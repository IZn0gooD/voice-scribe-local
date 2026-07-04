//! Capture du son de sortie sur Windows via WASAPI loopback (fournit `cpal`).
//!
//! cpal active automatiquement le mode loopback lorsqu'on appelle
//! `build_input_stream` sur un *output device*. C'est l'API native
//! recommandée pour la capture du mix de sortie sans pilote tiers.
//!
//! ## Optim hot path
//!
//! - Le callback cpal s'exécute toujours sur le **même thread** (thread audio
//!   WASAPI), donc le `staging` est gardé dans une `Cell`/closure capturée par
//!   `move`, **sans Mutex**.
//! - La conversion i16/u16 -> f32 se fait directement dans le staging (pas de
//!   `Vec` intermédiaire alloué par callback).
//! - `staging` et un `block_buf` sont pré-alloués à la taille cible et
//!   réutilisés à chaque tick.

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, Host, SampleFormat, StreamConfig};

use super::resampler::StreamResampler;
use super::system::OutputDeviceId;
use super::{AudioFrame, AudioOutputDevice, AudioSource, FrameSink, TARGET_SAMPLE_RATE};

pub fn list_outputs() -> Result<Vec<AudioOutputDevice>, String> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());
    let mut out = Vec::new();
    for d in host.output_devices().map_err(|e| e.to_string())? {
        let name = d.name().map_err(|e| e.to_string())?;
        let is_default = default_name.as_deref() == Some(name.as_str());
        out.push(AudioOutputDevice {
            id: name.clone(),
            name,
            is_default,
        });
    }
    Ok(out)
}

/// Source audio "loopback" : ouvre le stream sur un thread dédié (cpal::Stream
/// n'est pas `Send`, donc tout le cycle de vie reste confiné à ce thread)
/// et écoute l'arrêt via un channel.
pub struct WasapiLoopbackSource {
    device_name: OutputDeviceId,
    stop_tx: Mutex<Option<Sender<()>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl WasapiLoopbackSource {
    pub fn new(device_name: OutputDeviceId) -> Result<Self, String> {
        Ok(Self {
            device_name,
            stop_tx: Mutex::new(None),
            worker: Mutex::new(None),
        })
    }

    fn pick_device(host: &Host, name: &OutputDeviceId) -> Result<Device, String> {
        if let Some(target) = name {
            for d in host.output_devices().map_err(|e| e.to_string())? {
                if d.name().ok().as_deref() == Some(target.as_str()) {
                    return Ok(d);
                }
            }
            return Err(format!("Périphérique de sortie introuvable : {target}"));
        }
        host.default_output_device()
            .ok_or_else(|| "Aucun périphérique de sortie par défaut.".into())
    }
}

/// État interne du callback audio (mono-thread WASAPI). Tous les buffers sont
/// pré-alloués pour éviter toute allocation pendant la capture.
struct CaptureState {
    sink: FrameSink,
    channels: u16,
    /// Cible d'agrégation en frames (≈50 ms).
    target_frames: usize,
    /// Buffer interleaved f32, capacité ≈ 4× la cible.
    staging: Vec<f32>,
    /// Buffer mono temporaire, réutilisé.
    mono: Vec<f32>,
    /// Resampler FFT haute qualité (état persistant pour le streaming).
    resampler: StreamResampler,
    /// Buffer de sortie 16 kHz, réutilisé.
    out16k: Vec<f32>,
}

impl CaptureState {
    fn new(sink: FrameSink, src_rate: u32, channels: u16) -> Result<Self, String> {
        let target_frames = ((src_rate as usize) / 20).max(256);
        let cap = target_frames * channels as usize * 4;
        let resampler = StreamResampler::new(src_rate, TARGET_SAMPLE_RATE)?;
        Ok(Self {
            sink,
            channels,
            target_frames,
            staging: Vec::with_capacity(cap),
            mono: Vec::with_capacity(target_frames * 4),
            resampler,
            out16k: Vec::with_capacity(target_frames),
        })
    }

    /// Pousse les samples interleaved f32 dans le staging puis flush par paquets.
    fn push_f32(&mut self, src: &[f32]) {
        self.staging.extend_from_slice(src);
        self.try_flush();
    }

    fn push_i16(&mut self, src: &[i16]) {
        self.staging.reserve(src.len());
        for &s in src {
            self.staging.push(s as f32 / i16::MAX as f32);
        }
        self.try_flush();
    }

    fn push_u16(&mut self, src: &[u16]) {
        self.staging.reserve(src.len());
        for &s in src {
            self.staging.push((s as f32 - 32768.0) / 32768.0);
        }
        self.try_flush();
    }

    fn try_flush(&mut self) {
        let needed = self.target_frames * self.channels as usize;
        if self.staging.len() < needed {
            return;
        }
        // Travaille seulement sur des multiples du nombre de canaux pour ne pas
        // couper une frame en deux (et préserver l'alignement stéréo).
        let usable_frames = self.staging.len() / self.channels as usize;
        let usable = usable_frames * self.channels as usize;

        // Downmix mono dans `self.mono` (réutilise sa capacité).
        self.mono.clear();
        self.mono.reserve(usable_frames);
        downmix_into(&self.staging[..usable], self.channels, &mut self.mono);
        // Conserve les samples surnuméraires (frame partielle finale) en tête.
        if usable < self.staging.len() {
            self.staging.copy_within(usable.., 0);
            self.staging.truncate(self.staging.len() - usable);
        } else {
            self.staging.clear();
        }

        // Resample FFT haute qualité, append dans out16k réutilisé.
        self.out16k.clear();
        self.resampler.process(&self.mono, &mut self.out16k);
        if !self.out16k.is_empty() {
            // Take + remplace par un Vec vide (capacité regagnée à la prochaine alloc).
            // Le sink consomme le Vec, on en réserve un nouveau de même capacité.
            let cap = self.out16k.capacity();
            let frame = AudioFrame {
                samples: std::mem::replace(&mut self.out16k, Vec::with_capacity(cap)),
            };
            (self.sink)(frame);
        }
    }
}

/// Variante de downmix qui écrit dans un buffer `dst` réutilisé.
fn downmix_into(interleaved: &[f32], channels: u16, dst: &mut Vec<f32>) {
    if channels <= 1 {
        dst.extend_from_slice(interleaved);
        return;
    }
    let ch = channels as usize;
    let frames = interleaved.len() / ch;
    let inv = 1.0 / channels as f32;
    for i in 0..frames {
        let base = i * ch;
        let mut s = 0f32;
        for c in 0..ch {
            s += interleaved[base + c];
        }
        dst.push(s * inv);
    }
}

impl AudioSource for WasapiLoopbackSource {
    fn start(&mut self, sink: FrameSink) -> Result<(), String> {
        // Stop éventuel d'une session précédente.
        let _ = self.stop();

        let device_name = self.device_name.clone();
        let (stop_tx, stop_rx) = channel::<()>();
        let (init_tx, init_rx) = channel::<Result<(), String>>();

        let handle = std::thread::spawn(move || {
            let host = cpal::default_host();
            let device = match Self::pick_device(&host, &device_name) {
                Ok(d) => d,
                Err(e) => {
                    let _ = init_tx.send(Err(e));
                    return;
                }
            };

            let config = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("config sortie : {e}")));
                    return;
                }
            };

            let src_rate = config.sample_rate().0;
            let channels = config.channels();
            let stream_cfg: StreamConfig = config.clone().into();

            let err_cb = |e| eprintln!("[loopback] erreur stream : {e}");

            // L'état est confiné au callback (thread audio WASAPI = mono-thread).
            let stream_res = match config.sample_format() {
                SampleFormat::F32 => match CaptureState::new(sink, src_rate, channels) {
                    Ok(mut st) => device.build_input_stream(
                        &stream_cfg,
                        move |data: &[f32], _| st.push_f32(data),
                        err_cb,
                        None,
                    ),
                    Err(e) => {
                        let _ = init_tx.send(Err(format!("init capture state : {e}")));
                        return;
                    }
                },
                SampleFormat::I16 => match CaptureState::new(sink, src_rate, channels) {
                    Ok(mut st) => device.build_input_stream(
                        &stream_cfg,
                        move |data: &[i16], _| st.push_i16(data),
                        err_cb,
                        None,
                    ),
                    Err(e) => {
                        let _ = init_tx.send(Err(format!("init capture state : {e}")));
                        return;
                    }
                },
                SampleFormat::U16 => match CaptureState::new(sink, src_rate, channels) {
                    Ok(mut st) => device.build_input_stream(
                        &stream_cfg,
                        move |data: &[u16], _| st.push_u16(data),
                        err_cb,
                        None,
                    ),
                    Err(e) => {
                        let _ = init_tx.send(Err(format!("init capture state : {e}")));
                        return;
                    }
                },
                other => {
                    let _ = init_tx.send(Err(format!("Format audio non géré : {other:?}")));
                    return;
                }
            };

            let stream = match stream_res {
                Ok(s) => s,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("ouverture loopback : {e}")));
                    return;
                }
            };

            if let Err(e) = stream.play() {
                let _ = init_tx.send(Err(format!("démarrage loopback : {e}")));
                return;
            }

            let _ = init_tx.send(Ok(()));
            // Bloque jusqu'à `stop_tx` détruit ou message reçu.
            let _ = stop_rx.recv();
            // Drop explicite = arrêt propre côté cpal/WASAPI.
            drop(stream);
        });

        match init_rx.recv() {
            Ok(Ok(())) => {
                *self.stop_tx.lock().map_err(|_| "mutex stop_tx")? = Some(stop_tx);
                *self.worker.lock().map_err(|_| "mutex worker")? = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(e) => {
                let _ = handle.join();
                Err(format!("init capture : {e}"))
            }
        }
    }

    fn stop(&mut self) -> Result<(), String> {
        if let Some(tx) = self.stop_tx.lock().map_err(|_| "mutex stop_tx")?.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.worker.lock().map_err(|_| "mutex worker")?.take() {
            let _ = h.join();
        }
        Ok(())
    }
}

impl Drop for WasapiLoopbackSource {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

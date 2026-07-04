//! Capture du son système sur macOS via ScreenCaptureKit (macOS 13+).
//!
//! NOTE : implémentation stub, gated par `feature = "system-macos"`. Le
//! squelette définit l'interface ; le branchement réel SCStream est à finir
//! côté delegate audio (CMSampleBuffer -> [f32] -> downmix/resample -> sink).

use super::system::OutputDeviceId;
use super::{AudioOutputDevice, AudioSource, FrameSink};

pub fn list_outputs() -> Result<Vec<AudioOutputDevice>, String> {
    // SCK ne raisonne pas par "sink audio" mais par display/app. On expose
    // une entrée logique unique ("default") pour le moment.
    Ok(vec![AudioOutputDevice {
        id: "system-default".into(),
        name: "Sortie système (ScreenCaptureKit)".into(),
        is_default: true,
    }])
}

pub struct ScreenCaptureKitSource {
    _device: OutputDeviceId,
}

impl ScreenCaptureKitSource {
    pub fn new(device: OutputDeviceId) -> Result<Self, String> {
        Ok(Self { _device: device })
    }
}

impl AudioSource for ScreenCaptureKitSource {
    fn start(&mut self, _sink: FrameSink) -> Result<(), String> {
        // TODO :
        //   1. SCShareableContent::current() -> first display
        //   2. SCContentFilter excluant la fenêtre de l'app pour éviter la boucle
        //   3. SCStreamConfiguration { capturesAudio: true, sampleRate: 16000, channelCount: 1 }
        //   4. addStreamOutput(self, type: .audio)
        //   5. Dans le delegate audio : CMSampleBuffer -> &[f32]
        //      -> downmix_to_mono -> resample_linear -> sink(AudioFrame { samples })
        Err("ScreenCaptureKit : implémentation à finir.".into())
    }

    fn stop(&mut self) -> Result<(), String> {
        Ok(())
    }
}

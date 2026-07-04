//! Gestionnaire de capture audio native (loopback système).
//!
//! Détient la source courante (`Box<dyn AudioSource>`) et expose `start_system` /
//! `stop`. Le `LiveController` reçoit les samples via un `LivePusher` cloné dans
//! le `FrameSink`, ce qui évite tout couplage entre la source et Tauri/Whisper.

use std::sync::{Arc, Mutex};

use super::system::OutputDeviceId;
use super::{system, AudioFrame, AudioSource, FrameSink};
use crate::live::{LiveErrorPayload, LivePusher};
use tauri::{AppHandle, Emitter};

#[derive(Default)]
pub struct AudioCaptureManager {
    current: Mutex<Option<Box<dyn AudioSource>>>,
}

impl AudioCaptureManager {
    pub fn start_system(
        &self,
        device: OutputDeviceId,
        pusher: LivePusher,
        app: AppHandle,
    ) -> Result<(), String> {
        // Idempotence : on coupe toute capture native déjà en cours.
        self.stop_inner()?;

        let mut source = system::build_system_source(device)?;

        let sink: FrameSink = Arc::new(move |frame: AudioFrame| {
            if let Err(e) = pusher.push(frame.samples) {
                eprintln!("[audio] push live: {e}");
            }
        });

        if let Err(e) = source.start(sink) {
            // Émet l'erreur sur le canal partagé pour cohérence avec le mode micro.
            let _ = app.emit(
                "live:error",
                LiveErrorPayload {
                    message: format!("Capture système : {e}"),
                },
            );
            return Err(e);
        }

        *self.current.lock().map_err(|_| "mutex audio mgr")? = Some(source);
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        self.stop_inner()
    }

    fn stop_inner(&self) -> Result<(), String> {
        if let Some(mut src) = self
            .current
            .lock()
            .map_err(|_| "mutex audio mgr")?
            .take()
        {
            src.stop()?;
        }
        Ok(())
    }
}

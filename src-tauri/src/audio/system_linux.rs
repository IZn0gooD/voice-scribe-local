//! Capture du son système sur Linux via PipeWire monitor source.
//!
//! NOTE : implémentation stub, gated par `feature = "system-linux"`.
//! Pattern attendu :
//!   - `pw::MainLoop` + `pw::Context` + `pw::Core`
//!   - `pw::Stream::new` capture, target = `<sink>.monitor`
//!   - format négocié `audio.format = F32` mono 16 kHz si possible
//!   - dans le `process()` callback : remplir `AudioFrame` -> sink

use super::system::OutputDeviceId;
use super::{AudioOutputDevice, AudioSource, FrameSink};

pub fn list_outputs() -> Result<Vec<AudioOutputDevice>, String> {
    // À implémenter : énumérer les nodes PW media.class = "Audio/Sink"
    // et exposer leur monitor associé.
    Err("PipeWire : énumération des sinks non implémentée.".into())
}

pub struct PipewireMonitorSource {
    _device: OutputDeviceId,
}

impl PipewireMonitorSource {
    pub fn new(device: OutputDeviceId) -> Result<Self, String> {
        Ok(Self { _device: device })
    }
}

impl AudioSource for PipewireMonitorSource {
    fn start(&mut self, _sink: FrameSink) -> Result<(), String> {
        Err("PipeWire monitor : implémentation à finir.".into())
    }

    fn stop(&mut self) -> Result<(), String> {
        Ok(())
    }
}

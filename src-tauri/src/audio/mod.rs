//! Abstraction de source audio. Tout converge en f32 mono 16 kHz pour Whisper.
//!
//! Le micro reste capté côté front (déjà en place via `getUserMedia`/`AudioContext`),
//! cette abstraction sert principalement à brancher des sources natives
//! (capture du son système / loopback) en gardant `LiveController` audio-agnostique.

pub mod manager;
pub mod resample;
pub mod resampler;
pub mod system;

#[cfg(target_os = "windows")]
pub(crate) mod system_windows;

#[cfg(all(target_os = "macos", feature = "system-macos"))]
pub(crate) mod system_macos;

#[cfg(all(target_os = "linux", feature = "system-linux"))]
pub(crate) mod system_linux;

use serde::Serialize;
use std::sync::Arc;

/// Format pivot consommé par `LiveController` puis Whisper.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Bloc audio livré au consommateur, déjà mono 16 kHz f32.
#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub samples: Vec<f32>,
}

/// Périphérique de sortie observable (loopback).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Sink audio thread-safe : les sources natives le clonent et l'appellent
/// depuis leur thread interne (callback WASAPI / SCStream / PipeWire).
pub type FrameSink = Arc<dyn Fn(AudioFrame) + Send + Sync + 'static>;

/// Trait commun à toute source audio native (loopback, capture par-app, fichier, ...).
///
/// Contrat : après `start`, la source pousse périodiquement des `AudioFrame`
/// (mono 16 kHz f32) dans le `FrameSink` jusqu'à `stop`.
pub trait AudioSource: Send {
    fn start(&mut self, sink: FrameSink) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
}

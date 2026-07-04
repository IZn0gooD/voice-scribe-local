//! Façade portable pour la capture du son système (loopback).
//!
//! Dispatch via `cfg(target_os)` :
//! - Windows : WASAPI loopback (toujours actif, dépend de `cpal`).
//! - macOS   : ScreenCaptureKit (feature `system-macos`, requis macOS 13+).
//! - Linux   : PipeWire monitor (feature `system-linux`).
//!
//! En l'absence d'implémentation pour l'OS courant, `list_outputs` et
//! `build_system_source` renvoient une erreur explicite ; le front bascule
//! alors sur le mode micro.

use super::{AudioOutputDevice, AudioSource};

#[cfg(target_os = "windows")]
use super::system_windows;

#[cfg(all(target_os = "macos", feature = "system-macos"))]
use super::system_macos;

#[cfg(all(target_os = "linux", feature = "system-linux"))]
use super::system_linux;

/// Identifiant opaque d'un périphérique de sortie loopback (`None` = défaut).
pub type OutputDeviceId = Option<String>;

#[cfg(not(any(
    target_os = "windows",
    all(target_os = "macos", feature = "system-macos"),
    all(target_os = "linux", feature = "system-linux"),
)))]
const SYSTEM_AUDIO_ERR: &str =
    "Capture du son système non supportée sur cet OS / build (active la feature \
     `system-macos` ou `system-linux` à la compilation).";

pub fn list_outputs() -> Result<Vec<AudioOutputDevice>, String> {
    #[cfg(target_os = "windows")]
    {
        system_windows::list_outputs()
    }
    #[cfg(all(target_os = "macos", feature = "system-macos"))]
    {
        system_macos::list_outputs()
    }
    #[cfg(all(target_os = "linux", feature = "system-linux"))]
    {
        system_linux::list_outputs()
    }
    #[cfg(not(any(
        target_os = "windows",
        all(target_os = "macos", feature = "system-macos"),
        all(target_os = "linux", feature = "system-linux"),
    )))]
    {
        Err(SYSTEM_AUDIO_ERR.into())
    }
}

pub fn build_system_source(device: OutputDeviceId) -> Result<Box<dyn AudioSource>, String> {
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(system_windows::WasapiLoopbackSource::new(device)?))
    }
    #[cfg(all(target_os = "macos", feature = "system-macos"))]
    {
        Ok(Box::new(system_macos::ScreenCaptureKitSource::new(device)?))
    }
    #[cfg(all(target_os = "linux", feature = "system-linux"))]
    {
        Ok(Box::new(system_linux::PipewireMonitorSource::new(device)?))
    }
    #[cfg(not(any(
        target_os = "windows",
        all(target_os = "macos", feature = "system-macos"),
        all(target_os = "linux", feature = "system-linux"),
    )))]
    {
        let _ = device;
        Err(SYSTEM_AUDIO_ERR.into())
    }
}

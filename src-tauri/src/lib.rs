mod audio;
mod live;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use whisper_rs::{
    convert_integer_to_float_audio, convert_stereo_to_mono_audio, FullParams, SamplingStrategy,
    WhisperContext, WhisperContextParameters, WhisperVadParams,
};

use crate::audio::manager::AudioCaptureManager;

#[derive(Clone)]
pub(crate) struct WhisperCache(Arc<Mutex<Option<(PathBuf, WhisperContext)>>>);

impl Default for WhisperCache {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct AppSettingsDto {
    pub whisper_model_path: Option<String>,
    /// Active la VAD Silero (réduit drastiquement les hallucinations).
    /// Défaut : `true` si le modèle est présent.
    #[serde(default)]
    pub vad_enabled: Option<bool>,
    /// Seuil de probabilité voix Silero (0.0–1.0). Défaut 0.5 (Silero officiel).
    /// Plus haut = plus strict (moins de faux positifs, mais peut couper des
    /// passages parlés faibles).
    #[serde(default)]
    pub vad_threshold: Option<f32>,
}

#[derive(Debug, Serialize)]
pub struct ModelStatus {
    pub configured_path: Option<String>,
    pub file_exists: bool,
    pub resolved_path: Option<String>,
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("settings.json"))
}

fn load_settings(app: &AppHandle) -> Result<AppSettingsDto, String> {
    let path = settings_path(app)?;
    if !path.exists() {
        return Ok(AppSettingsDto::default());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

fn save_settings(app: &AppHandle, s: &AppSettingsDto) -> Result<(), String> {
    let path = settings_path(app)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let raw = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&path, raw).map_err(|e| e.to_string())
}

fn persist_model_path(app: &AppHandle, path: String, cache: &WhisperCache) -> Result<(), String> {
    let pb = PathBuf::from(&path);
    if !pb.is_file() {
        return Err("Le fichier modèle est introuvable.".into());
    }
    // Préserve les autres settings (vad_enabled, vad_threshold).
    let mut s = load_settings(app).unwrap_or_default();
    s.whisper_model_path = Some(path);
    save_settings(app, &s)?;
    *cache.0.lock().map_err(|_| "mutex")? = None;
    Ok(())
}

fn env_model_path() -> Option<PathBuf> {
    std::env::var("WHISPER_MODEL_PATH")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

fn exe_adjacent_models() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join("models").join("ggml-tiny.bin"),
                dir.join("models").join("ggml-base.bin"),
                dir.join("models").join("ggml-small.bin"),
                dir.join("ggml-tiny.bin"),
                dir.join("ggml-base.bin"),
                dir.join("ggml-small.bin"),
            ];
            for c in candidates {
                if c.is_file() {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// Modèles GGML fournis via `bundle.resources` (Tauri), sous `models/*.bin`.
fn bundled_resource_models(app: &AppHandle) -> Vec<PathBuf> {
    const NAMES: [&str; 3] = ["ggml-tiny.bin", "ggml-base.bin", "ggml-small.bin"];
    let mut out = Vec::new();
    for name in NAMES {
        let rel = format!("models/{name}");
        if let Ok(p) = app.path().resolve(&rel, BaseDirectory::Resource) {
            if p.is_file() {
                out.push(p);
            }
        }
    }
    out
}

pub(crate) fn resolve_model_path_inner(app: &AppHandle) -> Result<PathBuf, String> {
    if let Ok(s) = load_settings(app) {
        if let Some(ref p) = s.whisper_model_path {
            let pb = PathBuf::from(p);
            if pb.is_file() {
                return Ok(pb);
            }
        }
    }
    if let Some(p) = env_model_path() {
        return Ok(p);
    }
    for p in bundled_resource_models(app) {
        return Ok(p);
    }
    for p in exe_adjacent_models() {
        return Ok(p);
    }
    Err(
        "Aucun modèle Whisper trouvé. Définissez le chemin (bouton « Modèle »), la variable \
         WHISPER_MODEL_PATH, placez un fichier ggml-*.bin dans le dossier models/ à côté de \
         l'exécutable (build portable), ou incluez un .bin dans les ressources Tauri (bundle)."
            .into(),
    )
}

fn wav_bytes_to_mono_16k(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let cursor = Cursor::new(bytes);
    let reader = hound::WavReader::new(cursor).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    if spec.sample_format != hound::SampleFormat::Int || spec.bits_per_sample != 16 {
        return Err("Seul le PCM 16 bits entier est pris en charge.".into());
    }
    let channels = spec.channels;
    let sample_rate = spec.sample_rate;
    let samples: Vec<i16> = reader
        .into_samples::<i16>()
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let mut audio = vec![0f32; samples.len()];
    convert_integer_to_float_audio(&samples, &mut audio).map_err(|e| e.to_string())?;
    let mono = if channels == 1 {
        audio
    } else if channels == 2 {
        let mut o = vec![0f32; audio.len() / 2];
        convert_stereo_to_mono_audio(&audio, &mut o).map_err(|e| e.to_string())?;
        o
    } else {
        return Err(format!("Canaux non supportés : {channels} (attendu 1 ou 2)."));
    };
    Ok(crate::audio::resampler::resample_oneshot(
        &mono,
        sample_rate,
        16_000,
    ))
}

pub(crate) fn clip_prompt_tail(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    s.chars()
        .rev()
        .take(max_chars)
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

/// `single_segment`: true pour les fenêtres live courtes.
/// Segment de transcription avec timestamps **en millisecondes** depuis
/// le début de la fenêtre audio analysée (pas depuis le début de la session).
/// L'appelant est responsable d'ajouter un offset si la fenêtre n'est pas
/// alignée sur le t=0 de la session live.
#[derive(Debug, Serialize, Clone)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Configuration VAD (Silero) à appliquer à un appel Whisper.
/// Construite à partir des settings utilisateur via [`build_vad_config`].
#[derive(Debug, Clone)]
pub struct VadConfig {
    pub model_path: String,
    pub threshold: f32,
}

pub(crate) fn run_transcribe_pcm(
    cache: &WhisperCache,
    model_path: &Path,
    pcm: &[f32],
    initial_prompt: Option<&str>,
    single_segment: bool,
    vad: Option<&VadConfig>,
) -> Result<String, String> {
    let (text, _segments) = run_transcribe_pcm_full(
        cache,
        model_path,
        pcm,
        initial_prompt,
        single_segment,
        vad,
    )?;
    Ok(text)
}

pub(crate) fn run_transcribe_pcm_full(
    cache: &WhisperCache,
    model_path: &Path,
    pcm: &[f32],
    initial_prompt: Option<&str>,
    single_segment: bool,
    vad: Option<&VadConfig>,
) -> Result<(String, Vec<TranscriptSegment>), String> {
    if pcm.len() < 160 {
        return Ok((String::new(), Vec::new()));
    }

    let mut guard = cache.0.lock().map_err(|_| "mutex empoisonné")?;
    let need_reload = match &*guard {
        Some((p, _)) => p != model_path,
        None => true,
    };
    if need_reload {
        let ctx = WhisperContext::new_with_params(model_path, WhisperContextParameters::default())
            .map_err(|e| format!("Chargement du modèle : {e}"))?;
        *guard = Some((model_path.to_path_buf(), ctx));
    }
    let (_, ctx) = guard.as_ref().ok_or("contexte Whisper manquant")?;
    let mut state = ctx.create_state().map_err(|e| e.to_string())?;

    let n_threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8) as i32)
        .unwrap_or(4);

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(n_threads);
    params.set_language(Some("fr"));
    params.set_translate(false);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    // === Anti-hallucination ===
    // Fallback de température : si Whisper produit un décodage à compression
    // ratio anormal (= répétition stuck) ou logprob moyen trop bas, il
    // ré-essaie automatiquement avec une température plus haute (jusqu'à 1.0).
    // Casse les boucles déterministes du type "C'est X, c'est X, c'est X..."
    // typiques du décodage greedy à T=0 sur audio non vocal (musique, jingle).
    params.set_temperature(0.0);
    params.set_temperature_inc(0.2);
    params.set_entropy_thold(2.4); // valeur par défaut OpenAI
    params.set_logprob_thold(-1.0);
    // Supprime les tokens non-speech (musique, applaudissements, [BLANK_AUDIO]…)
    // qui sont à l'origine des hallucinations comme « Sous-titres : Amara.org »
    // ou des phrases inventées sur des passages musicaux.
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    if single_segment {
        params.set_single_segment(true);
    }
    if let Some(p) = initial_prompt {
        if !p.is_empty() {
            params.set_initial_prompt(p);
        }
    }

    // === VAD Silero (whisper.cpp ≥ v1.7) ===
    // Si un modèle VAD est fourni, on demande à Whisper de ne décoder que
    // les segments réellement parlés. Casse la quasi-totalité des
    // hallucinations restantes (silence, musique, bruit de fond constant)
    // et améliore les timestamps des segments produits.
    //
    // Note importante : `set_vad_model_path` doit IMPÉRATIVEMENT précéder
    // `enable_vad(true)` (whisper-rs panique sinon). On garde aussi une
    // référence au CString pour ne pas qu'il soit libéré avant `state.full`.
    if let Some(cfg) = vad {
        params.set_vad_model_path(Some(&cfg.model_path));
        let mut vad_p = WhisperVadParams::new();
        vad_p.set_threshold(cfg.threshold);
        // Heuristiques Silero recommandées par whisper.cpp upstream pour le
        // streaming temps réel français.
        vad_p.set_min_speech_duration(250);
        vad_p.set_min_silence_duration(100);
        vad_p.set_speech_pad(30);
        vad_p.set_samples_overlap(0.1);
        params.set_vad_params(vad_p);
        params.enable_vad(true);
    }

    state.full(params, pcm).map_err(|e| e.to_string())?;

    let mut lines = Vec::new();
    let mut segments = Vec::new();
    for segment in state.as_iter() {
        let t = segment.to_string();
        let trimmed = t.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Whisper retourne les timestamps en centisecondes (10 ms).
        let start_cs = segment.start_timestamp().max(0) as u64;
        let end_cs = segment.end_timestamp().max(0) as u64;
        segments.push(TranscriptSegment {
            start_ms: start_cs * 10,
            end_ms: end_cs * 10,
            text: trimmed.to_string(),
        });
        lines.push(trimmed.to_string());
    }
    Ok((lines.join(" ").trim().to_string(), segments))
}

#[derive(Debug, Serialize)]
pub struct TranscriptionResult {
    pub text: String,
    pub segments: Vec<TranscriptSegment>,
}

fn run_transcribe(
    cache: &WhisperCache,
    model_path: &Path,
    wav_bytes: &[u8],
    vad: Option<&VadConfig>,
) -> Result<TranscriptionResult, String> {
    let audio = wav_bytes_to_mono_16k(wav_bytes)?;
    if audio.len() < 160 {
        return Err("Audio trop court pour la transcription.".into());
    }
    let (text, segments) = run_transcribe_pcm_full(cache, model_path, &audio, None, false, vad)?;
    Ok(TranscriptionResult { text, segments })
}

fn file_path_to_string(path: tauri_plugin_fs::FilePath) -> Result<String, String> {
    path.into_path()
        .map_err(|_| "Chemin de fichier invalide".to_string())
        .map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn get_model_status(app: AppHandle) -> Result<ModelStatus, String> {
    let configured = load_settings(&app).ok().and_then(|s| s.whisper_model_path);
    let file_exists = configured
        .as_ref()
        .map(|p| Path::new(p).is_file())
        .unwrap_or(false);
    let resolved = resolve_model_path_inner(&app)
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    Ok(ModelStatus {
        configured_path: configured,
        file_exists,
        resolved_path: resolved,
    })
}

#[tauri::command]
fn set_whisper_model_path(
    app: AppHandle,
    path: String,
    cache: State<'_, WhisperCache>,
) -> Result<(), String> {
    persist_model_path(&app, path, &*cache)
}

#[tauri::command]
async fn pick_whisper_model(
    app: AppHandle,
    cache: State<'_, WhisperCache>,
) -> Result<Option<String>, String> {
    let path = app
        .dialog()
        .file()
        .set_title("Choisir un modèle Whisper (GGML)")
        .add_filter("GGML", &["bin"])
        .blocking_pick_file();
    let Some(file_path) = path else {
        return Ok(None);
    };
    let path_str = file_path_to_string(file_path)?;
    persist_model_path(&app, path_str.clone(), &*cache)?;
    Ok(Some(path_str))
}

#[tauri::command]
async fn transcribe_wav(
    app: AppHandle,
    wav_bytes: Vec<u8>,
    cache: State<'_, WhisperCache>,
) -> Result<TranscriptionResult, String> {
    let model_path = resolve_model_path_inner(&app)?;
    let vad = build_vad_config(&app);
    let cache = (*cache).clone();
    let model_path_clone = model_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        run_transcribe(&cache, &model_path_clone, &wav_bytes, vad.as_ref())
    })
    .await
    .map_err(|e| format!("tâche : {e}"))?
}

#[tauri::command]
fn list_audio_outputs() -> Result<Vec<crate::audio::AudioOutputDevice>, String> {
    crate::audio::system::list_outputs()
}

#[tauri::command]
fn system_audio_start(
    app: AppHandle,
    device_id: Option<String>,
    mgr: State<'_, AudioCaptureManager>,
    live: State<'_, live::LiveController>,
) -> Result<(), String> {
    let pusher = live.pusher();
    mgr.start_system(device_id, pusher, app)
}

#[tauri::command]
fn system_audio_stop(mgr: State<'_, AudioCaptureManager>) -> Result<(), String> {
    mgr.stop()
}

// === Silero VAD ======================================================
//
// Modèle Silero v5.1.2 packagé pour whisper.cpp (1,7 Mo). Utilisé en
// pré-traitement par whisper.cpp pour ne soumettre au décodage Whisper
// que les segments réellement parlés.
//
// Source officielle : https://huggingface.co/ggml-org/whisper-vad

const SILERO_FILENAME: &str = "ggml-silero-v5.1.2.bin";
const SILERO_URL: &str =
    "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin";

fn silero_local_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(models_dir(app)?.join(SILERO_FILENAME))
}

/// Construit la config VAD à passer à Whisper, en fonction des settings
/// utilisateur. Renvoie `None` si la VAD est désactivée ou si le modèle
/// Silero n'est pas téléchargé.
pub(crate) fn build_vad_config(app: &AppHandle) -> Option<VadConfig> {
    let s = load_settings(app).ok()?;
    // Défaut : VAD activée si modèle dispo (UX : on attend l'opposé d'opt-out).
    let enabled = s.vad_enabled.unwrap_or(true);
    if !enabled {
        return None;
    }
    let path = silero_local_path(app).ok()?;
    if !path.is_file() {
        return None;
    }
    Some(VadConfig {
        model_path: path.to_string_lossy().to_string(),
        threshold: s.vad_threshold.unwrap_or(0.5).clamp(0.05, 0.95),
    })
}

#[derive(Debug, Serialize)]
pub struct VadStatus {
    pub downloaded: bool,
    pub local_path: Option<String>,
    pub enabled: bool,
    pub threshold: f32,
    pub size_mb: u32,
}

#[tauri::command]
fn vad_status(app: AppHandle) -> Result<VadStatus, String> {
    let path = silero_local_path(&app)?;
    let downloaded = path.is_file();
    let s = load_settings(&app).unwrap_or_default();
    Ok(VadStatus {
        downloaded,
        local_path: if downloaded {
            Some(path.to_string_lossy().to_string())
        } else {
            None
        },
        enabled: s.vad_enabled.unwrap_or(true),
        threshold: s.vad_threshold.unwrap_or(0.5),
        size_mb: 2,
    })
}

#[tauri::command]
fn set_vad_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut s = load_settings(&app).unwrap_or_default();
    s.vad_enabled = Some(enabled);
    save_settings(&app, &s)
}

#[tauri::command]
fn set_vad_threshold(app: AppHandle, threshold: f32) -> Result<(), String> {
    let mut s = load_settings(&app).unwrap_or_default();
    s.vad_threshold = Some(threshold.clamp(0.05, 0.95));
    save_settings(&app, &s)
}

#[tauri::command]
async fn download_vad_model(app: AppHandle) -> Result<String, String> {
    let target = silero_local_path(&app)?;
    if target.is_file() {
        return Ok(target.to_string_lossy().to_string());
    }
    let tmp = target.with_extension("bin.partial");
    let _ = std::fs::remove_file(&tmp);

    let app_for_dl = app.clone();
    let tmp_for_dl = tmp.clone();
    let result: Result<(), String> = async move {
        let client = reqwest::Client::builder()
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(SILERO_URL)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {} sur {}", resp.status(), SILERO_URL));
        }
        let total = resp.content_length();
        let mut file = std::fs::File::create(&tmp_for_dl).map_err(|e| e.to_string())?;
        let mut stream = resp.bytes_stream();
        let mut bytes_done: u64 = 0;
        let mut last_emit = std::time::Instant::now();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| e.to_string())?;
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            bytes_done += bytes.len() as u64;
            if last_emit.elapsed().as_millis() >= 100 {
                let _ = app_for_dl.emit(
                    "vad:download:progress",
                    DownloadProgressPayload {
                        name: "silero".into(),
                        bytes_done,
                        bytes_total: total,
                    },
                );
                last_emit = std::time::Instant::now();
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        let _ = app_for_dl.emit(
            "vad:download:progress",
            DownloadProgressPayload {
                name: "silero".into(),
                bytes_done,
                bytes_total: total.or(Some(bytes_done)),
            },
        );
        Ok(())
    }
    .await;

    match result {
        Ok(()) => {
            std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
            // Active automatiquement si pas explicitement désactivé.
            let mut s = load_settings(&app).unwrap_or_default();
            if s.vad_enabled.is_none() {
                s.vad_enabled = Some(true);
                save_settings(&app, &s)?;
            }
            Ok(target.to_string_lossy().to_string())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

// === Catalogue de modèles téléchargeables =============================
//
// Catalogue restreint volontairement aux 4 modèles les plus utiles pour
// l'usage francophone temps réel : tiny (rapide, qualité moyenne),
// base (équilibre par défaut), small (qualité élevée), medium (qualité
// supérieure mais lourd ~1,5 GB et CPU élevé).
//
// On évite « large » qui pèse 3 GB et n'est pas utilisable en temps réel
// sur la plupart des machines.

#[derive(Debug, Serialize, Clone)]
pub struct ModelCatalogEntry {
    pub name: &'static str,
    pub display_name: &'static str,
    pub url: &'static str,
    pub size_mb: u32,
    pub description: &'static str,
}

const CATALOG: &[ModelCatalogEntry] = &[
    ModelCatalogEntry {
        name: "tiny",
        display_name: "Tiny",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
        size_mb: 75,
        description: "Très rapide, qualité moyenne. Idéal pour tester ou pour des machines modestes.",
    },
    ModelCatalogEntry {
        name: "base",
        display_name: "Base",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
        size_mb: 142,
        description: "Bon équilibre vitesse/qualité. Par défaut recommandé.",
    },
    ModelCatalogEntry {
        name: "small",
        display_name: "Small",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        size_mb: 466,
        description: "Qualité élevée. Recommandé pour les enregistrements importants.",
    },
    ModelCatalogEntry {
        name: "medium",
        display_name: "Medium",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin",
        size_mb: 1530,
        description: "Qualité supérieure, mais lourd. Vérifiez avoir 4 Go de RAM dispo.",
    },
];

#[derive(Debug, Serialize)]
pub struct ModelCatalogStatus {
    pub name: &'static str,
    pub display_name: &'static str,
    pub size_mb: u32,
    pub description: &'static str,
    pub local_path: Option<String>,
    pub downloaded: bool,
    pub is_active: bool,
}

fn models_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let models = dir.join("models");
    if !models.exists() {
        std::fs::create_dir_all(&models).map_err(|e| e.to_string())?;
    }
    Ok(models)
}

fn model_local_path(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    Ok(models_dir(app)?.join(format!("ggml-{name}.bin")))
}

#[tauri::command]
fn list_available_models(app: AppHandle) -> Result<Vec<ModelCatalogStatus>, String> {
    let active = load_settings(&app)
        .ok()
        .and_then(|s| s.whisper_model_path);
    let mut out = Vec::with_capacity(CATALOG.len());
    for entry in CATALOG {
        let path = model_local_path(&app, entry.name)?;
        let exists = path.is_file();
        let path_str = path.to_string_lossy().to_string();
        let is_active = active.as_deref() == Some(path_str.as_str());
        out.push(ModelCatalogStatus {
            name: entry.name,
            display_name: entry.display_name,
            size_mb: entry.size_mb,
            description: entry.description,
            local_path: if exists { Some(path_str) } else { None },
            downloaded: exists,
            is_active,
        });
    }
    Ok(out)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgressPayload {
    name: String,
    bytes_done: u64,
    bytes_total: Option<u64>,
}

#[tauri::command]
async fn download_model(
    app: AppHandle,
    name: String,
    cache: State<'_, WhisperCache>,
) -> Result<String, String> {
    let entry = CATALOG
        .iter()
        .find(|e| e.name == name)
        .ok_or_else(|| format!("Modèle inconnu : {name}"))?;
    let target = model_local_path(&app, entry.name)?;

    // Si déjà présent, on saute le download et on l'active.
    if target.is_file() {
        let path_str = target.to_string_lossy().to_string();
        let cache_clone = (*cache).clone();
        persist_model_path(&app, path_str.clone(), &cache_clone)?;
        return Ok(path_str);
    }

    let tmp = target.with_extension("bin.partial");
    // Nettoie un éventuel résidu de download interrompu pour éviter
    // d'écrire un fichier corrompu.
    let _ = std::fs::remove_file(&tmp);

    let url = entry.url.to_string();
    let name_for_event = entry.name.to_string();
    let app_for_dl = app.clone();
    let tmp_for_dl = tmp.clone();

    let download_result: Result<(), String> = async move {
        let client = reqwest::Client::builder()
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client.get(&url).send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {} sur {}", resp.status(), url));
        }
        let total = resp.content_length();
        let mut file = std::fs::File::create(&tmp_for_dl).map_err(|e| e.to_string())?;
        let mut stream = resp.bytes_stream();
        let mut bytes_done: u64 = 0;
        // Throttle des events à ~10/s pour ne pas saturer le bridge IPC.
        let mut last_emit = std::time::Instant::now();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| e.to_string())?;
            file.write_all(&bytes).map_err(|e| e.to_string())?;
            bytes_done += bytes.len() as u64;
            if last_emit.elapsed().as_millis() >= 100 {
                let _ = app_for_dl.emit(
                    "model:download:progress",
                    DownloadProgressPayload {
                        name: name_for_event.clone(),
                        bytes_done,
                        bytes_total: total,
                    },
                );
                last_emit = std::time::Instant::now();
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        // Émet une dernière progression à 100 %.
        let _ = app_for_dl.emit(
            "model:download:progress",
            DownloadProgressPayload {
                name: name_for_event,
                bytes_done,
                bytes_total: total.or(Some(bytes_done)),
            },
        );
        Ok(())
    }
    .await;

    match download_result {
        Ok(()) => {
            std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
            let path_str = target.to_string_lossy().to_string();
            let cache_clone = (*cache).clone();
            persist_model_path(&app, path_str.clone(), &cache_clone)?;
            Ok(path_str)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[tauri::command]
fn activate_local_model(
    app: AppHandle,
    name: String,
    cache: State<'_, WhisperCache>,
) -> Result<String, String> {
    let entry = CATALOG
        .iter()
        .find(|e| e.name == name)
        .ok_or_else(|| format!("Modèle inconnu : {name}"))?;
    let path = model_local_path(&app, entry.name)?;
    if !path.is_file() {
        return Err("Modèle non téléchargé.".into());
    }
    let path_str = path.to_string_lossy().to_string();
    persist_model_path(&app, path_str.clone(), &*cache)?;
    Ok(path_str)
}

#[tauri::command]
fn delete_local_model(app: AppHandle, name: String) -> Result<(), String> {
    let entry = CATALOG
        .iter()
        .find(|e| e.name == name)
        .ok_or_else(|| format!("Modèle inconnu : {name}"))?;
    let path = model_local_path(&app, entry.name)?;
    if path.is_file() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// === Auto-save / recovery ============================================
//
// Persiste périodiquement le transcript courant pour récupérer une session
// en cas de crash, freeze, ou fermeture brutale. Le fichier est volontairement
// dans `app_data_dir` (et non `app_config_dir`) pour ne pas mélanger avec la
// configuration utilisateur. Un seul fichier `recovery.json` est maintenu —
// la session précédente est écrasée à chaque sauvegarde, ce qui suffit pour
// l'objectif « ne pas perdre 1h de boulot ».

#[derive(Debug, Serialize, Deserialize)]
pub struct RecoverySnapshot {
    pub text: String,
    /// Timestamp (epoch ms) de la dernière sauvegarde.
    pub saved_at_ms: u64,
    /// Indique si la session live était active au moment du snapshot
    /// (utile pour informer l'utilisateur lors d'une récupération).
    pub live_was_active: bool,
}

fn recovery_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    if !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(dir.join("recovery.json"))
}

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[tauri::command]
fn autosave_session(
    app: AppHandle,
    text: String,
    live_was_active: bool,
) -> Result<(), String> {
    // Court-circuit : pas la peine de persister un transcript vide.
    if text.trim().is_empty() {
        return Ok(());
    }
    let snap = RecoverySnapshot {
        text,
        saved_at_ms: now_epoch_ms(),
        live_was_active,
    };
    let json = serde_json::to_vec_pretty(&snap).map_err(|e| e.to_string())?;
    let path = recovery_path(&app)?;
    // Écriture atomique : fichier temporaire puis rename, pour éviter de
    // laisser un JSON tronqué si l'app crashe pendant le write.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn load_recovery(app: AppHandle) -> Result<Option<RecoverySnapshot>, String> {
    let path = recovery_path(&app)?;
    if !path.exists() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    // Tolérant : si le fichier est corrompu (ex. crash en plein write avant
    // l'introduction du rename atomique), on l'ignore plutôt que d'échouer.
    let snap: RecoverySnapshot = match serde_json::from_slice(&bytes) {
        Ok(s) => s,
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            return Ok(None);
        }
    };
    Ok(Some(snap))
}

#[tauri::command]
fn clear_recovery(app: AppHandle) -> Result<(), String> {
    let path = recovery_path(&app)?;
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn save_transcript_file(
    app: AppHandle,
    text: String,
    suggested_name: Option<String>,
    extension: Option<String>,
    filter_label: Option<String>,
) -> Result<Option<String>, String> {
    let ext = extension.unwrap_or_else(|| "txt".to_string());
    let name = suggested_name.unwrap_or_else(|| format!("transcription.{ext}"));
    let label = filter_label.unwrap_or_else(|| "Texte".to_string());
    let path = app
        .dialog()
        .file()
        .set_title("Enregistrer")
        .set_file_name(&name)
        .add_filter(&label, &[ext.as_str()])
        .blocking_save_file();
    let Some(file_path) = path else {
        return Ok(None);
    };
    let path_str = file_path_to_string(file_path)?;
    let p = PathBuf::from(&path_str);
    std::fs::write(&p, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Some(path_str))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(WhisperCache::default())
        .manage(live::LiveController::default())
        .manage(AudioCaptureManager::default())
        .invoke_handler(tauri::generate_handler![
            get_model_status,
            set_whisper_model_path,
            pick_whisper_model,
            transcribe_wav,
            save_transcript_file,
            live::live_start,
            live::live_push_pcm_raw,
            live::live_stop,
            list_audio_outputs,
            system_audio_start,
            system_audio_stop,
            autosave_session,
            load_recovery,
            clear_recovery,
            list_available_models,
            download_model,
            activate_local_model,
            delete_local_model,
            vad_status,
            set_vad_enabled,
            set_vad_threshold,
            download_vad_model,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

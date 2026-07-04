//! Session de transcription « live » longue durée.
//!
//! ## Architecture
//!
//! - **Brouillon** (`live:partial`) : tick rapide sur la fenêtre courante (~4 s).
//! - **Commit progressif** (`live:committed`) : dès qu'un segment de ~28 s est
//!   accumulé hors de la fenêtre, il est transcrit en mode multi-segment et
//!   poussé au front, qui l'append au transcript validé. Un overlap de 2 s
//!   est conservé pour la cohérence prosodique entre commits.
//! - **Stop** (`live:done`) : transcrit uniquement la queue non commitée
//!   (≤ ~28 s), donc finalisation rapide même après plusieurs heures.
//!
//! ## Buffer
//!
//! `pcm` est un `Vec<f32>` qui croît jusqu'à `LIVE_HARD_CAP_SAMPLES` (1 h
//! par défaut). On ne *drain* jamais en flux normal ; on déplace simplement
//! des offsets. Une compaction périodique évite que le Vec dépasse une marge
//! confortable au-delà de l'offset commité.
//!
//! ## Backpressure
//!
//! Le worker mesure la durée de chaque inférence et adapte son intervalle de
//! sommeil (`max(LIVE_TICK_MS, last_inf_ms / 2)`), ce qui évite d'empiler des
//! jobs Whisper si le modèle est trop lourd pour le CPU.

use crate::{
    build_vad_config, resolve_model_path_inner, run_transcribe_pcm, run_transcribe_pcm_full,
    TranscriptSegment, VadConfig, WhisperCache,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

const SR: usize = 16_000;

/// Fenêtre d'audio analysée pour le brouillon (4 s).
const LIVE_WINDOW_SAMPLES: usize = SR * 4;
/// Minimum avant d'appeler Whisper (~1 s).
const LIVE_MIN_SAMPLES: usize = SR;
/// Intervalle minimum entre deux brouillons (ms).
const LIVE_TICK_MS: u64 = 1200;

/// Déclenche un commit dès qu'on a >= ~28 s d'audio non commitées.
const COMMIT_TRIGGER_SAMPLES: usize = SR * 28;
/// Overlap conservé entre deux commits successifs pour la cohérence (2 s).
const COMMIT_OVERLAP_SAMPLES: usize = SR * 2;

/// Garde-fou absolu (1 h). Au-delà, la session s'arrête automatiquement.
const LIVE_HARD_CAP_SAMPLES: usize = SR * 3600;
/// Marge gardée derrière `committed_offset` avant compaction.
const COMPACT_KEEP_BEHIND: usize = LIVE_WINDOW_SAMPLES + COMMIT_OVERLAP_SAMPLES;
/// Seuil de déclenchement de la compaction (60 s à drainer en une fois).
const COMPACT_TRIGGER: usize = SR * 60;

/// VAD énergie : seuils en amplitude normalisée (f32 ∈ [-1, 1]).
/// Un segment est considéré « silencieux » si **à la fois** son pic et son RMS
/// sont en dessous des seuils. Cela évite les faux positifs sur les bruits de
/// fond constants (ventilateurs) et les vrais silences.
///
/// Valeurs : peak 0.02 ≈ −34 dBFS, RMS 0.005 ≈ −46 dBFS. Calibrées pour rejeter
/// le silence pur et la musique très calme tout en gardant la voix murmurée.
const VAD_RMS_THRESHOLD: f32 = 0.005;
const VAD_PEAK_THRESHOLD: f32 = 0.02;

/// Nombre maximum de mots comparés en tête/queue lors de la déduplication
/// d'overlap inter-commits. Doit couvrir confortablement `COMMIT_OVERLAP_SAMPLES`
/// (2 s ≈ 5–10 mots en débit conversationnel normal).
const DEDUP_MAX_WORDS: usize = 20;

/// Normalise un mot pour la comparaison de dédup : lowercase + lettres/chiffres
/// uniquement. Tolère les variations de ponctuation que Whisper peut produire
/// d'une fenêtre à l'autre sur le même contenu audio.
fn normalize_word(w: &str) -> String {
    w.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Cherche le plus long préfixe de `new_text` qui est suffixe de `prev_tail`
/// (au sens des mots normalisés) et renvoie le `new_text` amputé de ce préfixe.
///
/// Empirique : on regarde au maximum `DEDUP_MAX_WORDS` mots en bord de chaque
/// chaîne. C'est assez large pour couvrir notre fenêtre d'overlap (~2 s) sans
/// risquer de mâcher du contenu légitimement répété plus loin dans le texte.
pub(crate) fn dedup_overlap(prev_tail: &str, new_text: &str) -> String {
    let prev_words: Vec<&str> = prev_tail.split_whitespace().collect();
    let new_words: Vec<&str> = new_text.split_whitespace().collect();
    if prev_words.is_empty() || new_words.is_empty() {
        return new_text.trim().to_string();
    }

    let max_check = prev_words.len().min(new_words.len()).min(DEDUP_MAX_WORDS);
    let prev_norm_tail: Vec<String> = prev_words[prev_words.len() - max_check..]
        .iter()
        .map(|w| normalize_word(w))
        .collect();
    let new_norm_head: Vec<String> = new_words[..max_check]
        .iter()
        .map(|w| normalize_word(w))
        .collect();

    let mut best = 0usize;
    for k in (1..=max_check).rev() {
        // suffix de prev_norm_tail de longueur k vs préfixe de new_norm_head de longueur k
        let prev_slice = &prev_norm_tail[max_check - k..];
        let new_slice = &new_norm_head[..k];
        // Ignore les correspondances purement vides (mots sans alphanum).
        if prev_slice.iter().all(|w| w.is_empty()) {
            continue;
        }
        if prev_slice == new_slice {
            best = k;
            break;
        }
    }

    if best == 0 {
        new_text.trim().to_string()
    } else {
        new_words[best..].join(" ")
    }
}

/// Détecte une boucle de répétition à la fin d'un texte transcrit et la
/// supprime en gardant uniquement la première occurrence du motif.
///
/// Cas typique attaqué : Whisper qui hallucine en boucle sur la fin d'un
/// segment, du type « C'est un X, c'est un X, c'est un X, c'est un X. »
///
/// Algorithme :
/// - On considère des motifs de 2 à 12 mots ;
/// - On vérifie si les 3 derniers blocs de `n` mots (en bordure de fin) sont
///   identiques (à la normalisation près) ;
/// - Si oui, on remonte tant que des blocs identiques précèdent, puis on
///   tronque le texte juste après la **première** occurrence trouvée ;
/// - Garde-fou : on n'active la troncature que si la zone répétée occupe au
///   moins 30 % du texte (évite de mâcher des refrains légitimes en début).
pub(crate) fn strip_repetition_loop(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let total = words.len();
    if total < 6 {
        return text.trim().to_string();
    }

    let normalized: Vec<String> = words.iter().map(|w| normalize_word(w)).collect();
    let eq_window = |a: &[String], b: &[String]| -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b.iter())
                .all(|(x, y)| !x.is_empty() && x == y)
    };

    // On préfère détecter d'abord les motifs courts (n=2) car ce sont les
    // plus "stuck loops" classiques. Mais on exige une zone répétée
    // significative pour ne pas écraser à tort.
    for n in 2..=12usize {
        if total < n * 3 {
            break;
        }
        let last = &normalized[total - n..];
        let second = &normalized[total - 2 * n..total - n];
        let third = &normalized[total - 3 * n..total - 2 * n];
        if !(eq_window(last, second) && eq_window(second, third)) {
            continue;
        }

        // Remonte tant que des blocs précédents sont aussi identiques.
        let mut first_repeat_start = total - 3 * n;
        while first_repeat_start >= n {
            let candidate = &normalized[first_repeat_start - n..first_repeat_start];
            if eq_window(candidate, last) {
                first_repeat_start -= n;
            } else {
                break;
            }
        }

        let repeated_zone_len = total - first_repeat_start;
        // Garde-fou anti-faux positifs : la zone doit occuper > 30 % du texte.
        if repeated_zone_len * 100 < total * 30 {
            continue;
        }

        // Conserve tout jusqu'à la fin de la **première** occurrence du motif.
        let truncate_at = first_repeat_start + n;
        return words[..truncate_at].join(" ");
    }

    text.trim().to_string()
}

/// Coupe les zones silencieuses en début et en fin de buffer audio, en
/// laissant un petit padding (200 ms) pour ne pas écraser l'attaque ni la
/// chute d'un mot. Réduit fortement le risque que Whisper hallucine sur des
/// bordures silencieuses ou bruitées non vocales.
///
/// Heuristique : on découpe le buffer en fenêtres de 100 ms, on calcule la
/// puissance RMS, et on délimite la zone "vocale" à partir du premier et du
/// dernier indice dépassant le seuil. Si rien ne dépasse, on retourne le
/// buffer initial (la VAD globale s'en chargera plus tôt dans le pipeline).
pub(crate) fn trim_silence_borders(samples: &[f32]) -> &[f32] {
    const SR: usize = 16_000;
    const WIN_MS: usize = 100;
    const PAD_MS: usize = 200;
    const WIN_SAMPLES: usize = SR * WIN_MS / 1000;
    const PAD_SAMPLES: usize = SR * PAD_MS / 1000;

    if samples.len() < WIN_SAMPLES * 3 {
        return samples;
    }

    let n_wins = samples.len() / WIN_SAMPLES;
    let mut active: Vec<bool> = Vec::with_capacity(n_wins);
    for w in 0..n_wins {
        let start = w * WIN_SAMPLES;
        let end = start + WIN_SAMPLES;
        let mut sum_sq = 0f64;
        let mut peak = 0f32;
        for &s in &samples[start..end] {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            sum_sq += (s as f64) * (s as f64);
        }
        let rms = (sum_sq / WIN_SAMPLES as f64).sqrt() as f32;
        active.push(peak >= VAD_PEAK_THRESHOLD || rms >= VAD_RMS_THRESHOLD);
    }

    let first_active = active.iter().position(|&a| a);
    let last_active = active.iter().rposition(|&a| a);

    let (Some(first), Some(last)) = (first_active, last_active) else {
        return samples;
    };

    let start = (first * WIN_SAMPLES).saturating_sub(PAD_SAMPLES);
    let end = ((last + 1) * WIN_SAMPLES + PAD_SAMPLES).min(samples.len());
    if end <= start {
        return samples;
    }
    // Garde-fou : si on coupe < 5 % du buffer, ce n'est pas la peine.
    let trimmed_len = end - start;
    if trimmed_len * 100 > samples.len() * 95 {
        return samples;
    }
    &samples[start..end]
}

/// Renvoie `true` si le bloc est globalement silencieux (à exclure de Whisper
/// pour éviter les hallucinations de type « Sous-titres : Amara.org »).
fn is_chunk_silent(samples: &[f32]) -> bool {
    if samples.is_empty() {
        return true;
    }
    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    for &s in samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        sum_sq += (s as f64) * (s as f64);
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    peak < VAD_PEAK_THRESHOLD && rms < VAD_RMS_THRESHOLD
}

#[derive(Default)]
struct LiveInner {
    active: bool,
    /// PCM 16 kHz mono. Ne jamais `drain` en dehors de la compaction.
    pcm: Vec<f32>,
    /// Offset (en samples) jusqu'auquel le texte a déjà été commité au front.
    committed_offset: usize,
    /// Texte déjà commité (utilisé pour amorcer le prompt des prochains commits).
    committed_text_tail: String,
    /// Queue mots-précis du dernier commit (≈ 30 mots) pour la dédup d'overlap.
    /// Distinct de `committed_text_tail` qui peut être tronqué au milieu d'un mot
    /// pour respecter le budget caractères du prompt.
    last_commit_word_tail: String,
    /// Texte de la dernière fenêtre brouillon (prompt des prochains brouillons).
    last_window_text: String,
    /// Préfixe de session (transcript déjà présent à l'ouverture, pour le contexte).
    session_base: String,
    /// Marqueur d'overflow (déjà signalé pour ne pas spammer).
    overflow_signaled: bool,
    /// Resampler FFT dédié au flux micro poussé depuis le front (JS n'envoie
    /// plus que du PCM brut au sample rate natif du device, cf.
    /// `live_push_pcm_raw`). Initialisé au premier chunk de la session sur la
    /// base du sample rate annoncé ; homogénéise la qualité avec la capture
    /// système qui utilise déjà ce même resampler côté natif.
    mic_resampler: Option<crate::audio::resampler::StreamResampler>,
}

/// Handle clonable, `Send + Sync`, qui pousse des samples dans le buffer live
/// sans dépendre de Tauri/State. Utilisé par les sources audio natives
/// (loopback) pour alimenter `LiveController` depuis leur thread interne.
#[derive(Clone)]
pub struct LivePusher {
    inner: Arc<Mutex<LiveInner>>,
}

impl LivePusher {
    pub fn push(&self, samples: Vec<f32>) -> Result<(), String> {
        let mut g = self.inner.lock().map_err(|_| "mutex live")?;
        if !g.active {
            return Ok(());
        }
        push_samples_inner(&mut g, &samples);
        Ok(())
    }
}

/// Push commun (mic JS et sources natives). N'effectue **pas** de drain :
/// la compaction est gérée par le worker pour ne pas pénaliser le hot path.
fn push_samples_inner(g: &mut LiveInner, samples: &[f32]) {
    g.pcm.extend_from_slice(samples);
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePartialPayload {
    pub text: String,
    pub tick: u32,
    pub words: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCommittedPayload {
    pub text: String,
    /// Numéro incrémental du segment commité (utile au debug front).
    pub index: u32,
    /// Durée du segment en secondes (informatif).
    pub seconds: f32,
    /// Segments avec timestamps **absolus depuis le début de la session live**.
    /// Vide si Whisper n'a pas produit de découpage (ex. segment silencieux
    /// court-circuité par la VAD).
    pub segments: Vec<TranscriptSegment>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDonePayload {
    /// Texte de la **queue** uniquement (le reste est déjà arrivé via
    /// `live:committed`). Le front concatène simplement.
    pub final_text: String,
    /// Segments timestampés (absolus session) pour la queue finale.
    pub segments: Vec<TranscriptSegment>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveErrorPayload {
    pub message: String,
}

pub struct LiveController {
    inner: Arc<Mutex<LiveInner>>,
    stop: Arc<AtomicBool>,
    generation: Arc<AtomicU32>,
    worker_lock: Arc<Mutex<()>>,
}

impl Default for LiveController {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(LiveInner::default())),
            stop: Arc::new(AtomicBool::new(true)),
            generation: Arc::new(AtomicU32::new(0)),
            worker_lock: Arc::new(Mutex::new(())),
        }
    }
}

impl LiveController {
    pub fn pusher(&self) -> LivePusher {
        LivePusher {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Construit un prompt court (≤ 400 chars) à partir du contexte commité +
    /// tail brouillon, pour stabiliser la langue / la prosodie.
    fn build_prompt(session_base: &str, committed_tail: &str, draft_tail: &str) -> String {
        let mut s = String::new();
        for part in [session_base, committed_tail, draft_tail] {
            let t = part.trim();
            if t.is_empty() {
                continue;
            }
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(t);
        }
        crate::clip_prompt_tail(&s, 400)
    }

    pub fn start_session(
        &self,
        app: AppHandle,
        session_base: String,
        cache: WhisperCache,
    ) -> Result<(), String> {
        let model_path = resolve_model_path_inner(&app)?;
        // VAD chargée une fois pour toute la session (évite tout I/O dans la
        // boucle hot path). L'utilisateur change la VAD entre deux sessions.
        let vad_config: Option<VadConfig> = build_vad_config(&app);

        self.stop.store(false, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        let my_gen = self.generation.load(Ordering::SeqCst);

        {
            let mut g = self.inner.lock().map_err(|_| "mutex live")?;
            g.active = true;
            g.pcm.clear();
            // Pré-alloue ~30 s pour amortir les premières extensions.
            g.pcm.reserve(SR * 30);
            g.committed_offset = 0;
            g.committed_text_tail.clear();
            g.last_commit_word_tail.clear();
            g.last_window_text.clear();
            g.session_base = session_base;
            g.overflow_signaled = false;
        }

        let inner = Arc::clone(&self.inner);
        let stop = Arc::clone(&self.stop);
        let generation = Arc::clone(&self.generation);
        let worker_lock = Arc::clone(&self.worker_lock);

        std::thread::spawn(move || {
            let _guard = match worker_lock.lock() {
                Ok(g) => g,
                Err(_) => return,
            };

            let mut tick: u32 = 0;
            let mut commit_index: u32 = 0;
            // Pour le tick adaptatif (backpressure).
            let mut last_inf_ms: u64 = 0;

            loop {
                let sleep_ms = LIVE_TICK_MS.max(last_inf_ms / 2);
                std::thread::sleep(Duration::from_millis(sleep_ms));

                if generation.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                if stop.load(Ordering::SeqCst) {
                    break;
                }

                // 1) Garde-fou : auto-stop sur dépassement RAM.
                let need_overflow_stop = {
                    let mut g = match inner.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    if g.pcm.len() >= LIVE_HARD_CAP_SAMPLES && !g.overflow_signaled {
                        g.overflow_signaled = true;
                        g.active = false;
                        true
                    } else {
                        false
                    }
                };
                if need_overflow_stop {
                    let _ = app.emit(
                        "live:error",
                        LiveErrorPayload {
                            message: format!(
                                "Limite d'enregistrement atteinte ({} h). Arrêt automatique.",
                                LIVE_HARD_CAP_SAMPLES / SR / 3600
                            ),
                        },
                    );
                    break;
                }

                // 2) Commit progressif si suffisamment de samples non commités.
                let commit_job = {
                    let g = match inner.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    let pending = g.pcm.len().saturating_sub(g.committed_offset);
                    if pending >= COMMIT_TRIGGER_SAMPLES {
                        let from = g.committed_offset;
                        let to = (from + COMMIT_TRIGGER_SAMPLES).min(g.pcm.len());
                        let segment = g.pcm[from..to].to_vec();
                        let prompt = Self::build_prompt(
                            &g.session_base,
                            &g.committed_text_tail,
                            "",
                        );
                        Some((segment, prompt, to))
                    } else {
                        None
                    }
                };

                if let Some((segment, prompt, end_offset)) = commit_job {
                    let segment_len = segment.len();

                    // VAD : segment silencieux → on avance l'offset sans appeler
                    // Whisper, puis on continue. Évite les hallucinations sur de
                    // longs blancs et économise une inférence longue inutile.
                    if is_chunk_silent(&segment) {
                        let advance = segment_len.saturating_sub(COMMIT_OVERLAP_SAMPLES);
                        let new_offset = end_offset.saturating_sub(COMMIT_OVERLAP_SAMPLES);
                        if let Ok(mut g) = inner.lock() {
                            g.committed_offset =
                                new_offset.max(g.committed_offset + advance);
                            g.last_window_text.clear();
                            if g.committed_offset > COMPACT_KEEP_BEHIND + COMPACT_TRIGGER {
                                let drop = g.committed_offset - COMPACT_KEEP_BEHIND;
                                g.pcm.drain(0..drop);
                                g.committed_offset -= drop;
                            }
                        }
                        continue;
                    }

                    let t0 = Instant::now();
                    let prompt_opt = if prompt.is_empty() { None } else { Some(prompt) };

                    // Trim des bordures silencieuses : empêche Whisper de
                    // s'amorcer sur du silence en début. Avec VAD Silero
                    // active, ce trim devient inutile (Silero applique son
                    // propre `speech_pad`) et le contourner permet à Silero
                    // de voir le contexte complet → meilleur découpage.
                    let segment_for_whisper: &[f32] = if vad_config.is_some() {
                        &segment
                    } else {
                        trim_silence_borders(&segment)
                    };

                    let res = run_transcribe_pcm_full(
                        &cache,
                        &model_path,
                        segment_for_whisper,
                        prompt_opt.as_deref(),
                        false, // multi-segment, qualité commit
                        vad_config.as_ref(),
                    );
                    last_inf_ms = t0.elapsed().as_millis() as u64;

                    match res {
                        Ok((text, raw_segments)) => {
                            // Casse les boucles d'hallucination Whisper avant
                            // toute autre opération (dédup, prompt-tail, etc.).
                            let trimmed = strip_repetition_loop(text.trim());
                            // Avance l'offset en gardant l'overlap pour le commit suivant.
                            let advance = segment_len.saturating_sub(COMMIT_OVERLAP_SAMPLES);
                            let new_offset = end_offset.saturating_sub(COMMIT_OVERLAP_SAMPLES);

                            commit_index += 1;
                            let secs = segment_len as f32 / SR as f32;

                            // Translate les timestamps relatifs Whisper (depuis le début
                            // de la fenêtre) en timestamps absolus session (depuis t=0).
                            let start_offset_samples =
                                end_offset.saturating_sub(segment_len);
                            // 16 samples = 1 ms à 16 kHz.
                            let offset_ms = (start_offset_samples / 16) as u64;
                            let absolute_segments: Vec<TranscriptSegment> = raw_segments
                                .into_iter()
                                .map(|s| TranscriptSegment {
                                    start_ms: s.start_ms + offset_ms,
                                    end_ms: s.end_ms + offset_ms,
                                    text: s.text,
                                })
                                .collect();

                            // Déduplication : tronque le préfixe de ce commit qui
                            // chevauche la queue du commit précédent (overlap audio
                            // re-transcrit). Évite « X. X » dans le transcript.
                            let prev_tail = inner
                                .lock()
                                .ok()
                                .map(|g| g.last_commit_word_tail.clone())
                                .unwrap_or_default();
                            let deduped = dedup_overlap(&prev_tail, &trimmed);

                            if let Ok(mut g) = inner.lock() {
                                g.committed_offset = new_offset.max(g.committed_offset + advance);
                                if !trimmed.is_empty() {
                                    g.committed_text_tail =
                                        crate::clip_prompt_tail(&trimmed, 200);
                                    // Garde les ~30 derniers mots pour la prochaine dédup.
                                    let words: Vec<&str> =
                                        trimmed.split_whitespace().collect();
                                    let from = words.len().saturating_sub(DEDUP_MAX_WORDS + 10);
                                    g.last_commit_word_tail = words[from..].join(" ");
                                }
                                // Reset du brouillon : il sera reconstruit sur la fenêtre fraîche.
                                g.last_window_text.clear();

                                // Compaction si l'offset committé prend trop d'avance.
                                if g.committed_offset > COMPACT_KEEP_BEHIND + COMPACT_TRIGGER {
                                    let drop = g.committed_offset - COMPACT_KEEP_BEHIND;
                                    g.pcm.drain(0..drop);
                                    g.committed_offset -= drop;
                                }
                            }

                            if !deduped.is_empty() {
                                let _ = app.emit(
                                    "live:committed",
                                    LiveCommittedPayload {
                                        text: deduped,
                                        index: commit_index,
                                        seconds: secs,
                                        segments: absolute_segments,
                                    },
                                );
                            }
                        }
                        Err(e) => {
                            let _ = app.emit("live:error", LiveErrorPayload { message: e });
                        }
                    }

                    // On a déjà tourné Whisper longuement : on saute le brouillon
                    // de ce tick pour redonner du temps CPU à la capture.
                    continue;
                }

                // 3) Brouillon (fenêtre 4 s côté tail).
                let draft_job = {
                    let g = match inner.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    if !g.active {
                        continue;
                    }
                    let pending = g.pcm.len().saturating_sub(g.committed_offset);
                    if pending < LIVE_MIN_SAMPLES {
                        continue;
                    }
                    let take = LIVE_WINDOW_SAMPLES.min(pending);
                    let start = g.pcm.len() - take;
                    let segment = g.pcm[start..].to_vec();
                    let prompt = Self::build_prompt(
                        &g.session_base,
                        &g.committed_text_tail,
                        &g.last_window_text,
                    );
                    Some((segment, prompt))
                };

                let Some((segment, prompt)) = draft_job else {
                    continue;
                };

                // VAD brouillon : silence prolongé → on saute l'inférence.
                // Le dernier brouillon affiché reste à l'écran tant que la voix
                // n'est pas revenue, ce qui évite à la fois les hallucinations
                // et la consommation CPU inutile.
                if is_chunk_silent(&segment) {
                    continue;
                }

                tick += 1;
                let tick_now = tick;
                let prompt_opt = if prompt.is_empty() { None } else { Some(prompt) };

                let t0 = Instant::now();
                let res = run_transcribe_pcm(
                    &cache,
                    &model_path,
                    &segment,
                    prompt_opt.as_deref(),
                    true, // single_segment, brouillon court
                    vad_config.as_ref(),
                );
                last_inf_ms = t0.elapsed().as_millis() as u64;

                match res {
                    Ok(text) => {
                        let trimmed = text.trim().to_string();
                        if let Ok(mut g) = inner.lock() {
                            g.last_window_text = trimmed.clone();
                        }
                        let words: Vec<String> =
                            trimmed.split_whitespace().map(String::from).collect();
                        let _ = app.emit(
                            "live:partial",
                            LivePartialPayload {
                                text: trimmed,
                                tick: tick_now,
                                words,
                            },
                        );
                    }
                    Err(e) => {
                        let _ = app.emit("live:error", LiveErrorPayload { message: e });
                    }
                }
            }
        });

        Ok(())
    }

    /// Pousse un chunk PCM brut (mono, au sample rate natif du device) reçu
    /// du micro JS. Rééchantillonne via un `StreamResampler` FFT (rubato)
    /// tenu par session, au lieu du resampling linéaire naïf qu'effectuait
    /// auparavant le navigateur — même qualité que la capture système, qui
    /// utilise déjà ce resampler côté natif.
    pub fn push_raw_samples(&self, sample_rate: u32, raw: &[f32]) -> Result<(), String> {
        let mut g = self.inner.lock().map_err(|_| "mutex live")?;
        if !g.active {
            return Ok(());
        }
        if g.mic_resampler.is_none() {
            g.mic_resampler = Some(crate::audio::resampler::StreamResampler::new(
                sample_rate,
                SR as u32,
            )?);
        }
        let mut resampled = Vec::with_capacity(raw.len() * SR / (sample_rate as usize).max(1) + 16);
        g.mic_resampler
            .as_mut()
            .expect("mic_resampler initialisé ci-dessus")
            .process(raw, &mut resampled);
        push_samples_inner(&mut g, &resampled);
        Ok(())
    }

    pub async fn stop_session(
        &self,
        app: &AppHandle,
        cache: WhisperCache,
        model_path: PathBuf,
    ) -> Result<String, String> {
        let vad_config = build_vad_config(app);
        self.stop.store(true, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);

        // Récupère uniquement la queue non commitée + queue du dernier commit
        // pour la dédup d'overlap final.
        let (tail, prompt, prev_word_tail, tail_offset) = {
            let mut g = self.inner.lock().map_err(|_| "mutex live")?;
            g.active = false;
            let from = g.committed_offset.min(g.pcm.len());
            let tail = g.pcm[from..].to_vec();
            let prompt =
                Self::build_prompt(&g.session_base, &g.committed_text_tail, &g.last_window_text);
            let prev_word_tail = std::mem::take(&mut g.last_commit_word_tail);
            let tail_offset = g.committed_offset;
            // Reset complet (libère la RAM).
            g.pcm = Vec::new();
            g.committed_offset = 0;
            g.committed_text_tail.clear();
            g.last_window_text.clear();
            g.session_base.clear();
            (tail, prompt, prev_word_tail, tail_offset)
        };

        if tail.len() < 160 || is_chunk_silent(&tail) {
            let _ = app.emit(
                "live:done",
                LiveDonePayload {
                    final_text: String::new(),
                    segments: Vec::new(),
                },
            );
            return Ok(String::new());
        }

        let prompt_opt = if prompt.is_empty() { None } else { Some(prompt) };

        let (final_text, raw_tail_segments) = tauri::async_runtime::spawn_blocking(move || {
            // Trim seulement si VAD inactive (cf. commentaire dans la boucle).
            let owned_trim;
            let tail_for_whisper: &[f32] = if vad_config.is_some() {
                &tail
            } else {
                owned_trim = trim_silence_borders(&tail).to_vec();
                // SAFETY-light : on ne peut pas borrow owned_trim après le if,
                // d'où la ré-affectation explicite.
                return run_transcribe_pcm_full(
                    &cache,
                    &model_path,
                    &owned_trim,
                    prompt_opt.as_deref(),
                    false,
                    vad_config.as_ref(),
                );
            };
            run_transcribe_pcm_full(
                &cache,
                &model_path,
                tail_for_whisper,
                prompt_opt.as_deref(),
                false,
                vad_config.as_ref(),
            )
        })
        .await
        .map_err(|e| format!("tâche : {e}"))??;
        let offset_ms = (tail_offset / 16) as u64;
        let tail_segments: Vec<TranscriptSegment> = raw_tail_segments
            .into_iter()
            .map(|s| TranscriptSegment {
                start_ms: s.start_ms + offset_ms,
                end_ms: s.end_ms + offset_ms,
                text: s.text,
            })
            .collect();

        // Idem que pour les commits : on casse une éventuelle boucle
        // d'hallucination avant la dédup d'overlap.
        let trimmed = strip_repetition_loop(final_text.trim());
        let deduped = dedup_overlap(&prev_word_tail, &trimmed);
        let _ = app.emit(
            "live:done",
            LiveDonePayload {
                final_text: deduped.clone(),
                segments: tail_segments,
            },
        );
        Ok(deduped)
    }
}

#[tauri::command]
pub fn live_start(
    app: AppHandle,
    session_base: String,
    live: State<'_, LiveController>,
    cache: State<'_, WhisperCache>,
) -> Result<(), String> {
    live.start_session(app, session_base, (*cache).clone())
}

/// Reçoit un chunk PCM mono brut (f32 little-endian, sample rate natif du
/// device) depuis le micro JS, via le corps de requête IPC binaire de Tauri
/// (évite la sérialisation JSON d'un array de flottants à chaque appel, ~5/s
/// pendant toute la session live).
#[tauri::command]
pub fn live_push_pcm_raw(
    request: tauri::ipc::Request<'_>,
    live: State<'_, LiveController>,
) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("live_push_pcm_raw : corps de requête binaire attendu".into());
    };
    let sample_rate: u32 = request
        .headers()
        .get("x-sample-rate")
        .ok_or("live_push_pcm_raw : en-tête x-sample-rate manquant")?
        .to_str()
        .map_err(|_| "live_push_pcm_raw : en-tête x-sample-rate invalide")?
        .parse()
        .map_err(|_| "live_push_pcm_raw : en-tête x-sample-rate invalide")?;
    if bytes.len() % 4 != 0 {
        return Err("live_push_pcm_raw : payload PCM invalide (taille non multiple de 4)".into());
    }
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    live.push_raw_samples(sample_rate, &samples)
}

#[tauri::command]
pub async fn live_stop(
    app: AppHandle,
    live: State<'_, LiveController>,
    cache: State<'_, WhisperCache>,
) -> Result<String, String> {
    let model_path = resolve_model_path_inner(&app)?;
    live.stop_session(&app, (*cache).clone(), model_path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_strips_exact_word_overlap() {
        let prev = "vous les branchez directement sur le";
        let new = "sur le jack de votre PC vous allez";
        // « sur le » est en queue de prev et en tête de new -> doit être retiré.
        assert_eq!(dedup_overlap(prev, new), "jack de votre PC vous allez");
    }

    #[test]
    fn dedup_handles_punctuation_diff() {
        let prev = "je vous conseille toujours d'en prendre";
        let new = "d'en prendre, avec un DAC fait exprès";
        assert_eq!(dedup_overlap(prev, new), "avec un DAC fait exprès");
    }

    #[test]
    fn dedup_no_overlap_returns_input_trimmed() {
        let prev = "phrase complètement différente.";
        let new = "  une autre phrase indépendante  ";
        assert_eq!(dedup_overlap(prev, new), "une autre phrase indépendante");
    }

    #[test]
    fn dedup_empty_inputs_safe() {
        assert_eq!(dedup_overlap("", "hello"), "hello");
        assert_eq!(dedup_overlap("hello", ""), "");
    }

    #[test]
    fn anti_loop_strips_n2_repeat_at_end() {
        // Cas observé en prod : « C'est un X, c'est un X, c'est un X, c'est un X. »
        let txt = "Bonjour à tous, c'est un test, c'est un test, c'est un test, c'est un test.";
        let out = strip_repetition_loop(txt);
        // Le résultat doit garder la 1re occurrence et couper le reste.
        // Note : la zone répétée doit représenter > 30 % du texte.
        assert!(out.starts_with("Bonjour à tous,"));
        // Doit garder exactement une occurrence de "c'est un test"
        let count = out.matches("c'est un test").count();
        assert_eq!(count, 1, "expected exactly one occurrence, got: {out}");
    }

    #[test]
    fn anti_loop_keeps_legitimate_text() {
        let txt = "Le chat dort sur le tapis et le chien aboie dans le jardin.";
        let out = strip_repetition_loop(txt);
        assert_eq!(out, txt);
    }

    #[test]
    fn anti_loop_short_text_unchanged() {
        // Garde-fou : on n'agit qu'à partir de 6 mots pour éviter d'écraser
        // des phrases courtes naturellement répétitives.
        let txt = "Bonjour bonjour bonjour";
        let out = strip_repetition_loop(txt);
        assert_eq!(out, "Bonjour bonjour bonjour");
    }

    #[test]
    fn anti_loop_strips_long_repeating_word_loop() {
        // Texte de 8 mots identiques. Algo détecte un motif de 2 mots qui
        // se répète dès le début : on garde une seule occurrence du motif.
        let txt = "Bonjour bonjour bonjour bonjour bonjour bonjour bonjour bonjour";
        let out = strip_repetition_loop(txt);
        assert_eq!(out, "Bonjour bonjour");
    }

    #[test]
    fn anti_loop_does_not_overstrip_on_minor_repetition() {
        // Une répétition courte mais isolée (< 30 % du total) ne doit pas
        // déclencher la troncature.
        let mut parts = vec!["mot"; 30];
        parts.extend_from_slice(&["fin", "fin"]);
        let txt = parts.join(" ");
        let out = strip_repetition_loop(&txt);
        assert_eq!(out, txt);
    }

    #[test]
    fn dedup_does_not_overshoot_max_words() {
        // Construit un suffixe/préfixe identiques de 25 mots.
        let words: Vec<String> = (0..25).map(|i| format!("w{i}")).collect();
        let phrase = words.join(" ");
        let prev = format!("xxx {phrase}");
        let new = format!("{phrase} extra suffix");
        // On ne dédup au max que DEDUP_MAX_WORDS mots, donc « extra suffix »
        // doit subsister, mais aussi les ~5 premiers mots qui dépassent la fenêtre.
        let result = dedup_overlap(&prev, &new);
        assert!(result.ends_with("extra suffix"));
        // Doit contenir les 5 premiers mots non couverts par la fenêtre de dédup.
        assert!(result.contains("w0"));
    }
}

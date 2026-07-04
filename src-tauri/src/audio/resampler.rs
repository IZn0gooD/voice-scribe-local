//! Resampling mono **f32** haute qualité (FFT, anti-aliasing) via `rubato`.
//!
//! Deux usages :
//!
//! - [`StreamResampler`] : streaming temps réel (un par flux, état persistant).
//!   À chaque appel `process`, accumule l'entrée et flushe par chunks fixes
//!   de `chunk_in` frames. Pas d'allocation pendant le hot path (les buffers
//!   internes `in_scratch` / `out_scratch` sont pré-alloués).
//! - [`resample_oneshot`] : conversion d'un buffer entier (utile pour les
//!   fichiers WAV batch). Pad zéro + `process_partial_into_buffer` pour vider
//!   la queue interne du resampler.
//!
//! Si `in_rate == out_rate`, on passe en mode passthrough (zéro coût).
//! Si la construction échoue (cas pathologique), on fallback vers
//! `super::resample::resample_linear` pour ne pas casser la capture.

use rubato::{FftFixedIn, Resampler};

const STREAM_CHUNK_IN: usize = 1024;

pub struct StreamResampler {
    inner: Option<FftFixedIn<f32>>,
    chunk_in: usize,
    /// Accumulateur d'entrée tant qu'on n'a pas atteint `chunk_in` frames.
    in_buf: Vec<f32>,
    /// Buffers pré-alloués pour `process_into_buffer` (1 canal mono).
    in_scratch: Vec<Vec<f32>>,
    out_scratch: Vec<Vec<f32>>,
    passthrough: bool,
    /// Si `true` : un appel a échoué, on bascule en linéaire pour le reste de la session.
    fallback_linear: bool,
    in_rate: u32,
    out_rate: u32,
}

impl StreamResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Result<Self, String> {
        if in_rate == 0 || out_rate == 0 {
            return Err("Sample rates must be > 0".into());
        }
        if in_rate == out_rate {
            return Ok(Self {
                inner: None,
                chunk_in: 0,
                in_buf: Vec::new(),
                in_scratch: Vec::new(),
                out_scratch: Vec::new(),
                passthrough: true,
                fallback_linear: false,
                in_rate,
                out_rate,
            });
        }
        let resampler = FftFixedIn::<f32>::new(
            in_rate as usize,
            out_rate as usize,
            STREAM_CHUNK_IN,
            2,
            1,
        )
        .map_err(|e| format!("rubato init : {e}"))?;
        let in_scratch = resampler.input_buffer_allocate(true);
        let out_scratch = resampler.output_buffer_allocate(true);
        Ok(Self {
            inner: Some(resampler),
            chunk_in: STREAM_CHUNK_IN,
            in_buf: Vec::with_capacity(STREAM_CHUNK_IN * 2),
            in_scratch,
            out_scratch,
            passthrough: false,
            fallback_linear: false,
            in_rate,
            out_rate,
        })
    }

    /// Pousse `input` (mono f32 @ in_rate) dans le resampler et écrit la sortie
    /// (mono f32 @ out_rate) en append dans `output`.
    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if self.passthrough {
            output.extend_from_slice(input);
            return;
        }
        if self.fallback_linear {
            output.extend(super::resample::resample_linear(input, self.in_rate, self.out_rate));
            return;
        }
        let Some(inner) = self.inner.as_mut() else {
            return;
        };

        self.in_buf.extend_from_slice(input);

        while self.in_buf.len() >= self.chunk_in {
            let take = self.chunk_in;
            self.in_scratch[0].clear();
            self.in_scratch[0].extend_from_slice(&self.in_buf[..take]);

            // Conserve la queue (sans drain coûteux : copy_within + truncate).
            let remaining = self.in_buf.len() - take;
            self.in_buf.copy_within(take.., 0);
            self.in_buf.truncate(remaining);

            match inner.process_into_buffer(&self.in_scratch, &mut self.out_scratch, None) {
                Ok((_, frames_out)) => {
                    output.extend_from_slice(&self.out_scratch[0][..frames_out]);
                }
                Err(e) => {
                    eprintln!("[resampler] process: {e} — fallback linéaire pour la suite.");
                    self.fallback_linear = true;
                    return;
                }
            }
        }
    }

    /// Flush final : zéro-pad la queue d'entrée et tire les samples encore
    /// retenus dans le pipeline FFT. À appeler une fois en fin de stream.
    pub fn flush(&mut self, output: &mut Vec<f32>) {
        if self.passthrough || self.fallback_linear {
            return;
        }
        let Some(inner) = self.inner.as_mut() else {
            return;
        };

        if !self.in_buf.is_empty() {
            self.in_scratch[0].clear();
            self.in_scratch[0].extend_from_slice(&self.in_buf);
            self.in_buf.clear();
            if let Ok((_, frames_out)) =
                inner.process_partial_into_buffer(Some(&self.in_scratch), &mut self.out_scratch, None)
            {
                output.extend_from_slice(&self.out_scratch[0][..frames_out]);
            }
        }

        // Pousse les frames retardées (dépendant de la latence du resampler).
        let empty: [Vec<f32>; 1] = [Vec::new()];
        if let Ok((_, frames_out)) =
            inner.process_partial_into_buffer(Some(&empty), &mut self.out_scratch, None)
        {
            output.extend_from_slice(&self.out_scratch[0][..frames_out]);
        }
    }
}

/// Conversion oneshot d'un buffer mono complet. Crée un resampler temporaire,
/// processe le buffer puis flush. Coûteux à créer (FFT init), à éviter dans le
/// hot path — pour les fichiers batch.
pub fn resample_oneshot(input: &[f32], in_rate: u32, out_rate: u32) -> Vec<f32> {
    if input.is_empty() {
        return Vec::new();
    }
    if in_rate == out_rate {
        return input.to_vec();
    }
    let mut r = match StreamResampler::new(in_rate, out_rate) {
        Ok(r) => r,
        Err(_) => return super::resample::resample_linear(input, in_rate, out_rate),
    };
    let approx_out = ((input.len() as u64 * out_rate as u64) / in_rate as u64) as usize + 1024;
    let mut out = Vec::with_capacity(approx_out);
    r.process(input, &mut out);
    r.flush(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passthrough_when_same_rate() {
        let input = vec![0.1, 0.2, 0.3, 0.4];
        let out = resample_oneshot(&input, 16000, 16000);
        assert_eq!(out, input);
    }

    #[test]
    fn downsample_48k_to_16k_lengths() {
        // 1 s de signal à 48 kHz -> ~16000 samples à 16 kHz (±1 % de marge).
        let input = vec![0.0f32; 48_000];
        let out = resample_oneshot(&input, 48_000, 16_000);
        let lo = 16_000 - 200;
        let hi = 16_000 + 200;
        assert!(
            out.len() >= lo && out.len() <= hi,
            "expected ~16k samples, got {}",
            out.len()
        );
    }

    #[test]
    fn streaming_matches_oneshot_within_tolerance() {
        let input: Vec<f32> = (0..8000).map(|i| (i as f32 * 0.01).sin()).collect();
        let oneshot = resample_oneshot(&input, 48_000, 16_000);

        let mut r = StreamResampler::new(48_000, 16_000).unwrap();
        let mut streaming = Vec::new();
        for chunk in input.chunks(317) {
            r.process(chunk, &mut streaming);
        }
        r.flush(&mut streaming);

        // Tolérance large : la latence interne et le padding peuvent décaler
        // de quelques frames. On vérifie surtout l'ordre de grandeur.
        let diff = (streaming.len() as i64 - oneshot.len() as i64).abs();
        assert!(diff <= 64, "len diff too large: {diff}");
    }
}

//! Helpers de conversion audio : downmix multicanal -> mono, resampling linéaire.
//!
//! Implémentation volontairement simple pour rester sans dépendance lourde.
//! Pour de la qualité supérieure on remplacerait `resample_linear` par `rubato`
//! (ré-échantillonnage par sinc). Pour Whisper, le linéaire est suffisant.

/// Resampling linéaire 1D (cible : convertir vers 16 kHz pour Whisper).
pub fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if from_rate == to_rate || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let new_len = ((input.len() as f64) / ratio).floor() as usize;
    let new_len = new_len.max(1);
    let mut out = Vec::with_capacity(new_len);
    for i in 0..new_len {
        let src_idx = (i as f64 * ratio).min((input.len() - 1) as f64);
        let i0 = src_idx.floor() as usize;
        let i1 = (i0 + 1).min(input.len() - 1);
        let frac = src_idx - i0 as f64;
        let v = input[i0] as f64 * (1.0 - frac) + input[i1] as f64 * frac;
        out.push(v as f32);
    }
    out
}

/// Downmix entrelacé `interleaved` (channels canaux) vers mono moyen.
/// Si `channels == 1`, copie. Sinon, moyenne par frame.
///
/// Allocation par appel : utilisé pour les sources qui ne maintiennent pas un
/// buffer mono persistant (tests, futurs backends macOS/Linux). Sur Windows on
/// emploie une variante in-place dans `system_windows::downmix_into`.
#[allow(dead_code)]
pub fn downmix_to_mono(interleaved: &[f32], channels: u16) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let ch = channels as usize;
    let frames = interleaved.len() / ch;
    let mut out = Vec::with_capacity(frames);
    let inv = 1.0 / channels as f32;
    for i in 0..frames {
        let base = i * ch;
        let mut s = 0f32;
        for c in 0..ch {
            s += interleaved[base + c];
        }
        out.push(s * inv);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_identity() {
        let xs = vec![0.1, 0.2, 0.3];
        assert_eq!(resample_linear(&xs, 16_000, 16_000), xs);
    }

    #[test]
    fn resample_downsample_halves_length() {
        let xs: Vec<f32> = (0..32000).map(|i| (i as f32) * 0.0001).collect();
        let out = resample_linear(&xs, 32_000, 16_000);
        // Tolérance liée au floor() : ~16 000 ± 1.
        assert!((out.len() as i64 - 16_000).abs() <= 1);
    }

    #[test]
    fn downmix_stereo_average() {
        let xs = vec![1.0, -1.0, 0.5, 0.5];
        let out = downmix_to_mono(&xs, 2);
        assert_eq!(out, vec![0.0, 0.5]);
    }
}

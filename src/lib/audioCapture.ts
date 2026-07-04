/**
 * Capture micro → WAV PCM 16-bit mono.
 *
 * Le rééchantillonnage vers 16 kHz (requis par Whisper) n'est plus fait ici :
 * on encode le WAV au sample rate natif du device et on laisse Rust
 * rééchantillonner (FFT, anti-aliasing, `resampler.rs`/rubato) — même
 * qualité que la capture système, qui utilise déjà ce chemin. Un
 * rééchantillonnage linéaire naïf en JS dégradait spécifiquement la
 * précision de Whisper sur la source micro par rapport à la source système.
 */

function encodeWavMonoPcm16(samples: Float32Array, sampleRate: number): Uint8Array {
  const numChannels = 1;
  const bitsPerSample = 16;
  const blockAlign = (numChannels * bitsPerSample) / 8;
  const byteRate = sampleRate * blockAlign;
  const dataSize = samples.length * 2;
  const buffer = new ArrayBuffer(44 + dataSize);
  const view = new DataView(buffer);

  const writeStr = (off: number, s: string) => {
    for (let i = 0; i < s.length; i++) {
      view.setUint8(off + i, s.charCodeAt(i));
    }
  };

  writeStr(0, "RIFF");
  view.setUint32(4, 36 + dataSize, true);
  writeStr(8, "WAVE");
  writeStr(12, "fmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, numChannels, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, byteRate, true);
  view.setUint16(32, blockAlign, true);
  view.setUint16(34, bitsPerSample, true);
  writeStr(36, "data");
  view.setUint32(40, dataSize, true);

  let off = 44;
  for (let i = 0; i < samples.length; i++, off += 2) {
    const s = Math.max(-1, Math.min(1, samples[i]!));
    view.setInt16(off, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }

  return new Uint8Array(buffer);
}

export type RecordingSession = {
  stop: () => Promise<Uint8Array>;
};

export type LiveCaptureHandle = {
  /** Sample rate natif du device, à renvoyer en en-tête `X-Sample-Rate` de `live_push_pcm_raw`. */
  sourceRate: number;
  stop: () => Promise<void>;
};

/** Reçoit un chunk PCM brut, au sample rate natif du device (pas de resampling en JS). */
export type LiveChunkHandler = (raw: Float32Array) => void;

const WORKLET_URL = "/pcm-capture-processor.js";
const WORKLET_NAME = "pcm-capture-processor";

/**
 * Ouvre le micro et branche un `AudioWorkletNode` sur le thread audio dédié.
 * Remplace `ScriptProcessorNode` (déprécié, exécuté sur le thread principal :
 * si celui-ci est occupé — rendu React, toasts — des buffers peuvent être
 * perdus, créant des trous silencieux dans la transcription). Le worklet
 * tourne indépendamment du thread principal et ne glitch pas dans ces cas.
 *
 * `onChunk` reçoit chaque paquet PCM brut (au sample rate natif du device,
 * pas encore resamplé) posté par le worklet.
 */
async function openMicWorklet(
  onChunk: (raw: Float32Array) => void,
): Promise<{ audioContext: AudioContext; sourceRate: number; stop: () => Promise<void> }> {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: {
      channelCount: 1,
      echoCancellation: true,
      noiseSuppression: true,
    },
  });

  const audioContext = new AudioContext();
  const sourceRate = audioContext.sampleRate;
  await audioContext.audioWorklet.addModule(WORKLET_URL);

  const source = audioContext.createMediaStreamSource(stream);
  const node = new AudioWorkletNode(audioContext, WORKLET_NAME, {
    numberOfInputs: 1,
    numberOfOutputs: 1,
    channelCount: 1,
    outputChannelCount: [1],
  });
  node.port.onmessage = (e: MessageEvent<Float32Array>) => {
    onChunk(e.data);
  };

  const mute = audioContext.createGain();
  mute.gain.value = 0;
  source.connect(node);
  node.connect(mute);
  mute.connect(audioContext.destination);

  return {
    audioContext,
    sourceRate,
    stop: async () => {
      node.port.onmessage = null;
      node.disconnect();
      mute.disconnect();
      source.disconnect();
      stream.getTracks().forEach((t) => t.stop());
      await audioContext.close();
    },
  };
}

/**
 * Démarre l'enregistrement. Appeler `stop()` pour obtenir les octets WAV.
 */
export async function startRecording(): Promise<RecordingSession> {
  const chunks: Float32Array[] = [];
  const mic = await openMicWorklet((raw) => {
    chunks.push(raw);
  });

  return {
    stop: async () => {
      await mic.stop();

      let total = 0;
      for (const c of chunks) {
        total += c.length;
      }
      const merged = new Float32Array(total);
      let o = 0;
      for (const c of chunks) {
        merged.set(c, o);
        o += c.length;
      }

      return encodeWavMonoPcm16(merged, mic.sourceRate);
    },
  };
}

/**
 * Capture continue : chaque chunk brut (sample rate natif) est passé au
 * handler tel quel. Utile pour le mode temps réel (invoke `live_push_pcm_raw`
 * côté app, qui rééchantillonne côté Rust).
 */
export async function startLiveCapture(onChunk: LiveChunkHandler): Promise<LiveCaptureHandle> {
  const mic = await openMicWorklet(onChunk);

  return {
    sourceRate: mic.sourceRate,
    stop: () => mic.stop(),
  };
}

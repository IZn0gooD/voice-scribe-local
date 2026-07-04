// AudioWorkletProcessor : tourne sur le thread audio dédié (contrairement à
// ScriptProcessorNode, déprécié, qui s'exécutait sur le thread principal et
// pouvait perdre des buffers si celui-ci était occupé — trous silencieux
// dans la transcription temps réel).
//
// `process()` est appelé toutes les ~128 échantillons (un "render quantum").
// On accumule plusieurs quanta avant de poster au thread principal pour
// éviter de spammer `postMessage` (128 échantillons @ 48 kHz ≈ 2,7 ms).

const POST_THRESHOLD_SAMPLES = 2048;

class PcmCaptureProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this._buffer = new Float32Array(POST_THRESHOLD_SAMPLES * 2);
    this._writeIndex = 0;
  }

  process(inputs) {
    const input = inputs[0];
    const channel = input && input[0];
    if (!channel || channel.length === 0) {
      return true;
    }

    if (this._writeIndex + channel.length > this._buffer.length) {
      this._flush();
    }
    this._buffer.set(channel, this._writeIndex);
    this._writeIndex += channel.length;

    if (this._writeIndex >= POST_THRESHOLD_SAMPLES) {
      this._flush();
    }
    return true;
  }

  _flush() {
    if (this._writeIndex === 0) {
      return;
    }
    const chunk = this._buffer.slice(0, this._writeIndex);
    this._writeIndex = 0;
    this.port.postMessage(chunk, [chunk.buffer]);
  }
}

registerProcessor("pcm-capture-processor", PcmCaptureProcessor);

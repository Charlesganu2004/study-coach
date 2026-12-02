'use strict';

// Runs on the audio thread. It turns the microphone, at whatever rate the device uses, into
// 16 kHz 16-bit mono sound and hands it to the page in blocks of 50 milliseconds.
const TARGET_RATE = 16000;
const BLOCK_SAMPLES = 800;

class CaptureProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.ratio = sampleRate / TARGET_RATE;
    this.position = 0;
    this.sum = 0;
    this.count = 0;
    this.block = new Int16Array(BLOCK_SAMPLES);
    this.length = 0;
  }

  process(inputs) {
    const channel = inputs[0] && inputs[0][0];
    if (!channel) return true;
    for (let index = 0; index < channel.length; index++) {
      this.sum += channel[index];
      this.count += 1;
      this.position += 1;
      if (this.position < this.ratio) continue;
      this.position -= this.ratio;
      const value = Math.max(-1, Math.min(1, this.sum / this.count));
      this.block[this.length++] = value < 0 ? value * 0x8000 : value * 0x7fff;
      this.sum = 0;
      this.count = 0;
      if (this.length === BLOCK_SAMPLES) {
        this.port.postMessage(this.block.buffer, [this.block.buffer]);
        this.block = new Int16Array(BLOCK_SAMPLES);
        this.length = 0;
      }
    }
    return true;
  }
}

registerProcessor('voice-capture', CaptureProcessor);

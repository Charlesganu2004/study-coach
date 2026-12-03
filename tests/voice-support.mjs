// Shared parts of the voice room browser suites: Edge with its fake microphone, stand-ins for the
// browser's speech features, and small readers for the voice page inside its frame.
import { readFile } from 'node:fs/promises';
import path from 'node:path';

export const FAKE_KEY = 'test-key-123';
export const GEMINI_ADDRESS = 'https://generativelanguage.googleapis.com/v1beta/openai/chat/completions';
export const GROQ_ADDRESS = 'https://api.groq.com/openai/v1/chat/completions';

export const launchOptions = {
  headless: true,
  ...(process.platform === 'win32' ? { channel: 'msedge' } : {}),
  args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', '--autoplay-policy=no-user-gesture-required', '--disable-features=LocalNetworkAccessChecks,PrivateNetworkAccessSendPreflights,PrivateNetworkAccessRespectPreflightResults,BlockInsecurePrivateNetworkRequests'],
};

/** Runs in every page and frame before their own scripts: counts the sound the page plays. */
export function instrumentSound() {
  window.__sound = { started: [], stopped: 0 };
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (when, ...rest) {
    const data = this.buffer.getChannelData(0);
    let peak = 0;
    for (let index = 0; index < data.length; index += 16) peak = Math.max(peak, Math.abs(data[index]));
    window.__sound.started.push({ when, duration: this.buffer.duration, rate: this.buffer.sampleRate, peak });
    return start.call(this, when, ...rest);
  };
  const stop = AudioBufferSourceNode.prototype.stop;
  AudioBufferSourceNode.prototype.stop = function (...args) {
    window.__sound.stopped += 1;
    return stop.apply(this, args);
  };
}

/** Stands in for the browser's speech recognition and speech synthesis. */
export function stubSpeech(options) {
  const state = { recognitions: [], spoken: [], queue: [], cancelled: 0 };
  window.__speech = state;
  if (options.recognition) {
    class FakeRecognition {
      constructor() { this.started = false; this.stopped = false; this.aborted = false; state.recognitions.push(this); }
      start() { this.started = true; }
      stop() { this.stopped = true; setTimeout(() => { if (this.onend) this.onend(); }, 0); }
      abort() { this.aborted = true; }
    }
    window.SpeechRecognition = FakeRecognition;
    window.webkitSpeechRecognition = FakeRecognition;
  } else {
    window.SpeechRecognition = undefined;
    window.webkitSpeechRecognition = undefined;
  }
  if (options.synthesis === false) {
    Object.defineProperty(window, 'speechSynthesis', { value: undefined, configurable: true });
    window.SpeechSynthesisUtterance = undefined;
    return;
  }
  // `voices` lists the browser's voices; `lateVoices` leaves the list empty until setVoices is
  // called, the way a browser that loads its voices after the page does.
  const stored = (options.voices || [{ name: 'Stand-in voice', lang: 'en-US', localService: true }]).map(voice => ({ voiceURI: voice.name, ...voice }));
  let current = options.lateVoices ? [] : stored;
  const listeners = [];
  state.utterances = [];
  state.setVoices = next => {
    current = (next || stored).map(voice => ({ voiceURI: voice.name, ...voice }));
    for (const listener of listeners) listener({ type: 'voiceschanged' });
  };
  state.allVoices = stored;
  const synthesis = {
    speaking: false,
    pending: false,
    getVoices: () => current,
    addEventListener(type, listener) { if (type === 'voiceschanged') listeners.push(listener); },
    speak(utterance) {
      state.spoken.push(utterance.text);
      state.utterances.push({ text: utterance.text, voice: utterance.voice ? utterance.voice.name : null, lang: utterance.lang, rate: utterance.rate, pitch: utterance.pitch });
      state.queue.push(utterance);
      this.speaking = true;
    },
    cancel() {
      state.cancelled += 1;
      const queued = state.queue.splice(0);
      this.speaking = false;
      for (const utterance of queued) if (utterance.onerror) utterance.onerror({ error: 'interrupted' });
    },
    finishNext() {
      const utterance = state.queue.shift();
      if (!state.queue.length) this.speaking = false;
      if (utterance && utterance.onend) utterance.onend();
    },
  };
  Object.defineProperty(window, 'speechSynthesis', { value: synthesis, configurable: true });
  window.SpeechSynthesisUtterance = class { constructor(text) { this.text = text; } };
}

export async function voiceFrame(page) {
  await page.locator('#voice-frame').waitFor();
  const handle = await page.locator('#voice-frame').elementHandle();
  const frame = await handle.contentFrame();
  await frame.waitForLoadState('domcontentloaded');
  return frame;
}

export const stateWord = frame => frame.locator('#state-word').innerText();

export async function waitForState(frame, word, milliseconds = 15000) {
  await frame.waitForFunction(expected => document.getElementById('state-word').textContent === expected, word, { timeout: milliseconds });
}

export async function readConversations(dataDir) {
  try { return JSON.parse(await readFile(path.join(dataDir, 'conversations.json'), 'utf8')); }
  catch { return { conversations: [] }; }
}

export async function overflowing(target) {
  return target.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth + 1);
}

/** Runs in every page and frame: remembers every microphone stream the page opens, and can hold
 *  the browser's answer back (set window.__mic.gate to a promise) the way a permission prompt does. */
export function trackMicrophone() {
  const mic = { streams: [], gate: null, open: null };
  window.__mic = mic;
  const original = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  navigator.mediaDevices.getUserMedia = async constraints => {
    const gate = mic.gate;
    if (gate) await gate;
    const stream = await original(constraints);
    mic.streams.push(stream);
    return stream;
  };
}

/** Holds the next microphone request until releaseMicrophone is called. */
export const holdMicrophone = frame => frame.evaluate(() => { window.__mic.gate = new Promise(resolve => { window.__mic.open = resolve; }); });

export const releaseMicrophone = frame => frame.evaluate(() => { window.__mic.gate = null; window.__mic.open(); });

/** How many microphone tracks are still capturing. */
export const liveTracks = frame => frame.evaluate(() => window.__mic.streams.flatMap(stream => stream.getTracks()).filter(track => track.readyState === 'live').length);

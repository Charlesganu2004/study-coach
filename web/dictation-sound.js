'use strict';

// The short start and stop sounds of dictation and the level of the microphone. Both come from
// the Web Audio API: no sound file is shipped or fetched. The sounds can be switched off in the
// Dictation settings, and a browser without Web Audio simply stays quiet.
(() => {
  let context = null;

  function audio() {
    if (context) return context;
    const Context = window.AudioContext || window.webkitAudioContext;
    if (!Context) return null;
    try { context = new Context(); } catch { context = null; }
    return context;
  }

  // One soft tone with a quick rise and fall so it never clicks. `from` and `to` are the pitch
  // at the start and the end: a rising pair says "listening", a falling pair says "done".
  function tone(from, to) {
    const sound = audio();
    if (!sound) return;
    if (sound.state === 'suspended') sound.resume().catch(() => {});
    const now = sound.currentTime;
    const oscillator = sound.createOscillator();
    const gain = sound.createGain();
    oscillator.type = 'sine';
    oscillator.frequency.setValueAtTime(from, now);
    oscillator.frequency.linearRampToValueAtTime(to, now + 0.12);
    gain.gain.setValueAtTime(0.0001, now);
    gain.gain.linearRampToValueAtTime(0.12, now + 0.02);
    gain.gain.linearRampToValueAtTime(0.0001, now + 0.14);
    oscillator.connect(gain).connect(sound.destination);
    oscillator.start(now);
    oscillator.stop(now + 0.15);
  }

  // Follows the microphone's loudness. `onLevel` is called about every 80 ms with a number from
  // 0 to 1. The returned function stops it.
  function meter(stream, onLevel) {
    const sound = audio();
    if (!sound) return () => {};
    let source;
    try { source = sound.createMediaStreamSource(stream); } catch { return () => {}; }
    const analyser = sound.createAnalyser();
    analyser.fftSize = 512;
    source.connect(analyser);
    const samples = new Uint8Array(analyser.fftSize);
    const timer = setInterval(() => {
      analyser.getByteTimeDomainData(samples);
      let peak = 0;
      for (const sample of samples) peak = Math.max(peak, Math.abs(sample - 128));
      onLevel(Math.min(1, peak / 64));
    }, 80);
    return () => { clearInterval(timer); try { source.disconnect(); } catch { /* Already disconnected. */ } };
  }

  window.DictationSound = {
    start: () => tone(660, 880),
    stop: () => tone(880, 520),
    meter,
    // The browser only lets sound start after a key press or click, so the page calls this from
    // the first key or click to be ready.
    prepare: () => { const sound = audio(); if (sound && sound.state === 'suspended') sound.resume().catch(() => {}); },
  };
})();

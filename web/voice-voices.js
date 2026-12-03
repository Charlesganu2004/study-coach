'use strict';

// The "Tutor voice" panel. For Gemini Live the app saves the voice, because the live service
// fixes it when a session starts. For the relay the browser's own voices are listed and the
// choice is saved in this browser, because every device has a different list. Every voice name
// from the browser or from the service is put on the page as text, never as markup.
(() => {
  const $ = id => document.getElementById(id);
  const STORE = 'study-coach-relay-voice';
  const SAMPLE = 'Hello, I am your study tutor. This is how I will sound.';
  const WHEN = {
    'gemini-live': 'Gemini Live fixes the voice when a session starts, so a new choice is used from your next session.',
    relay: 'Your browser speaks each sentence with the voice you choose, so a new choice is used from the next sentence.',
  };
  const AUTOMATIC = 'Automatic (the best voice for your language)';
  const state = { engine: null, active: false, startedWith: null, saved: { voice: '', rate: 1, pitch: 1 }, stored: true };

  const ui = () => window.voiceRoom.ui;
  const synth = () => (window.speechSynthesis && window.SpeechSynthesisUtterance ? window.speechSynthesis : null);
  const liveInfo = () => ((ui().options() || {}).engines || []).find(engine => engine.id === 'gemini-live') || null;
  const voiceId = voice => voice.voiceURI || voice.name;
  const STUDIO = 'studio:';
  const relayInfo = () => ((ui().options() || {}).engines || []).find(engine => engine.id === 'relay') || null;
  const studioInfo = () => {
    const info = relayInfo();
    return info && info.studio ? info.studio : null;
  };
  const studioLabel = name => `${name.charAt(0).toUpperCase()}${name.slice(1)}`;

  function say(text, problem = false) {
    const line = $('voice-status');
    line.textContent = text;
    line.classList.toggle('error', problem);
  }

  function clamp(value, low, high) {
    const number = Number(value);
    return Number.isFinite(number) ? Math.min(high, Math.max(low, number)) : 1;
  }

  function load() {
    try {
      const raw = window.localStorage.getItem(STORE);
      if (!raw) return;
      const saved = JSON.parse(raw);
      state.saved = {
        voice: typeof saved.voice === 'string' ? saved.voice : '',
        rate: clamp(saved.rate, 0.5, 2),
        pitch: clamp(saved.pitch, 0, 2),
      };
    } catch { state.stored = false; }
  }

  function store() {
    try { window.localStorage.setItem(STORE, JSON.stringify(state.saved)); return true; }
    catch { state.stored = false; return false; }
  }

  // ---- Gemini Live -------------------------------------------------------------------------

  function describeLive() {
    const info = liveInfo();
    const chosen = info && info.voices.find(voice => voice.id === info.voice);
    $('live-voice-desc').textContent = chosen && chosen.description ? `${chosen.id} sounds ${chosen.description.toLowerCase()}.` : '';
  }

  function offerRestart() {
    const info = liveInfo();
    $('voice-restart').hidden = !(state.engine === 'gemini-live' && state.active && info && state.startedWith && state.startedWith !== info.voice);
  }

  function buildLive() {
    const info = liveInfo();
    const select = $('live-voice');
    select.replaceChildren();
    if (!info || !Array.isArray(info.voices)) { select.disabled = true; return; }
    for (const voice of info.voices) {
      const option = document.createElement('option');
      option.value = voice.id;
      option.textContent = voice.description ? `${voice.id}, ${voice.description.toLowerCase()}` : voice.id;
      select.append(option);
    }
    select.value = info.voice;
    select.disabled = false;
    describeLive();
  }

  async function chooseLive() {
    const info = liveInfo();
    const select = $('live-voice');
    if (!info) return;
    say('');
    try {
      const saved = await ui().api('/api/voice/settings', { live_voice: select.value });
      info.voice = saved.live_voice;
      select.value = info.voice;
      say(state.active ? `Saved. ${info.voice} will speak from your next session.` : `Saved. ${info.voice} will speak the next time you start a session.`);
    } catch (error) {
      select.value = info.voice;
      say(error.message, true);
    }
    describeLive();
    offerRestart();
  }

  async function restart() {
    const info = liveInfo();
    $('voice-restart').hidden = true;
    say('Restarting…');
    const started = await ui().restart();
    say(started && info ? `The tutor now speaks with ${info.voice}.` : '');
  }

  // ---- The browser's voices ----------------------------------------------------------------

  const voices = () => {
    const speech = synth();
    return speech ? Array.from(speech.getVoices() || []).filter(voice => voice && voice.name) : [];
  };

  function languageName(tag) {
    try {
      const name = new Intl.DisplayNames([navigator.language || 'en'], { type: 'language' }).of(tag);
      if (name && name !== tag) return name;
    } catch { /* The tag is not one this browser can name. */ }
    return tag;
  }

  // The learner's language first, then the others by name. Inside a group, voices whose name says
  // they are natural or online come first because they sound the least robotic.
  function grouped(list) {
    const mine = (navigator.language || 'en-US').toLowerCase();
    const primary = mine.split('-')[0];
    const groups = new Map();
    for (const voice of list) {
      const tag = String(voice.lang || 'und').replace('_', '-');
      if (!groups.has(tag)) groups.set(tag, []);
      groups.get(tag).push(voice);
    }
    const natural = voice => (/\b(natural|online)\b/i.test(voice.name) ? 0 : 1);
    const rank = tag => {
      const lower = tag.toLowerCase();
      if (lower === mine) return 0;
      return lower.split('-')[0] === primary ? 1 : 2;
    };
    return Array.from(groups.entries())
      .map(([tag, members]) => ({ tag, label: tag === 'und' ? 'Other' : languageName(tag), members: members.sort((a, b) => natural(a) - natural(b) || a.name.localeCompare(b.name)) }))
      .sort((a, b) => rank(a.tag) - rank(b.tag) || a.label.localeCompare(b.label));
  }

  // What the relay speaks with: a studio voice when one is saved and Groq is connected, the saved
  // browser voice when this device has it, the automatic choice otherwise, plus the saved speed
  // and pitch.
  function choice() {
    const list = voices();
    const studio = studioInfo();
    if (state.saved.voice.startsWith(STUDIO)) {
      const name = state.saved.voice.slice(STUDIO.length);
      const usable = Boolean(studio && studio.ready && studio.voices.includes(name));
      return { studio: usable ? name : null, voice: null, rate: state.saved.rate, pitch: state.saved.pitch, missing: !usable, studioMissing: !usable };
    }
    const found = state.saved.voice ? list.find(voice => voiceId(voice) === state.saved.voice) || null : null;
    return { studio: null, voice: found, rate: state.saved.rate, pitch: state.saved.pitch, missing: Boolean(state.saved.voice && !found && list.length), studioMissing: false };
  }

  function describeStudio() {
    const studio = studioInfo();
    const now = choice();
    $('relay-studio-note').textContent = now.studio ? studio.leaves : (studio && !studio.ready ? studio.reason : '');
    $('relay-sample').disabled = !synth() || Boolean(now.studio);
    if (now.studio) say('A studio voice is not played as a sample, to save your Groq allowance. It speaks in the tutor\u2019s next answer.');
  }

  function buildRelay() {
    const select = $('relay-voice');
    const speech = synth();
    select.replaceChildren();
    const automatic = document.createElement('option');
    automatic.value = '';
    automatic.textContent = AUTOMATIC;
    select.append(automatic);
    $('relay-sample').disabled = !speech;
    if (!speech) {
      select.disabled = true;
      say('This browser cannot read answers aloud, so there is no voice to choose here. The tutor’s answers appear as captions.', true);
      return;
    }
    select.disabled = false;
    const studio = studioInfo();
    for (const group of grouped(voices())) {
      const set = document.createElement('optgroup');
      set.label = group.label;
      for (const voice of group.members) {
        const option = document.createElement('option');
        option.value = voiceId(voice);
        option.textContent = voice.localService === false ? `${voice.name} (online)` : voice.name;
        set.append(option);
      }
      select.append(set);
    }
    if (studio && studio.ready) {
      const set = document.createElement('optgroup');
      set.label = 'Studio voices (through Groq)';
      for (const name of studio.voices) {
        const option = document.createElement('option');
        option.value = `${STUDIO}${name}`;
        option.textContent = studioLabel(name);
        set.append(option);
      }
      select.append(set);
    }
    const now = choice();
    select.value = now.studio ? `${STUDIO}${now.studio}` : (now.voice ? voiceId(now.voice) : '');
    $('relay-rate').value = String(state.saved.rate);
    $('relay-pitch').value = String(state.saved.pitch);
    $('relay-rate-out').textContent = state.saved.rate.toFixed(1);
    $('relay-pitch-out').textContent = state.saved.pitch.toFixed(1);
    if (now.studioMissing) say('The studio voice you chose needs a saved Groq connection, so the automatic voice is used. Add one in Models or choose another voice.');
    else if (now.missing) say('The voice you chose before is not on this device, so the automatic voice is used. Choose another one below.');
    else if (!state.stored) say('This browser cannot keep your choice after you close it.');
    else if ($('voice-status').textContent.startsWith('The voice you chose before')) say('');
    describeStudio();
  }

  function chooseRelay() {
    state.saved.voice = $('relay-voice').value;
    state.saved.rate = clamp($('relay-rate').value, 0.5, 2);
    state.saved.pitch = clamp($('relay-pitch').value, 0, 2);
    say(store() ? 'Saved in this browser.' : 'This browser cannot keep your choice after you close it, so it applies until you leave this page.', !state.stored);
    describeStudio();
  }

  // Sets the voice, language, speed and pitch of one spoken sentence. `automatic` is the voice the
  // relay picks for the learner's language when none is chosen.
  function applyTo(utterance, automatic) {
    const now = choice();
    const voice = now.voice || automatic;
    if (voice) { utterance.voice = voice; utterance.lang = voice.lang; }
    else utterance.lang = navigator.language || 'en-US';
    utterance.rate = now.rate;
    utterance.pitch = now.pitch;
  }

  function sample() {
    const speech = synth();
    if (!speech) { say('This browser cannot speak out loud.', true); return; }
    speech.cancel();
    const utterance = new window.SpeechSynthesisUtterance(SAMPLE);
    applyTo(utterance, null);
    speech.speak(utterance);
    say('Playing a sample on this computer.');
  }

  // ---- The panel ---------------------------------------------------------------------------

  function show(engine) {
    state.engine = engine;
    $('voice-panel').hidden = false;
    $('voice-live').hidden = engine !== 'gemini-live';
    $('voice-relay').hidden = engine !== 'relay';
    $('voice-when').textContent = WHEN[engine] || '';
    say('');
    if (engine === 'gemini-live') buildLive();
    else buildRelay();
    offerRestart();
  }

  function sessionChanged(active, engine) {
    if (active && !state.active) {
      const info = liveInfo();
      state.startedWith = engine === 'gemini-live' && info ? info.voice : null;
    }
    if (!active) state.startedWith = null;
    state.active = active;
    offerRestart();
  }

  function wire() {
    load();
    $('live-voice').addEventListener('change', chooseLive);
    $('voice-restart').addEventListener('click', restart);
    $('relay-voice').addEventListener('change', chooseRelay);
    for (const name of ['rate', 'pitch']) {
      $(`relay-${name}`).addEventListener('input', () => { $(`relay-${name}-out`).textContent = clamp($(`relay-${name}`).value, 0, 2).toFixed(1); });
      $(`relay-${name}`).addEventListener('change', chooseRelay);
    }
    $('relay-sample').addEventListener('click', sample);
    const speech = synth();
    // The list of voices can arrive after the page has loaded, and can change while it is open.
    if (speech && typeof speech.addEventListener === 'function') speech.addEventListener('voiceschanged', () => { if (state.engine === 'relay') buildRelay(); });
    else if (speech) speech.onvoiceschanged = () => { if (state.engine === 'relay') buildRelay(); };
  }

  window.voiceRoom.voices = { show, sessionChanged, choice, applyTo };
  document.addEventListener('DOMContentLoaded', wire);
})();

'use strict';

// The voice room: picks the engine, draws the state, the captions and the two big controls,
// and saves the transcript. The engines (voice-live.js and voice-relay.js) do the talking.
(() => {
  const $ = id => document.getElementById(id);
  const STATES = { idle: 'Ready', connecting: 'Connecting', listening: 'Listening', thinking: 'Thinking', speaking: 'Speaking', stopped: 'Ready' };
  const encoder = new TextEncoder();
  const room = { csrf: '', options: null, sources: [], engines: {}, engine: null, mode: null, active: false, busy: false, holding: false, stopRequested: false, engaged: false, latched: false, conversationId: null, saving: Promise.resolve(), suppressClickUntil: 0 };
  window.voiceRoom = { factories: {} };

  async function api(path, body, method) {
    const verb = method || (body !== undefined ? 'POST' : 'GET');
    const headers = { 'Content-Type': 'application/json' };
    if (verb !== 'GET') headers['X-Coach-Token'] = room.csrf;
    let response;
    try { response = await fetch(path, { method: verb, headers, body: body !== undefined ? JSON.stringify(body) : undefined, cache: 'no-store', credentials: 'same-origin' }); }
    catch { throw new Error('The local app is not responding. Keep its launcher open, then reload this page.'); }
    let data;
    try { data = await response.json(); }
    catch { throw new Error('The local app sent a reply this page could not read. Restart the app and try again.'); }
    if (!response.ok) {
      const failure = new Error(data.error || 'That did not work. Try again in a moment.');
      failure.status = response.status;
      throw failure;
    }
    return data;
  }

  function setState(name, detail = '') {
    $('orb').dataset.state = name;
    document.body.dataset.state = name;
    $('state-word').textContent = STATES[name];
    $('state-detail').textContent = detail;
  }

  function notice(kind, text, action) {
    const box = $('notice');
    box.hidden = !text;
    box.className = `notice ${kind}`;
    $('notice-text').textContent = text || '';
    const button = $('notice-action');
    button.hidden = !action;
    button.onclick = action ? action.run : null;
    if (action) button.textContent = action.label;
  }

  // Captions are always on. The list is not announced by a screen reader because the state line
  // is, and the tutor's voice is already speaking the words aloud.
  function caption(role) {
    $('captions-empty').hidden = true;
    const row = document.createElement('p');
    row.className = `line ${role}`;
    const who = document.createElement('span');
    who.className = 'who';
    who.textContent = role === 'user' ? 'You' : 'Tutor';
    const said = document.createElement('span');
    said.className = 'said';
    row.append(who, said);
    const log = $('captions');
    log.append(row);
    const keepEnd = () => { log.scrollTop = log.scrollHeight; };
    keepEnd();
    return {
      set(text, interim = false) { said.textContent = text; row.classList.toggle('interim', interim); keepEnd(); },
      get text() { return said.textContent; },
      remove() { row.remove(); },
    };
  }

  // Splits text into pieces the saved transcript accepts (4000 bytes each), at spaces.
  function pieces(text) {
    const result = [];
    let rest = text.trim();
    while (encoder.encode(rest).length > 3500) {
      let cut = Math.min(rest.length, 3000);
      const space = rest.lastIndexOf(' ', cut);
      if (space > 1000) cut = space;
      result.push(rest.slice(0, cut).trim());
      rest = rest.slice(cut).trim();
    }
    if (rest) result.push(rest);
    return result;
  }

  function saveTurns(engine, turns, usage, seconds) {
    const body = { engine, turns: turns.flatMap(turn => pieces(turn.text || '').map(text => ({ role: turn.role, text }))) };
    if (!body.turns.length) return room.saving;
    if (usage) body.usage = usage;
    if (seconds) body.seconds = seconds;
    room.saving = room.saving.then(async () => {
      try {
        const posts = [];
        for (let start = 0; start < body.turns.length; start += 24) posts.push({ ...body, turns: body.turns.slice(start, start + 24) });
        for (const post of posts) {
          if (room.conversationId) post.conversation_id = room.conversationId;
          const saved = await api('/api/voice/transcript', post);
          room.conversationId = saved.conversation_id;
          delete body.usage;
          delete body.seconds;
        }
        $('saved-note').textContent = 'Saved on this computer.';
        window.voiceRoom.past.refresh();
      } catch (error) {
        $('saved-note').textContent = `This part could not be saved. ${error.message}`;
      }
    });
    return room.saving;
  }

  function chosenNotes() {
    const ids = Array.from($('notes-list').querySelectorAll('input:checked')).map(input => input.value);
    return ids.length ? ids : undefined;
  }

  function renderNotes() {
    const list = $('notes-list');
    list.replaceChildren();
    if (!room.sources.length) {
      const none = document.createElement('p');
      none.className = 'muted';
      none.textContent = 'You have no saved notes yet. Add some in My notes to talk about them.';
      list.append(none);
      return;
    }
    for (const source of room.sources) {
      const label = document.createElement('label');
      const box = document.createElement('input');
      box.type = 'checkbox';
      box.value = source.id;
      label.append(box, document.createTextNode(source.title));
      list.append(label);
    }
  }

  const ui = { api, setState, notice, caption, saveTurns, notes: chosenNotes, options: () => room.options, restart: () => restartSession() };
  window.voiceRoom.ui = ui;

  function refreshControls() {
    const caps = room.engine ? room.engine.capabilities() : { handsFree: false, pushToTalk: false, note: null };
    const talk = $('talk');
    const free = $('hands-free');
    talk.disabled = !caps.pushToTalk || (room.busy && !room.holding);
    free.disabled = !caps.handsFree || room.busy;
    const holding = room.holding || room.latched;
    talk.setAttribute('aria-pressed', String(holding));
    free.setAttribute('aria-pressed', String(room.active && room.mode === 'hands-free'));
    $('talk-label').textContent = holding ? (room.latched ? 'Tap again to send' : 'Release to send') : 'Hold to talk';
    $('hands-free-label').textContent = room.active && room.mode === 'hands-free' ? 'Stop hands-free' : 'Hands-free';
    $('talk-hint').textContent = caps.pushToTalkHint || 'Hold this button, or hold Space while it is selected';
    $('hands-free-hint').textContent = caps.handsFreeHint || 'Just talk. The tutor answers when you stop.';
    $('end').hidden = !room.active || room.mode !== 'push-to-talk';
    if (caps.note && !room.active && $('notice').hidden) notice('', caps.note);
    window.voiceRoom.voices.sessionChanged(room.active, room.engine ? room.engine.id : null);
  }

  function ended(reason) {
    room.active = false;
    room.holding = false;
    room.engaged = false;
    room.latched = false;
    setState('stopped', reason.detail || '');
    if (reason.text) {
      const mode = room.mode;
      notice(reason.limit ? 'limit' : 'error', reason.text, { label: 'Restart', run: () => { notice('', ''); startSession(mode); } });
    }
    refreshControls();
  }
  ui.ended = ended;

  async function useEngine(id) {
    room.engine = room.engines[id] || (room.engines[id] = window.voiceRoom.factories[id](ui));
    const info = room.options.engines.find(engine => engine.id === id);
    $('engine-name').textContent = id === 'gemini-live' ? 'Gemini Live (talk and listen at the same time)' : 'Relay (your browser listens and reads answers aloud)';
    $('engine-summary').textContent = info.summary;
    $('engine-leaves').textContent = id === 'relay' && room.engine.dictationOnly()
      ? room.options.dictation.leaves
      : info.leaves;
    window.voiceRoom.voices.show(id);
  }

  // True when the learner left or stopped the room while a session was still opening.
  async function openingWasStopped() {
    if (!room.stopRequested) return false;
    await room.engine.stop();
    setState('idle');
    return true;
  }

  // The relay is never started for the learner. When live voice cannot start, the page says why
  // and what the relay would send away, and waits for the learner to choose it.
  function offerRelay(reason, mode) {
    const relay = room.options.engines.find(engine => engine.id === 'relay');
    setState('idle');
    if (!relay || !relay.ready) { notice('error', reason); return; }
    const caps = (room.engines.relay || (room.engines.relay = window.voiceRoom.factories.relay(ui))).capabilities();
    const fits = mode === 'hands-free' ? caps.handsFree : caps.pushToTalk;
    if (!fits) {
      notice('error', `${reason} The relay, the other way to talk, cannot listen in this browser.`);
      return;
    }
    const leaves = room.engines.relay.dictationOnly() ? room.options.dictation.leaves : relay.leaves;
    notice('error', `${reason} You can talk through the relay instead. ${leaves}`, {
      label: 'Use the relay instead',
      run: async () => { notice('', ''); await useEngine('relay'); startSession(mode); },
    });
  }

  async function startSession(mode) {
    if (room.busy) return false;
    room.busy = true;
    room.stopRequested = false;
    room.conversationId = null;
    notice('', '');
    refreshControls();
    try {
      await room.engine.start(mode);
      if (await openingWasStopped()) return false;
      room.active = true;
      room.mode = mode;
      return true;
    } catch (error) {
      if (room.stopRequested) { setState('idle'); return false; }
      if (room.engine.id === 'gemini-live') offerRelay(error.message, mode);
      else { notice('error', error.message); setState('idle'); }
      return false;
    } finally {
      room.busy = false;
      refreshControls();
    }
  }

  async function stopSession() {
    if (!room.active) {
      // A session that is still opening gives up as soon as it can, and the microphone with it.
      if (room.busy) { room.stopRequested = true; await room.engine.stop(); }
      return;
    }
    room.active = false;
    room.holding = false;
    room.engaged = false;
    room.latched = false;
    await room.engine.stop();
    setState('idle');
    refreshControls();
  }

  // Ends the open session and starts the same kind again, for a change that only a new session
  // can carry, such as the Gemini Live voice.
  async function restartSession() {
    const mode = room.mode;
    if (!room.active || !mode) return false;
    await stopSession();
    return startSession(mode);
  }

  async function holdStart() {
    if (room.holding || room.busy) return;
    room.holding = true;
    refreshControls();
    if (!room.active || room.mode !== 'push-to-talk') {
      if (room.active) await stopSession();
      if (!(await startSession('push-to-talk'))) { room.holding = false; refreshControls(); return; }
    }
    if (room.holding && room.active) { room.engaged = true; room.engine.holdStart(); }
  }

  function holdEnd() {
    const wasHolding = room.holding;
    room.holding = false;
    room.latched = false;
    if (wasHolding && room.engaged && room.active) room.engine.holdEnd();
    room.engaged = false;
    refreshControls();
  }

  async function toggleHandsFree() {
    if (room.busy) return;
    if (room.active && room.mode === 'hands-free') { await stopSession(); return; }
    if (room.active) await stopSession();
    await startSession('hands-free');
  }

  function wireControls() {
    const talk = $('talk');
    talk.addEventListener('pointerdown', event => {
      if (event.button !== 0 || talk.disabled) return;
      talk.setPointerCapture(event.pointerId);
      holdStart();
    });
    const release = () => { room.suppressClickUntil = performance.now() + 500; holdEnd(); };
    talk.addEventListener('pointerup', release);
    talk.addEventListener('pointercancel', release);
    talk.addEventListener('keydown', event => {
      if (event.key !== ' ' && event.key !== 'Enter') return;
      event.preventDefault();
      if (!event.repeat) holdStart();
    });
    talk.addEventListener('keyup', event => {
      if (event.key !== ' ' && event.key !== 'Enter') return;
      event.preventDefault();
      holdEnd();
    });
    talk.addEventListener('blur', holdEnd);
    talk.addEventListener('contextmenu', event => event.preventDefault());
    // A click that did not come from holding the button, for example from a screen reader, turns
    // the microphone on until the next click.
    talk.addEventListener('click', () => {
      if (performance.now() < room.suppressClickUntil || talk.disabled) return;
      if (room.latched) { holdEnd(); return; }
      room.latched = true;
      holdStart();
    });
    $('hands-free').addEventListener('click', toggleHandsFree);
    $('end').addEventListener('click', stopSession);
    document.addEventListener('keydown', event => {
      if (event.key === 'Escape' && room.engine) room.engine.interrupt();
    });
    window.addEventListener('message', event => {
      if (event.origin !== location.origin || !event.data) return;
      if (event.data.type === 'voice-stop') stopSession();
      // The main window forwards the dictation key when it has the keyboard.
      if (event.data.type === 'voice-hold') { if (event.data.phase === 'start') holdStart(); else holdEnd(); }
    });
    wireDictationKey();
    window.addEventListener('pagehide', () => { if (room.engine) room.engine.stop(); });
    $('notes').addEventListener('change', () => {
      const count = $('notes-list').querySelectorAll('input:checked').length;
      $('notes-summary').textContent = count ? `${count} chosen` : 'none';
    });
  }

  // The dictation key, set in the main window's Dictation settings, also holds the room's
  // push-to-talk: hold it, or tap it twice to keep listening until one more tap.
  async function wireDictationKey() {
    let saved = { key: 'ControlRight', mode: 'hold-lock' };
    try { saved = (await api('/api/dictation')).settings; } catch { /* The default key still works. */ }
    window.DictationKey.attach(document, {
      key: () => saved.key,
      mode: () => saved.mode,
      onHold: holdStart,
      onRelease: holdEnd,
      onLock: holdStart,
      onFinish: holdEnd,
      onCancel: holdEnd,
    });
  }

  function openModels() {
    window.parent.postMessage({ type: 'open-page', page: 'settings' }, location.origin);
  }

  async function init() {
    wireControls();
    setState('idle', 'Choose how you want to talk.');
    try {
      const state = await api('/api/state');
      room.csrf = state.csrf_token;
      room.sources = (state.sources || []).filter(source => source && source.id && source.title);
      room.options = await api('/api/voice/options');
      window.voiceRoom.past.refresh();
    } catch (error) {
      $('engine-name').textContent = 'Not available';
      notice('error', error.message);
      refreshControls();
      return;
    }
    renderNotes();
    const first = room.options.default;
    if (!first) {
      $('engine-name').textContent = 'Nothing is ready yet';
      $('engine-summary').textContent = room.options.engines.map(engine => engine.reason).filter(Boolean).join(' ');
      notice('', 'Add a free model in Models and the relay will be ready. Add a Google Gemini connection there too and live voice will be ready as well.', { label: 'Open Models', run: openModels });
      refreshControls();
      return;
    }
    await useEngine(first);
    refreshControls();
  }

  document.addEventListener('DOMContentLoaded', init);
})();

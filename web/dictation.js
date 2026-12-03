'use strict';

// Hold to talk anywhere in the app. Holding the dictation key (or clicking a microphone button)
// records a short clip, the service turns it into text, and the words are inserted at the cursor
// of the text box that had focus. With no text box the words wait in a small panel to copy or to
// ask on Home. Every transcript is inserted as text, never as markup.
//
// The behaviour is modelled on what the Hex dictation app does for its users: hold a key, speak,
// and the words appear at the cursor. No code from that app is used.
(() => {
  const MIN_CLIP_MS = 350;
  const TEXT_TYPES = ['text', 'search', 'url', 'tel', ''];
  const MIC_ICON = 'M12 15a3 3 0 0 0 3-3V6a3 3 0 0 0-6 0v6a3 3 0 0 0 3 3zM6 11.5a6 6 0 0 0 12 0M12 17.5V21M9 21h6';
  const BOXES = ['question', 'tutor-message', 'quiz-answer', 'note-text', 'quiz-topic', 'material-topic', 'video-transcript'];
  const dictation = { settings: null, listening: null, history: [], state: 'idle', session: null, gesture: null, pill: null, live: null, hideTimer: 0 };
  window.dictation = dictation;

  const make = (tag, text, className) => {
    const node = document.createElement(tag);
    if (text !== undefined && text !== null) node.textContent = String(text);
    if (className) node.className = className;
    return node;
  };
  const motion = () => document.documentElement.dataset.motion || 'full';
  const recognitionType = () => window.SpeechRecognition || window.webkitSpeechRecognition || null;

  // The one plain line that says who is listening and what leaves the computer.
  function whoLine() {
    const listening = dictation.listening;
    if (listening && listening.engine !== 'none') return listening.line;
    if (recognitionType()) return 'Your browser is listening. Depending on the browser, its maker’s speech service may receive your voice.';
    return listening ? listening.line : 'Checking who can listen…';
  }
  function canListen() {
    return Boolean((dictation.listening && dictation.listening.engine !== 'none') || recognitionType());
  }
  dictation.whoLine = whoLine;

  function announce(text) {
    const live = dictation.live;
    live.textContent = '';
    requestAnimationFrame(() => { live.textContent = text; });
  }

  // ---- The panel -------------------------------------------------------------------------

  function buildPill() {
    const pill = make('div', null, 'dictation-pill');
    pill.id = 'dictation-pill';
    pill.setAttribute('role', 'group');
    pill.setAttribute('aria-label', 'Dictation');
    pill.dataset.state = 'listening';
    if ('popover' in HTMLElement.prototype) pill.setAttribute('popover', 'manual');
    else pill.hidden = true;
    const top = make('div', null, 'dictation-row');
    const meter = make('div', null, 'dictation-meter');
    meter.setAttribute('aria-hidden', 'true');
    for (let index = 0; index < 5; index++) meter.append(make('i'));
    const dot = make('span', null, 'dictation-dot');
    dot.setAttribute('aria-hidden', 'true');
    const words = make('p', null, 'dictation-words');
    words.id = 'dictation-words';
    top.append(dot, meter, words);
    const text = make('p', null, 'dictation-text');
    text.id = 'dictation-text';
    text.hidden = true;
    const who = make('p', null, 'dictation-who');
    who.id = 'dictation-who';
    const actions = make('div', null, 'dictation-actions');
    actions.hidden = true;
    const copy = make('button', 'Copy', 'button small');
    copy.type = 'button';
    copy.id = 'dictation-copy';
    const ask = make('button', 'Ask this on Home', 'button small');
    ask.type = 'button';
    ask.id = 'dictation-ask';
    const settings = make('button', 'Open Dictation settings', 'button small');
    settings.type = 'button';
    settings.id = 'dictation-open-settings';
    const close = make('button', 'Close', 'text-button');
    close.type = 'button';
    close.id = 'dictation-close';
    actions.append(copy, ask, settings, close);
    pill.append(top, text, who, actions);
    copy.addEventListener('click', () => copyWords(copy));
    ask.addEventListener('click', askOnHome);
    settings.addEventListener('click', () => { hidePill(); navigate('settings'); });
    close.addEventListener('click', hidePill);
    document.body.append(pill);
    return pill;
  }

  function showPill() {
    const pill = dictation.pill;
    clearTimeout(dictation.hideTimer);
    if (pill.hasAttribute('popover')) { if (!pill.matches(':popover-open')) pill.showPopover(); }
    else pill.hidden = false;
  }
  function hidePill() {
    const pill = dictation.pill;
    clearTimeout(dictation.hideTimer);
    if (pill.hasAttribute('popover')) { if (pill.matches(':popover-open')) pill.hidePopover(); }
    else pill.hidden = true;
    if (dictation.state === 'result') dictation.state = 'idle';
  }

  // `state` is listening, processing, result or problem. `extra` may carry the words, buttons to
  // show and a time after which the panel closes by itself.
  function draw(state, headline, extra = {}) {
    const pill = dictation.pill;
    pill.dataset.state = state;
    $('dictation-words').textContent = headline;
    const text = $('dictation-text');
    text.hidden = !extra.text;
    text.textContent = extra.text || '';
    $('dictation-who').textContent = whoLine();
    const buttons = extra.buttons || [];
    pill.querySelector('.dictation-actions').hidden = !buttons.length && !extra.closable;
    for (const id of ['copy', 'ask', 'open-settings']) $(`dictation-${id}`).hidden = !buttons.includes(id);
    $('dictation-close').hidden = !extra.closable;
    pill.style.setProperty('--level', '0');
    showPill();
    clearTimeout(dictation.hideTimer);
    if (extra.hideAfter) dictation.hideTimer = setTimeout(hidePill, extra.hideAfter);
    if (extra.focus) $(extra.focus).focus();
  }
  const $ = id => document.getElementById(id);

  function setLevel(level) {
    if (motion() === 'off') return;
    dictation.pill.style.setProperty('--level', level.toFixed(2));
  }

  // ---- Where the words go ----------------------------------------------------------------

  function isTextBox(node) {
    if (!(node instanceof HTMLElement) || node.disabled || node.readOnly || !node.isConnected) return false;
    if (node instanceof HTMLTextAreaElement) return true;
    return node instanceof HTMLInputElement && TEXT_TYPES.includes(node.type);
  }
  function visible(node) { return Boolean(node.offsetParent || node.getClientRects().length); }

  // Puts `text` where the cursor is, or in place of what is selected, and keeps everything
  // else the learner typed. Returns false when the box has no room left.
  function insert(field, text) {
    const start = field.selectionStart ?? field.value.length;
    const end = field.selectionEnd ?? start;
    const before = field.value.slice(0, start);
    const after = field.value.slice(end);
    let piece = text.trim();
    if (before && !/\s$/.test(before) && !/^[,.;:!?)\]]/.test(piece)) piece = ` ${piece}`;
    if (after && !/^\s/.test(after) && !/[\s(]$/.test(piece)) piece += ' ';
    if (field.maxLength > 0) {
      const room = field.maxLength - (field.value.length - (end - start));
      if (room <= 0) return false;
      piece = piece.slice(0, room);
    }
    field.focus();
    field.setRangeText(piece, start, end, 'end');
    field.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: piece }));
    return true;
  }
  dictation.insert = insert;

  function currentField() {
    const active = document.activeElement;
    return isTextBox(active) ? active : null;
  }

  async function copyWords(button) {
    const text = $('dictation-text').textContent;
    try { await navigator.clipboard.writeText(text); }
    catch {
      const range = document.createRange();
      range.selectNodeContents($('dictation-text'));
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      try { document.execCommand('copy'); } catch { /* The words stay selected to copy by hand. */ }
    }
    button.textContent = 'Copied';
    announce('Copied.');
    setTimeout(() => { button.textContent = 'Copy'; }, 2000);
  }

  async function askOnHome() {
    const text = $('dictation-text').textContent;
    hidePill();
    await navigate('study');
    const box = $('question');
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
    insert(box, text);
    announce('Your words are in the Home question box. Choose Ask when you are ready.');
  }

  // ---- Recording -------------------------------------------------------------------------

  function recordingProblem(error) {
    const name = error && error.name;
    if (name === 'NotAllowedError' || name === 'SecurityError') return 'The microphone is blocked. Allow it in your browser, then try again.';
    if (name === 'NotFoundError') return 'No microphone was found. Plug one in or check your sound settings.';
    return 'The microphone could not be started. Check your sound settings, then try again.';
  }

  async function blobToBase64(blob) {
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let binary = '';
    for (let index = 0; index < bytes.length; index += 0x8000) binary += String.fromCharCode(...bytes.subarray(index, index + 0x8000));
    return btoa(binary);
  }

  async function openRecorder(session) {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
    const chunks = [];
    const recorder = new MediaRecorder(stream);
    recorder.addEventListener('dataavailable', event => { if (event.data && event.data.size) chunks.push(event.data); });
    const stopMeter = window.DictationSound.meter(stream, setLevel);
    session.recorder = recorder;
    session.openedAt = performance.now();
    session.release = () => { stopMeter(); for (const track of stream.getTracks()) track.stop(); };
    session.collect = () => new Promise(resolve => {
      const done = () => resolve(new Blob(chunks, { type: recorder.mimeType || 'audio/webm' }));
      if (recorder.state === 'inactive') { done(); return; }
      recorder.addEventListener('stop', done, { once: true });
      recorder.stop();
    });
    recorder.start();
  }

  function startBrowserListening(session) {
    const Recognition = recognitionType();
    const recognition = new Recognition();
    recognition.lang = (dictation.settings && dictation.settings.language) || navigator.language || 'en-US';
    recognition.interimResults = false;
    recognition.continuous = true;
    session.heard = [];
    recognition.onresult = event => {
      for (let index = event.resultIndex; index < event.results.length; index++) {
        if (event.results[index].isFinal) session.heard.push(event.results[index][0].transcript);
      }
    };
    recognition.onerror = event => { session.problem = event.error; };
    recognition.onend = () => { session.ended = true; if (session.onEnded) session.onEnded(); };
    session.recognition = recognition;
    recognition.start();
  }

  // ---- One round of dictation ------------------------------------------------------------

  // `how` is hold (the key is down), lock (listening until the next tap) or click (the
  // microphone button). `field` is the box to fill, or null to use the one that has focus.
  async function begin(how, field) {
    if (dictation.state !== 'idle' && dictation.state !== 'result') return;
    hidePill();
    if (!canListen()) {
      dictation.state = 'idle';
      draw('problem', 'No speech service is ready yet.', { buttons: ['open-settings'], closable: true, hideAfter: 12000 });
      announce('No speech service is ready yet. Open the Dictation settings to set one up.');
      return;
    }
    const session = { how, field: field || currentField(), recorder: null, cancelled: false, finishing: false, usesBrowser: !(dictation.listening && dictation.listening.engine !== 'none') };
    dictation.session = session;
    dictation.state = 'listening';
    if (dictation.settings.sounds) window.DictationSound.start();
    const keyName = window.DictationKey.keyName(dictation.settings.key);
    const headline = how === 'hold' ? 'Listening. Let go to finish.'
      : how === 'lock' ? `Listening. Tap ${keyName} again to finish.`
      : 'Listening. Click the microphone again to finish.';
    draw('listening', headline);
    announce('Listening');
    markButtons();
    try {
      if (session.usesBrowser) startBrowserListening(session);
      else await openRecorder(session);
    } catch (error) {
      if (dictation.session === session) problem(recordingProblem(error));
      return;
    }
    if (session.finishing && !session.cancelled) finish();
    else if (session.cancelled) discard(session);
  }

  function discard(session) {
    if (session.release) session.release();
    if (session.recorder && session.recorder.state !== 'inactive') { try { session.recorder.stop(); } catch { /* Already stopped. */ } }
    if (session.recognition) { try { session.recognition.abort(); } catch { /* Already stopped. */ } }
  }

  function problem(text) {
    const session = dictation.session;
    if (session) discard(session);
    dictation.session = null;
    dictation.state = 'idle';
    markButtons();
    draw('problem', text, { closable: true, hideAfter: 8000 });
    announce(text);
  }

  function cancel() {
    const session = dictation.session;
    if (!session || dictation.state !== 'listening') return;
    session.cancelled = true;
    dictation.session = null;
    dictation.state = 'idle';
    if (dictation.settings.sounds) window.DictationSound.stop();
    discard(session);
    hidePill();
    markButtons();
    announce('Dictation cancelled. Nothing was added.');
  }

  async function finish() {
    const session = dictation.session;
    if (!session || dictation.state !== 'listening') return;
    session.finishing = true;
    if (!session.recorder && !session.recognition) return;
    dictation.state = 'processing';
    if (dictation.settings.sounds) window.DictationSound.stop();
    draw('processing', 'Turning speech into text…');
    announce('Turning speech into text');
    markButtons();
    let reply;
    try {
      if (session.usesBrowser) {
        const heard = await new Promise(resolve => {
          const done = () => resolve(session.heard.join(' ').trim());
          if (session.ended) done(); else { session.onEnded = done; session.recognition.stop(); }
        });
        if (!heard) { problem('No words were heard. Try again a little closer to the microphone.'); return; }
        reply = await api('/api/dictation/text', { method: 'POST', body: JSON.stringify({ text: heard }) });
      } else {
        const length = performance.now() - session.openedAt;
        const blob = await session.collect();
        session.release();
        if (length < MIN_CLIP_MS || blob.size < 200) { problem('That was too short. Hold the key while you speak, then let go.'); return; }
        reply = await api('/api/dictation/transcribe', { method: 'POST', body: JSON.stringify({ audio_base64: await blobToBase64(blob), mime: blob.type, language: navigator.language || 'en' }) });
      }
    } catch (error) {
      problem(error.message);
      return;
    }
    dictation.session = null;
    dictation.history = reply.history || dictation.history;
    window.dictationSettings && window.dictationSettings.showHistory();
    deliver(session, String(reply.text || ''));
  }

  // Puts the words in the box, or offers them in the panel when there is no box.
  function deliver(session, text) {
    dictation.state = 'idle';
    markButtons();
    if (!text.trim()) {
      draw('problem', 'No words were heard. Try again a little closer to the microphone.', { closable: true, hideAfter: 6000 });
      announce('No words were heard.');
      return;
    }
    const field = session.field;
    if (field && isTextBox(field) && visible(field) && insert(field, text)) {
      draw('result', 'Added to your text.', { hideAfter: 1800 });
      announce(`Added: ${text}`);
      return;
    }
    dictation.state = 'result';
    draw('result', field ? 'That box is not available, so here are your words.' : 'No text box was selected, so here are your words.', { text, buttons: ['copy', 'ask'], closable: true, focus: 'dictation-copy' });
    announce(`Your words: ${text}`);
  }

  // ---- Keys, buttons and the Voice room --------------------------------------------------

  function toVoiceRoom(phase) {
    const frame = $('voice-frame');
    if (frame && frame.contentWindow) frame.contentWindow.postMessage({ type: 'voice-hold', phase }, location.origin);
  }
  const inVoiceRoom = () => app.page === 'voice';
  let routed = false;

  function wireKey() {
    dictation.gesture = window.DictationKey.attach(document, {
      key: () => (dictation.settings ? dictation.settings.key : ''),
      mode: () => (dictation.settings ? dictation.settings.mode : 'hold'),
      enabled: () => Boolean(dictation.settings) && !dictation.capturing,
      onHold: () => { routed = inVoiceRoom(); if (routed) toVoiceRoom('start'); else begin('hold'); },
      onRelease: () => { if (routed) toVoiceRoom('end'); else finish(); routed = false; },
      onLock: () => { routed = inVoiceRoom(); if (routed) toVoiceRoom('start'); else begin('lock'); },
      onFinish: () => { if (routed) toVoiceRoom('end'); else finish(); routed = false; },
      onCancel: () => { if (routed) toVoiceRoom('end'); else cancel(); routed = false; },
    });
    document.addEventListener('keydown', event => {
      if (event.key !== 'Escape') return;
      if (dictation.state === 'listening') { cancel(); dictation.gesture.reset(); }
      else if (dictation.state === 'result') hidePill();
    }, true);
    const prepare = () => window.DictationSound.prepare();
    document.addEventListener('keydown', prepare, { once: true });
    document.addEventListener('pointerdown', prepare, { once: true });
  }

  function markButtons() {
    for (const button of document.querySelectorAll('.dictate-mic')) {
      const active = dictation.state === 'listening' && dictation.session && dictation.session.how === 'click' && dictation.session.field === button.fieldBox;
      button.setAttribute('aria-pressed', String(Boolean(active)));
      button.classList.toggle('listening', Boolean(active));
    }
  }

  // A microphone button beside a text box, for people who prefer to click or who use a touch screen.
  function addMicButton(field) {
    if (!field || field.dataset.dictateWired) return;
    field.dataset.dictateWired = 'true';
    const wrap = make('div', null, 'dictate-field');
    field.replaceWith(wrap);
    const label = (field.labels && field.labels[0] ? field.labels[0].textContent : field.getAttribute('aria-label') || 'this box').trim();
    const button = make('button', null, 'dictate-mic');
    button.type = 'button';
    button.fieldBox = field;
    button.setAttribute('aria-pressed', 'false');
    button.setAttribute('aria-label', `Dictate into: ${label}`);
    button.title = 'Click to speak. Click again to finish.';
    const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    icon.setAttribute('viewBox', '0 0 24 24');
    icon.setAttribute('aria-hidden', 'true');
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', MIC_ICON);
    icon.append(path);
    button.append(icon);
    button.addEventListener('click', () => {
      if (dictation.state === 'listening' && dictation.session && dictation.session.how === 'click') finish();
      else begin('click', field);
    });
    wrap.append(field, button);
  }

  // ---- Start ----------------------------------------------------------------------------

  dictation.apply = state => {
    dictation.settings = state.settings;
    dictation.listening = state.listening;
    dictation.history = state.history;
    dictation.starters = state.starter_fillers;
    dictation.limits = state.limits;
    if (window.dictationSettings) window.dictationSettings.render();
  };

  dictation.look = async () => {
    const state = await api('/api/dictation/look', { method: 'POST', body: '{}' });
    dictation.apply(state);
    return state;
  };

  window.startDictation = async () => {
    if (dictation.pill) return;
    dictation.live = make('div', null, 'visually-hidden');
    dictation.live.id = 'dictation-live';
    dictation.live.setAttribute('role', 'status');
    dictation.live.setAttribute('aria-live', 'polite');
    document.body.append(dictation.live);
    dictation.pill = buildPill();
    try { dictation.apply(await api('/api/dictation')); }
    catch { return; }
    for (const id of BOXES) addMicButton($(id));
    wireKey();
    // Looking for a speech server on this PC takes about a second, so it never holds anything up.
    dictation.look().catch(() => {});
    window.addEventListener('message', event => {
      if (event.origin === location.origin && event.data && event.data.type === 'open-dictation-settings') navigate('settings');
    });
  };
})();

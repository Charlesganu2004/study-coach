'use strict';

// The Dictation section of the settings page: the key to hold, how to hold it, sounds, language,
// the word fixes and the last twenty transcripts. Each choice is saved as soon as it is made.
// Everything shown from the service or from the learner is put on the page as text.
(() => {
  const DOCS = 'https://github.com/Charlesganu2004/study-coach/blob/alpha/docs/PROVIDERS.md#listening-on-this-pc';
  const LANGUAGES = [['', 'Same as my browser'], ['en', 'English'], ['es', 'Spanish'], ['fr', 'French'], ['de', 'German'], ['it', 'Italian'], ['pt', 'Portuguese'], ['nl', 'Dutch'], ['hi', 'Hindi'], ['ja', 'Japanese'], ['ko', 'Korean'], ['zh', 'Chinese']];
  const mount = () => document.getElementById('dictation-settings');
  const ids = {};
  let built = false;
  let confirming = false;

  const make = (tag, text, className) => {
    const node = document.createElement(tag);
    if (text !== undefined && text !== null) node.textContent = String(text);
    if (className) node.className = className;
    return node;
  };
  function field(labelText, control, hint) {
    const wrap = make('div', null, 'dictation-field-row');
    const label = make('label', labelText);
    label.htmlFor = control.id;
    wrap.append(label, control);
    if (hint) { const note = make('p', hint, 'field-hint'); note.id = `${control.id}-hint`; control.setAttribute('aria-describedby', note.id); wrap.append(note); }
    return wrap;
  }
  const say = (text, error = false) => {
    ids.message.textContent = text;
    ids.message.className = error ? 'notice error' : 'success-message';
    ids.message.hidden = !text;
  };

  async function save(change) {
    try {
      const state = await api('/api/dictation/settings', { method: 'POST', body: JSON.stringify(change) });
      window.dictation.apply(state);
      say('Saved.');
      return true;
    } catch (error) {
      say(error.message, true);
      window.dictationSettings.render();
      return false;
    }
  }

  function build() {
    const root = mount();
    root.replaceChildren();
    const heading = make('h2', 'Dictation');
    heading.id = 'dictation-heading';
    root.append(heading, make('p', 'Hold a key, speak, and your words appear where your cursor is. You can also click the small microphone beside a text box. The clip is turned into words, then dropped: sound is never saved.', 'muted'));

    ids.who = make('p', null, 'dictation-who-line');
    ids.who.id = 'dictation-who-line';
    ids.who.setAttribute('role', 'status');
    const look = make('button', 'Look again', 'button small');
    look.type = 'button';
    look.id = 'dictation-look';
    look.addEventListener('click', async () => {
      look.disabled = true;
      say('Looking for a speech server on this computer…');
      try { await window.dictation.look(); say(''); } catch (error) { say(error.message, true); }
      look.disabled = false;
    });
    const how = make('p', 'To listen on this computer, you start a speech server on it yourself, then press Look again. Study Coach installs nothing and never looks beyond this computer.', 'field-hint');
    const link = make('a', 'How to set one up');
    link.href = DOCS;
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
    how.append(' ', link, '.');
    const who = make('div', null, 'dictation-who-box');
    who.append(ids.who, how, look);
    root.append(who);

    ids.message = make('div');
    ids.message.id = 'dictation-message';
    ids.message.setAttribute('role', 'status');
    ids.message.hidden = true;
    root.append(ids.message);

    // The key.
    ids.key = make('button', null, 'button small');
    ids.key.type = 'button';
    ids.key.id = 'dictation-key';
    ids.key.addEventListener('click', capture);
    const reset = make('button', 'Use right Ctrl', 'text-button');
    reset.type = 'button';
    reset.id = 'dictation-key-reset';
    reset.addEventListener('click', () => save({ key: 'ControlRight' }));
    const keyRow = make('div', null, 'dictation-field-row');
    const keyLabel = make('p', 'Key to hold', 'dictation-label');
    keyLabel.id = 'dictation-key-label';
    ids.key.setAttribute('aria-describedby', 'dictation-key-hint');
    const keyHint = make('p', 'Hold it alone for a third of a second, so ordinary shortcuts never start it. Press the button, then the key you want.', 'field-hint');
    keyHint.id = 'dictation-key-hint';
    const keyButtons = make('div', null, 'dictation-inline');
    keyButtons.append(ids.key, reset);
    keyRow.append(keyLabel, keyButtons, keyHint);
    root.append(keyRow);

    ids.mode = make('select');
    ids.mode.id = 'dictation-mode';
    for (const [value, text] of [['hold-lock', 'Hold to talk, or tap twice to keep listening'], ['hold', 'Hold to talk only']]) ids.mode.append(new Option(text, value));
    ids.mode.addEventListener('change', () => save({ mode: ids.mode.value }));
    root.append(field('How to talk', ids.mode, 'With two quick taps the app keeps listening until you tap the key once more. Esc always cancels.'));

    ids.sounds = make('input');
    ids.sounds.type = 'checkbox';
    ids.sounds.id = 'dictation-sounds';
    ids.sounds.setAttribute('role', 'switch');
    ids.sounds.addEventListener('change', () => save({ sounds: ids.sounds.checked }));
    const soundsRow = make('div', null, 'dictation-switch-row');
    const soundsLabel = make('label', 'Play a short sound when listening starts and stops');
    soundsLabel.htmlFor = 'dictation-sounds';
    soundsRow.append(ids.sounds, soundsLabel);
    root.append(soundsRow);

    ids.language = make('select');
    ids.language.id = 'dictation-language';
    for (const [value, text] of LANGUAGES) ids.language.append(new Option(text, value));
    ids.language.addEventListener('change', () => save({ language: ids.language.value }));
    root.append(field('Language you speak', ids.language));

    // Word fixes.
    root.append(make('h3', 'Word fixes'));
    root.append(make('p', 'Your own spellings, applied to everything you dictate. The titles of your notes are also sent to the listener as a hint, so course terms are spelled the way your notes spell them.', 'field-hint'));
    const pairs = make('div', null, 'dictation-pairs');
    ids.pairs = make('ul', null, 'dictation-list');
    ids.pairs.setAttribute('aria-label', 'When I say, write');
    ids.say = make('input');
    ids.say.id = 'dictation-say';
    ids.say.maxLength = 60;
    ids.say.placeholder = 'pie thon';
    ids.write = make('input');
    ids.write.id = 'dictation-write';
    ids.write.maxLength = 120;
    ids.write.placeholder = 'Python';
    const addPair = make('button', 'Add word fix', 'button small');
    addPair.type = 'button';
    addPair.id = 'dictation-add-pair';
    addPair.addEventListener('click', async () => {
      const current = window.dictation.settings.replacements;
      const next = current.concat([{ say: ids.say.value, write: ids.write.value }]);
      if (await save({ replacements: next })) { ids.say.value = ''; ids.write.value = ''; ids.say.focus(); }
    });
    pairs.append(field('When I say', ids.say), field('Write', ids.write), addPair);
    root.append(pairs, ids.pairs);

    ids.removals = make('ul', null, 'dictation-list');
    ids.removals.setAttribute('aria-label', 'Words never to write');
    ids.never = make('input');
    ids.never.id = 'dictation-never';
    ids.never.maxLength = 40;
    ids.never.placeholder = 'um';
    const addNever = make('button', 'Never write this', 'button small');
    addNever.type = 'button';
    addNever.id = 'dictation-add-never';
    addNever.addEventListener('click', async () => {
      const next = window.dictation.settings.removals.concat([ids.never.value]);
      if (await save({ removals: next })) { ids.never.value = ''; ids.never.focus(); }
    });
    const fillers = make('button', 'Add common fillers', 'text-button');
    fillers.type = 'button';
    fillers.id = 'dictation-add-fillers';
    fillers.addEventListener('click', () => {
      const have = window.dictation.settings.removals.map(word => word.toLowerCase());
      const next = window.dictation.settings.removals.concat(window.dictation.starters.filter(word => !have.includes(word)));
      save({ removals: next });
    });
    const never = make('div', null, 'dictation-pairs');
    never.append(field('Never write these words', ids.never), addNever, fillers);
    root.append(never, ids.removals);

    // History.
    root.append(make('h3', 'Your last dictations'));
    ids.historyNote = make('p', 'Only the words are kept, never the sound. The newest twenty are listed.', 'field-hint');
    ids.history = make('ul', null, 'dictation-history');
    ids.history.id = 'dictation-history';
    ids.history.setAttribute('aria-label', 'Last dictations');
    ids.clear = make('button', 'Delete all', 'button small');
    ids.clear.type = 'button';
    ids.clear.id = 'dictation-clear';
    ids.clear.addEventListener('click', onClear);
    ids.sure = make('div', null, 'dictation-sure');
    ids.sure.hidden = true;
    const yes = make('button', 'Yes, delete them all', 'button small');
    yes.type = 'button';
    yes.id = 'dictation-clear-yes';
    yes.addEventListener('click', async () => {
      try { const reply = await api('/api/dictation/history', { method: 'DELETE' }); window.dictation.history = reply.history; say('All dictations were deleted.'); } catch (error) { say(error.message, true); }
      confirming = false;
      showHistory();
      ids.clear.focus();
    });
    const no = make('button', 'Keep them', 'text-button');
    no.type = 'button';
    no.addEventListener('click', () => { confirming = false; showHistory(); ids.clear.focus(); });
    ids.sure.append(make('span', 'Delete every saved dictation? This cannot be undone.'), yes, no);
    root.append(ids.historyNote, ids.history, ids.clear, ids.sure);
    built = true;
  }

  function onClear() { confirming = true; showHistory(); document.getElementById('dictation-clear-yes').focus(); }

  // Waits for the next key and offers it as the dictation key.
  function capture() {
    const dictation = window.dictation;
    dictation.capturing = true;
    ids.key.textContent = 'Press the key you want… (Esc cancels)';
    const done = () => { dictation.capturing = false; window.dictationSettings.render(); };
    const onKey = async event => {
      event.preventDefault();
      event.stopPropagation();
      document.removeEventListener('keydown', onKey, true);
      if (event.code === 'Escape') { done(); return; }
      if (!window.DictationKey.usableKey(event.code)) {
        say('That key is used for typing or moving around. Choose Ctrl, Alt, Shift, Caps Lock or a function key such as F9.', true);
        done();
        return;
      }
      dictation.capturing = false;
      await save({ key: event.code });
      done();
    };
    document.addEventListener('keydown', onKey, true);
  }

  function chip(text, remove) {
    const item = make('li', null, 'dictation-chip');
    const button = make('button', 'Remove', 'text-button');
    button.type = 'button';
    button.setAttribute('aria-label', `Remove ${text}`);
    button.addEventListener('click', remove);
    item.append(make('span', text), button);
    return item;
  }

  function showHistory() {
    if (!built) return;
    const entries = window.dictation.history || [];
    ids.history.replaceChildren();
    if (!entries.length) ids.history.append(make('li', 'Nothing here yet. Your last twenty dictations will appear here as text.', 'muted'));
    for (const entry of entries) {
      const item = make('li', null, 'dictation-entry');
      const words = make('p', entry.text);
      const when = make('small', `${new Date(entry.at * 1000).toLocaleString()}`, 'muted');
      const copy = make('button', 'Copy', 'text-button');
      copy.type = 'button';
      copy.setAttribute('aria-label', 'Copy this dictation');
      copy.addEventListener('click', async () => {
        try { await navigator.clipboard.writeText(entry.text); copy.textContent = 'Copied'; } catch { copy.textContent = 'Select and copy by hand'; }
        setTimeout(() => { copy.textContent = 'Copy'; }, 2000);
      });
      const body = make('div');
      body.append(words, when);
      item.append(body, copy);
      ids.history.append(item);
    }
    ids.clear.hidden = !entries.length || confirming;
    ids.sure.hidden = !confirming;
  }

  function render() {
    const dictation = window.dictation;
    if (!dictation.settings || !mount()) return;
    if (!built || !mount().contains(ids.who)) build();
    const settings = dictation.settings;
    ids.who.textContent = dictation.whoLine();
    ids.key.textContent = `${window.DictationKey.keyName(settings.key)} (press to change)`;
    ids.mode.value = settings.mode;
    ids.sounds.checked = settings.sounds;
    ids.language.value = LANGUAGES.some(([value]) => value === settings.language) ? settings.language : '';
    ids.pairs.replaceChildren(...settings.replacements.map((pair, index) => chip(`When I say “${pair.say}”, write “${pair.write}”`, () => save({ replacements: settings.replacements.filter((_, at) => at !== index) }))));
    ids.removals.replaceChildren(...settings.removals.map((word, index) => chip(`Never write “${word}”`, () => save({ removals: settings.removals.filter((_, at) => at !== index) }))));
    showHistory();
  }

  window.dictationSettings = { render, showHistory };
})();

'use strict';

(() => {
  const histories = new Map();
  let profiles = [];
  let savedGroup = [];
  let draftGroup = [];
  let sending = false;
  let saving = false;
  let turnCount = 0;

  const get = id => document.getElementById(id);
  const same = (left, right) => left.length === right.length && left.every((id, i) => id === right[i]);
  const profileFor = id => profiles.find(profile => profileId(profile) === id);
  const nameOf = profile => profile.provider === 'openai-compatible' ? profile.name || profile.model : profile.model;
  const askMode = () => get('tutor-form').querySelector('input[name="tutor-ask"]:checked').value;
  const savedSources = () => app.state?.sources || [];
  const usingNotes = () => get('tutor-use-notes').checked && savedSources().length > 0;

  const context = createContextMeter({
    mount: 'tutor-context',
    fewer: 'Choose fewer notes: turn off Use my notes, or remove a source in My notes.',
    collect: () => usingNotes()
      ? { body: { task: 'tutor', text: get('tutor-message').value, source_ids: savedSources().map(source => source.id) } }
      : { idle: 'Your notes are not sent with this message.' },
  });

  function controls() {
    const locked = sending || saving;
    get('tutor-model-options').disabled = locked;
    get('tutor-model-save').disabled = locked || !draftGroup.length || same(draftGroup, savedGroup);
    get('tutor-model-count').textContent = draftGroup.length + ' of 4 selected';
    const everyModel = askMode() === 'all';
    get('tutor-send').disabled = locked || (everyModel && !savedGroup.length) || !get('tutor-message').value.trim();
    get('tutor-new').disabled = sending || !turnCount;
    const names = savedGroup.map(profileFor).filter(Boolean).map(nameOf);
    get('tutor-send-hint').textContent = !everyModel ? 'Model: Chosen for you.' : names.length ? 'Send to ' + names.join(', ') : 'Choose at least one model in Models.';
    get('tutor-options-summary').textContent = `${everyModel ? 'every selected model' : 'best model'}, ${usingNotes() ? 'using your notes' : 'not using your notes'}`;
    get('tutor-use-notes').disabled = !savedSources().length;
    get('tutor-notes-hint').textContent = !savedSources().length
      ? 'Add a source in My notes to let the tutor use it.'
      : get('tutor-use-notes').checked ? 'Your saved notes go to the model that answers.' : 'Turn on to let the tutor answer from your saved notes. They go to the model that answers.';
    get('tutor-form').setAttribute('aria-busy', String(sending));
    get('tutor-send').textContent = sending ? 'Waiting for replies…' : 'Send message';
    for (const box of get('tutor-model-options').querySelectorAll('input'))
      box.disabled = !box.checked && draftGroup.length >= 4;
  }

  function renderModels() {
    const options = get('tutor-model-options');
    const recipients = get('tutor-recipients');
    options.replaceChildren();
    recipients.replaceChildren();
    for (const profile of profiles) {
      const id = profileId(profile);
      const row = element('label', null, 'tutor-model-option');
      const input = document.createElement('input');
      input.type = 'checkbox';
      input.value = id;
      input.checked = draftGroup.includes(id);
      const info = element('span', null, 'tutor-model-info');
      info.append(element('strong', nameOf(profile)), element('small', providerLabel(profile) + ' · ' + profile.model));
      row.append(input, info, element('span', hasKey(profile) ? 'Ready' : 'Needs a key', 'tutor-readiness'));
      options.append(row);
    }
    for (const id of savedGroup) {
      const profile = profileFor(id);
      if (!profile) continue;
      const item = element('li');
      item.append(element('strong', nameOf(profile)), element('small', hasKey(profile) ? 'Ready' : 'Needs a key'));
      recipients.append(item);
    }
    if (!savedGroup.length) recipients.append(element('li', 'Choose models in Models.'));
    controls();
  }

  window.renderTutorState = state => {
    const dirty = !same(savedGroup, draftGroup);
    profiles = state.profiles || [];
    const incoming = (state.chat_profiles || []).filter(id => profileFor(id));
    if (!dirty || !same(incoming, savedGroup)) draftGroup = [...incoming];
    else draftGroup = draftGroup.filter(id => profileFor(id));
    savedGroup = [...incoming];
    renderModels();
  };

  get('tutor-model-options').addEventListener('change', event => {
    const input = event.target;
    if (!(input instanceof HTMLInputElement)) return;
    draftGroup = input.checked ? [...draftGroup, input.value] : draftGroup.filter(id => id !== input.value);
    get('tutor-model-status').textContent = '';
    controls();
  });

  get('tutor-model-form').addEventListener('submit', async event => {
    event.preventDefault();
    if (saving || sending || !draftGroup.length || draftGroup.length > 4) return;
    saving = true;
    controls();
    try {
      const result = await api('/api/chat-profiles', {method: 'POST', body: JSON.stringify({profiles: draftGroup})});
      renderState(result);
      get('tutor-model-status').textContent = 'Tutor models saved.';
    } catch (error) {
      get('tutor-model-status').textContent = error.message;
    } finally {
      saving = false;
      controls();
    }
  });

  get('tutor-edit-models').addEventListener('click', async () => {
    await navigate('settings');
    get('tutor-models-heading').focus({preventScroll: true});
    get('tutor-model-form').scrollIntoView({block: 'center', behavior: 'instant'});
  });

  function replyCard(reply, everyModel, notes) {
    const card = element('article', null, 'tutor-reply');
    const profile = profileFor(reply.profile);
    const name = everyModel ? reply.name || (profile && nameOf(profile)) || reply.model || reply.profile : 'Your tutor';
    card.append(element('h3', name));
    if (everyModel && reply.model && reply.model !== name) card.append(element('small', reply.model));
    const chip = routeChip(reply.route);
    if (chip) card.append(chip);
    card.append(element('p', reply.error || reply.content, reply.error ? 'tutor-reply-error' : 'tutor-reply-text'));
    if (!reply.error) {
      const grounded = typeof reply.grounded === 'boolean' ? reply.grounded : notes;
      const mark = element('small', grounded ? 'Using your notes' : 'Not using your notes', 'tutor-notes-mark');
      mark.dataset.grounded = String(grounded);
      card.append(mark);
    }
    return card;
  }

  get('tutor-form').addEventListener('submit', async event => {
    event.preventDefault();
    const everyModel = askMode() === 'all';
    if (sending || saving || (everyModel && !savedGroup.length)) return;
    const editor = get('tutor-message');
    const messageText = editor.value.trim();
    const status = get('tutor-status');
    if (!messageText) return;
    if (new TextEncoder().encode(messageText).length > 2400) {
      status.textContent = 'Please shorten this message to 2,400 UTF-8 bytes.';
      editor.focus();
      return;
    }
    const mode = get('tutor-form').querySelector('input[name="tutor-mode"]:checked').value;
    const group = [...savedGroup];
    const shared = histories.get('best') || [];
    // One shared conversation when the best model answers; one per model when every model does.
    const history = everyModel
      ? Object.fromEntries(group.map(id => [id, histories.get(id) || []]))
      : { best: shared, ...Object.fromEntries(group.map(id => [id, shared])) };
    const notes = usingNotes();
    sending = true;
    turnCount++;
    editor.value = '';
    get('tutor-empty').hidden = true;
    const turn = element('section', null, 'tutor-turn');
    const question = element('div', null, 'tutor-question');
    question.append(element('h2', mode === 'quiz' ? 'You · Quiz me' : 'You'), element('p', messageText));
    const replies = element('div', null, 'tutor-replies');
    turn.append(question, replies);
    get('tutor-thread').append(turn);
    status.textContent = everyModel ? 'Waiting for your selected tutors.' : 'Waiting for your tutor.';
    controls();
    try {
      const request = {message: messageText, mode, ask: everyModel ? 'all' : 'best', history};
      if (everyModel) request.profiles = group;
      if (notes) request.source_ids = savedSources().map(source => source.id);
      const result = await api('/api/chat', {method: 'POST', body: JSON.stringify(request)});
      let received = 0;
      for (const reply of result.replies) {
        replies.append(replyCard(reply, everyModel, notes));
        if (!reply.error && reply.content) {
          const key = everyModel ? reply.profile : 'best';
          const past = histories.get(key) || [];
          histories.set(key, [...past, {role: 'user', content: messageText}, {role: 'assistant', content: reply.content}].slice(-12));
          received++;
        }
      }
      status.textContent = everyModel ? received + ' of ' + group.length + ' tutors replied.' : received ? 'Your tutor replied.' : 'Your tutor could not reply.';
      window.afterModelCall?.(result.replies.map(reply => reply.route));
    } catch (error) {
      if (error.status === 503 && window.renderUnavailable) {
        const panel = element('div', null, 'notice error unavailable');
        replies.append(panel);
        window.renderUnavailable(panel, error, () => { editor.value = messageText; get('tutor-form').requestSubmit(); });
      } else replies.append(element('p', error.message, 'tutor-reply-error'));
      status.textContent = 'Message could not be completed.';
      if (!editor.value) editor.value = messageText;
      // Another tab may have changed the recipient group.
      try { renderState(await api('/api/state')); } catch { /* Keep the visible error and draft. */ }
    } finally {
      sending = false;
      controls();
    }
  });

  // Wide screens show the options; a phone keeps Send on the first screen and folds them away.
  get('tutor-options').open = matchMedia('(min-width: 680px)').matches;
  get('tutor-message').addEventListener('input', () => { controls(); context.update(400); });
  get('tutor-use-notes').addEventListener('change', () => { controls(); context.update(0); });
  const earlierSourcesChanged = window.sourcesChanged;
  window.sourcesChanged = () => { earlierSourcesChanged?.(); controls(); context.update(0); };
  get('tutor-message').addEventListener('keydown', event => {
    if ((event.ctrlKey || event.metaKey) && event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      get('tutor-form').requestSubmit();
    }
  });
  get('tutor-form').addEventListener('change', event => {
    if (event.target.name === 'tutor-mode') {
      get('tutor-message').placeholder = event.target.value === 'quiz' ? 'What should your tutors quiz you on?' : 'What concept would you like to understand?';
    }
    if (event.target.name === 'tutor-ask') controls();
  });
  get('tutor-new').addEventListener('click', () => {
    if (sending) return;
    histories.clear();
    turnCount = 0;
    get('tutor-thread').replaceChildren();
    get('tutor-empty').hidden = false;
    get('tutor-message').value = '';
    get('tutor-status').textContent = 'New conversation started.';
    controls();
    get('tutor-message').focus();
  });
  if (app.state) window.renderTutorState(app.state);
  else controls();
})();

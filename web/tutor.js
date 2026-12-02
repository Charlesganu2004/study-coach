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

  function controls() {
    const locked = sending || saving;
    get('tutor-model-options').disabled = locked;
    get('tutor-model-save').disabled = locked || !draftGroup.length || same(draftGroup, savedGroup);
    get('tutor-model-count').textContent = draftGroup.length + ' of 4 selected';
    get('tutor-send').disabled = locked || !savedGroup.length || !get('tutor-message').value.trim();
    get('tutor-new').disabled = sending || !turnCount;
    const names = savedGroup.map(profileFor).filter(Boolean).map(nameOf);
    get('tutor-send-hint').textContent = names.length ? 'Send to ' + names.join(', ') : 'Choose at least one model in Connections.';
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
      row.append(input, info, element('span', hasKey(profile) ? 'Ready' : 'Key needed', 'tutor-readiness'));
      options.append(row);
    }
    for (const id of savedGroup) {
      const profile = profileFor(id);
      if (!profile) continue;
      const item = element('li');
      item.append(element('strong', nameOf(profile)), element('small', hasKey(profile) ? 'Ready' : 'Key needed'));
      recipients.append(item);
    }
    if (!savedGroup.length) recipients.append(element('li', 'Choose models in Connections.'));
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

  function replyCard(reply) {
    const card = element('article', null, 'tutor-reply');
    const profile = profileFor(reply.profile);
    const name = reply.name || (profile && nameOf(profile)) || reply.model || reply.profile;
    const heading = element('h3', name);
    card.append(heading);
    if (reply.model && reply.model !== name) card.append(element('small', reply.model));
    card.append(element('p', reply.error || reply.content, reply.error ? 'tutor-reply-error' : 'tutor-reply-text'));
    return card;
  }

  get('tutor-form').addEventListener('submit', async event => {
    event.preventDefault();
    if (sending || saving || !savedGroup.length) return;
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
    const history = Object.fromEntries(group.map(id => [id, histories.get(id) || []]));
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
    status.textContent = 'Waiting for your selected tutors.';
    controls();
    try {
      const result = await api('/api/chat', {method: 'POST', body: JSON.stringify({message: messageText, mode, profiles: group, history})});
      let received = 0;
      for (const reply of result.replies) {
        replies.append(replyCard(reply));
        if (!reply.error && reply.content) {
          const past = histories.get(reply.profile) || [];
          histories.set(reply.profile, [...past, {role: 'user', content: messageText}, {role: 'assistant', content: reply.content}].slice(-12));
          received++;
        }
      }
      status.textContent = received + ' of ' + group.length + ' tutors replied.';
    } catch (error) {
      replies.append(element('p', error.message, 'tutor-reply-error'));
      status.textContent = 'Message could not be completed.';
      if (!editor.value) editor.value = messageText;
      // Another tab may have changed the recipient group.
      try { renderState(await api('/api/state')); } catch { /* Keep the visible error and draft. */ }
    } finally {
      sending = false;
      controls();
    }
  });

  get('tutor-message').addEventListener('input', controls);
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

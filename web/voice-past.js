'use strict';

// Past conversations: everything said in the voice room is saved on this computer, so this list
// lets the learner read it again and delete any of it for good. Words are shown as text only.
(() => {
  const $ = id => document.getElementById(id);
  const ENGINES = { 'gemini-live': 'Live voice', relay: 'Relay' };
  const KINDS = { voice: 'Voice conversation', tutor: 'Tutor chat' };
  let loaded = false;

  const api = (path, body, method) => window.voiceRoom.ui.api(path, body, method);

  function when(seconds) {
    const date = new Date(seconds * 1000);
    return Number.isNaN(date.getTime()) ? '' : date.toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
  }

  function label(entry) {
    const kind = KINDS[entry.kind] || 'Conversation';
    const engine = ENGINES[entry.engine];
    return engine ? `${kind}, ${engine}` : kind;
  }

  function button(text, handler, extra = '') {
    const control = document.createElement('button');
    control.type = 'button';
    control.className = `text-button ${extra}`.trim();
    control.textContent = text;
    control.addEventListener('click', handler);
    return control;
  }

  function row(entry) {
    const item = document.createElement('div');
    item.className = 'past-row';
    item.dataset.id = entry.id;
    const text = document.createElement('p');
    const title = document.createElement('strong');
    title.textContent = `${label(entry)}, ${when(entry.updated)}`;
    const detail = document.createElement('span');
    detail.className = 'muted';
    detail.textContent = entry.preview ? `${entry.turns} turns. You said: “${entry.preview}”` : `${entry.turns} turns.`;
    text.append(title, document.createElement('br'), detail);
    const actions = document.createElement('div');
    actions.className = 'past-actions';
    const ask = () => {
      actions.replaceChildren(
        Object.assign(document.createElement('span'), { className: 'past-ask', textContent: 'Delete this conversation for good?' }),
        button('Delete for good', () => remove(entry.id), 'danger'),
        button('Keep it', () => { actions.replaceChildren(read, erase); }),
      );
    };
    const read = button('Read', () => show(entry.id));
    const erase = button('Delete', ask);
    actions.append(read, erase);
    item.append(text, actions);
    return item;
  }

  function note(text) {
    const none = document.createElement('p');
    none.className = 'muted';
    none.textContent = text;
    return none;
  }

  function draw(conversations) {
    const list = $('past-list');
    list.replaceChildren();
    $('past-summary').textContent = conversations.length ? String(conversations.length) : 'none';
    if (!conversations.length) { list.append(note('Nothing is saved yet. What you say in this room is saved here when you talk.')); return; }
    for (const entry of conversations) list.append(row(entry));
  }

  async function refresh() {
    try {
      const result = await api('/api/conversations');
      loaded = true;
      draw(result.conversations);
    } catch (error) {
      $('past-list').replaceChildren(note(`The saved conversations could not be listed. ${error.message}`));
    }
  }

  async function show(id) {
    const view = $('past-view');
    view.hidden = false;
    view.replaceChildren();
    try {
      const { conversation } = await api(`/api/conversations/${encodeURIComponent(id)}`);
      const heading = document.createElement('h3');
      heading.textContent = `${label(conversation)}, ${when(conversation.updated)}`;
      view.append(heading);
      const turns = Array.isArray(conversation.turns) ? conversation.turns : null;
      if (!turns) { view.append(note('This conversation can be deleted here, but only the page it came from can show it.')); return; }
      for (const turn of turns) {
        const line = document.createElement('p');
        line.className = `line ${turn.role === 'user' ? 'user' : 'tutor'}`;
        const who = document.createElement('span');
        who.className = 'who';
        who.textContent = turn.role === 'user' ? 'You' : 'Tutor';
        const said = document.createElement('span');
        said.className = 'said';
        said.textContent = turn.text;
        line.append(who, said);
        view.append(line);
      }
    } catch (error) {
      view.replaceChildren(note(error.message));
    }
  }

  async function remove(id) {
    try {
      const result = await api(`/api/conversations/${encodeURIComponent(id)}`, undefined, 'DELETE');
      $('past-view').hidden = true;
      $('past-view').replaceChildren();
      draw(result.conversations);
      $('past-status').textContent = 'Deleted. It is gone from this computer.';
    } catch (error) {
      $('past-status').textContent = `That could not be deleted. ${error.message}`;
      refresh();
    }
  }

  window.voiceRoom.past = { refresh };
  document.addEventListener('DOMContentLoaded', () => {
    $('past').addEventListener('toggle', () => { if ($('past').open && !loaded) refresh(); });
  });
})();

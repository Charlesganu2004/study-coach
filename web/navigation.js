'use strict';

(() => {
  const dialog = $('workspace-navigator');
  const opener = $('open-navigator');
  const search = $('navigator-search');
  const list = $('navigator-options');
  const destinations = [
    ['study', 'Ask a question about your sources', 'home guide tour start study'],
    ['tutor', 'Chat about a concept and get quizzed', 'tutor chat ai conversation hints multiple models'],
    ['notes', 'Import files and manage saved sources', 'upload pdf screenshot slides excel video documents'],
    ['quiz', 'Take a test or revisit missed questions', 'exam quiz review practice'],
    ['materials', 'Make flashcards, diagrams and study notes', 'memory acronym song export word pdf'],
    ['history', 'Reopen answers from earlier sessions', 'recent previous saved answers'],
    ['settings', 'Choose or connect a model', 'api key provider model settings'],
  ];
  let selected = -1;

  function highlight(index) {
    const rows = Array.from(list.children);
    selected = rows.length ? (index + rows.length) % rows.length : -1;
    rows.forEach((row, position) => row.setAttribute('aria-selected', String(position === selected)));
    if (selected < 0) {
      search.removeAttribute('aria-activedescendant');
    } else {
      search.setAttribute('aria-activedescendant', rows[selected].id);
      if (dialog.open) rows[selected].scrollIntoView({block:'nearest'});
    }
  }

  function renderResults() {
    const words = search.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
    list.replaceChildren();
    for (const [page, description, terms] of destinations) {
      const text = [labels[page], description, terms].join(' ').toLowerCase();
      if (!words.every(word => text.includes(word))) continue;
      const row = document.createElement('li');
      row.id = 'navigator-option-' + page;
      row.dataset.destination = page;
      row.setAttribute('role', 'option');
      const icon = document.querySelector('.nav-item[data-page="' + page + '"] svg');
      if (icon) row.append(icon.cloneNode(true));
      const copy = document.createElement('span');
      copy.append(element('strong', labels[page]), element('small', description));
      row.append(copy);
      list.append(row);
    }
    $('navigator-empty').hidden = list.childElementCount > 0;
    highlight(0);
  }

  function openFinder() {
    if (dialog.open || app.closing || app.closed || !$('shutdown-screen').hidden) return;
    search.value = '';
    renderResults();
    dialog.showModal();
    search.focus();
  }

  function goTo(row) {
    if (!row) return;
    dialog.close();
    navigate(row.dataset.destination);
  }

  const appleKeyboard = /Mac|iPhone|iPad/.test(navigator.platform);
  $('navigator-shortcut').textContent = appleKeyboard ? '⌘ K' : 'Ctrl K';
  opener.setAttribute('aria-keyshortcuts', appleKeyboard ? 'Meta+K' : 'Control+K');
  opener.addEventListener('click', openFinder);
  $('close-navigator').addEventListener('click', () => dialog.close());
  search.addEventListener('input', renderResults);
  list.addEventListener('click', event => goTo(event.target.closest('[data-destination]')));
  search.addEventListener('keydown', event => {
    if (event.isComposing) return;
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      highlight(selected + (event.key === 'ArrowDown' ? 1 : -1));
    } else if (event.key === 'Enter') {
      event.preventDefault();
      goTo(list.children[selected]);
    }
  });
  document.addEventListener('keydown', event => {
    if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'k') return;
    if (app.closing || app.closed || !$('shutdown-screen').hidden) return;
    event.preventDefault();
    if (event.repeat) return;
    if (dialog.open) dialog.close();
    else openFinder();
  });
})();

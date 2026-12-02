'use strict';

// Display preferences run synchronously from <head>, so the theme and the motion
// level are on the page before its first paint. Everything else waits for the
// deferred scripts and the markup.
const studyDisplay = (() => {
  const themes = ['system', 'light', 'dark'];
  const motions = ['full', 'reduced', 'off'];
  const sizes = ['small', 'default', 'large'];
  const root = document.documentElement;
  const systemReduced = matchMedia('(prefers-reduced-motion: reduce)');
  const systemLight = matchMedia('(prefers-color-scheme: light)');
  const read = key => { try { return localStorage.getItem(key); } catch { return null; } };
  const write = (key, value) => { try { localStorage.setItem(key, value); } catch { /* The choice still applies to this visit. */ } };
  const forget = key => { try { localStorage.removeItem(key); } catch { /* Nothing to remove. */ } };
  let theme = themes.includes(read('study-coach-theme')) ? read('study-coach-theme') : 'system';
  let motionChoice = motions.includes(read('study-coach-motion')) ? read('study-coach-motion') : null;
  let size = sizes.includes(read('study-coach-text-size')) ? read('study-coach-text-size') : 'default';
  if (!motionChoice && read('study-coach-reduced-motion') === 'true') {
    motionChoice = 'off';
    write('study-coach-motion', 'off');
  }
  forget('study-coach-reduced-motion');

  const motion = () => (systemReduced.matches && motionChoice !== 'off' ? 'reduced' : motionChoice || 'full');
  const resolvedTheme = () => (theme === 'system' ? (systemLight.matches ? 'light' : 'dark') : theme);

  function apply() {
    if (theme === 'system') root.removeAttribute('data-theme');
    else root.setAttribute('data-theme', theme);
    root.setAttribute('data-motion', motion());
    if (size === 'default') root.removeAttribute('data-text-size');
    else root.setAttribute('data-text-size', size);
    document.body?.classList.toggle('motion-off', motion() !== 'full');
    document.dispatchEvent(new CustomEvent('study-display-change', { detail: { theme, resolvedTheme: resolvedTheme(), motionChoice: motionChoice || 'full', motion: motion(), size } }));
  }

  const display = {
    get theme() { return theme; },
    get resolvedTheme() { return resolvedTheme(); },
    get motionChoice() { return motionChoice || 'full'; },
    get motion() { return motion(); },
    get deviceReduced() { return systemReduced.matches; },
    get size() { return size; },
    setSize(value) {
      if (!sizes.includes(value)) return;
      size = value;
      write('study-coach-text-size', value);
      apply();
    },
    setTheme(value) {
      if (!themes.includes(value)) return;
      theme = value;
      write('study-coach-theme', value);
      apply();
    },
    setMotion(value) {
      if (!motions.includes(value)) return;
      motionChoice = value;
      write('study-coach-motion', value);
      apply();
    },
    canvas: null,
  };
  systemReduced.addEventListener('change', apply);
  systemLight.addEventListener('change', apply);
  apply();
  window.studyDisplay = display;
  return display;
})();

// The background draws a slowly turning point field at the screen's pixel
// density. It takes over the #depth-field canvas from the older one-shot
// drawing in app.js, which keeps painting onto a canvas that is no longer shown.
function startDepthField(display) {
  const stale = document.getElementById('depth-field');
  if (!stale) return;
  const canvas = stale.cloneNode(false);
  stale.replaceWith(canvas);
  const context = canvas.getContext('2d');
  if (!context) return;
  const points = Array.from({ length: 95 }, (_, index) => {
    const seed = (index * 137.508) * Math.PI / 180;
    return { x: Math.cos(seed) * (200 + index * 7), y: Math.sin(seed * 1.71) * 600, z: Math.sin(seed) * 650 };
  });
  const densityCap = 2;
  const slowMs = 20;
  const fastMs = 12;
  let width = innerWidth;
  let height = innerHeight;
  let density = 1;
  let ceilingValue = 1;
  let color = '146,228,212';
  let angle = 0.35;
  let frameCount = 0;
  let slowFrames = 0;
  let fastFrames = 0;
  let lastChange = 0;
  let handle = 0;
  let running = false;
  let last = 0;

  const ceiling = () => Math.min(devicePixelRatio || 1, densityCap, Math.sqrt(40_000_000 / (width * height)), 16384 / Math.max(width, height));

  function resize() {
    width = innerWidth;
    height = innerHeight;
    ceilingValue = ceiling();
    density = Math.min(density, ceilingValue);
    allocate();
  }
  function allocate() {
    canvas.width = Math.round(width * density);
    canvas.height = Math.round(height * density);
    context.setTransform(canvas.width / width, 0, 0, canvas.height / height, 0, 0);
    draw();
  }
  function draw() {
    context.clearRect(0, 0, width, height);
    const cosine = Math.cos(angle);
    const sine = Math.sin(angle);
    const projected = points.map(point => {
      const x = point.x * cosine - point.z * sine;
      const z = point.x * sine + point.z * cosine;
      const depth = 1 / (1 + (z + 700) / 1500);
      return { x: width * 0.5 + x * depth * width / 1200, y: height * 0.5 + point.y * depth * height / 1100, depth };
    });
    for (let index = 0; index < projected.length; index++) {
      const point = projected[index];
      context.beginPath();
      context.fillStyle = `rgba(${color},${Math.min(0.4, point.depth * 0.2)})`;
      context.arc(point.x, point.y, Math.max(0.6, point.depth * 1.4), 0, Math.PI * 2);
      context.fill();
      for (let next = index + 1; next < Math.min(index + 6, projected.length); next++) {
        const neighbor = projected[next];
        const distance = Math.hypot(point.x - neighbor.x, point.y - neighbor.y);
        if (distance > 145) continue;
        context.beginPath();
        context.strokeStyle = `rgba(${color},${(1 - distance / 145) * 0.12})`;
        context.lineWidth = 0.7;
        context.moveTo(point.x, point.y);
        context.lineTo(neighbor.x, neighbor.y);
        context.stroke();
      }
    }
  }
  // Lowers the internal resolution after 30 slow frames and raises it again after
  // 120 fast ones, in steps of 0.25 and never more than once a second.
  function recordFrameCost(ms, now = performance.now()) {
    slowFrames = ms > slowMs ? slowFrames + 1 : 0;
    fastFrames = ms < fastMs ? fastFrames + 1 : 0;
    if (now - lastChange < 1000) return;
    if (slowFrames >= 30 && density > 0.5) {
      density = Math.max(0.5, density - 0.25);
    } else if (fastFrames >= 120 && density < ceilingValue) {
      density = Math.min(ceilingValue, density + 0.25);
    } else {
      return;
    }
    slowFrames = 0;
    fastFrames = 0;
    lastChange = now;
    allocate();
  }
  function frame(now) {
    handle = requestAnimationFrame(frame);
    angle += Math.min(now - last, 100) * 0.00002;
    last = now;
    const started = performance.now();
    draw();
    frameCount++;
    recordFrameCost(performance.now() - started, now);
  }
  function sync() {
    const shouldRun = display.motion === 'full' && !document.hidden;
    if (shouldRun && !running) {
      running = true;
      last = performance.now();
      handle = requestAnimationFrame(frame);
    } else if (!shouldRun && running) {
      running = false;
      cancelAnimationFrame(handle);
    }
    if (!shouldRun) draw();
  }
  function readColor() {
    color = getComputedStyle(document.documentElement).getPropertyValue('--canvas-rgb').trim() || color;
    draw();
  }
  function watchDensity() {
    const query = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
    query.addEventListener('change', () => { resize(); watchDensity(); }, { once: true });
  }

  let pending = 0;
  window.addEventListener('resize', () => { clearTimeout(pending); pending = setTimeout(resize, 100); }, { passive: true });
  document.addEventListener('visibilitychange', sync);
  document.addEventListener('study-display-change', () => { readColor(); sync(); });
  watchDensity();
  color = getComputedStyle(document.documentElement).getPropertyValue('--canvas-rgb').trim() || color;
  ceilingValue = ceiling();
  density = ceilingValue;
  allocate();
  sync();
  display.canvas = {
    element: canvas,
    density: () => density,
    ceiling: () => ceilingValue,
    running: () => running,
    frames: () => frameCount,
    recordFrameCost,
  };
}

// Theme and motion controls in the top bar.
function wireDisplayControls(display) {
  const theme = document.getElementById('theme-select');
  const motion = document.getElementById('motion-select');
  const size = document.getElementById('size-select');
  const note = document.getElementById('motion-note');
  // The control always shows the level the page runs at. When the device asks for
  // reduced motion, Full cannot apply, so it is disabled and the page says why.
  const show = () => {
    theme.value = display.theme;
    motion.querySelector('option[value="full"]').disabled = display.deviceReduced;
    motion.value = display.motion;
    size.value = display.size;
    note.hidden = !display.deviceReduced;
  };
  theme.addEventListener('change', () => display.setTheme(theme.value));
  motion.addEventListener('change', () => display.setMotion(motion.value));
  size.addEventListener('change', () => display.setSize(size.value));
  document.addEventListener('study-display-change', show);
  // The older drawing code in app.js switches this class by its own rules; the
  // class has to follow the chosen motion level instead.
  new MutationObserver(() => {
    const wanted = display.motion !== 'full';
    if (document.body.classList.contains('motion-off') !== wanted) document.body.classList.toggle('motion-off', wanted);
  }).observe(document.body, { attributes: true, attributeFilter: ['class'] });
  document.body.classList.toggle('motion-off', display.motion !== 'full');
  show();
}

// On phones the tools and the less used pages sit in a menu that opens above the tab bar. Closing
// the app is in that menu, away from the buttons a thumb uses on the page.
function wirePhoneMenu() {
  const toggle = document.getElementById('menu-toggle');
  const more = document.getElementById('nav-more');
  const menu = document.getElementById('topbar-menu');
  let opener = toggle;
  const setOpen = (open, restoreFocus = true) => {
    document.body.classList.toggle('menu-open', open);
    for (const button of [toggle, more]) button.setAttribute('aria-expanded', String(open));
    if (open) menu.querySelector('a, select, button')?.focus();
    else if (restoreFocus && opener.offsetParent) opener.focus();
  };
  const isOpen = () => document.body.classList.contains('menu-open');
  for (const button of [toggle, more]) button.addEventListener('click', () => { opener = button; setOpen(!isOpen()); });
  menu.addEventListener('click', event => { if (event.target.closest('.menu-page')) setOpen(false, false); });
  document.addEventListener('click', event => {
    if (isOpen() && !menu.contains(event.target) && !toggle.contains(event.target) && !more.contains(event.target)) setOpen(false, false);
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && isOpen() && !document.querySelector('dialog[open]')) { event.preventDefault(); setOpen(false); }
  });
  matchMedia('(min-width: 680px)').addEventListener('change', event => { if (event.matches) setOpen(false, false); });
  window.closeMenu = () => { if (isOpen()) setOpen(false, false); };
}

document.addEventListener('DOMContentLoaded', () => {
  wireDisplayControls(studyDisplay);
  startDepthField(studyDisplay);
  wirePhoneMenu();

  const dialog = $('workspace-navigator');
  const opener = $('open-navigator');
  const search = $('navigator-search');
  const list = $('navigator-options');
  // Pages, sections of a page, and controls, each with the everyday words people use for them.
  const focusControl = id => () => {
    const toggle = $('menu-toggle');
    if (toggle.offsetParent !== null && !document.body.classList.contains('menu-open')) toggle.click();
    $(id).focus();
  };
  const destinations = [
    { page: 'study', description: 'Ask a question about your notes', terms: 'home guide tour start study help ask question skip' },
    { page: 'tutor', description: 'Chat about a concept and get quizzed', terms: 'tutor chat ai conversation hints multiple models talk' },
    { page: 'voice', description: 'Talk to your tutor and hear it answer', terms: 'voice speak talk speech microphone mic listen hands-free dictate say aloud' },
    { page: 'notes', description: 'Add notes or import a file', terms: 'upload pdf screenshot slides excel video documents paste import add' },
    { page: 'notes', title: 'Remove notes', description: 'Delete a note, or the sample notes', terms: 'delete remove sample clear erase', target: '#note-list' },
    { page: 'quiz', description: 'Take a test or revisit missed questions', terms: 'exam quiz review practice test retry missed questions' },
    { page: 'materials', description: 'Make flashcards, diagrams and study notes', terms: 'cards flashcards memory acronym song study guide' },
    { page: 'materials', title: 'Export a study set', description: 'Save as Word or PDF, or copy for OneNote', terms: 'export download word pdf onenote print share save copy', target: '#library-heading' },
    { page: 'history', description: 'Reopen answers from earlier sessions', terms: 'recent previous saved answers past questions' },
    { page: 'settings', description: 'Choose or connect a model', terms: 'api key provider model settings connect' },
    { page: 'settings', title: 'Free allowance and limits', description: 'See what is left today and look for free models', terms: 'quota limit limits usage reset allowance meter left free refresh', target: '#refresh-heading' },
    { page: 'settings', title: 'Add a free model', description: 'Paste a key from a free provider', terms: 'key keys api groq gemini openrouter nvidia connect account', target: '#wizard-heading' },
    { page: 'settings', title: 'Keys and privacy', description: 'Where your keys are kept and what leaves this computer', terms: 'privacy private keys secret safe data delete remove', target: '#advanced-models', open: true },
    { title: 'Text size', description: 'Make everything smaller or larger', terms: 'text size font bigger larger smaller zoom read', run: focusControl('size-select') },
    { title: 'Colour theme and animation', description: 'Light or dark, and how much things move', terms: 'theme dark light colour color motion animation reduce night mode', run: focusControl('theme-select') },
  ].map(item => ({ title: item.page && !item.title ? labels[item.page] : item.title, ...item }));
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
    for (const [index, item] of destinations.entries()) {
      const text = [item.title, item.description, item.terms].join(' ').toLowerCase();
      if (!words.every(word => text.includes(word))) continue;
      const row = document.createElement('li');
      row.id = 'navigator-option-' + index;
      row.dataset.destination = String(index);
      row.setAttribute('role', 'option');
      const icon = item.page && document.querySelector('.nav-item[data-page="' + item.page + '"] svg');
      if (icon) row.append(icon.cloneNode(true));
      const copy = document.createElement('span');
      copy.append(element('strong', item.title), element('small', item.page && item.title !== labels[item.page] ? labels[item.page] + ' · ' + item.description : item.description));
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

  async function goTo(row) {
    if (!row) return;
    const item = destinations[Number(row.dataset.destination)];
    dialog.close();
    if (item.run) { item.run(); return; }
    await navigate(item.page);
    const target = item.target && document.querySelector(item.target);
    if (!target) return;
    if (item.open && target.matches('details')) target.open = true;
    target.scrollIntoView({ block: 'start', behavior: 'auto' });
    const heading = target.matches('details') ? target.querySelector('summary') : target;
    heading.tabIndex = heading.matches('summary') ? 0 : -1;
    heading.focus({ preventScroll: true });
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
});

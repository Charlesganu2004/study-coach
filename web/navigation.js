'use strict';

// Display preferences run synchronously from <head>, so the theme and the motion
// level are on the page before its first paint. Everything else waits for the
// deferred scripts and the markup.
const studyDisplay = (() => {
  const themes = ['system', 'light', 'dark'];
  const motions = ['full', 'reduced', 'off'];
  const root = document.documentElement;
  const systemReduced = matchMedia('(prefers-reduced-motion: reduce)');
  const systemLight = matchMedia('(prefers-color-scheme: light)');
  const read = key => { try { return localStorage.getItem(key); } catch { return null; } };
  const write = (key, value) => { try { localStorage.setItem(key, value); } catch { /* The choice still applies to this visit. */ } };
  const forget = key => { try { localStorage.removeItem(key); } catch { /* Nothing to remove. */ } };
  let theme = themes.includes(read('study-coach-theme')) ? read('study-coach-theme') : 'system';
  let motionChoice = motions.includes(read('study-coach-motion')) ? read('study-coach-motion') : null;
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
    document.body?.classList.toggle('motion-off', motion() !== 'full');
    document.dispatchEvent(new CustomEvent('study-display-change', { detail: { theme, resolvedTheme: resolvedTheme(), motionChoice: motionChoice || 'full', motion: motion() } }));
  }

  const display = {
    get theme() { return theme; },
    get resolvedTheme() { return resolvedTheme(); },
    get motionChoice() { return motionChoice || 'full'; },
    get motion() { return motion(); },
    get deviceReduced() { return systemReduced.matches; },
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
  const note = document.getElementById('motion-note');
  // The control always shows the level the page runs at. When the device asks for
  // reduced motion, Full cannot apply, so it is disabled and the page says why.
  const show = () => {
    theme.value = display.theme;
    motion.querySelector('option[value="full"]').disabled = display.deviceReduced;
    motion.value = display.motion;
    note.hidden = !display.deviceReduced;
  };
  theme.addEventListener('change', () => display.setTheme(theme.value));
  motion.addEventListener('change', () => display.setMotion(motion.value));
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

// On phones the page list is one row that scrolls sideways: keep the current page in view.
function keepActivePageInView() {
  const nav = document.querySelector('.nav');
  const reveal = () => {
    const active = nav.querySelector('.nav-item.active');
    if (!active || nav.scrollWidth <= nav.clientWidth) return;
    nav.scrollLeft = Math.max(0, active.offsetLeft - (nav.clientWidth - active.offsetWidth) / 2);
  };
  new MutationObserver(reveal).observe(nav, { attributes: true, attributeFilter: ['class'], subtree: true });
  reveal();
}

document.addEventListener('DOMContentLoaded', () => {
  wireDisplayControls(studyDisplay);
  startDepthField(studyDisplay);
  keepActivePageInView();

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
});

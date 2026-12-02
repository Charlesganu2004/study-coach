'use strict';

// The voice room is its own document inside the Study Coach window. It follows the colour theme,
// the motion level and the text size the learner chose there, which are kept in this browser's
// storage, and it follows the device's own settings when nothing was chosen.
(() => {
  const root = document.documentElement;
  const read = key => { try { return localStorage.getItem(key); } catch { return null; } };
  const systemReduced = matchMedia('(prefers-reduced-motion: reduce)');
  function apply() {
    const theme = read('study-coach-theme');
    if (theme === 'light' || theme === 'dark') root.setAttribute('data-theme', theme);
    else root.removeAttribute('data-theme');
    const chosen = ['full', 'reduced', 'off'].includes(read('study-coach-motion')) ? read('study-coach-motion') : 'full';
    root.setAttribute('data-motion', systemReduced.matches && chosen !== 'off' ? 'reduced' : chosen);
    const size = read('study-coach-text-size');
    if (size === 'small' || size === 'large') root.setAttribute('data-text-size', size);
    else root.removeAttribute('data-text-size');
  }
  apply();
  window.addEventListener('storage', apply);
  systemReduced.addEventListener('change', apply);
})();

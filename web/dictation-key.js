'use strict';

// The dictation key, as one small state machine that both documents share (the main window and
// the Voice room). Holding the key alone for about a third of a second starts listening; letting
// go finishes. Two quick taps keep listening until one more tap. Any other key, a click or
// leaving the window means the key was part of something else, so nothing starts, or what
// started is cancelled. Esc cancels too. A plain press shorter than the hold time does nothing.
(() => {
  const HOLD_MS = 330;
  const DOUBLE_MS = 450;
  const FRIENDLY = {
    ControlRight: 'Right Ctrl', ControlLeft: 'Left Ctrl', AltRight: 'Right Alt', AltLeft: 'Left Alt',
    ShiftRight: 'Right Shift', ShiftLeft: 'Left Shift', CapsLock: 'Caps Lock', ScrollLock: 'Scroll Lock',
    Pause: 'Pause', Insert: 'Insert', Home: 'Home', End: 'End', PageUp: 'Page Up', PageDown: 'Page Down',
  };
  // Keys that type, move around or close things cannot be the dictation key. The service checks
  // the same list, so this only saves a round trip.
  const REFUSED = ['Key', 'Digit', 'Arrow', 'Escape', 'Tab', 'Enter', 'Backspace', 'Space', 'Delete', 'Numpad', 'Meta', 'Context'];

  function keyName(code) { return FRIENDLY[code] || String(code || ''); }
  function usableKey(code) { return /^[A-Z][A-Za-z0-9]{1,23}$/.test(code || '') && !REFUSED.some(prefix => code.startsWith(prefix)); }

  // `options`: key() and mode() read the current choice; onHold, onRelease, onLock, onFinish and
  // onCancel are the five things that can happen. `holdMs` and `doubleMs` exist for tests.
  function create(options) {
    const holdMs = options.holdMs || HOLD_MS;
    const doubleMs = options.doubleMs || DOUBLE_MS;
    let state = 'idle';
    let timer = 0;
    let lastTap = 0;

    function clear() { clearTimeout(timer); timer = 0; }
    function settle() { state = 'idle'; clear(); }
    // Something else happened while the key was down: whatever it started stops, and the key is
    // ignored until it comes up.
    function spoil() {
      lastTap = 0;
      if (state === 'pending') { clear(); state = 'spoiled'; }
      else if (state === 'holding') { clear(); state = 'spoiled'; options.onCancel(); }
      else if (state === 'locked') { /* Typing while locked keeps listening; Esc or the key ends it. */ }
    }

    function down(event) {
      if (event.code === options.key()) {
        if (event.repeat) return;
        if (state === 'locked') { state = 'spoiled'; options.onFinish(); return; }
        if (state !== 'idle') return;
        state = 'pending';
        timer = setTimeout(() => {
          timer = 0;
          if (state !== 'pending') return;
          state = 'holding';
          lastTap = 0;
          options.onHold();
        }, holdMs);
        return;
      }
      if (event.code === 'Escape' && (state === 'holding' || state === 'locked')) {
        const wasLocked = state === 'locked';
        clear();
        state = wasLocked ? 'idle' : 'spoiled';
        options.onCancel();
        return;
      }
      if (event.key === 'Dead' || event.key === 'Process') return;
      spoil();
    }

    function up(event) {
      if (event.code !== options.key()) return;
      if (state === 'pending') {
        clear();
        const now = performance.now();
        if (options.mode() === 'hold-lock' && now - lastTap <= doubleMs) {
          lastTap = 0;
          state = 'locked';
          options.onLock();
          return;
        }
        lastTap = now;
        state = 'idle';
        return;
      }
      if (state === 'holding') { settle(); options.onRelease(); return; }
      if (state === 'spoiled') settle();
    }

    function lose() {
      if (state === 'holding' || state === 'locked') options.onCancel();
      settle();
      lastTap = 0;
    }

    return {
      down, up, lose,
      // A click or touch while the key is down belongs to something else, such as Ctrl-click.
      spoil,
      get state() { return state; },
      // The caller ended the session itself (for example the pill's own button).
      reset() { settle(); lastTap = 0; },
    };
  }

  // Wires a gesture to a document: keys, clicks and leaving the window. Returns the gesture.
  function attach(target, options) {
    const gesture = create(options);
    target.addEventListener('keydown', event => { if (!options.enabled || options.enabled()) gesture.down(event); }, true);
    target.addEventListener('keyup', event => { if (!options.enabled || options.enabled()) gesture.up(event); }, true);
    target.addEventListener('pointerdown', () => gesture.spoil(), true);
    window.addEventListener('blur', () => gesture.lose());
    document.addEventListener('visibilitychange', () => { if (document.hidden) gesture.lose(); });
    return gesture;
  }

  window.DictationKey = { create, attach, keyName, usableKey, HOLD_MS };
})();

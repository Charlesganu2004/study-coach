import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { chromium, fixtureModel, fixtureName, partialAnswer, root, sourceText, sourceTitle, startDemoHarness } from './demo-provider.mjs';

const evidence = process.env.STUDY_COACH_DISPLAY_EVIDENCE || path.join(root, 'target', 'display-checks');
await mkdir(evidence, { recursive: true });
const harness = await startDemoHarness();
let browser;

const sizes = [[390, 844], [768, 1024], [1440, 900], [1920, 1080], [2560, 1440], [3840, 2160], [5120, 2880]];
const shotWidths = new Set([390, 1440, 2560, 3840, 5120]);
const themes = ['light', 'dark'];

// Runs in the page: WCAG contrast of an element's text colour against the colour
// painted behind it, found by compositing the background layers up the tree.
function pageContrast([selector, property = 'color']) {
  const element = document.querySelector(selector);
  if (!element) return { selector, missing: true };
  const parse = value => {
    const match = value.match(/rgba?\(([^)]+)\)/) || value.match(/color\(srgb ([^)]+)\)/);
    if (!match) return null;
    const parts = match[1].split(/[ ,/]+/).filter(Boolean).map(Number);
    const scale = value.startsWith('color(') ? 255 : 1;
    return { r: parts[0] * scale, g: parts[1] * scale, b: parts[2] * scale, a: parts.length > 3 ? parts[3] : 1 };
  };
  const over = (top, below) => ({ r: top.r * top.a + below.r * (1 - top.a), g: top.g * top.a + below.g * (1 - top.a), b: top.b * top.a + below.b * (1 - top.a), a: 1 });
  const layers = [];
  for (let node = element; node; node = node.parentElement) {
    const background = parse(getComputedStyle(node).backgroundColor);
    if (background && background.a > 0) layers.push(background);
    if (background && background.a === 1) break;
  }
  let backdrop = { r: 255, g: 255, b: 255, a: 1 };
  for (const layer of layers.reverse()) backdrop = over(layer, backdrop);
  const style = getComputedStyle(element);
  let foreground = parse(property === 'border' ? style.borderTopColor : style.color);
  foreground = over(foreground, backdrop);
  const luminance = color => {
    const channel = value => { const unit = value / 255; return unit <= 0.03928 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
  };
  const light = Math.max(luminance(foreground), luminance(backdrop));
  const dark = Math.min(luminance(foreground), luminance(backdrop));
  return { selector, ratio: (light + 0.05) / (dark + 0.05) };
}

// Runs in the page: contrast of the focus ring against the surface behind the control.
function pageFocusRing(selector) {
  const element = document.querySelector(selector);
  if (!element || !element.checkVisibility()) return { selector, missing: true };
  element.focus();
  const style = getComputedStyle(element);
  const parse = value => {
    const match = value.match(/rgba?\(([^)]+)\)/) || value.match(/color\(srgb ([^)]+)\)/);
    if (!match) return null;
    const parts = match[1].split(/[ ,/]+/).filter(Boolean).map(Number);
    const scale = value.startsWith('color(') ? 255 : 1;
    return { r: parts[0] * scale, g: parts[1] * scale, b: parts[2] * scale, a: parts.length > 3 ? parts[3] : 1 };
  };
  const over = (top, below) => ({ r: top.r * top.a + below.r * (1 - top.a), g: top.g * top.a + below.g * (1 - top.a), b: top.b * top.a + below.b * (1 - top.a), a: 1 });
  const layers = [];
  for (let node = element.parentElement; node; node = node.parentElement) {
    const background = parse(getComputedStyle(node).backgroundColor);
    if (background && background.a > 0) layers.push(background);
    if (background && background.a === 1) break;
  }
  let backdrop = { r: 255, g: 255, b: 255, a: 1 };
  for (const layer of layers.reverse()) backdrop = over(layer, backdrop);
  const ring = over(parse(style.outlineColor), backdrop);
  const luminance = color => {
    const channel = value => { const unit = value / 255; return unit <= 0.03928 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
  };
  const light = Math.max(luminance(ring), luminance(backdrop));
  const dark = Math.min(luminance(ring), luminance(backdrop));
  return { selector, shown: style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) >= 2, ratio: (light + 0.05) / (dark + 0.05) };
}

// Runs in the page: every visible piece of text against what is painted behind it.
// Large text needs 3:1, everything else 4.5:1. Placeholders count; disabled controls do not.
function pageAllContrast() {
  const parse = value => {
    const match = value.match(/rgba?\(([^)]+)\)/) || value.match(/color\(srgb ([^)]+)\)/);
    if (!match) return null;
    const parts = match[1].split(/[ ,/]+/).filter(Boolean).map(Number);
    const scale = value.startsWith('color(') ? 255 : 1;
    return { r: parts[0] * scale, g: parts[1] * scale, b: parts[2] * scale, a: parts.length > 3 ? parts[3] : 1 };
  };
  const over = (top, below) => ({ r: top.r * top.a + below.r * (1 - top.a), g: top.g * top.a + below.g * (1 - top.a), b: top.b * top.a + below.b * (1 - top.a), a: 1 });
  const luminance = color => {
    const channel = value => { const unit = value / 255; return unit <= 0.03928 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b);
  };
  const backdropOf = element => {
    const layers = [];
    for (let node = element; node; node = node.parentElement) {
      const background = parse(getComputedStyle(node).backgroundColor);
      if (background && background.a > 0) layers.push(background);
      if (background && background.a === 1) break;
    }
    let backdrop = { r: 255, g: 255, b: 255, a: 1 };
    for (const layer of layers.reverse()) backdrop = over(layer, backdrop);
    return backdrop;
  };
  const opacityOf = element => { let value = 1; for (let node = element; node; node = node.parentElement) value *= Number(getComputedStyle(node).opacity); return value; };
  const failures = [];
  let measured = 0;
  const judge = (element, colour, label) => {
    const style = getComputedStyle(element);
    const size = parseFloat(style.fontSize);
    const large = size >= 24 || (size >= 18.66 && Number(style.fontWeight) >= 700);
    const backdrop = backdropOf(element);
    const foreground = parse(colour);
    if (!foreground) return;
    foreground.a *= opacityOf(element);
    const painted = over(foreground, backdrop);
    const light = Math.max(luminance(painted), luminance(backdrop));
    const dark = Math.min(luminance(painted), luminance(backdrop));
    const ratio = (light + 0.05) / (dark + 0.05);
    measured++;
    if (ratio < (large ? 3 : 4.5)) failures.push({ name: element.tagName.toLowerCase() + (element.id ? '#' + element.id : '') + '.' + String(element.className).split(' ').join('.'), label, ratio: Math.round(ratio * 100) / 100, size });
  };
  for (const element of document.querySelectorAll('body *')) {
    if (element.closest('[aria-hidden="true"], .guide-sr-only, .skip, .legacy-motion, option, script, style, canvas, svg') || !element.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) continue;
    const box = element.getBoundingClientRect();
    if (box.width < 2 || box.height < 2) continue;
    if (element.matches(':disabled') || element.closest('fieldset:disabled')) continue;
    const text = Array.from(element.childNodes).filter(child => child.nodeType === 3 && child.textContent.trim()).map(child => child.textContent.trim()).join(' ');
    if (text) judge(element, getComputedStyle(element).color, text.slice(0, 30));
    if (element.matches('input, textarea') && element.placeholder && !element.value) judge(element, getComputedStyle(element, '::placeholder').color, 'placeholder');
  }
  return { measured, failures };
}

// Runs in the page: how far every visible block of reading text runs past 66 characters.
function pageReadingWidths() {
  const groups = ['.answer-text', '.home-intro', '.source-item p', '.answer-empty p', '.material-section p', '.quiz-solution p', '.page-heading > p', '.tutor-reply p', '.tutor-question p', '#quiz-question', '.citation blockquote', '.quiz-feedback p', '.field-hint'];
  for (const details of document.querySelectorAll('details')) details.open = true;
  const found = [];
  for (const group of groups) {
    for (const node of document.querySelectorAll(group)) {
      if (node.matches('.eyebrow') || !node.checkVisibility() || !node.textContent.trim()) continue;
      const probe = document.createElement('span');
      probe.style.cssText = 'display:inline-block;flex:none;width:66ch;height:0';
      node.append(probe);
      const limit = probe.getBoundingClientRect().width;
      probe.remove();
      found.push({ group, excess: node.getBoundingClientRect().width - limit });
    }
  }
  return found;
}

// Runs in the page: widths and extents of the panes of one page, for the wide-screen checks.
function pagePanes([page, selectors]) {
  const root = document.getElementById('page-' + page).getBoundingClientRect();
  const boxes = selectors.map(selector => { const node = document.querySelector(selector); return node && node.checkVisibility() ? { selector, box: node.getBoundingClientRect() } : { selector, missing: true }; });
  const visible = boxes.filter(item => !item.missing);
  return {
    page: root.width,
    height: innerHeight,
    boxes: boxes.map(item => ({ selector: item.selector, missing: Boolean(item.missing), width: item.box?.width, right: item.box?.right, bottom: item.box?.bottom + scrollY })),
    span: visible.length ? Math.max(...visible.map(item => item.box.right)) - Math.min(...visible.map(item => item.box.left)) : 0,
    bottom: visible.length ? Math.max(...visible.map(item => item.box.bottom + scrollY)) : 0,
    columns: getComputedStyle(document.querySelector('#page-' + page + (page === 'tutor' ? ' .tutor-workspace' : ''))).gridTemplateColumns.split(' ').length,
  };
}

// Waits until no finite animation or transition is still running, then two frames more.
async function settle(page) {
  await page.waitForFunction(() => document.getAnimations().every(animation => animation.effect?.getTiming().iterations === Infinity || animation.playState === 'finished' || animation.playState === 'idle'));
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

async function open(browser, width, height, options = {}) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 1, reducedMotion: 'no-preference', ...options });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error' && /Content Security Policy/.test(message.text())) errors.push(message.text()); });
  await page.goto(harness.url);
  await page.bringToFront();
  await page.waitForFunction(() => document.getElementById('version')?.textContent && window.studyDisplay);
  return { context, page, errors };
}

async function show(page, name) {
  await page.evaluate(target => navigate(target), name);
  await page.waitForFunction(target => !document.getElementById('page-' + target).hidden, name);
}

try {
  browser = await chromium.launch({ headless: true, args: ['--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding'], ...(process.platform === 'win32' ? { channel: 'msedge' } : {}) });
  const samples = [];

  // 1. Layout at every width: no zoom, fluid type, wider content, more columns, no overflow.
  for (const [width, height] of sizes.concat([[360, 740]])) {
    const { context, page, errors } = await open(browser, width, height);
    await page.waitForFunction(() => document.documentElement.dataset.motion === 'full');
    await page.waitForFunction(() => document.querySelector('.art-book')?.getAnimations().length > 0);
    const layerTransforms = () => page.locator('.art-book, .note-one').evaluateAll(nodes => nodes.map(node => getComputedStyle(node).transform));
    const shot = await page.screenshot();
    const first = await layerTransforms();
    await page.waitForTimeout(350);
    await page.screenshot({ clip: { x: 0, y: 0, width: 8, height: 8 } });
    const last = await layerTransforms();
    const sample = await page.evaluate(() => {
      const main = document.querySelector('main');
      const zooms = [];
      for (let node = main; node; node = node.parentElement) zooms.push(getComputedStyle(node).zoom);
      const home = document.getElementById('page-study');
      const grid = getComputedStyle(home).gridTemplateColumns;
      const studyStyle = getComputedStyle(document.querySelector('.study-grid'));
      const study = studyStyle.display === 'contents' ? 'stacked' : studyStyle.gridTemplateColumns;
      const art = document.querySelector('.studio-art').getBoundingClientRect();
      const body = parseFloat(getComputedStyle(document.body).fontSize);
      const texts = Array.from(document.querySelectorAll('body *')).filter(node => node.offsetParent && !node.closest('[aria-hidden="true"]') && Array.from(node.childNodes).some(child => child.nodeType === 3 && child.textContent.trim())).map(node => ({ name: node.tagName.toLowerCase() + (node.id ? '#' + node.id : '') + '.' + String(node.className).split(' ').join('.'), size: parseFloat(getComputedStyle(node).fontSize) }));
      const smallest = texts.reduce((least, item) => (item.size < least.size ? item : least), { size: 99, name: 'none' });
      return {
        viewport: [innerWidth, innerHeight],
        zooms,
        body,
        smallest,
        pageWidth: home.getBoundingClientRect().width,
        homeColumns: grid === 'none' ? 1 : grid.split(' ').length,
        studyColumns: study.split(' ').length,
        overflow: document.documentElement.scrollWidth > innerWidth,
        visibleArtwork: art.width > 100 && art.height > 80 && art.x >= 0 && art.right <= innerWidth + 1,
        canvas: [document.getElementById('depth-field').width, document.getElementById('depth-field').height],
      };
    });
    sample.movingLayers = last.filter((matrix, index) => matrix !== first[index]).length;
    assert.ok(sample.zooms.every(zoom => zoom === '1'), `zoom other than 1 above main at ${width}: ${sample.zooms}`);
    assert.ok(sample.body >= 16 && sample.body <= 20, `body text ${sample.body}px at ${width}`);
    assert.ok(sample.smallest.size >= 12 - 0.01, `text below 12px at ${width}: ${sample.smallest.size} in ${sample.smallest.name}`);
    assert.equal(sample.overflow, false, `horizontal scroll at ${width}`);
    assert.equal(sample.visibleArtwork, true, `artwork clipped at ${width}`);
    assert.deepEqual(sample.canvas, [width, height], `canvas density at ${width}`);
    assert.equal(sample.movingLayers, 2, `artwork layers not moving at ${width}`);
    assert.equal(shot.readUInt32BE(16), width);
    assert.equal(shot.readUInt32BE(20), height);
    if (width >= 3840) assert.ok(sample.pageWidth > (width === 3840 ? 2300 : 3000), `content ${sample.pageWidth}px wide at ${width}`);
    if (width >= 2560) assert.ok(sample.homeColumns >= 2, `Home has ${sample.homeColumns} column at ${width}`);
    if (width >= 1000) assert.ok(sample.studyColumns >= 2 || sample.homeColumns >= 2, `Home has one column at ${width}`);
    if (width < 1000) assert.equal(sample.studyColumns, 1, `Home should stack at ${width}`);
    if (width <= 390) {
      const phone = await page.evaluate(() => {
        const box = selector => document.querySelector(selector).getBoundingClientRect();
        const tops = new Set(Array.from(document.querySelectorAll('.nav-item')).map(item => item.offsetTop));
        return { chrome: box('.sidebar').height + box('.topbar').height, navRows: tops.size, questionBottom: box('#question').bottom, viewport: innerHeight };
      });
      assert.equal(phone.navRows, 1, `Navigation wraps onto ${phone.navRows} rows at ${width}.`);
      assert.ok(phone.chrome <= phone.viewport * 0.2, `Navigation and tools take ${phone.chrome}px of ${phone.viewport}px at ${width}.`);
      assert.ok(phone.questionBottom <= phone.viewport, `The question field ends at ${phone.questionBottom}px, below the ${phone.viewport}px first screen at ${width}.`);
      for (const target of ['tutor', 'quiz', 'materials', 'notes', 'history', 'settings']) {
        await show(page, target);
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, `horizontal scroll on ${target} at ${width}`);
        if (target === 'tutor') {
          const send = await page.evaluate(() => ({ bottom: document.getElementById('tutor-send').getBoundingClientRect().bottom, viewport: innerHeight }));
          assert.ok(send.bottom <= send.viewport, `Tutor Send button ends at ${Math.round(send.bottom)}px, below the ${send.viewport}px first screen at ${width}.`);
        }
      }
    }
    assert.deepEqual(errors, []);
    samples.push({ width, ...sample });
    console.log(`Layout ${width} wide: content ${Math.round(sample.pageWidth)} px, ${sample.homeColumns} home columns, body ${sample.body.toFixed(1)} px.`);
    await context.close();
  }

  // 2. Both themes: contrast, mount point for the usage meter, and the controls.
  {
    const { context, page, errors } = await open(browser, 1440, 900);
    await page.locator('#fuel-meter .fuel-button').waitFor();
    const meter = await page.locator('#fuel-meter').evaluate(node => ({ live: node.getAttribute('aria-live'), cls: node.className, buttons: node.querySelectorAll('button').length, height: node.getBoundingClientRect().height }));
    assert.deepEqual({ live: meter.live, cls: meter.cls, buttons: meter.buttons }, { live: null, cls: 'fuel-meter', buttons: 1 });
    assert.ok(meter.height < 80, 'The usage meter fits in the top bar.');
    const checks = [['body', '.answer-empty p', 'body text'], ['body', '.context-panel > .muted', 'muted text'], ['body', '#ask-button', 'primary button'], ['body', '.context-panel .text-button', 'link'], ['body', '.suggestions button', 'secondary button'], ['body', '.nav-item:not(.active)', 'navigation'], ['body', '.nav-item.active', 'active navigation'], ['body', '.study-heading .home-intro', 'hero text']];
    await page.selectOption('#motion-select', 'off');
    for (const theme of themes) {
      await page.selectOption('#theme-select', theme);
      await page.waitForFunction(value => document.documentElement.dataset.theme === value, theme);
      assert.equal(await page.evaluate(() => studyDisplay.resolvedTheme), theme);
      for (const [, selector, label] of checks) {
        const result = await page.evaluate(pageContrast, [selector]);
        assert.ok(!result.missing, `${label} (${selector}) missing`);
        assert.ok(result.ratio >= 4.5, `${label} contrast ${result.ratio.toFixed(2)} in ${theme} theme`);
      }
      const field = await page.evaluate(pageContrast, ['#theme-select', 'border']);
      assert.ok(field.ratio >= 3, `control border contrast ${field.ratio.toFixed(2)} in ${theme} theme`);
      await page.keyboard.press('Tab');
      for (const selector of ['#workspace-guide-toggle', '#ask-button', '#question', '.nav-item.active', '#theme-select', '.suggestions button']) {
        const ring = await page.evaluate(pageFocusRing, selector);
        assert.ok(!ring.missing, `focus target ${selector} is missing or hidden`);
        assert.ok(ring.shown, `no focus ring on ${selector} in ${theme} theme`);
        assert.ok(ring.ratio >= 3, `focus ring on ${selector} is ${ring.ratio.toFixed(2)}:1 in ${theme} theme`);
      }
      console.log(`Contrast passes in the ${theme} theme.`);
    }
    // The system choice follows prefers-color-scheme and is remembered.
    await page.selectOption('#theme-select', 'system');
    await page.emulateMedia({ colorScheme: 'light' });
    await page.waitForFunction(() => studyDisplay.resolvedTheme === 'light');
    assert.equal(await page.evaluate(() => getComputedStyle(document.body).backgroundColor), 'rgb(238, 244, 242)');
    await page.selectOption('#theme-select', 'dark');
    await page.selectOption('#motion-select', 'off');
    assert.deepEqual(await page.evaluate(() => [localStorage.getItem('study-coach-theme'), localStorage.getItem('study-coach-motion'), document.body.classList.contains('motion-off')]), ['dark', 'off', true]);
    assert.deepEqual(errors, []);
    await context.close();
  }

  // 3. Settings are applied before the first paint.
  {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: 'no-preference' });
    await context.addInitScript(() => {
      window.__appliedAt = null;
      try { localStorage.setItem('study-coach-theme', 'light'); localStorage.setItem('study-coach-motion', 'reduced'); } catch { /* ignore */ }
      new MutationObserver(() => {
        const root = document.documentElement || {};
        if (window.__appliedAt === null && root.dataset.theme && root.dataset.motion) window.__appliedAt = performance.now();
      }).observe(document, { attributes: true, subtree: true });
    });
    const page = await context.newPage();
    await page.goto(harness.url);
    await page.locator('#setup-notice').getByRole('button', { name: 'Add a model' }).waitFor();
    const timing = await page.evaluate(() => ({ appliedAt: window.__appliedAt, paint: performance.getEntriesByName('first-paint')[0]?.startTime ?? null, theme: document.documentElement.dataset.theme, motion: document.documentElement.dataset.motion }));
    assert.equal(timing.theme, 'light');
    assert.equal(timing.motion, 'reduced');
    assert.ok(timing.paint !== null && timing.appliedAt !== null && timing.appliedAt <= timing.paint, `Theme applied at ${timing.appliedAt} ms, first paint at ${timing.paint} ms.`);
    console.log('Theme and motion are applied before the first paint.');
    await context.close();
  }

  // 4. Motion: three states, system reduced motion honoured, canvas loop and CSS animations stop.
  {
    const { context, page } = await open(browser, 1440, 900);
    const frames = async () => { await page.screenshot({ clip: { x: 0, y: 0, width: 8, height: 8 } }); return page.evaluate(() => studyDisplay.canvas.frames()); };
    const runningAnimations = () => page.evaluate(() => document.getAnimations().filter(animation => animation.playState === 'running' && animation.effect?.getTiming().iterations === Infinity).length);
    await page.selectOption('#motion-select', 'full');
    await page.waitForFunction(() => studyDisplay.canvas.running());
    const before = await frames();
    await page.waitForTimeout(250);
    assert.ok(await frames() > before, 'The canvas loop does not advance under full motion.');
    assert.ok(await runningAnimations() > 0, 'No CSS animation runs under full motion.');
    for (const level of ['reduced', 'off']) {
      await page.selectOption('#motion-select', level);
      await page.waitForFunction(() => !studyDisplay.canvas.running());
      const stopped = await frames();
      await page.waitForTimeout(250);
      assert.equal(await frames(), stopped, `The canvas loop still advances under ${level} motion.`);
      assert.equal(await runningAnimations(), 0, `CSS animations still run under ${level} motion.`);
      assert.equal(await page.evaluate(() => document.documentElement.dataset.motion), level);
      assert.equal(await page.locator('#motion-select').inputValue(), level, 'The motion control does not show the level the page runs at.');
    }
    await context.close();
    const reduced = await open(browser, 1440, 900, { reducedMotion: 'reduce' });
    assert.equal(await reduced.page.evaluate(() => document.documentElement.dataset.motion), 'reduced');
    assert.equal(await reduced.page.evaluate(() => studyDisplay.canvas.running()), false);
    // The control tells the truth: it shows the level the page runs at, Full cannot be picked, and a sentence says why.
    const motionControl = () => reduced.page.evaluate(() => ({ shown: document.getElementById('motion-select').value, applied: document.documentElement.dataset.motion, fullDisabled: document.querySelector('#motion-select option[value="full"]').disabled, noteVisible: !document.getElementById('motion-note').hidden, note: document.getElementById('motion-note').textContent }));
    let control = await motionControl();
    assert.deepEqual({ shown: control.shown, applied: control.applied, fullDisabled: control.fullDisabled, noteVisible: control.noteVisible }, { shown: 'reduced', applied: 'reduced', fullDisabled: true, noteVisible: true });
    assert.match(control.note, /device asks for reduced motion/);
    await reduced.page.evaluate(() => studyDisplay.setMotion('full'));
    control = await motionControl();
    assert.equal(control.applied, 'reduced', 'The system reduced-motion setting was overridden.');
    assert.equal(control.shown, control.applied, 'The motion control shows a level the page does not run at.');
    await reduced.page.selectOption('#motion-select', 'off');
    control = await motionControl();
    assert.deepEqual([control.shown, control.applied], ['off', 'off']);
    assert.equal(await reduced.page.locator('.art-book').evaluate(node => node.getAnimations().length), 0);
    assert.equal(await reduced.page.locator('.knowledge-cube').evaluate(node => getComputedStyle(node).animationName), 'none');
    await reduced.page.evaluate(() => studyDisplay.setMotion('full'));
    await reduced.page.emulateMedia({ reducedMotion: 'no-preference' });
    await reduced.page.waitForFunction(() => document.documentElement.dataset.motion === 'full');
    control = await motionControl();
    assert.deepEqual({ shown: control.shown, fullDisabled: control.fullDisabled, noteVisible: control.noteVisible }, { shown: 'full', fullDisabled: false, noteVisible: false });
    await reduced.context.close();
    console.log('Motion levels stop the canvas loop and the CSS animations.');
  }

  // 5. The canvas follows the device pixel ratio and lowers its resolution when frames run slow.
  {
    const { context, page } = await open(browser, 1440, 900, { deviceScaleFactor: 2 });
    const state = () => page.evaluate(() => { const canvas = studyDisplay.canvas; return { density: canvas.density(), ceiling: canvas.ceiling(), width: canvas.element.width, height: canvas.element.height, css: [innerWidth, innerHeight] }; });
    let current = await state();
    assert.equal(current.density, 2);
    assert.deepEqual([current.width, current.height], [2880, 1800]);
    await page.evaluate(() => { const start = performance.now() + 5000; for (let index = 0; index < 30; index++) studyDisplay.canvas.recordFrameCost(40, start); });
    current = await state();
    assert.equal(current.density, 1.75, 'Thirty slow frames did not lower the resolution.');
    assert.equal(current.width, Math.round(1440 * 1.75));
    await page.evaluate(() => { const start = performance.now() + 20000; for (let index = 0; index < 30 * 12; index++) studyDisplay.canvas.recordFrameCost(40, start + Math.floor(index / 30) * 1100); });
    current = await state();
    assert.equal(current.density, 0.5, 'The resolution does not stop at 0.5.');
    await page.evaluate(() => { const start = performance.now() + 60000; for (let index = 0; index < 120 * 10; index++) studyDisplay.canvas.recordFrameCost(2, start + Math.floor(index / 120) * 1100); });
    current = await state();
    assert.equal(current.density, current.ceiling, 'The resolution does not recover when frames are fast.');
    console.log('The canvas density follows devicePixelRatio and adapts to slow frames.');
    await context.close();
  }

  // 6. Touch screens get 44 px targets in both directions; every other pointer gets at least 24 px.
  for (const [label, options, minimum, width, height] of [['touch', { hasTouch: true, isMobile: true, deviceScaleFactor: 2 }, 44, 390, 844], ['pointer', {}, 24, 1440, 900]]) {
    const { context, page } = await open(browser, width, height, options);
    for (const target of ['study', 'tutor', 'quiz', 'materials', 'notes', 'history', 'settings']) {
      await show(page, target);
      const small = await page.evaluate(floor => {
        const selector = 'button, a[href], select, summary, textarea, input:not([type="hidden"]), [role="button"]';
        return Array.from(document.querySelectorAll(selector)).filter(node => node.offsetParent && !node.closest('[hidden], .guide-sr-only, .skip') && !node.classList.contains('legacy-motion')).map(node => {
          const holder = node.matches('input[type="checkbox"], input[type="radio"], input[type="file"]') ? node.closest('label') || node : node;
          const box = holder.getBoundingClientRect();
          return { name: (node.id || node.className || node.tagName) + ':' + (node.textContent || node.getAttribute('aria-label') || '').trim().slice(0, 24), width: box.width, height: box.height };
        }).filter(item => item.width && item.height && (item.height < floor - 0.5 || item.width < floor - 0.5));
      }, minimum);
      assert.deepEqual(small, [], `${label} targets below ${minimum}px on ${target}`);
    }
    await context.close();
  }
  console.log('Touch targets pass.');

  // 7. Real content at every width and theme. The service gets a connection and a source, then each
  //    pass asks a question, chats with the tutor, makes notes and runs a practice test. On every page
  //    in both themes it checks all text for contrast, reading text for line length, the navigation,
  //    the wide layouts and horizontal scroll, and it takes screenshots once everything has settled.
  const connected = await harness.api('/api/connections', { provider: 'custom', name: fixtureName, model: fixtureModel, endpoint: harness.endpoint, api_key: '' });
  const profile = connected.profiles.at(-1);
  const profileId = profile.id ?? profile.name;
  await harness.api('/api/sources', { title: sourceTitle, text: sourceText });
  await harness.api('/api/settings', { profile: profileId });
  await harness.api('/api/chat-profiles', { profiles: [profileId] });

  const renderContent = async page => {
    await show(page, 'study');
    await page.locator('#question').fill('What does a unit test check?');
    await page.locator('#ask-button').click();
    await page.locator('#answer-text').getByText(/A unit test checks one function/).waitFor();
    await show(page, 'tutor');
    await page.locator('#tutor-message').fill('Explain what a unit test checks.');
    await page.locator('#tutor-send').click();
    await page.locator('.tutor-reply-text').first().waitFor();
    await show(page, 'materials');
    await page.locator('#material-topic').fill('Testing concepts');
    await page.locator('#generate-material').click();
    await page.locator('#material-document').waitFor();
  };
  const startQuiz = async page => {
    await show(page, 'quiz');
    await page.locator('#quiz-topic').fill('Unit and integration tests');
    await page.locator('#start-quiz').click();
    await page.locator('#quiz-question').filter({ hasText: 'Practice' }).waitFor();
    await page.locator('#quiz-answer').fill(partialAnswer);
    await page.locator('#check-quiz-answer').click();
    await page.locator('#quiz-feedback').waitFor();
    await page.locator('#see-quiz-solution').click();
    await page.locator('#quiz-solution').waitFor();
  };
  const requiredReading = ['.answer-text', '.home-intro', '.source-item p', '.material-section p', '.quiz-solution p', '.quiz-feedback p', '.page-heading > p', '.tutor-reply p', '.tutor-question p', '#quiz-question', '.citation blockquote'];
  const verify = async (page, label, reading) => {
    await settle(page);
    assert.equal(await page.locator('.nav-item.active').count(), 1, `${label}: more than one navigation item looks active`);
    const colours = await page.evaluate(pageAllContrast);
    assert.ok(colours.measured > 10, `${label}: only ${colours.measured} pieces of text were measured`);
    assert.equal(colours.failures.length, 0, `${label}: text below the contrast floor ${JSON.stringify(colours.failures.slice(0, 6))}`);
    for (const item of await page.evaluate(pageReadingWidths)) {
      reading.groups.add(item.group);
      reading.worst = Math.max(reading.worst, item.excess);
      assert.ok(item.excess <= 1, `${label}: ${item.group} runs ${Math.round(item.excess)}px past 66 characters`);
    }
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, `${label}: horizontal scroll`);
  };
  // Wide screens widen the layout into more panes: text entry stays readable and the panes fill the screen.
  const widePanes = async (page, name, width, height, label) => {
    if (width < 2200 || !['practice-test', 'tutor'].includes(name)) return;
    const quiz = name === 'practice-test';
    const result = await page.evaluate(pagePanes, quiz
      ? ['quiz', ['#quiz-topic', '.quiz-setup', '.review-section']]
      : ['tutor', ['#tutor-message', '.tutor-composer', '.tutor-empty', '.tutor-thread', '.tutor-recipients']]);
    const field = result.boxes.find(item => item.selector === (quiz ? '#quiz-topic' : '#tutor-message'));
    assert.ok(field.width <= 1120, `${label}: the text field is ${Math.round(field.width)}px wide`);
    assert.ok(result.columns >= (quiz ? (width >= 3000 ? 3 : 2) : 3), `${label}: ${result.columns} columns`);
    if (width >= 3840) {
      assert.ok(result.span >= result.page * 0.85, `${label}: panes cover ${Math.round(result.span)}px of ${Math.round(result.page)}px`);
      assert.ok(result.bottom >= height * 0.85, `${label}: panes end at ${Math.round(result.bottom)}px of ${height}px`);
    }
  };
  const pages = [['home', 'study'], ['practice-test', 'quiz'], ['tutor', 'tutor'], ['materials', 'materials']];
  const shots = [];
  const capture = async (width, height, { reduced, shoot }) => {
    const { context, page, errors } = await open(browser, width, height, { reducedMotion: reduced ? 'reduce' : 'no-preference' });
    const reading = { groups: new Set(), worst: -Infinity };
    try {
      await renderContent(page);
      const level = await page.evaluate(() => ({ applied: document.documentElement.dataset.motion, shown: document.getElementById('motion-select').value }));
      assert.deepEqual(level, reduced ? { applied: 'reduced', shown: 'reduced' } : { applied: 'full', shown: 'full' });
      for (const theme of themes) {
        await page.evaluate(value => studyDisplay.setTheme(value), theme);
        for (const [name, target] of pages) {
          const label = `${name} at ${width} in ${theme}${reduced ? ' with reduced motion' : ''}`;
          await show(page, target);
          await page.mouse.move(0, 0);
          await verify(page, label, reading);
          await widePanes(page, name, width, height, label);
          if (shoot && name !== 'materials') {
            const file = path.join(evidence, `${name}-${width}-${theme}${reduced ? '-reduced' : ''}.png`);
            await page.screenshot({ path: file, fullPage: true });
            shots.push(path.basename(file));
          }
        }
      }
      await startQuiz(page);
      for (const theme of themes) {
        await page.evaluate(value => studyDisplay.setTheme(value), theme);
        const label = `practice-exam at ${width} in ${theme}${reduced ? ' with reduced motion' : ''}`;
        await show(page, 'quiz');
        await page.mouse.move(0, 0);
        await verify(page, label, reading);
        if (width >= 3000) assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('.exam-body')).gridTemplateColumns.split(' ').length), 2, `${label}: the exam has one pane`);
        if (shoot) {
          const file = path.join(evidence, `practice-exam-${width}-${theme}${reduced ? '-reduced' : ''}.png`);
          await page.screenshot({ path: file, fullPage: true });
          shots.push(path.basename(file));
        }
      }
      const missing = requiredReading.filter(group => !reading.groups.has(group));
      assert.deepEqual(missing, [], `reading text was never measured at ${width}`);
      assert.deepEqual(errors, []);
      return reading.worst;
    } finally { await context.close(); }
  };
  const worstReading = [];
  for (const [width, height] of sizes.concat([[360, 740]])) worstReading.push(await capture(width, height, { reduced: false, shoot: shotWidths.has(width) }));
  for (const [width, height] of [[390, 844], [1440, 900]]) await capture(width, height, { reduced: true, shoot: true });
  await writeFile(path.join(evidence, 'display-verification.json'), JSON.stringify({ samples, screenshots: shots }, null, 2));
  console.log(`PASS: no zoom at 8 widths, fluid type, wider content and columns at 2560 to 5120, wide Practice test and Tutor panes with 66-character reading text, single-row phone navigation, AA contrast of all visible text in two themes and ${pages.length + 1} pages at every width, focus rings of 3:1, the motion control matching the page, adaptive canvas, 44 px touch targets, ${shots.length} settled screenshots (reading text overshoot at most ${Math.max(...worstReading).toFixed(1)}px).`);
} finally {
  await browser?.close();
  await harness.close();
}

import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { chromium, root, startDemoHarness } from './demo-provider.mjs';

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

async function open(browser, width, height, options = {}) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 1, reducedMotion: 'no-preference', ...options });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (message.type() === 'error' && /Content Security Policy/.test(message.text())) errors.push(message.text()); });
  await page.goto(harness.url);
  await page.bringToFront();
  await page.locator('#setup-notice').getByRole('button', { name: 'Set up connection' }).waitFor();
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
      const study = getComputedStyle(document.querySelector('.study-grid')).gridTemplateColumns;
      const art = document.querySelector('.studio-art').getBoundingClientRect();
      const body = parseFloat(getComputedStyle(document.body).fontSize);
      const texts = Array.from(document.querySelectorAll('body *')).filter(node => node.offsetParent && !node.closest('[aria-hidden="true"]') && Array.from(node.childNodes).some(child => child.nodeType === 3 && child.textContent.trim())).map(node => ({ name: node.tagName.toLowerCase() + (node.id ? '#' + node.id : '') + '.' + String(node.className).split(' ').join('.'), size: parseFloat(getComputedStyle(node).fontSize) }));
      const smallest = texts.reduce((least, item) => (item.size < least.size ? item : least), { size: 99, name: 'none' });
      const widest = Array.from(document.querySelectorAll('.answer-text, .home-intro, .source-item p, .answer-empty p, .material-section p, .quiz-solution p, .page-heading > p')).filter(node => node.offsetParent).map(node => {
        const probe = document.createElement('span');
        probe.style.cssText = 'display:inline-block;width:66ch;height:0';
        node.append(probe);
        const limit = probe.getBoundingClientRect().width;
        probe.remove();
        return node.getBoundingClientRect().width - limit;
      });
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
        overMeasure: Math.max(-1, ...widest),
      };
    });
    sample.movingLayers = last.filter((matrix, index) => matrix !== first[index]).length;
    assert.ok(sample.zooms.every(zoom => zoom === '1'), `zoom other than 1 above main at ${width}: ${sample.zooms}`);
    assert.ok(sample.body >= 16 && sample.body <= 20, `body text ${sample.body}px at ${width}`);
    assert.ok(sample.smallest.size >= 12 - 0.01, `text below 12px at ${width}: ${sample.smallest.size} in ${sample.smallest.name}`);
    assert.ok(sample.overMeasure <= 1, `reading text wider than 66 characters at ${width}`);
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
      for (const target of ['tutor', 'quiz', 'materials', 'notes', 'history', 'settings']) {
        await show(page, target);
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, `horizontal scroll on ${target} at ${width}`);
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
    const meter = await page.locator('#fuel-meter').evaluate(node => ({ live: node.getAttribute('aria-live'), cls: node.className, empty: node.childNodes.length === 0, width: node.getBoundingClientRect().width, height: node.getBoundingClientRect().height }));
    assert.deepEqual({ live: meter.live, cls: meter.cls, empty: meter.empty }, { live: 'polite', cls: 'fuel-meter', empty: true });
    assert.ok(meter.width <= 1 && meter.height <= 1, 'The empty usage meter takes space.');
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
      const focus = await page.evaluate(() => { document.getElementById('ask-button').focus(); return getComputedStyle(document.getElementById('ask-button')).outlineStyle; });
      assert.notEqual(focus, 'none');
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
    await page.locator('#setup-notice').getByRole('button', { name: 'Set up connection' }).waitFor();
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
    }
    await context.close();
    const reduced = await open(browser, 1440, 900, { reducedMotion: 'reduce' });
    assert.equal(await reduced.page.evaluate(() => document.documentElement.dataset.motion), 'reduced');
    assert.equal(await reduced.page.evaluate(() => studyDisplay.canvas.running()), false);
    await reduced.page.selectOption('#motion-select', 'full');
    assert.equal(await reduced.page.evaluate(() => document.documentElement.dataset.motion), 'reduced', 'The system reduced-motion setting was overridden.');
    assert.equal(await reduced.page.locator('.art-book').evaluate(node => node.getAnimations().length), 0);
    assert.equal(await reduced.page.locator('.knowledge-cube').evaluate(node => getComputedStyle(node).animationName), 'none');
    await reduced.page.emulateMedia({ reducedMotion: 'no-preference' });
    await reduced.page.waitForFunction(() => document.documentElement.dataset.motion === 'full');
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

  // 6. Touch screens get 44 px targets; every other pointer gets at least 24 px.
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
        }).filter(item => item.width && item.height && (item.height < floor - 0.5 || item.width < 24));
      }, minimum);
      assert.deepEqual(small, [], `${label} targets below ${minimum}px on ${target}`);
    }
    await context.close();
  }
  console.log('Touch targets pass.');

  // 7. Screenshots of Home, Practice test and Tutor in both themes at five widths.
  const shots = [];
  for (const [width, height] of sizes.filter(([width]) => shotWidths.has(width))) {
    const { context, page } = await open(browser, width, height, { reducedMotion: 'reduce' });
    for (const theme of themes) {
      await page.evaluate(value => studyDisplay.setTheme(value), theme);
      for (const [name, target] of [['home', 'study'], ['practice-test', 'quiz'], ['tutor', 'tutor']]) {
        await show(page, target);
        await page.mouse.move(0, 0);
        const file = path.join(evidence, `${name}-${width}-${theme}.png`);
        await page.screenshot({ path: file, fullPage: true });
        shots.push(path.basename(file));
      }
    }
    await context.close();
  }
  await writeFile(path.join(evidence, 'display-verification.json'), JSON.stringify({ samples, screenshots: shots }, null, 2));
  console.log(`PASS: no zoom at 7 widths, fluid type, wider content and columns at 2560 to 5120, two themes with AA contrast, three motion levels, adaptive canvas, touch targets, ${shots.length} screenshots.`);
} finally {
  await browser?.close();
  await harness.close();
}

// First-run behaviour against the packaged Rust service: an empty start, sample notes as a choice,
// Home first, the phone layout, plain words, retrying missed practice questions, the text size
// control and the page finder. A labelled local fixture stands in for the model; no cloud call is made.
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { chromium, root, startDemoHarness, fixtureName, fixtureModel, sourceTitle, sourceText, expectedAnswer, paraphrasedAnswer, wrongAnswer } from './demo-provider.mjs';

const evidence = process.env.STUDY_COACH_FIRST_RUN_EVIDENCE || path.join(root, 'target', 'first-run');
await mkdir(evidence, { recursive: true });
const checks = [];
const check = name => checks.push(name);
const errors = [];
const harness = await startDemoHarness();
let old;
let browser;
const bundled = JSON.parse(await readFile(path.join(root, 'data', 'notes.json'), 'utf8')).sources;

async function open(width, height, url = harness.url, options = {}) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 1, reducedMotion: 'reduce', ...options });
  context.setDefaultTimeout(15000);
  const page = await context.newPage();
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(url);
  await page.waitForFunction(() => document.getElementById('version')?.textContent && window.studyDisplay);
  return { context, page };
}
const phoneNav = (page, name) => page.evaluate(target => navigate(target), name);
const shot = (page, name) => page.screenshot({ path: path.join(evidence, `${name}.png`) });
const documentTop = (page, selector) => page.locator(selector).first().evaluate(node => node.getBoundingClientRect().top + scrollY);

try {
  browser = await chromium.launch({ headless: true, ...(process.platform === 'win32' ? { channel: 'msedge' } : {}) });

  // ---------- a. Start empty; samples are a choice ----------
  assert.deepEqual((await harness.api('/api/state')).sources, [], 'A new workspace has no notes.');
  {
    const { context, page } = await open(1440, 900);
    assert.equal(await page.locator('#note-count').innerText(), '0');
    assert.match(await page.locator('#guide-step-title').innerText(), /Connect your study model/, 'With no model the tour shows the model step.');
    await shot(page, 'home-1440-empty');
    await page.locator('#context-sources').getByRole('button', { name: 'Try it with sample notes' }).waitFor();
    await page.locator('#question').fill('What is a unit test?');
    await page.locator('#ask-button').click();
    await page.locator('#answer-error').getByText(/Add some notes first/).waitFor();
    check('A new workspace starts with no notes and says what to do');

    await harness.api('/api/connections', { provider: 'custom', name: fixtureName, model: fixtureModel, endpoint: harness.endpoint, api_key: '' });
    await page.reload();
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    await page.locator('#guide-step-title').filter({ hasText: 'Bring in your course material' }).waitFor();
    check('With a model and no notes the tour shows the notes step');

    await phoneNav(page, 'notes');
    await page.locator('#note-list').getByRole('button', { name: 'Try it with sample notes' }).click();
    await page.locator('#note-count').filter({ hasText: String(bundled.length) }).waitFor();
    assert.equal(await page.locator('#remove-samples').isVisible(), true);
    assert.equal(await page.locator('.note-detail .sample-tag').count(), bundled.length);
    assert.ok((await harness.api('/api/state')).sources.every(source => source.sample === true));
    await phoneNav(page, 'study');
    await page.locator('#workspace-guide').waitFor({ state: 'hidden' });
    check('Sample notes come in with one click, are tagged Sample, and fold the tour away');

    await harness.api('/api/sources', { title: sourceTitle, text: sourceText });
    await page.reload();
    await page.locator('#note-count').filter({ hasText: String(bundled.length + 1) }).waitFor();
    // Sample notes are listed with their tag but never ticked on their own, in Practice and in Study materials.
    for (const [name, prefix] of [['quiz', 'quiz'], ['materials', 'material']]) {
      await phoneNav(page, name);
      await page.locator(`#${prefix}-source-options input`).first().waitFor({ state: 'attached' });
      const ticks = await page.locator(`#${prefix}-source-options .source-choice`).evaluateAll(rows => rows.map(row => ({ checked: row.querySelector('input').checked, sample: Boolean(row.querySelector('.sample-tag')) })));
      assert.equal(ticks.length, bundled.length + 1);
      assert.equal(ticks.filter(row => row.sample).length, bundled.length, 'Sample notes keep the Sample tag in the picker.');
      assert.deepEqual(ticks.filter(row => row.checked), [{ checked: true, sample: false }], 'Only the learner\'s own note is ticked by default.');
      assert.equal(await page.locator(`#${prefix}-source-count`).innerText(), `Using 1 of ${bundled.length + 1} notes`);
    }
    check('Sample notes stay unticked by default in Practice and Study materials; the learner\'s own note is ticked');
    await phoneNav(page, 'notes');
    await shot(page, 'notes-1440-samples');
    await page.locator('#remove-samples').click();
    await page.locator('#note-count').filter({ hasText: /^1$/ }).waitFor();
    const afterRemoval = await harness.api('/api/state');
    assert.deepEqual(afterRemoval.sources.map(source => source.title), [sourceTitle]);
    assert.equal(await page.locator('#remove-samples').isVisible(), false);
    check('One click removes the sample notes and keeps the learner\'s own');
    await context.close();
  }
  {
    const directory = await mkdtemp(path.join(os.tmpdir(), 'study-coach-old-'));
    await mkdir(path.join(directory, 'data'));
    await writeFile(path.join(directory, 'data', 'sources.json'), JSON.stringify({ title: 'Computing study notes', sources: [...bundled, { id: 'U1', title: 'My heart notes', text: 'The aortic valve keeps blood moving one way.' }], next_source_id: 2 }));
    old = await startDemoHarness({ temporary: directory });
    const state = await old.api('/api/state');
    assert.equal(state.sources.length, bundled.length + 1, 'An existing workspace keeps every note.');
    assert.equal(state.sources.filter(source => source.sample).length, bundled.length);
    const removed = await old.api('/api/sources/sample', undefined, 'DELETE');
    assert.deepEqual(removed.sources.map(source => source.title), ['My heart notes']);
    check('An existing workspace keeps its notes and can remove the unchanged samples');
    await old.close();
    old = null;
  }

  // ---------- d. Home first, the tour follows the app ----------
  for (const [width, height] of [[390, 844], [768, 1024], [1440, 900], [3840, 2160]]) {
    const { context, page } = await open(width, height);
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    await page.locator('#workspace-guide-toggle').waitFor();
    assert.equal(await page.locator('#workspace-guide').isHidden(), true, `The tour folds away when a model is ready and a note exists (${width})`);
    const question = await documentTop(page, '#question-form');
    for (const selector of ['#workspace-guide-toggle', '.study-heading', '.answer-column', '.context-panel']) {
      assert.ok(question <= await documentTop(page, selector), `The question box comes before ${selector} at ${width}`);
    }
    const box = await page.locator('#question').boundingBox();
    assert.ok(box.y + box.height <= height, `The question field ends inside the first screen at ${width}`);
    if (width === 390 || width === 1440) await shot(page, `home-${width}`);
    await context.close();
  }
  check('The question box is the first thing on Home at 390, 768, 1440 and 3840 wide');
  {
    const { context, page } = await open(1440, 900);
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    await page.locator('#workspace-guide-toggle').click();
    await page.locator('#guide-step-title').filter({ hasText: 'Test what you remember' }).waitFor();
    assert.equal(await page.locator('#guide-skip').isVisible(), true);
    await page.locator('#guide-skip').click();
    await page.locator('#workspace-guide').waitFor({ state: 'hidden' });
    assert.equal((await harness.api('/api/state')).guide_visible, false);
    await harness.api('/api/guide-preference', { visible: true });
    check('The tour opens on the next step, can be skipped, and the choice is saved');

    await page.reload();
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    await page.locator('#question').fill('What does a unit test check?');
    await page.locator('#ask-button').click();
    await page.locator('#answer-text').getByText(/A unit test checks/).waitFor();
    await page.waitForFunction(() => { const top = document.getElementById('answer-card').getBoundingClientRect().top; return top >= 0 && top < innerHeight; });
    await context.close();
    const phone = await open(390, 844);
    await phone.page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    await phone.page.locator('#question').fill('What does a unit test check?');
    await phone.page.locator('#ask-button').click();
    await phone.page.locator('#answer-text').getByText(/A unit test checks/).waitFor();
    await phone.page.waitForFunction(() => { const top = document.getElementById('answer-card').getBoundingClientRect().top; return top >= 0 && top < innerHeight / 2; });
    await shot(phone.page, 'home-390-answer');
    await phone.context.close();
    check('When an answer arrives the page brings it into view, at desktop and phone width');
  }

  // ---------- e. Phone layout ----------
  {
    const { context, page } = await open(390, 844, harness.url, { hasTouch: true, isMobile: true });
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    const bars = await page.evaluate(() => {
      const box = selector => document.querySelector(selector).getBoundingClientRect();
      const tabs = [...document.querySelectorAll('.nav-item')].filter(node => node.offsetParent !== null).map(node => node.innerText.trim());
      return { sidebar: box('.sidebar'), topbar: box('.topbar'), tabs, vh: innerHeight };
    });
    assert.deepEqual(bars.tabs, ['Home', 'Practice test', 'Study materials', 'My notes', 'More']);
    assert.ok(Math.abs(bars.sidebar.bottom - bars.vh) < 1, 'The tab bar sits at the bottom of the screen');
    assert.ok(bars.topbar.height <= 64, `One compact top bar, ${bars.topbar.height}px`);
    assert.ok(bars.sidebar.height + bars.topbar.height <= bars.vh * 0.2);
    check('Phone: one compact top bar and a bottom tab bar of five main pages');

    await page.locator('#nav-more').tap();
    await page.locator('#topbar-menu').waitFor({ state: 'visible' });
    assert.equal(await page.locator('#close-app').isVisible(), true);
    await page.locator('#close-app').tap();
    assert.equal(await page.locator('#close-confirm-cancel').evaluate(node => node === document.activeElement), true);
    await page.getByText('Close Study Coach?').waitFor();
    await page.locator('#close-confirm-cancel').tap();
    assert.equal((await fetch(`${harness.url}api/state`)).status, 200);
    await page.locator('#menu-toggle').tap();
    await page.locator('.menu-page', { hasText: 'Models' }).tap();
    await page.locator('#page-settings').waitFor({ state: 'visible' });
    assert.equal(await page.locator('#nav-more').evaluate(node => node.classList.contains('active')), true);
    check('Phone: closing sits in the menu and asks first with Cancel focused');

    const small = [];
    const reach = [];
    const mainActions = { study: '#ask-button', quiz: '#start-quiz', materials: '#generate-material', notes: '#save-note', tutor: '#tutor-send', settings: '#models-refresh' };
    for (const name of ['study', 'tutor', 'quiz', 'materials', 'notes', 'history', 'settings']) {
      await phoneNav(page, name);
      await page.locator(`#page-${name}`).waitFor({ state: 'visible' });
      for (const details of await page.locator(`#page-${name} details`).all()) await details.evaluate(node => { node.open = true; });
      const found = await page.evaluate(({ page: pageName, action }) => {
        const section = document.getElementById('page-' + pageName);
        const targets = [...section.querySelectorAll('button, select, summary, a[href], textarea, input:not([type="checkbox"]):not([type="radio"]):not([type="file"]):not([type="hidden"]), label.file-button, label.source-choice, label.quiz-choice')]
          .filter(node => node.checkVisibility() && !node.closest('[aria-hidden="true"], .guide-sr-only') && !node.closest('p, li > span'));
        const tooSmall = targets.map(node => ({ name: node.tagName.toLowerCase() + (node.id ? '#' + node.id : '') + '.' + String(node.className).split(' ').join('.') + ' ' + node.textContent.trim().slice(0, 24), box: node.getBoundingClientRect() }))
          .filter(item => item.box.height < 43.5 || item.box.width < 43.5).map(item => `${item.name} ${Math.round(item.box.width)}x${Math.round(item.box.height)}`);
        const button = action ? document.querySelector(action) : null;
        const bottom = button ? button.getBoundingClientRect().bottom + scrollY : 0;
        return { tooSmall, bottom, vh: innerHeight, scrollWidth: document.documentElement.scrollWidth, width: innerWidth };
      }, { page: name, action: mainActions[name] });
      small.push(...found.tooSmall.map(item => `${name}: ${item}`));
      if (mainActions[name]) reach.push([name, found.bottom, found.vh]);
      assert.ok(found.scrollWidth <= found.width, `${name} scrolls sideways on a phone`);
      if (['study', 'quiz', 'notes'].includes(name)) await shot(page, `${name}-390`);
    }
    assert.deepEqual(small, [], `Tap targets under 44 px:\n${small.join('\n')}`);
    check('Phone: every tap target on every page is at least 44 px');
    for (const [name, bottom, vh] of reach) assert.ok(bottom <= vh * 2 - 120, `${name}: the main action sits ${Math.round(bottom)}px down, more than one screen of scrolling`);
    check('Phone: each page reaches its main action within one screen of scrolling');
    await context.close();
  }

  // ---------- f. Plain words ----------
  {
    const { context, page } = await open(1440, 900);
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    const banned = /Model ID|Chat completions|Key needed|Provider HTTP|endpoint|\btokens?\b|OpenAI-compatible|HTTP \d|\b429\b|\\\\\?\\|[A-Z]:\\|evaluation|unit tests and integration/i;
    for (const name of ['study', 'tutor', 'quiz', 'materials', 'notes', 'history', 'settings']) {
      await phoneNav(page, name);
      for (const details of await page.locator(`#page-${name} details`).all()) await details.evaluate(node => { node.open = true; });
      await page.waitForTimeout(150);
      const words = await page.evaluate(pageName => {
        const section = document.getElementById('page-' + pageName);
        const attributes = [...section.querySelectorAll('[placeholder], [aria-label], [title]')].flatMap(node => [node.getAttribute('placeholder'), node.getAttribute('aria-label'), node.getAttribute('title')]).filter(Boolean);
        const options = [...section.querySelectorAll('option')].map(node => node.textContent);
        return [section.innerText, ...attributes, ...options].join('\n');
      }, name);
      const found = words.match(banned);
      assert.equal(found, null, `Developer wording on ${name}: ${found ? JSON.stringify(words.slice(Math.max(0, found.index - 50), found.index + 50)) : ''}`);
    }
    await page.locator('#question').evaluate(node => node.scrollIntoView());
    check('No developer wording on any page: model ID, chat completions URL, key needed, status codes, endpoints, raw tokens, drive paths');
    await context.close();
  }

  // ---------- g. Practice results ----------
  {
    const { context, page } = await open(1440, 900);
    await page.locator('#connection-status').filter({ hasText: /models? ready/ }).waitFor({ state: 'attached' });
    await phoneNav(page, 'quiz');
    await page.locator('#quiz-topic').fill('Unit tests');
    await page.locator('#quiz-count').fill('3');
    await shot(page, 'quiz-1440-setup');
    await page.locator('#start-quiz').click();
    await page.locator('#quiz-question').filter({ hasText: 'Practice 1' }).waitFor();
    await page.locator('#quiz-answer').fill(paraphrasedAnswer);
    await page.locator('#check-quiz-answer').click();
    await page.locator('#next-quiz-question').waitFor({ state: 'visible' });
    await page.locator('#next-quiz-question').click();
    await page.locator('#quiz-question').filter({ hasText: 'Practice 2' }).waitFor();
    await page.locator('#quiz-answer').fill(wrongAnswer);
    await page.locator('#check-quiz-answer').click();
    await page.locator('#next-quiz-question').waitFor({ state: 'visible' });
    await page.locator('#next-quiz-question').click();
    await page.locator('#quiz-question').filter({ hasText: 'Practice 3' }).waitFor();
    await page.locator('#see-quiz-solution').click();
    await page.locator('#next-quiz-question').waitFor({ state: 'visible' });
    await page.locator('#next-quiz-question').click();
    await page.locator('#quiz-summary').waitFor({ state: 'visible' });
    const summary = await page.locator('#quiz-summary-results').innerText();
    assert.match(summary, /Your answer: It makes coffee\./);
    assert.match(summary, /You looked at the solution\./);
    assert.equal((summary.match(/The right answer: A unit test checks one function in isolation\./g) || []).length, 2, 'Every missed question shows the right answer');
    assert.equal(await page.locator('.summary-result.incorrect .citation').count(), 2, 'Missed questions show the passage behind the answer');
    await shot(page, 'quiz-1440-results');
    const quizCalls = harness.calls.filter(call => call.kind === 'quiz').length;
    await page.locator('#retry-missed').click();
    await page.locator('#quiz-question').filter({ hasText: 'Practice 2' }).waitFor();
    assert.equal(await page.locator('#quiz-progress-label').innerText(), '1 / 2');
    await page.locator('#quiz-answer').fill(expectedAnswer);
    await page.locator('#check-quiz-answer').click();
    await page.locator('#next-quiz-question').waitFor({ state: 'visible' });
    await page.locator('#next-quiz-question').click();
    await page.locator('#quiz-question').filter({ hasText: 'Practice 3' }).waitFor();
    await page.locator('#quiz-answer').fill(expectedAnswer);
    await page.locator('#check-quiz-answer').click();
    await page.locator('#next-quiz-question').click();
    await page.locator('#quiz-summary-text').filter({ hasText: '2 of 2 correct' }).waitFor();
    assert.equal(await page.locator('#retry-missed').isHidden(), true);
    assert.equal(harness.calls.filter(call => call.kind === 'quiz').length, quizCalls, 'Retrying the missed questions asks no model for new ones');
    check('Retry the ones I missed starts a round with only the missed questions, and every miss shows the right answer');
    await context.close();
  }

  // ---------- extras: text size and the page finder ----------
  {
    const { context, page } = await open(1440, 900);
    const size = () => page.evaluate(() => parseFloat(getComputedStyle(document.querySelector('.answer-empty p')).fontSize));
    const normal = await size();
    await page.selectOption('#size-select', 'large');
    assert.ok(await size() > normal * 1.1, 'Larger text is larger');
    assert.equal(await page.evaluate(() => document.documentElement.dataset.textSize), 'large');
    await page.reload();
    assert.equal(await page.locator('#size-select').inputValue(), 'large', 'The text size is remembered');
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    await page.selectOption('#size-select', 'small');
    assert.ok(await size() < normal, 'Smaller text is smaller');
    await page.selectOption('#size-select', 'default');
    assert.equal(await page.evaluate(() => document.documentElement.hasAttribute('data-text-size')), false);
    check('Text size: smaller, default and larger, remembered after a reload');

    const opener = page.locator('#open-navigator');
    for (const word of ['quota', 'limit', 'usage', 'reset', 'privacy', 'keys', 'delete', 'remove', 'cards', 'flashcards', 'export', 'help', 'tour', 'notes', 'upload', 'dark', 'text size']) {
      await opener.click();
      await page.locator('#navigator-search').fill(word);
      assert.ok(await page.locator('#navigator-options li').count() > 0, `The page finder understands "${word}"`);
      await page.keyboard.press('Escape');
      if (await page.locator('#workspace-navigator').isVisible()) await page.keyboard.press('Escape'); // a search box clears itself on the first Escape
      await page.locator('#workspace-navigator').waitFor({ state: 'hidden', timeout: 3000 }).catch(() => { throw new Error(`The finder stayed open after "${word}"`); });
    }
    await opener.click();
    await page.locator('#navigator-search').fill('quota');
    await page.keyboard.press('Enter');
    await page.locator('#page-settings').waitFor({ state: 'visible' });
    assert.equal(await page.locator('#refresh-heading').evaluate(node => { const top = node.getBoundingClientRect().top; return top >= 0 && top < innerHeight; }), true, 'A section result scrolls to its section');
    await opener.click();
    await page.locator('#navigator-search').fill('zzzz');
    assert.match(await page.locator('#navigator-empty').innerText(), /notes.*practice test.*models/);
    await page.keyboard.press('Escape');
    check('The page finder understands everyday words and opens sections, not only pages');
    await context.close();
  }

  assert.deepEqual(errors, []);
  await writeFile(path.join(evidence, 'first-run-verification.json'), JSON.stringify({ checks, screenshots: evidence }, null, 2));
  console.log(`PASS: ${checks.length} first-run checks; empty start, samples as a choice, Home first, phone layout, plain words, retry missed, text size, page finder.`);
  console.log(`Evidence: ${evidence}`);
} finally {
  await browser?.close();
  await old?.close();
  await harness.close();
}

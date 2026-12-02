// Exercise Home against the packaged Rust service with temporary app data.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { chromium, root, startDemoHarness } from './demo-provider.mjs';

const evidence = path.join(root, 'target', 'home-guide-navigation');
await mkdir(evidence, { recursive: true });
const harness = await startDemoHarness();
const errors = [];
const checks = [];
const displays = [];
let browser;

function watch(context) {
  context.on('page', page => page.on('pageerror', error => errors.push(error.message)));
  context.on('request', request => {
    const target = new URL(request.url());
    if (['http:', 'https:'].includes(target.protocol) && target.hostname !== '127.0.0.1') {
      errors.push('Unexpected non-loopback request to ' + target.hostname);
    }
  });
}

async function atPage(page, view, focusTitle = false) {
  const hash = view === 'study' ? 'home' : view;
  await page.waitForURL(url => url.hash === '#' + hash);
  await page.locator('#page-' + view).waitFor({ state:'visible' });
  const active = page.locator('.nav-item[aria-current="page"]');
  assert.equal(await active.count(), 1, 'Exactly one current navigation item');
  assert.equal(await active.getAttribute('data-page'), view);
  if (focusTitle) {
    await page.waitForFunction(id => document.activeElement?.id === id, view + '-title', {polling:100});
  }
}

async function clickNav(page, view) {
  await page.locator('.nav-item[data-page="' + view + '"]').click();
  await atPage(page, view, true);
}

async function savePreference(page, button, visible) {
  const saved = page.waitForResponse(response =>
    new URL(response.url()).pathname === '/api/guide-preference' && response.request().method() === 'POST');
  await page.locator(button).click();
  assert.equal((await saved).status(), 200);
  assert.equal((await harness.api('/api/state')).guide_visible, visible);
}

const steps = [
  ['connect','settings'], ['notes','notes'], ['practice','quiz'], ['materials','materials'],
];

async function inspectArt(page, scene) {
  const asset = '/guide-art/' + scene + '.svg';
  await page.waitForFunction(target => {
    const image = document.getElementById('guide-image');
    return image?.complete && image.naturalWidth > 0 && new URL(image.currentSrc).pathname === target;
  }, asset, {polling:100});
  const response = await page.request.get(new URL(asset,harness.url).href);
  assert.equal(response.status(), 200);
  assert.match(response.headers()['content-type'], /^image\/svg\+xml/i);
  const sample = await page.locator('#guide-image').evaluate(async image => {
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = 144;
    canvas.height = 96;
    const context = canvas.getContext('2d', {willReadFrequently:true});
    context.drawImage(image,0,0,canvas.width,canvas.height);
    const {data} = context.getImageData(0,0,canvas.width,canvas.height);
    const colors = new Set();
    for (let i=0; i<data.length; i+=4) {
      if (data[i+3]) colors.add((data[i]<<16) | (data[i+1]<<8) | data[i+2]);
    }
    const digest = await crypto.subtle.digest('SHA-256', data);
    return {colors:colors.size, digest:[...new Uint8Array(digest)].map(value => value.toString(16).padStart(2,'0')).join('')};
  });
  assert.ok(sample.colors > 8, 'Expected rendered illustration detail for ' + scene);
  return sample.digest;
}

async function checkDisplay(width, height) {
  const context = await browser.newContext({viewport:{width,height}, deviceScaleFactor:1, reducedMotion:'reduce'});
  try {
    watch(context);
    const page = await context.newPage();
    await page.goto(harness.url + '#home');
    const guide = page.locator('#workspace-guide');
    await guide.waitFor({state:'visible'});
    await inspectArt(page,'connect');
    const next = page.locator('#guide-next');
    await next.scrollIntoViewIfNeeded();
    const hit = await next.evaluate(button => {
      const b = button.getBoundingClientRect();
      return button.contains(document.elementFromPoint(b.x+b.width/2,b.y+b.height/2));
    });
    assert.equal(hit,true,'Guide navigation must be usable at width ' + width);
    await next.click();
    await inspectArt(page,'notes');
    await page.locator('#guide-back').click();
    await inspectArt(page,'connect');
    const layout = await guide.evaluate(section => {
      const r = section.getBoundingClientRect();
      const image = section.querySelector('img').getBoundingClientRect();
      return {
        viewport:[innerWidth,innerHeight],
        overflows:document.documentElement.scrollWidth > innerWidth,
        clipped: r.left < -1 || r.right > innerWidth+1 || section.scrollWidth > section.clientWidth+1,
        artWidth:image.width, artHeight:image.height,
        reducedMotion:matchMedia('(prefers-reduced-motion: reduce)').matches,
        loopingAnimations:section.getAnimations({subtree:true}).filter(a => a.playState==='running' && a.effect?.getTiming().iterations===Infinity).length,
      };
    });
    assert.deepEqual(layout.viewport,[width,height]);
    assert.ok(!layout.overflows && !layout.clipped,'Viewport or guide overflow at ' + width);
    assert.ok(layout.artWidth>0 && layout.artHeight>0,'Guide art must be shown at ' + width);
    assert.ok(layout.reducedMotion && layout.loopingAnimations===0,'Reduced-motion guide at ' + width);
    // The full viewport PNG proves these are browser-rasterized native pixels.
    const filename = 'home-guide-' + width + '.png';
    await guide.evaluate(node => node.scrollIntoView({block:'start',behavior:'instant'}));
    const pixels = await page.screenshot({path:path.join(evidence,filename), timeout:60000});
    assert.deepEqual([pixels.readUInt32BE(16),pixels.readUInt32BE(20)],[width,height]);
    displays.push({...layout,file:filename});
  } finally {
    await context.close();
  }
}

try {
  assert.equal((await harness.api('/api/state')).guide_visible,true,'A new workspace opens the guide');
  browser = await chromium.launch({headless:true, ...(process.platform==='win32'?{channel:'msedge'}:{})});
  const context = await browser.newContext({viewport:{width:1500,height:970}});
  watch(context);
  const page = await context.newPage();
  await page.goto(harness.url);
  const guide = page.locator('#workspace-guide');
  await guide.waitFor({state:'visible'});
  await atPage(page,'study');
  assert.equal(await page.getByRole('link',{name:'Home',exact:true}).count(),1);
  assert.equal(await page.locator('.guide-chapter').count(),steps.length);
  const firstTitle = await page.locator('#guide-step-title').innerText();
  await page.locator('#guide-next').click();
  await inspectArt(page,'notes');
  assert.notEqual(await page.locator('#guide-step-title').innerText(),firstTitle);
  await page.locator('#guide-back').click();
  await inspectArt(page,'connect');
  assert.equal(await page.locator('#guide-step-title').innerText(),firstTitle);
  const illustrations = new Set();
  for (const [index,[scene,view]] of steps.entries()) {
    await page.locator('.guide-chapter[data-guide-step="' + index + '"]').click();
    illustrations.add(await inspectArt(page,scene));
    await page.locator('#guide-destination').click();
    await atPage(page,view,true);
    await clickNav(page,'study');
  }
  assert.equal(illustrations.size,4,'The four Rust scenes must render distinct artwork');
  checks.push('Four illustrated guide steps, forward/back and all real destinations');

  await savePreference(page,'#guide-preference',false);
  await guide.waitFor({state:'hidden'});
  await page.locator('#workspace-guide-toggle').click();
  await guide.waitFor({state:'visible'});
  assert.equal((await harness.api('/api/state')).guide_visible,false,'Replay preserves the startup choice');
  await page.reload();
  await page.locator('#workspace-guide-toggle:enabled').waitFor({state:'visible'});
  await guide.waitFor({state:'hidden'});
  const oldOrigin = new URL(harness.url).origin;
  await harness.restart();
  assert.notEqual(new URL(harness.url).origin,oldOrigin,'Restart must exercise another app port');
  assert.equal((await harness.api('/api/state')).guide_visible,false);
  await page.goto(harness.url + '#home');
  await page.locator('#workspace-guide-toggle:enabled').waitFor({state:'visible'});
  assert.equal(await guide.isVisible(),false);
  await page.locator('#workspace-guide-toggle').click();
  await guide.waitFor({state:'visible'});
  await savePreference(page,'#guide-preference',true);
  await page.reload();
  await guide.waitFor({state:'visible'});
  await page.locator('.guide-chapter[data-guide-step="3"]').click();
  await savePreference(page,'#guide-next',false);
  await guide.waitFor({state:'hidden'});
  checks.push('Hide, manual replay, reload, new-port restart, re-enable and finish');

  await page.goto(harness.url + '#notes');
  await atPage(page,'notes');
  await clickNav(page,'history');
  await page.goBack();
  await atPage(page,'notes');
  await page.goForward();
  await atPage(page,'history');
  await page.reload();
  await atPage(page,'history');
  await page.goto(harness.url + '#study');
  await atPage(page,'study');
  checks.push('Direct links, legacy Home link, browser Back/Forward and hard reload');

  const opener = page.locator('#open-navigator');
  const search = page.locator('#navigator-search');
  const dialog = page.locator('#workspace-navigator');
  await opener.focus();
  await page.keyboard.press('Control+k');
  await dialog.waitFor({state:'visible'});
  assert.equal(await search.evaluate(node => node === document.activeElement),true);
  const before = await search.getAttribute('aria-activedescendant');
  await page.keyboard.press('ArrowDown');
  const after = await search.getAttribute('aria-activedescendant');
  assert.ok(after && before!==after,'ArrowDown changes the active destination');
  await page.keyboard.press('ArrowUp');
  assert.equal(await search.getAttribute('aria-activedescendant'),before);
  await page.keyboard.press('Escape');
  await dialog.waitFor({state:'hidden'});
  assert.equal(await opener.evaluate(node => node === document.activeElement),true);
  await opener.click();
  await search.fill('exam');
  await page.keyboard.press('Enter');
  await atPage(page,'quiz',true);
  await dialog.waitFor({state:'hidden'});
  checks.push('Keyboard page finder, filtered navigation, escape and restored focus');
  await context.close();

  await harness.api('/api/guide-preference',{visible:true});
  for (const [width,height] of [[390,844],[5120,2880],[7680,4320]]) await checkDisplay(width,height);
  assert.deepEqual(harness.calls,[]);
  assert.deepEqual(errors,[]);
  await writeFile(path.join(evidence,'verification.json'),JSON.stringify({checks,displays,modelRequests:0,browserErrors:errors},null,2)+'\n');
  console.log('PASS: Home tour, saved preference across ports, navigation history, keyboard page finder, phone and native 5K/8K guide screenshots.');
  console.log('Evidence: '+evidence);
} finally {
  await browser?.close();
  await harness.close();
}

// The Voice room's relay: the browser listens, the tutor answers through the Conductor and the
// browser reads the answer aloud a sentence at a time. The browser's speech features are stand-ins
// so each step can be driven; the real service, the real chat route and a local model stand-in run.
// Push-to-talk dictation records with Edge's fake microphone; only the Groq call itself is answered
// by the test, so no sound leaves this PC.
import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import path from 'node:path';
import { chromium, fixtureModel, fixtureName, startDemoHarness } from './demo-provider.mjs';
import { waitFor } from './fake-live-socket.mjs';
import { FAKE_KEY, holdMicrophone, launchOptions, liveTracks, overflowing, readConversations, releaseMicrophone, stubSpeech, trackMicrophone, voiceFrame, waitForState } from './voice-support.mjs';

const harness = await startDemoHarness({ evidence: process.env.STUDY_COACH_UI_EVIDENCE });
const evidence = harness.evidence;
await mkdir(evidence, { recursive: true });
const checks = [];
const check = name => checks.push(name);
const consoleLines = [];
let browser;
try {
  await harness.api('/api/connections', { provider: 'custom', name: fixtureName, model: fixtureModel, endpoint: harness.endpoint, api_key: '' });
  const note = await harness.api('/api/sources', { title: 'Heart notes', text: 'The heart has four chambers.' });
  const noteId = note.sources.find(source => source.title === 'Heart notes').id;
  const tutorQuestions = () => harness.calls.filter(call => call.kind === 'tutor').map(call => call.question);

  browser = await chromium.launch(launchOptions);
  const open = async (options, size = { width: 1440, height: 1000 }) => {
    const context = await browser.newContext({ viewport: size, permissions: ['microphone'] });
    await context.addInitScript(stubSpeech, options);
    await context.addInitScript(trackMicrophone);
    const page = await context.newPage();
    page.errors = [];
    page.chats = [];
    page.on('pageerror', error => page.errors.push(error.message));
    context.on('console', message => consoleLines.push(`${message.type()}: ${message.text()}`));
    page.on('request', request => { if (request.url().endsWith('/api/chat')) page.chats.push(JSON.parse(request.postData())); });
    await page.goto(`${harness.url}#voice`);
    return { context, page, frame: await voiceFrame(page) };
  };
  const hear = (frame, text, final) => frame.evaluate(([words, isFinal]) => {
    const recognition = window.__speech.recognitions.at(-1);
    recognition.onresult({ resultIndex: 0, results: [Object.assign([{ transcript: words }], { isFinal })] });
  }, [text, final]);
  const speech = frame => frame.evaluate(() => ({ spoken: window.__speech.spoken.slice(), cancelled: window.__speech.cancelled, recognitions: window.__speech.recognitions.length }));

  // Part one: a browser that listens and speaks.
  let { context, page, frame } = await open({ recognition: true });
  await frame.locator('#engine-name').filter({ hasText: 'Relay' }).waitFor();
  assert.match(await frame.locator('#engine-leaves').innerText(), /browser turns your speech into text/);
  assert.equal(await frame.locator('#hands-free').isEnabled(), true);
  assert.equal(await frame.locator('#talk').isEnabled(), true);
  check('the relay is named, says what leaves this computer and both controls are ready');

  await frame.locator('#hands-free').click();
  await waitForState(frame, 'Listening');
  const listening = await frame.evaluate(() => { const recognition = window.__speech.recognitions.at(-1); return { started: recognition.started, continuous: recognition.continuous, interim: recognition.interimResults }; });
  assert.deepEqual(listening, { started: true, continuous: true, interim: true });
  await hear(frame, 'what is a', false);
  await frame.locator('.line.user.interim .said').filter({ hasText: 'what is a' }).waitFor();
  await hear(frame, 'What is a chamber?', true);
  await frame.locator('.line.tutor .said').filter({ hasText: 'Local demonstration fixture reply.' }).waitFor();
  assert.equal(await frame.locator('.line.user .said').innerText(), 'What is a chamber?');
  await waitForState(frame, 'Speaking');
  const first = await speech(frame);
  assert.equal(first.spoken.length, 3, 'the reply is spoken one sentence at a time');
  assert.ok(first.spoken.every(sentence => sentence.length <= 220));
  assert.match(first.spoken.at(-1), /Local demonstration fixture reply\./);
  assert.deepEqual(tutorQuestions(), ['What is a chamber?']);
  assert.equal(page.chats[0].mode, 'voice');
  assert.equal(page.chats[0].ask, 'best');
  assert.equal(page.chats[0].source_ids, undefined);
  check('speech becomes a tutor question and the reply is captioned and spoken sentence by sentence');

  // The learner interrupts by speaking, then with a key.
  await hear(frame, 'wait', false);
  await waitForState(frame, 'Listening');
  assert.equal((await speech(frame)).cancelled > first.cancelled, true, 'speaking stops the voice');
  await hear(frame, 'Tell me more.', true);
  await frame.locator('.line.tutor .said').filter({ hasText: 'Tell me more.' }).waitFor();
  await waitForState(frame, 'Speaking');
  const beforeKey = (await speech(frame)).cancelled;
  await frame.locator('#hands-free').press('Escape');
  await waitForState(frame, 'Listening');
  assert.ok((await speech(frame)).cancelled > beforeKey, 'the Escape key stops the voice');
  assert.equal(page.chats[1].history.best.length, 2, 'the earlier turn travels as history');
  check('the learner can interrupt by speaking and with a key');

  // Reading to the end returns to listening.
  await hear(frame, 'One more thing.', true);
  await waitForState(frame, 'Speaking');
  for (let index = 0; index < 3; index++) await frame.evaluate(() => window.speechSynthesis.finishNext());
  await waitForState(frame, 'Listening');
  const saved = await waitFor(async () => {
    const found = (await readConversations(harness.dataDir)).conversations;
    return found.length === 1 && found[0].turns.length >= 6 ? found : null;
  }, 'the relay transcript');
  assert.equal(saved[0].engine, 'relay');
  assert.equal(saved[0].turns[0].role, 'user');
  assert.equal(saved[0].turns[0].text, 'What is a chamber?');
  assert.equal(saved[0].turns[1].role, 'tutor');
  const usage = await harness.api('/api/usage');
  assert.ok(usage.recent.some(event => event.task === 'voice'), 'the Conductor counted the relay turn as a voice turn');
  check('the transcript is saved and the Conductor counted the turns');

  // Push-to-talk with the browser's recognition.
  await frame.locator('#hands-free').click();
  await waitForState(frame, 'Ready');
  const talk = frame.locator('#talk');
  await frame.locator('#notes summary').click();
  await frame.locator('#notes-list label').filter({ hasText: 'Heart notes' }).locator('input').check();
  await talk.hover();
  await page.mouse.down();
  await waitFor(async () => (await frame.evaluate(() => { const recognition = window.__speech.recognitions.at(-1); return recognition.started && !recognition.continuous; })), 'a one-shot recognition');
  assert.equal(await talk.getAttribute('aria-pressed'), 'true');
  await hear(frame, 'Say it simply.', true);
  await page.mouse.up();
  await frame.locator('.line.tutor .said').filter({ hasText: 'Say it simply.' }).waitFor();
  assert.ok(tutorQuestions().includes('Say it simply.'));
  assert.deepEqual(page.chats.at(-1).source_ids, [noteId]);
  await context.close();
  check('push-to-talk asks one question per hold and names only ticked notes');

  // A browser that cannot read aloud still shows the answer as captions.
  ({ context, page, frame } = await open({ recognition: true, synthesis: false }));
  await frame.locator('#notice-text').filter({ hasText: /cannot read answers aloud/ }).waitFor();
  await frame.locator('#hands-free').click();
  await waitForState(frame, 'Listening');
  await hear(frame, 'Why captions?', true);
  await frame.locator('.line.tutor .said').filter({ hasText: 'Why captions?' }).waitFor();
  await waitForState(frame, 'Listening');
  await context.close();
  check('without speech output the answer is captioned and the page says so');

  // A browser without recognition and no Groq connection cannot hear, and says so plainly.
  ({ context, page, frame } = await open({ recognition: false }));
  await frame.locator('#engine-name').filter({ hasText: 'Relay' }).waitFor();
  assert.equal(await frame.locator('#talk').isDisabled(), true);
  assert.equal(await frame.locator('#hands-free').isDisabled(), true);
  assert.match(await frame.locator('#notice-text').innerText(), /cannot turn speech into words/);
  assert.match(await frame.locator('#notice-text').innerText(), /Groq connection in Models/);
  await context.close();
  check('no recognition and no Groq connection: both controls are off and the page says why');

  // The same browser with a saved Groq connection offers push-to-talk dictation.
  const groq = await harness.api('/api/connections', { provider: 'groq', name: 'Groq test', model: 'llama-test-8b', api_key: FAKE_KEY });
  const groqId = groq.profiles.find(profile => profile.name === 'Groq test').id;
  await harness.api('/api/models/preferences', { enabled: { [groqId]: false } });
  ({ context, page, frame } = await open({ recognition: false }));
  const uploads = [];
  await context.route('**/api/voice/transcribe', async route => {
    uploads.push(JSON.parse(route.request().postData()));
    await route.fulfill({ json: { text: 'Dictated question words' } });
  });
  await page.reload();
  frame = await voiceFrame(page);
  await frame.locator('#engine-name').filter({ hasText: 'Relay' }).waitFor();
  assert.equal(await frame.locator('#hands-free').isDisabled(), true);
  assert.equal(await frame.locator('#talk').isEnabled(), true);
  assert.match(await frame.locator('#notice-text').innerText(), /sends each recording to Groq/);
  assert.match(await frame.locator('#engine-leaves').innerText(), /recording you make goes to Groq/);
  const dictate = frame.locator('#talk');
  await dictate.hover();
  await page.mouse.down();
  await waitForState(frame, 'Listening');
  await frame.waitForTimeout(1200);
  await page.mouse.up();
  await frame.locator('.line.tutor .said').filter({ hasText: 'Dictated question words' }).waitFor();
  assert.equal(uploads.length, 1);
  assert.match(uploads[0].mime, /^audio\//);
  assert.ok(uploads[0].audio_base64.length > 200);
  assert.ok(tutorQuestions().includes('Dictated question words'));
  assert.equal(await frame.locator('.line.user .said').first().innerText(), 'Dictated question words');
  check('without recognition, a saved Groq connection offers push-to-talk dictation');

  // A tap that ends before the browser has opened the microphone records nothing and leaves it closed.
  assert.equal(await liveTracks(frame), 0, 'the finished recording closed its microphone');
  await holdMicrophone(frame);
  await dictate.hover();
  await page.mouse.down();
  await frame.waitForTimeout(150);
  await page.mouse.up();
  await frame.waitForTimeout(150);
  await releaseMicrophone(frame);
  await waitFor(async () => (await liveTracks(frame)) === 0 && (await frame.evaluate(() => window.__mic.streams.length)) === 2, 'the late microphone to be closed again');
  await frame.waitForTimeout(500);
  assert.equal(await liveTracks(frame), 0, 'no microphone stays open after a quick tap');
  assert.equal(await frame.locator('#state-word').innerText(), 'Ready', 'the room does not claim to be recording');
  assert.equal(await frame.locator('#talk').getAttribute('aria-pressed'), 'false');
  assert.equal(uploads.length, 1, 'a tap that recorded nothing sends nothing');
  check('a tap that ends before the microphone opens leaves no microphone open and no stuck Recording state');

  // Press, let go and press again before the first request is answered: only the second press records.
  await holdMicrophone(frame);
  await page.mouse.down();
  await frame.waitForTimeout(100);
  await page.mouse.up();
  await page.mouse.down();
  await frame.waitForTimeout(100);
  await releaseMicrophone(frame);
  await waitForState(frame, 'Listening');
  await frame.waitForTimeout(800);
  assert.equal(await liveTracks(frame), 1, 'only the second press holds a microphone');
  await page.mouse.up();
  await frame.locator('.line.tutor .said').nth(1).waitFor();
  await waitFor(async () => uploads.length === 2, 'the second recording to be sent');
  assert.equal(await liveTracks(frame), 0, 'everything is closed after the recording');
  check('a second press while the first is still waiting never leaves the first microphone open');

  // Saved conversations can be read again and deleted for good, after a second look.
  const kept = (await readConversations(harness.dataDir)).conversations;
  assert.ok(kept.length >= 2, 'the earlier parts saved conversations');
  await frame.locator('#past summary').click();
  await frame.locator('#past-list .past-row').first().waitFor();
  assert.equal(await frame.locator('#past-list .past-row').count(), kept.length);
  assert.equal(await frame.locator('#past-summary').innerText(), String(kept.length));
  const newest = frame.locator('#past-list .past-row').first();
  const doomed = await newest.getAttribute('data-id');
  await newest.getByRole('button', { name: 'Read', exact: true }).click();
  await frame.locator('#past-view .line.user .said').filter({ hasText: 'Dictated question words' }).first().waitFor();
  await newest.getByRole('button', { name: 'Delete', exact: true }).click();
  await newest.getByText('Delete this conversation for good?').waitFor();
  await newest.getByRole('button', { name: 'Keep it', exact: true }).click();
  assert.equal((await readConversations(harness.dataDir)).conversations.length, kept.length, 'Keep it deletes nothing');
  await newest.getByRole('button', { name: 'Delete', exact: true }).click();
  await newest.getByRole('button', { name: 'Delete for good', exact: true }).click();
  await frame.locator('#past-status').filter({ hasText: /Deleted/ }).waitFor();
  const remaining = (await readConversations(harness.dataDir)).conversations;
  assert.equal(remaining.length, kept.length - 1);
  assert.ok(!remaining.some(conversation => conversation.id === doomed), 'the deleted transcript is gone from the data folder');
  assert.equal(await frame.locator('#past-list .past-row').count(), kept.length - 1);
  assert.ok(!(await frame.locator('#past-list').innerHTML()).includes(`data-id="${doomed}"`));
  assert.equal(await frame.locator('#past-view').isHidden(), true);
  check('saved conversations are listed, can be read again, and Delete removes one from the screen and from the data folder');

  // Layout of the relay's own states.
  for (const [width, height] of [[360, 740], [1440, 1000], [5120, 1440]]) {
    await page.setViewportSize({ width, height });
    await frame.waitForTimeout(150);
    assert.equal(await overflowing(frame), false, `the room fits at ${width}`);
    await page.screenshot({ path: path.join(evidence, `voice-relay-${width}.png`) });
  }
  // The tutor's voice in the browser: voices that arrive late, grouped by language, speed and pitch,
  // a spoken sample, and a saved choice that the device may no longer have.
  const injected = 'Anna <b>bold</b> <img src=x onerror=window.__injected=1>';
  const voices = [
    { name: 'Alex', lang: 'en-US', localService: true },
    { name: 'Microsoft Jenny Online (Natural) - English (United States)', lang: 'en-US', localService: false },
    { name: 'Hortense', lang: 'fr-FR', localService: true },
    { name: injected, lang: 'de-DE', localService: true },
  ];
  const chosenVoice = await open({ recognition: true, lateVoices: true, voices });
  const vf = chosenVoice.frame;
  await vf.locator('#engine-name').filter({ hasText: 'Relay' }).waitFor();
  assert.equal(await vf.locator('#voice-title').innerText(), 'Tutor voice');
  assert.equal(await vf.locator('#voice-live').isHidden(), true, 'the live voice picker is hidden for the relay');
  assert.match(await vf.locator('#voice-when').innerText(), /from the next sentence/);
  assert.equal(await vf.locator('#relay-voice option').count(), 7, 'the automatic choice and the six studio voices, before the browser voices arrive');
  assert.equal(await vf.locator('#relay-voice optgroup').count(), 1);
  assert.equal(await vf.locator('#relay-sample').isVisible(), true);
  await vf.evaluate(() => window.__speech.setVoices());
  await vf.locator('#relay-voice optgroup').nth(3).waitFor({ state: 'attached' });
  const groups = await vf.locator('#relay-voice optgroup').evaluateAll(nodes => nodes.map(node => ({ label: node.label, names: Array.from(node.querySelectorAll('option')).map(option => option.textContent) })));
  assert.match(groups[0].label, /^English/, 'the learner’s language comes first');
  assert.match(groups[0].names[0], /^Microsoft Jenny Online \(Natural\).*\(online\)$/, 'a natural or online voice comes first in its group');
  assert.equal(groups[0].names[1], 'Alex');
  assert.deepEqual(groups.slice(1, 3).map(group => group.label), ['French (France)', 'German (Germany)']);
  assert.equal(groups[3].label, 'Studio voices (through Groq)', 'studio voices come last, and only because a Groq connection is saved');
  assert.deepEqual(groups[3].names, ['Autumn', 'Diana', 'Hannah', 'Austin', 'Daniel', 'Troy']);
  assert.equal(groups[2].names[0], injected, 'a voice name is shown as plain text');
  assert.equal(await vf.locator('#relay-voice b, #relay-voice img').count(), 0);
  assert.equal(await vf.evaluate(() => window.__injected), undefined);
  check('voices that arrive late are grouped by language with the learner’s language and natural voices first, shown as text');

  await vf.locator('#relay-voice').selectOption('Alex');
  await vf.locator('#relay-rate').fill('1.5');
  await vf.locator('#relay-pitch').fill('0.8');
  assert.equal(await vf.locator('#relay-rate-out').innerText(), '1.5');
  await vf.locator('#voice-status').filter({ hasText: 'Saved in this browser.' }).waitFor();
  await vf.locator('#relay-sample').click();
  await vf.locator('#voice-status').filter({ hasText: /Playing a sample on this computer/ }).waitFor();
  const sample = await vf.evaluate(() => window.__speech.utterances.at(-1));
  assert.deepEqual({ voice: sample.voice, rate: sample.rate, pitch: sample.pitch, lang: sample.lang }, { voice: 'Alex', rate: 1.5, pitch: 0.8, lang: 'en-US' });
  assert.match(sample.text, /study tutor/);
  assert.equal(sample.text.length < 80, true, 'the sample is one short sentence');
  assert.equal(await vf.evaluate(() => window.__speech.spoken.length), 1, 'only the sample was spoken');
  check('Hear a sample speaks one short sentence with the chosen voice, speed and pitch');

  await vf.locator('#hands-free').click();
  await waitForState(vf, 'Listening');
  await hear(vf, 'What is a chamber?', true);
  await vf.locator('.line.tutor .said').filter({ hasText: 'Local demonstration fixture reply.' }).waitFor();
  await waitForState(vf, 'Speaking');
  const spoken = await vf.evaluate(() => window.__speech.utterances.slice(1));
  assert.ok(spoken.length >= 2);
  for (const utterance of spoken) assert.deepEqual({ voice: utterance.voice, rate: utterance.rate, pitch: utterance.pitch }, { voice: 'Alex', rate: 1.5, pitch: 0.8 });
  check('the tutor’s sentences are spoken with the chosen voice, speed and pitch');

  await chosenVoice.page.reload();
  const again = await voiceFrame(chosenVoice.page);
  await again.locator('#engine-name').filter({ hasText: 'Relay' }).waitFor();
  await again.evaluate(() => window.__speech.setVoices());
  await again.locator('#relay-voice optgroup').nth(3).waitFor({ state: 'attached' });
  assert.equal(await again.locator('#relay-voice').inputValue(), 'Alex', 'the choice is saved in this browser');
  assert.equal(await again.locator('#relay-rate').inputValue(), '1.5');
  assert.equal(await again.locator('#relay-pitch').inputValue(), '0.8');
  assert.equal(await again.locator('#voice-status').innerText(), '');
  check('the choice survives a reload');

  await again.evaluate(() => window.localStorage.setItem('study-coach-relay-voice', JSON.stringify({ voice: 'Gone', rate: 1, pitch: 1 })));
  await chosenVoice.page.reload();
  const missing = await voiceFrame(chosenVoice.page);
  await missing.evaluate(() => window.__speech.setVoices());
  await missing.locator('#voice-status').filter({ hasText: /not on this device, so the automatic voice is used/ }).waitFor();
  assert.equal(await missing.locator('#relay-voice').inputValue(), '');
  await missing.locator('#relay-sample').click();
  const fallback = await missing.evaluate(() => window.__speech.utterances.at(-1));
  assert.equal(fallback.voice, null, 'a missing saved voice falls back to the automatic one');
  assert.equal(fallback.lang, 'en-US');
  check('a saved voice this device no longer has falls back to the automatic voice and says so');

  // Studio voices: spoken sentence by sentence through the service, never stored, and given up
  // for the room after the first refusal, with one plain notice and the browser's voice instead.
  const wav = (() => {
    const samples = 1600;
    const file = Buffer.alloc(44 + samples * 2);
    file.write('RIFF', 0);
    file.writeUInt32LE(36 + samples * 2, 4);
    file.write('WAVEfmt ', 8);
    file.writeUInt32LE(16, 16);
    file.writeUInt16LE(1, 20);
    file.writeUInt16LE(1, 22);
    file.writeUInt32LE(8000, 24);
    file.writeUInt32LE(16000, 28);
    file.writeUInt16LE(2, 32);
    file.writeUInt16LE(16, 34);
    file.write('data', 36);
    file.writeUInt32LE(samples * 2, 40);
    for (let index = 0; index < samples; index++) file.writeInt16LE(Math.round(Math.sin(index / 8) * 8000), 44 + index * 2);
    return file.toString('base64');
  })();
  const speakRequests = [];
  let refuseStudio = false;
  await chosenVoice.context.route('**/api/voice/speak', async route => {
    const request = JSON.parse(route.request().postData());
    speakRequests.push(request);
    if (refuseStudio) { await route.fulfill({ status: 502, json: { error: 'Groq has no more speech left for today. Try again tomorrow.' } }); return; }
    await route.fulfill({ json: { audio_base64: wav, mime: 'audio/wav', voice: request.voice } });
  });
  await missing.locator('#relay-voice').selectOption('studio:autumn');
  await missing.locator('#voice-status').filter({ hasText: /not played as a sample/ }).waitFor();
  assert.equal(await missing.locator('#relay-sample').isDisabled(), true, 'a studio voice is not sampled, to save the allowance');
  assert.match(await missing.locator('#relay-studio-note').innerText(), /goes to Groq.*never saved/);
  await missing.locator('#hands-free').click();
  await waitForState(missing, 'Listening');
  const browserBefore = await missing.evaluate(() => window.__speech.utterances.length);
  await hear(missing, 'What is a chamber?', true);
  await missing.locator('.line.tutor .said').filter({ hasText: 'Local demonstration fixture reply.' }).waitFor();
  await waitFor(() => speakRequests.length === 3, 'one studio request for each of the three sentences');
  await waitForState(missing, 'Listening');
  assert.ok(speakRequests.every(request => request.voice === 'autumn' && request.text.length > 0 && request.text.length <= 200));
  assert.equal(await missing.evaluate(() => window.__speech.utterances.length), browserBefore, 'the browser voice stayed quiet');
  assert.equal(await missing.locator('#notice').isHidden(), true);
  check('a studio voice speaks each sentence, at most 200 characters, through the service and not the browser');

  refuseStudio = true;
  await hear(missing, 'And another one?', true);
  await missing.locator('#notice-text').filter({ hasText: /studio voice could not speak.*Groq has no more speech left for today.*browser.s voice instead/ }).waitFor();
  await waitFor(async () => (await missing.evaluate(() => window.__speech.utterances.length)) > browserBefore, 'the browser voice to take over');
  assert.equal(speakRequests.length, 4, 'one refused request, then no more');
  await hear(missing, 'One more question.', true);
  await missing.locator('.line.tutor .said').nth(2).waitFor();
  await missing.waitForTimeout(500);
  assert.equal(speakRequests.length, 4, 'the studio voice is not tried again in this room');
  check('a refused studio voice gives one plain notice and the reply is read by the browser instead');
  await chosenVoice.context.unroute('**/api/voice/speak');
  await missing.locator('#hands-free').click();

  for (const [width, height] of [[360, 740], [1440, 1000]]) {
    await chosenVoice.page.setViewportSize({ width, height });
    await missing.waitForTimeout(150);
    assert.equal(await overflowing(missing), false, `the voice panel fits at ${width}`);
    for (const id of ['#relay-voice', '#relay-rate', '#relay-pitch', '#relay-sample']) {
      const box = await missing.locator(id).boundingBox();
      assert.ok(box.height >= 44 && box.width >= 44, `${id} is at least 44 px at ${width}`);
    }
    await chosenVoice.page.screenshot({ path: path.join(evidence, `voice-relay-panel-${width}.png`) });
  }
  assert.deepEqual(chosenVoice.page.errors, []);
  await chosenVoice.context.close();
  check('the relay voice controls fit from 360 px and keep 44 px targets');

  assert.deepEqual(page.errors, []);
  await context.close();
  console.log(`PASS: ${checks.length} voice room relay checks (${checks.join('; ')}).`);
  console.log(`Screenshots: ${evidence}`);
} catch (error) {
  console.error(`Browser console during the failure:\n${consoleLines.filter(line => !line.startsWith('verbose')).slice(-20).join('\n')}`);
  throw error;
} finally {
  if (browser) await browser.close();
  await harness.close();
}

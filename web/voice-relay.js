'use strict';

// The relay: the browser listens, the tutor answers through the same model routing as the
// Tutor chat, and the browser reads the answer aloud one sentence at a time. It needs no
// extra key. Every browser feature is checked before it is used.
(() => {
  const MAX_MESSAGE_BYTES = 2300;
  const MAX_SENTENCE = 220;
  // One studio request speaks at most 200 characters.
  const STUDIO_SENTENCE = 200;
  const encoder = new TextEncoder();

  // The words of a reply cut into sentences short enough for any voice to read cleanly.
  function sentences(text, longest = MAX_SENTENCE) {
    const found = text.replace(/\s+/g, ' ').trim().match(/[^.!?…]+(?:[.!?…]+["')\]]*|$)\s*/g) || [];
    const result = [];
    for (let piece of found) {
      piece = piece.trim();
      while (piece.length > longest) {
        let cut = piece.lastIndexOf(',', longest);
        if (cut < 40) cut = piece.lastIndexOf(' ', longest);
        if (cut < 40) cut = longest;
        result.push(piece.slice(0, cut + 1).trim());
        piece = piece.slice(cut + 1).trim();
      }
      if (piece) result.push(piece);
    }
    return result;
  }

  function limitBytes(text) {
    let result = text.trim();
    while (encoder.encode(result).length > MAX_MESSAGE_BYTES) result = result.slice(0, Math.floor(result.length * 0.9));
    return result;
  }

  function recordingProblem(error) {
    const name = error && error.name;
    if (name === 'NotAllowedError' || name === 'SecurityError') return 'The microphone is blocked. Allow it in your browser, then try again.';
    if (name === 'NotFoundError') return 'No microphone was found. Plug one in or check your sound settings.';
    return 'The microphone could not be started. Check your sound settings, then try again.';
  }

  function speechProblem(code) {
    if (code === 'not-allowed' || code === 'service-not-allowed') return 'The microphone or the browser’s speech service is blocked. Allow the microphone in your browser, then try again.';
    if (code === 'audio-capture') return 'No microphone was found. Plug one in or check your sound settings.';
    if (code === 'network') return 'The browser’s speech service could not be reached. Check your internet connection, then try again.';
    if (code === 'language-not-supported') return 'The browser cannot listen in your language here. Try push-to-talk with a Groq connection, or another browser.';
    return '';
  }

  window.voiceRoom.factories.relay = ui => {
    const Recognition = window.SpeechRecognition || window.webkitSpeechRecognition;
    const synth = window.speechSynthesis;
    const canListen = Boolean(Recognition);
    const canSpeak = Boolean(synth && window.SpeechSynthesisUtterance);
    const dictation = !canListen && Boolean(window.MediaRecorder && navigator.mediaDevices && navigator.mediaDevices.getUserMedia)
      && Boolean(ui.options() && ui.options().dictation && ui.options().dictation.ready);
    const history = [];
    let mode = 'hands-free';
    let active = false;
    let recognition = null;
    let heard = '';
    let lastInterim = '';
    let userLine = null;
    let answering = false;
    let waiting = [];
    let speakingToken = 0;
    // The studio voice is given up for the rest of the room after its first refusal, so the
    // learner hears one notice and the browser's voice, not a notice for every sentence.
    let studioFailed = false;
    let studioContext = null;
    let studioSource = null;
    let restartTimer = 0;
    let recorder = null;
    let recorderStream = null;
    let chunks = [];
    // Counts button presses. A recording that is still waiting for the microphone belongs to one
    // press, and is dropped if that press has already ended.
    let press = 0;
    let held = false;

    const idleState = () => (mode === 'hands-free' ? 'listening' : 'idle');
    const idleDetail = () => (mode === 'hands-free' ? 'Go ahead, I am listening.' : 'Hold the button to talk.');
    const speaking = () => canSpeak && (synth.speaking || synth.pending);

    function pickVoice() {
      const voices = synth.getVoices();
      const language = (navigator.language || 'en-US').toLowerCase();
      const primary = language.split('-')[0];
      const fits = voices.filter(voice => voice.lang && voice.lang.toLowerCase().startsWith(primary));
      return fits.find(voice => voice.localService && voice.lang.toLowerCase() === language)
        || fits.find(voice => voice.localService)
        || fits.find(voice => voice.lang.toLowerCase() === language)
        || fits[0] || null;
    }

    function interrupt() {
      speakingToken += 1;
      if (studioSource) { const source = studioSource; studioSource = null; try { source.stop(); } catch { /* It had already ended. */ } }
      if (canSpeak) synth.cancel();
      if (active && !answering) ui.setState(idleState(), idleDetail());
    }

    function bytesOf(base64) {
      const binary = atob(base64);
      const bytes = new Uint8Array(binary.length);
      for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
      return bytes.buffer;
    }

    // Plays one piece of studio sound from memory and resolves when it ends. The sound is never
    // stored.
    async function playStudio(base64, token) {
      if (!studioContext) studioContext = new AudioContext();
      if (studioContext.state === 'suspended') await studioContext.resume();
      const buffer = await studioContext.decodeAudioData(bytesOf(base64));
      if (token !== speakingToken) return;
      await new Promise(resolve => {
        const source = studioContext.createBufferSource();
        source.buffer = buffer;
        source.connect(studioContext.destination);
        source.onended = resolve;
        studioSource = source;
        source.start();
      });
      studioSource = null;
    }

    // Speaks a reply sentence by sentence with a studio voice. The next sentence is asked for while
    // the current one plays. The first refusal ends the studio voice for this room and the rest of
    // the reply is read by the browser instead.
    async function speakStudio(text, voice, token) {
      const parts = sentences(text, STUDIO_SENTENCE);
      if (!parts.length) { ui.setState(idleState(), idleDetail()); return; }
      const ask = part => {
        const request = ui.api('/api/voice/speak', { text: part, voice });
        request.catch(() => {});
        return request;
      };
      ui.setState('speaking');
      let index = 0;
      try {
        let pending = ask(parts[0]);
        for (; index < parts.length; index++) {
          const reply = await pending;
          if (token !== speakingToken || !active) return;
          pending = index + 1 < parts.length ? ask(parts[index + 1]) : null;
          await playStudio(reply.audio_base64, token);
          if (token !== speakingToken || !active) return;
        }
        if (active) ui.setState(idleState(), idleDetail());
      } catch (error) {
        if (token !== speakingToken || !active) return;
        studioFailed = true;
        ui.notice('', `The studio voice could not speak. ${error.message} The tutor will use your browser\u2019s voice instead.`);
        speakWithBrowser(parts.slice(index).join(' '), token);
      }
    }

    function speak(text) {
      const chosen = window.voiceRoom.voices.choice();
      const token = ++speakingToken;
      if (canSpeak) synth.cancel();
      if (chosen.studio && !studioFailed) { speakStudio(text, chosen.studio, token); return; }
      speakWithBrowser(text, token);
    }

    function speakWithBrowser(text, token) {
      if (!canSpeak) { ui.setState(idleState(), idleDetail()); return; }
      const parts = sentences(text);
      const voice = pickVoice();
      const chosen = window.voiceRoom.voices;
      let remaining = parts.length;
      if (!remaining) { ui.setState(idleState(), idleDetail()); return; }
      ui.setState('speaking');
      for (const part of parts) {
        const utterance = new SpeechSynthesisUtterance(part);
        chosen.applyTo(utterance, voice);
        const done = () => {
          remaining -= 1;
          if (token === speakingToken && remaining === 0 && active) ui.setState(idleState(), idleDetail());
        };
        utterance.onend = done;
        utterance.onerror = done;
        synth.speak(utterance);
      }
    }

    async function answer(text) {
      const message = limitBytes(text);
      if (!message) return;
      if (answering) { waiting.push(message); return; }
      answering = true;
      ui.setState('thinking', 'The tutor is working out an answer.');
      try {
        const request = { message, mode: 'voice', ask: 'best', history: { best: history.slice(-12) } };
        const ids = ui.notes();
        if (ids) request.source_ids = ids;
        const result = await ui.api('/api/chat', request);
        const reply = result.replies && result.replies[0];
        if (!reply || reply.error || !reply.content) throw new Error((reply && reply.error) || 'The tutor could not answer. Try again in a moment.');
        history.push({ role: 'user', content: message }, { role: 'assistant', content: reply.content });
        ui.caption('tutor').set(reply.content);
        ui.saveTurns('relay', [{ role: 'user', text: message }, { role: 'tutor', text: reply.content }]);
        if (!waiting.length && active) speak(reply.content);
        else if (active) ui.setState(idleState(), idleDetail());
      } catch (error) {
        ui.notice('error', error.message);
        ui.setState(idleState(), idleDetail());
      } finally {
        answering = false;
        const next = waiting.shift();
        if (next && active) answer(next);
      }
    }

    function showHeard(text, interim) {
      if (!userLine) userLine = ui.caption('user');
      userLine.set(text, interim);
      if (!interim) userLine = null;
    }

    function listen(continuous) {
      const instance = new Recognition();
      instance.lang = navigator.language || 'en-US';
      instance.continuous = continuous;
      instance.interimResults = true;
      instance.onspeechstart = () => { if (speaking()) interrupt(); };
      instance.onresult = event => {
        let interim = '';
        for (let index = event.resultIndex; index < event.results.length; index++) {
          const result = event.results[index];
          const text = result[0].transcript.trim();
          if (!text) continue;
          if (speaking()) interrupt();
          if (result.isFinal) {
            if (continuous) { showHeard(text, false); answer(text); }
            else heard = `${heard} ${text}`.trim();
          } else interim += `${interim ? ' ' : ''}${text}`;
        }
        if (interim) { lastInterim = interim; showHeard(interim, true); ui.setState('listening'); }
      };
      instance.onerror = event => {
        const text = speechProblem(event.error);
        if (!text) return;
        active = false;
        ui.ended({ text, detail: 'Listening stopped.' });
      };
      instance.onend = () => {
        if (recognition !== instance) return;
        if (continuous && active) {
          window.clearTimeout(restartTimer);
          restartTimer = window.setTimeout(() => { if (active && recognition === instance) { try { instance.start(); } catch { /* It is already listening. */ } } }, 250);
          return;
        }
        const text = (heard || lastInterim).trim();
        heard = '';
        lastInterim = '';
        recognition = null;
        if (text) { showHeard(text, false); answer(text); }
        else if (active) { if (userLine) { userLine.remove(); userLine = null; } ui.setState(idleState(), idleDetail()); }
      };
      recognition = instance;
      instance.start();
    }

    function blobToBase64(blob) {
      return new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result).split(',')[1] || '');
        reader.onerror = () => reject(new Error('The recording could not be read. Record it again.'));
        reader.readAsDataURL(blob);
      });
    }

    function closeRecorder() {
      const stream = recorderStream;
      recorder = null;
      recorderStream = null;
      if (stream) for (const track of stream.getTracks()) track.stop();
    }

    async function startRecording(mine) {
      let stream;
      try {
        stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
      } catch (error) {
        if (mine === press) ui.notice('error', recordingProblem(error));
        return;
      }
      // The button was let go (or the room stopped) while the browser was still asking for the
      // microphone, so nothing is recorded and the microphone is closed again.
      if (mine !== press || !held || !active) {
        for (const track of stream.getTracks()) track.stop();
        if (active && mine === press) ui.setState(idleState(), idleDetail());
        return;
      }
      closeRecorder();
      recorderStream = stream;
      chunks = [];
      recorder = new MediaRecorder(recorderStream);
      recorder.ondataavailable = event => { if (event.data && event.data.size) chunks.push(event.data); };
      recorder.start();
      ui.setState('listening', 'Recording. Let go of the button when you are done.');
    }

    async function finishRecording() {
      const finished = recorder;
      const stream = recorderStream;
      recorder = null;
      recorderStream = null;
      if (!finished) return;
      const stopped = new Promise(resolve => { finished.onstop = resolve; });
      try { finished.stop(); } catch { /* It had already stopped. */ }
      await stopped;
      if (stream) for (const track of stream.getTracks()) track.stop();
      const blob = new Blob(chunks, { type: finished.mimeType || 'audio/webm' });
      chunks = [];
      if (!blob.size) { ui.setState(idleState(), idleDetail()); return; }
      ui.setState('thinking', 'Turning your recording into words.');
      try {
        const sent = await ui.api('/api/voice/transcribe', { audio_base64: await blobToBase64(blob), mime: blob.type, language: navigator.language || 'en' });
        if (!sent.text) {
          ui.notice('', 'I did not catch that. Hold the button, speak, then let go.');
          ui.setState(idleState(), idleDetail());
          return;
        }
        showHeard(sent.text, false);
        answer(sent.text);
      } catch (error) {
        ui.notice('error', error.message);
        ui.setState(idleState(), idleDetail());
      }
    }

    function capabilities() {
      if (canListen) {
        return { handsFree: true, pushToTalk: true, note: canSpeak ? null : 'This browser cannot read answers aloud, so the tutor’s answers appear as captions only.' };
      }
      if (dictation) {
        return {
          handsFree: false,
          pushToTalk: true,
          handsFreeHint: 'Not available here: this browser cannot listen on its own.',
          note: 'This browser cannot turn speech into words by itself. Push-to-talk records you, then sends each recording to Groq to turn it into words.',
        };
      }
      return {
        handsFree: false,
        pushToTalk: false,
        handsFreeHint: 'Not available here: this browser cannot turn speech into words.',
        pushToTalkHint: 'Not available here: this browser cannot turn speech into words.',
        note: 'This browser cannot turn speech into words, so the relay cannot hear you. Try Chrome or Edge, or save a Groq connection in Models to use push-to-talk here.',
      };
    }

    return {
      id: 'relay',
      capabilities,
      dictationOnly: () => dictation,

      async start(wanted) {
        mode = wanted;
        active = true;
        heard = '';
        history.length = 0;
        waiting = [];
        ui.setState(idleState(), idleDetail());
        if (mode === 'hands-free') {
          if (!canListen) { active = false; throw new Error('This browser cannot turn speech into words, so hands-free is not possible here.'); }
          listen(true);
        }
      },

      async stop() {
        active = false;
        studioFailed = false;
        if (studioContext) { studioContext.close().catch(() => {}); studioContext = null; }
        window.clearTimeout(restartTimer);
        waiting = [];
        if (recognition) { const finished = recognition; recognition = null; try { finished.abort(); } catch { /* Already stopped. */ } }
        press += 1;
        held = false;
        closeRecorder();
        interrupt();
      },

      holdStart() {
        if (!active) return;
        interrupt();
        heard = '';
        lastInterim = '';
        if (canListen) listen(false);
        else if (dictation) { press += 1; held = true; startRecording(press); }
      },

      holdEnd() {
        if (!active) return;
        held = false;
        if (recognition) {
          try { recognition.stop(); } catch { /* It had already finished. */ }
          ui.setState('thinking', 'Finishing what you said.');
        } else if (recorder) finishRecording();
      },

      interrupt,
    };
  };
})();

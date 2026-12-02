'use strict';

// Gemini Live: realtime speech to speech. The microphone is sent as 16 kHz 16-bit sound, the
// replies come back as 24 kHz sound that is played without gaps, and both sides are captioned.
(() => {
  const CONNECT_SECONDS = 12;
  const LEAD_SECONDS = 0.06;

  function toBase64(bytes) {
    let text = '';
    for (let start = 0; start < bytes.length; start += 0x8000) text += String.fromCharCode.apply(null, bytes.subarray(start, start + 0x8000));
    return btoa(text);
  }

  function fromBase64(text) {
    const binary = atob(text);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
    return bytes;
  }

  function microphoneProblem(error) {
    const name = error && error.name;
    if (name === 'NotAllowedError' || name === 'SecurityError') return 'The microphone is blocked. Allow it in your browser, then press the button again.';
    if (name === 'NotFoundError' || name === 'OverconstrainedError') return 'No microphone was found. Plug one in or check your sound settings, then try again.';
    if (name === 'NotReadableError') return 'Another program is using the microphone. Close it, then try again.';
    return 'The microphone could not be started. Check your sound settings, then try again.';
  }

  window.voiceRoom.factories['gemini-live'] = ui => {
    let socket = null;
    let context = null;
    let stream = null;
    let capture = null;
    let output = null;
    let session = null;
    let mode = 'hands-free';
    let streaming = false;
    let ending = false;
    // Set when the room is left or stopped while a session is still being opened, so that the
    // opening gives up instead of turning the microphone on afterwards.
    let cancelled = false;
    let abortConnect = null;
    let goAway = false;
    // After the learner stops the tutor, the rest of that reply is thrown away as it arrives.
    let skipping = false;
    let startedAt = 0;
    let nextStart = 0;
    const playing = new Set();
    let userLine = null;
    let tutorLine = null;
    let turn = { user: '', tutor: '' };
    let totals = { input: 0, output: 0 };
    let posted = { input: 0, output: 0, at: 0 };
    let thinkingTimer = 0;

    const open = () => socket && socket.readyState === WebSocket.OPEN;
    const send = message => { if (open()) socket.send(JSON.stringify(message)); };
    const idleState = () => (mode === 'hands-free' ? 'listening' : 'idle');

    function stopPlayback() {
      for (const node of playing) {
        node.onended = null;
        try { node.stop(); } catch { /* The sound had already finished. */ }
      }
      playing.clear();
      nextStart = 0;
    }

    function play(bytes) {
      const samples = bytes.length >> 1;
      if (!samples || !context || skipping) return;
      const view = new DataView(bytes.buffer, bytes.byteOffset, samples * 2);
      const buffer = context.createBuffer(1, samples, 24000);
      const channel = buffer.getChannelData(0);
      for (let index = 0; index < samples; index++) channel[index] = view.getInt16(index * 2, true) / 32768;
      const node = context.createBufferSource();
      node.buffer = buffer;
      node.connect(output);
      // Each piece starts exactly where the one before it ends, so the reply has no gaps.
      const at = Math.max(context.currentTime + LEAD_SECONDS, nextStart);
      node.start(at);
      nextStart = at + buffer.duration;
      playing.add(node);
      node.onended = () => {
        playing.delete(node);
        if (!playing.size) { nextStart = 0; if (!ending) ui.setState(idleState(), idleDetail()); }
      };
      window.clearTimeout(thinkingTimer);
      ui.setState('speaking');
    }

    function idleDetail() {
      return mode === 'hands-free' ? 'Go ahead, I am listening.' : 'Hold the button to talk.';
    }

    function addTo(role, text) {
      if (!text) return;
      if (role === 'user') {
        if (!userLine) userLine = ui.caption('user');
        turn.user += text;
        userLine.set(turn.user.trim(), true);
        if (!playing.size) {
          ui.setState('listening');
          window.clearTimeout(thinkingTimer);
          thinkingTimer = window.setTimeout(() => { if (!playing.size) ui.setState('thinking'); }, 1300);
        }
      } else {
        if (!tutorLine) tutorLine = ui.caption('tutor');
        turn.tutor += text;
        tutorLine.set(turn.tutor.trim());
      }
    }

    function flushTurn() {
      if (userLine) userLine.set(turn.user.trim());
      const turns = [];
      if (turn.user.trim()) turns.push({ role: 'user', text: turn.user.trim() });
      if (turn.tutor.trim()) turns.push({ role: 'tutor', text: turn.tutor.trim() });
      userLine = null;
      tutorLine = null;
      turn = { user: '', tutor: '' };
      if (!turns.length) return;
      const now = Date.now();
      const usage = { input_tokens: Math.max(0, totals.input - posted.input), output_tokens: Math.max(0, totals.output - posted.output) };
      const seconds = Math.round((now - (posted.at || startedAt)) / 1000);
      posted = { input: totals.input, output: totals.output, at: now };
      ui.saveTurns('gemini-live', turns, usage, seconds);
    }

    function handle(message) {
      if (message.usageMetadata) {
        totals = { input: Number(message.usageMetadata.promptTokenCount) || totals.input, output: Number(message.usageMetadata.responseTokenCount) || totals.output };
      }
      if (message.goAway) {
        goAway = true;
        ui.notice('limit', 'This voice session is about to reach its time limit. Your conversation is saved as you go.');
      }
      const content = message.serverContent;
      if (!content) return;
      if (content.interrupted) {
        skipping = false;
        stopPlayback();
        flushTurn();
        ui.setState(idleState(), idleDetail());
        return;
      }
      for (const part of (content.modelTurn && content.modelTurn.parts) || []) {
        if (part.inlineData && part.inlineData.data) play(fromBase64(part.inlineData.data));
      }
      if (content.inputTranscription && content.inputTranscription.text) addTo('user', content.inputTranscription.text);
      if (content.outputTranscription && content.outputTranscription.text) addTo('tutor', content.outputTranscription.text);
      if (content.turnComplete) {
        skipping = false;
        flushTurn();
        if (!playing.size) ui.setState(idleState(), idleDetail());
      }
    }

    function stillWanted() {
      if (cancelled) throw new Error('Live voice was stopped before it was ready.');
    }

    async function openMicrophone() {
      try {
        stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
      } catch (error) {
        throw new Error(microphoneProblem(error));
      }
      stillWanted();
      context = new AudioContext({ latencyHint: 'interactive' });
      await context.audioWorklet.addModule('/voice-worklet.js');
      stillWanted();
      await context.resume();
      stillWanted();
      output = context.createGain();
      output.connect(context.destination);
      const source = context.createMediaStreamSource(stream);
      capture = new AudioWorkletNode(context, 'voice-capture', { numberOfInputs: 1, numberOfOutputs: 0, channelCount: 1 });
      capture.port.onmessage = event => {
        if (!streaming || !open()) return;
        send({ realtimeInput: { audio: { data: toBase64(new Uint8Array(event.data)), mimeType: 'audio/pcm;rate=16000' } } });
      };
      source.connect(capture);
      for (const track of stream.getAudioTracks()) track.enabled = false;
    }

    function connect() {
      return new Promise((resolve, reject) => {
        const timer = window.setTimeout(() => reject(new Error('Live voice did not answer in time. Check your internet connection, then try again.')), CONNECT_SECONDS * 1000);
        const failed = text => { window.clearTimeout(timer); reject(new Error(text)); };
        abortConnect = () => failed('Live voice was stopped before it was ready.');
        socket = new WebSocket(`${session.url}?access_token=${encodeURIComponent(session.token)}`);
        socket.onopen = () => send(session.setup);
        socket.onerror = () => failed('Live voice could not connect. Check your internet connection, then try again.');
        socket.onmessage = async event => {
          let message;
          try { message = JSON.parse(typeof event.data === 'string' ? event.data : await event.data.text()); } catch { return; }
          if (message.setupComplete) { window.clearTimeout(timer); resolve(); return; }
          handle(message);
        };
        socket.onclose = () => failed('Live voice closed before it was ready. Try again in a moment.');
      });
    }

    function closedByService() {
      if (ending) return;
      const elapsed = (Date.now() - startedAt) / 1000;
      const limit = goAway || elapsed >= session.session_seconds - 30;
      flushTurn();
      release();
      ui.ended(limit
        ? { limit: true, text: 'This voice session reached its time limit. Your conversation is saved. Start a new session to keep talking.', detail: 'The session ended.' }
        : { text: 'The live voice connection closed. Your conversation so far is saved. Start a new session to keep talking.', detail: 'The connection closed.' });
    }

    function release() {
      streaming = false;
      window.clearTimeout(thinkingTimer);
      stopPlayback();
      if (capture) { capture.port.onmessage = null; capture.disconnect(); capture = null; }
      if (stream) { for (const track of stream.getTracks()) track.stop(); stream = null; }
      if (context) { context.close().catch(() => {}); context = null; }
      if (socket) { socket.onclose = null; socket.onmessage = null; try { socket.close(); } catch { /* Already closed. */ } socket = null; }
    }

    return {
      id: 'gemini-live',
      capabilities: () => ({ handsFree: true, pushToTalk: true, note: null }),
      dictationOnly: () => false,

      async start(wanted) {
        mode = wanted;
        ending = false;
        cancelled = false;
        goAway = false;
        skipping = false;
        totals = { input: 0, output: 0 };
        posted = { input: 0, output: 0, at: 0 };
        ui.setState('connecting', 'Opening live voice…');
        try {
          await openMicrophone();
          const request = { engine: 'gemini-live', mode };
          const ids = ui.notes();
          if (ids) request.source_ids = ids;
          stillWanted();
          session = await ui.api('/api/voice/session', request);
          stillWanted();
          try { await connect(); } finally { abortConnect = null; }
          stillWanted();
        } catch (error) {
          ending = true;
          release();
          throw error;
        }
        startedAt = Date.now();
        socket.onclose = () => closedByService();
        if (session.notes && session.notes.trimmed) ui.notice('', 'Your notes were too long to share in full, so only the first part was shared.');
        if (mode === 'hands-free') {
          streaming = true;
          for (const track of stream.getAudioTracks()) track.enabled = true;
        }
        ui.setState(idleState(), idleDetail());
      },

      async stop() {
        ending = true;
        cancelled = true;
        if (abortConnect) abortConnect();
        if (streaming && open()) send({ realtimeInput: { audioStreamEnd: true } });
        flushTurn();
        release();
      },

      holdStart() {
        if (!open() || mode !== 'push-to-talk') return;
        skipping = true;
        stopPlayback();
        for (const track of stream.getAudioTracks()) track.enabled = true;
        streaming = true;
        send({ realtimeInput: { activityStart: {} } });
        ui.setState('listening', 'Go ahead. Let go of the button when you are done.');
      },

      holdEnd() {
        if (!streaming || mode !== 'push-to-talk') return;
        streaming = false;
        skipping = false;
        for (const track of stream.getAudioTracks()) track.enabled = false;
        send({ realtimeInput: { activityEnd: {} } });
        ui.setState('thinking');
      },

      interrupt() {
        if (!playing.size) return;
        skipping = true;
        stopPlayback();
        ui.setState(idleState(), idleDetail());
      },
    };
  };
})();

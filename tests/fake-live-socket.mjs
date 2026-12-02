// A stand-in for the Gemini Live socket, written with node:http and manual WebSocket framing so
// no package is needed. It accepts the upgrade only with the expected token, answers the setup
// message, records everything the page sends, and plays the service's part on request: a
// transcript, reply sound, an interruption, the end of a turn, a time-limit warning and a close.
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { once } from 'node:events';

const GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11';

function encode(opcode, payload) {
  const length = payload.length;
  const header = length < 126 ? Buffer.from([0x80 | opcode, length])
    : length < 65536 ? Buffer.from([0x80 | opcode, 126, length >> 8, length & 255])
      : Buffer.concat([Buffer.from([0x80 | opcode, 127]), Buffer.from(new BigUint64Array([BigInt(length)]).buffer).reverse()]);
  return Buffer.concat([header, payload]);
}

// Client frames are always masked. Returns the whole frames in the buffer and what is left over.
function decode(buffer) {
  const frames = [];
  let offset = 0;
  while (buffer.length - offset >= 2) {
    const first = buffer[offset];
    const second = buffer[offset + 1];
    let length = second & 127;
    let at = offset + 2;
    if (length === 126) { if (buffer.length - at < 2) break; length = buffer.readUInt16BE(at); at += 2; }
    else if (length === 127) { if (buffer.length - at < 8) break; length = Number(buffer.readBigUInt64BE(at)); at += 8; }
    const masked = Boolean(second & 128);
    if (buffer.length - at < (masked ? 4 : 0) + length) break;
    const mask = masked ? buffer.subarray(at, at + 4) : null;
    at += masked ? 4 : 0;
    const payload = Buffer.from(buffer.subarray(at, at + length));
    if (mask) for (let index = 0; index < payload.length; index++) payload[index] ^= mask[index % 4];
    frames.push({ fin: Boolean(first & 128), opcode: first & 15, payload });
    offset = at + length;
  }
  return { frames, rest: buffer.subarray(offset) };
}

/** Sound as the service sends it: 16-bit little-endian mono at 24 kHz, base64 encoded. */
export function replySound(milliseconds, frequency = 440) {
  const samples = Math.round(24000 * milliseconds / 1000);
  const bytes = Buffer.alloc(samples * 2);
  for (let index = 0; index < samples; index++) bytes.writeInt16LE(Math.round(Math.sin(2 * Math.PI * frequency * index / 24000) * 9000), index * 2);
  return bytes.toString('base64');
}

export async function startFakeLive({ token = 'auth_tokens/fake-short-lived-token' } = {}) {
  const sessions = [];
  const refused = [];
  const server = createServer((request, response) => { response.writeHead(404); response.end(); });
  server.on('upgrade', (request, socket) => {
    const address = new URL(request.url, 'http://127.0.0.1');
    if (!address.pathname.endsWith('BidiGenerateContentConstrained') || address.searchParams.get('access_token') !== token) {
      refused.push(request.url);
      socket.end('HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\n');
      return;
    }
    const accept = createHash('sha1').update(`${request.headers['sec-websocket-key']}${GUID}`).digest('base64');
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const session = { messages: [], setup: null, audio: [], activity: [], streamEnds: 0, closed: false, closeCode: null, request };
    sessions.push(session);
    let pending = Buffer.alloc(0);
    let fragments = [];
    socket.on('data', chunk => {
      const { frames, rest } = decode(Buffer.concat([pending, chunk]));
      pending = rest;
      for (const frame of frames) {
        if (frame.opcode === 8) { session.closed = true; session.closeCode = frame.payload.length >= 2 ? frame.payload.readUInt16BE(0) : null; socket.end(encode(8, frame.payload)); continue; }
        if (frame.opcode === 9) { socket.write(encode(10, frame.payload)); continue; }
        fragments.push(frame.payload);
        if (!frame.fin) continue;
        const text = Buffer.concat(fragments).toString('utf8');
        fragments = [];
        let message;
        try { message = JSON.parse(text); } catch { continue; }
        session.messages.push(message);
        if (message.setup) {
          session.setup = message.setup;
          socket.write(encode(1, Buffer.from(JSON.stringify({ setupComplete: {} }))));
        } else if (message.realtimeInput?.audio) {
          session.audio.push(message.realtimeInput.audio);
        } else if (message.realtimeInput?.activityStart) {
          session.activity.push('start');
        } else if (message.realtimeInput?.activityEnd) {
          session.activity.push('end');
        } else if (message.realtimeInput?.audioStreamEnd) {
          session.streamEnds += 1;
        }
      }
    });
    socket.on('close', () => { session.closed = true; });
    socket.on('error', () => { session.closed = true; });
    // The service sends JSON in binary frames; the setup answer above goes as text, so the page is
    // checked against both.
    session.send = message => { if (!socket.destroyed) socket.write(encode(2, Buffer.from(JSON.stringify(message)))); };
    session.close = (code = 1000) => { const body = Buffer.alloc(2); body.writeUInt16BE(code); socket.end(encode(8, body)); };
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const port = server.address().port;
  return {
    port,
    token,
    address: `ws://127.0.0.1:${port}/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContentConstrained`,
    sessions,
    refused,
    current: () => sessions[sessions.length - 1],
    async close() {
      for (const session of sessions) session.close?.();
      server.closeAllConnections?.();
      await new Promise(resolve => server.close(resolve));
    },
  };
}

export async function waitFor(check, what, milliseconds = 15000) {
  const until = Date.now() + milliseconds;
  for (;;) {
    const found = await check();
    if (found) return found;
    if (Date.now() > until) throw new Error(`Timed out waiting for ${what}.`);
    await new Promise(resolve => setTimeout(resolve, 50));
  }
}

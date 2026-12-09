# Study Coach architecture, version 0.3

![Application architecture](architecture.svg)

![How the Conductor routes one request](architecture-routing.svg)

[Open the standalone page with both diagrams](architecture.html). It was checked against the code on 2 December 2026.

Study Coach is a local Rust application with an embedded browser workspace. The service listens only on `127.0.0.1`. It owns the saved data, the keys, source validation and the private quiz solutions. Browser code owns navigation, drawing, printing, clipboard export and the voice room's microphone and speaker. Imports and exports stay on this computer. A study action sends the notes it needs to a model, and which model that is depends on what you connected and what runs on your PC.

```mermaid
flowchart LR
    B[Browser workspace] <-->|same-origin session| A[Local service and guard]
    A <-->|atomic writes, one instance per folder| D[(Data folder)]
    A --> S[Study engine]
    S --> C[Conductor]
    C <--> U[Meters and usage ledger]
    C <-->|saved connections only, HTTPS through curl| M[Cloud models]
    C <-->|loopback only| L[Models on this PC]
    S --> G[Output guard]
    G -->|checked content| B
    B <-->|live audio, short-lived pass| V[Gemini Live]
    A -->|dictation clip, deleted after use| W[Groq speech to text]
```

## What is in the build

The browser workspace has eight pages: Home (with the first-run tour), Tutor chat, Voice room, Practice test, Study materials, My notes, History and Settings, where the Models page and its meters live. Web code is plain JavaScript and CSS served by the Rust binary from one static asset table in `src/app.rs`. There is no build step, no CDN and no web font.

The service is split in two layers. `src/app.rs` and `src/app/` hold the routes, the guard and the saved data. `src/engine/` holds the model engine: `types.rs` (shared vocabulary), `transport.rs` (curl), `providers.rs` (the provider table), `router.rs` (the Conductor's decisions), `usage.rs` (the ledger and meters), `quality.rs` (quality scores), `discovery.rs` (models found without setup) and `voice.rs` (the voice room's service calls). `src/conductor.rs` joins the app to the engine. The historical evaluator (`src/main.rs`, `src/eval.rs`, `core::answer`, the prompts and `models.json`) keeps its exact behaviour.

Dependencies are the Rust standard library plus `serde_json`. HTTPS is a `curl` subprocess.

## The local service and its guard

The service binds `127.0.0.1` and ignores any connection whose peer is not loopback. It handles one request at a time: the accept loop reads a request, dispatches it and writes the reply before it takes the next one. This is deliberate. Changing a key cannot race a request that is already running. The cost is that a slow model call holds every other request, including page loads, until it finishes. The tutor's "ask all" option is the one place that runs several model calls at once, and it does so inside a single request.

Every request must carry the expected `Host`. A request that carries an `Origin` must match it. Every request that is not a `GET` must also carry that `Origin`, the per-process session token in the `X-Coach-Token` header, and `application/json` as its content type. Headers are limited to 8 KiB and bodies to 17 MiB. A duplicate `Content-Length` or a chunked body is refused.

Responses are never cached (`Cache-Control: no-store`). The main document's Content Security Policy is `connect-src 'self'` with scripts and styles from the same origin only. The voice room is a separate document at `/voice`, shown in an iframe with microphone permission. Only that document's policy also allows `wss://generativelanguage.googleapis.com`. Model and source text is shown as text. No model-supplied HTML, SVG or script runs.

An operating-system lock stops a second copy of the app from opening the same data folder. Writes go to a temporary file and are renamed into place.

## The study engine and the output guard

The study engine builds every request from your notes: Home answers, practice tests, grading, study materials and tutor turns. `core::answer` is the single function behind answers. The study code in `study.rs` validates notes, five-card recall sets, memory aids and diagrams. The browser draws diagrams from validated JSON.

Nothing a model returns is shown before it passes the output guard:

- The reply must match the full schema for its task (status `answer`, `clarify` or `abstain`, with citations only for an answer).
- Every quotation must occur exactly in a source that was sent.
- A reply that contains a saved key is suppressed and replaced by one sentence saying so.
- Tutor replies are also held to a length limit of 8,000 characters.

Exact quotation checks prove a passage occurs in a source. They do not prove that it supports the claim, and the guard does not judge the quality of a lesson.

Creating a practice test returns question identifiers, text, format and choices. Solutions, accepted answers and a snapshot of the chosen sources stay in the service. A test or a study material can use the whole notebook or only the source IDs you ticked, and the service checks that selection before it calls a model. Tests have 1 to 30 questions, made in batches of at most five. Exact grading preserves signs, decimals and operators. Other free-text answers are graded by a model against the source snapshot and a reference. A transport or schema failure leaves an answer ungraded. Changing a credential invalidates the active test.

`progress.json` keeps the latest result per attempted question, up to 100. The dashboard counts correct, partial and incorrect answers by topic. It does not claim a mastery score, and model grading can be wrong.

## The Conductor

The Conductor chooses the model for every model call, in every section. Its decisions are pure functions in `src/engine/router.rs`: the clock, the sleeping and the call itself are passed in, so each rule is tested without a network. `src/conductor.rs` supplies the real clock, transport and book.

**Choosing.** For each request the Conductor builds a need: the task (answer, quiz, grade, material, tutor, voice or check-up), the estimated input tokens, an output allowance and whether strict JSON is required. The pool is every model that is enabled and ready, whose context window, when known, holds the input plus the output with a 10 percent margin. A model is left out, with a plain reason, when it is switched off, needs a key, is not reachable (a runtime on this PC that stopped answering), is resting after a failure, has used its allowance, or is too small. Models still waiting for a key are not counted when the app explains why the pool is empty.

Ranking depends on the preference you set on the Models page. The default is quality: a higher quality score first, with scores within 0.05 counting as equal; among equals, more allowance left, then lower typical latency, then models on this PC before cloud models. The other preferences reorder the same factors. Balanced weighs quality and allowance together, fastest puts latency first, and save allowance puts models on this PC first among models that are good enough (score 0.5 or higher). No preference adds a model from outside the pool, and a model you pinned for a task goes first only while it is usable.

**Pacing.** Before a call the Conductor respects the provider's per-minute limit, as the provider last reported it or as documented. Only when the provider has said nothing does it fall back to a fixed gap of at most 3 seconds that a profile may ask for. A wait of 8 seconds or less is taken. A longer wait moves the request to the next model in the same quality band. If there is none, the wait is taken, because quality outranks speed, but never longer than one minute: a model that would need longer is passed over for that request.

**Checking.** The reply goes through the output guard. A failed check retries the same model once, then moves to the next model without resting the first. A timeout or a server error is retried on the same model up to the number set in Settings (0 to 3, with pauses of 1, 2 and 4 seconds) and then the request moves on.

**Replacing.** A limit, an exhausted quota, missing credit, a rejected key or a missing model puts that model to rest and moves the request to the next one without asking. The rest lasts until the time the provider stated, or, when it stated none, 30 seconds, then 2 minutes, 10 minutes and 30 minutes for each further failure in a row. A success clears the rest. The takeover only ever uses models in the pool, that is, connections you saved, keys already in the credentials file and runtimes found on this PC. It never reaches for a service you did not connect. The answer carries a route report: the model used, why it was chosen and every attempt in order with a plain-language reason. A banner names the model that took over only when it differs from the first choice.

**Empty pool.** When no model can answer, the reply is one sentence that says why and what to do, for example that every connected model has used today's free allowance, when the first one resets, and to add another free connection in Models or start a model on this PC. It is never a bare status code.

**Quality.** Each model has a score from 0 to 1 and a visible basis. Until anything is measured, the score is an estimate read from the model name: a parameter count such as `120b` picks a base score from 0.24 to 0.92, and words such as "pro" or "large" add 0.06 while "mini", "lite", "flash" or "instant" take away 0.08. An unknown size scores 0.5. The check-up replaces the estimate: five fixed questions from the repository's own evaluation data (E01, E04, E06, E08 and E10) with known grounded answers, spending a few requests, with the result being how many answers passed the output guard. After at least three live calls for a task, the score is blended with the share of calls that passed the guard, with half the weight at 8 calls. The score is never presented as more than that.

State between requests lives in `router.json`: cooldowns, learned quality, your preference, enabled switches, pins and the models a refresh found. It is loaded at start-up, and a malformed file stops start-up with a message instead of being replaced.

## Meters and where each number comes from

The usage ledger (`usage.json`) counts requests and tokens for each model and keeps the limits it is told about. `GET /api/usage` returns, for each model, requests and tokens with `used`, `limit`, `remaining`, `window` (minute or day), `resets_at` and a `basis` that says where the number came from. When several sources exist for one allowance, the ledger uses this order:

1. `provider`: the provider's own response headers or key-status page.
2. `observed`: a limit the provider revealed when it refused a request.
3. `documented`: a limit from the provider's published page, with its source and checking date in `providers.rs` (see [PROVIDERS.md](PROVIDERS.md)).
4. `counted`: plain counting of what this app sent.

A limit that none of these gives is `null` and the interface says "limit not published". The meters never present a guess as a fact.

| Provider | What the meters read |
|---|---|
| Groq | `x-ratelimit-*` headers: the requests headers count the day, the tokens headers count the minute; resets are duration strings such as `2m59.56s` |
| OpenAI | the same header names, per minute |
| OpenRouter | `x-ratelimit-*` headers when present, and `GET /api/v1/key` for the free requests left today, reset at UTC midnight |
| Google Gemini | no documented headers: counted usage and the daily reset at midnight Pacific time (United States daylight-saving rule) |
| NVIDIA | no documented headers: counted usage and refusals |
| Cloudflare, SambaNova, Cohere | documented limits plus counted usage |
| Models on this PC | counted usage only; they have no allowance |

A meter turns low under 20 percent left, critical under 5 percent and empty at zero. The overall figure on the Models page is the mean of the known shares left across usable models. A refusal sets a rest and records the observed limit. Day windows roll over at the reset time the provider supplies. Context is separate: `POST /api/context` estimates the tokens of a request at four characters per token, labels the figure as an estimate, and compares it with the model's window. After a call, the provider's own `usage` object replaces the estimate. The ledger keeps the last 200 events and up to 64 models.

## Discovery of models

"Refresh free models" is the one action that finds models. It costs no allowance. It clears finished rests, probes six local runtimes on loopback, lists the models under keys you already saved, reads OpenRouter's key status, and then says in sentences what changed.

- **This PC.** Ollama (port 11434), LM Studio (1234), llama.cpp (9931), Jan (1337), GPT4All (4891) and Docker Model Runner (12434), probed on `127.0.0.1` only with `GET` and a one-second timeout, in parallel. A scan can only talk to loopback. A runtime that answers but asks for a key is reported as needing one.
- **Under saved keys.** For each provider key already in the credentials file or a saved connection, the service asks that provider's model list (20 second timeout). A refresh adds models by itself only for Groq, NVIDIA, OpenRouter and Google Gemini. OpenRouter models are added only when their id ends in `:free`, and Gemini models only when the pricing page lists them as free. OpenAI and other services that bill by default are never added automatically.
- **Limits of discovery.** At most 24 found models are kept, at most 8 per provider. No account is ever created and no key is ever guessed. Microsoft Foundry Local, which uses a changing port, is not probed. The browser's built-in model is not used.

Every model carries an origin (`bundled`, `saved` or `discovered`), a location (`cloud` or `this-pc`) and a state (`ready`, `cooling`, `needs-key`, `offline` or `disabled`).

## The voice room and what leaves the computer

The voice room has two engines and a dictation helper. `GET /api/voice/options` says which are ready and why not when they are not.

- **Gemini Live.** A speech-to-speech session over a WebSocket. The service asks Google for a short-lived token with the saved key (the key travels in a header through curl). The token allows one session and expires on its own. The page receives the socket address, the token, its expiry and the opening setup message, and then streams audio directly to Google. The saved key never reaches the browser. A session lasts 15 minutes at most. While it is open, your voice, the tutor's replies and the notes you ticked (up to 48 KiB) travel to Google. Google's free tier may use content to improve its products.
- **Relay.** Your browser turns speech into text with the browser's own speech recognition, which in some browsers uses its maker's speech service. The text and any ticked notes go to the model the Conductor picks, and the reply is spoken by the browser's own voice.
- **Dictation.** A recorded clip is sent to the local service and on to Groq (`whisper-large-v3-turbo`) for transcription. The clip is limited to 6 MiB, exists on disk only as a temporary upload file, and is deleted before the request ends.

Audio is never saved. A finished session saves a transcript of words, with the turns and usage, to `conversations.json`.

### Dictation

Dictation is the voice room's recording step made available on every page. The behaviour is modelled on what the Hex dictation app does (hold a key, speak, the words appear at the cursor); no code or asset from that app is used.

- **Who listens.** `src/app/dictation.rs` chooses in this order: a speech server found on the loopback address (`discovery::scan_speech`, GET probes only, run by `POST /api/dictation/look`, at page start and as part of `POST /api/models/refresh`), then the saved Groq connection, then nothing, in which case the page uses the browser's own recognition and sends the heard words to `POST /api/dictation/text`. A local server that stops answering is reported and the clip is not sent to Groq instead. `GET /api/dictation` returns the settings, the history, `listening` (engine, name, one plain line, what leaves the computer), the starter fillers and the limits.
- **Routes.** `GET /api/dictation`, `POST /api/dictation/settings`, `POST /api/dictation/look`, `POST /api/dictation/transcribe` (a base64 clip, same body as the voice room's), `POST /api/dictation/text`, `DELETE /api/dictation/history`. All go through the same access guard as every other route. `POST /api/voice/transcribe` now listens the same way, so the room's push-to-talk also prefers a local server and gets the word fixes.
- **Word fixes and hint.** `apply_fixes` replaces whole phrases without regard to case, then drops the never-write words with the commas that hung on them. `build_hint` makes the recognition hint from the learner's note titles and the replacement words, capped at 400 characters (Groq allows 224 tokens). Up to 40 pairs and 40 words are saved in the `dictation` block of `settings.json` (the file may now be up to 64 KiB); a saved block that no longer passes the checks falls back to the defaults.
- **History.** `dictation.json` holds the last 20 transcripts as text only (id, time, text of at most 2,300 bytes, and which service heard it). It is size capped, validated on load (a broken file is refused with a sentence, never replaced), written atomically and checked for saved keys. Audio is never stored: the clip exists only as a temporary upload file that is deleted in the same request.
- **Page.** `web/dictation-key.js` is the key gesture (hold for 330 ms alone, two quick taps lock, any other key or click cancels, Esc cancels) and is shared with the voice room, which loads it too. `web/dictation.js` records with `MediaRecorder`, shows the panel (a `popover` so it sits above the page finder), inserts at the cursor with `setRangeText` and fires an `input` event, and adds a microphone button beside the main boxes. `web/dictation-sound.js` makes the two cues and the level meter with Web Audio; `web/dictation-settings.js` builds the Dictation section of the settings page. Transcripts and server strings are always put on the page as text. The panel and meter follow the three motion levels.

### Tutor voice

The voice page has one panel, "Tutor voice", that shows the picker for the engine in use.

- **Gemini Live voice.** The service owns one table of the 30 prebuilt voices (`LIVE_VOICES` in `src/engine/voice.rs`, each with Google's one-word description) and serves it in `GET /api/voice/options`, under the Gemini Live engine as `voices`, `voice` (the chosen one) and `default_voice` (Kore). `POST /api/voice/settings` with `{"live_voice": "Puck"}` checks the name against the table, writes it to `settings.json` through `write_preferences` and answers `{"live_voice": ...}`. An unknown name is refused with a sentence and nothing is written. A saved name the table no longer holds falls back to the default when the workspace loads, and the name is checked again when a session starts. The setup message carries it in `generationConfig.speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName`. The Live service fixes the voice when a session opens, so the page offers "Restart with this voice" when the saved voice differs from the one the open session started with.
- **Relay voice.** The browser's `speechSynthesis` voices are listed by language (the learner's language first, natural or online voices first inside a group) and rebuilt on `voiceschanged`, because many browsers load them late. The voice, speed and pitch are saved in this browser's `localStorage` (`study-coach-relay-voice`), because the list differs on every device. A saved voice the device no longer has falls back to the automatic voice and the panel says so. "Hear a sample" speaks one sentence with the browser; it is not offered for a studio voice, which costs Groq allowance.
- **Studio voices.** `POST /api/voice/speak` accepts `{"text", "voice"}` with at most 200 characters and one of six English voice names, asks Groq text to speech for a WAV file through the curl transport with the saved key, records the call in the usage ledger and returns `{"audio_base64", "mime", "voice"}`. The sound is held in memory only. The page plays it with the Web Audio API, asks for the next sentence while the current one plays, and after the first refusal gives one notice and reads the rest with the browser for the rest of the room.

Every voice name, from the browser or from the service, is put on the page as text.

## Files in the data folder

The data folder is `%APPDATA%\StudyCoach` on Windows, `$XDG_DATA_HOME/study-coach` or `~/.local/share/study-coach` on Linux, and `~/Library/Application Support/StudyCoach` on macOS. `--data-dir` overrides it. Windows directories get a restricted ACL; Unix directories use mode 0700 and files 0600. Every JSON file has a size cap and is checked on load. A malformed or oversized file is refused with a message that names it, never silently replaced.

| File | Holds | Cap |
|---|---|---|
| `sources.json` | your notes | 64 sources, 16 KiB each, 180 KiB in all |
| `history.json` | accepted answers | 50 entries |
| `progress.json` | latest result per practice question | 100 records |
| `materials.json` | generated study materials | 100 items, 8 MiB |
| `settings.json` | chosen model, tour preference, Gemini Live voice, retry count and similar | 4 KiB |
| `connections.json` | saved connections and their keys | 32 connections, 256 KiB |
| `.env` | keys for the bundled Groq and NVIDIA models | 16 KiB |
| `router.json` | the Conductor's book: rests, learned quality, preference, switches, pins, found models | 256 KiB, 128 entries |
| `usage.json` | the usage ledger | 256 KiB, 200 events, 64 models |
| `conversations.json` | voice transcripts | 2 MiB, 50 conversations, 200 turns each, 4,000 bytes a turn |

Uploads are limited to 12 MiB and extracted text to 180 KiB. `documents.rs` reads text, Markdown, CSV, TSV and caption files with bounded extraction. A fixed Windows PowerShell helper reads DOCX, PPTX and XLSX through .NET ZIP and XML APIs, rejecting macros, DTDs, unsafe archive paths and excessive expansion. Windows native OCR handles screenshots and rendered PDF pages. Video imports use a supplied transcript or embedded captions when FFmpeg is installed; there is no automatic speech transcription. Rich binary extraction needs Windows; text imports and Word export are portable.

## Trust boundaries

| Boundary | What crosses it | Control |
|---|---|---|
| Browser and service | JSON on loopback | Host, Origin, session token and content-type checks; restrictive Content Security Policy |
| Service and a cloud model | the prompt and the notes chosen for it | HTTPS only, no redirects, no credentials or queries in endpoint URLs; keys go to curl on standard input, never in arguments; provider key variables are removed from the child environment; responses capped at 1 MiB |
| Service and a model on this PC | the same, over loopback | plain HTTP allowed for loopback only; discovery sends no notes |
| Browser and Gemini Live | live audio, ticked notes | short-lived one-session token; only the `/voice` document may connect |
| Service and Groq speech to text | one recording at a time | deleted before the request ends |
| Model output and the page | text | output guard, then rendered as text |

Keys are read from `.env` or the saved connections file at call time. They do not appear in state, responses, logs, history, exports or error text. A malicious process running as the same account is outside this boundary, and the credential files are not an encrypted vault.

## Limits and things not verified

- The automated tests never call a live provider: every cloud path was tested against local stand-ins, and the keys used in tests are made up. One separate live check with real Groq and NVIDIA keys was made on 2 December 2026 and is recorded in [VERIFICATION-0.3.md](VERIFICATION-0.3.md); Google Gemini, OpenRouter and the other providers were not called, and no real limit was hit, so the takeover on a real refusal is unproven. The request shapes, limits and headers follow the providers' own pages as read on 1 December 2026 (see [PROVIDERS.md](PROVIDERS.md)); a provider can change them.
- The voice room was tested against local fakes: a stand-in Gemini Live socket, a fake microphone, and stubbed speech to text. Real microphones, real browsers' speech recognition and the real Live service were not tried; only Groq speech to text was called live, once. The Live model name and the token request are pinned to Google's pages, not to a live call.
- OpenAI Realtime is not built. The browser's built-in model, Foundry Local, and a keyless public endpoint are not used.
- Tutor replies arrive in one piece rather than streaming, and tutor chats are not saved to disk. Only the voice room saves transcripts.
- Adding a free model needs only a key: the key is checked through the provider's model list and the best allowed model from that list is saved. A fixed starter name remains only for Cloudflare, SambaNova and Cohere, which have no verified list address, and the Cohere name is unconfirmed. Some model names in the provider table can still lag the provider's current list; the provider's own list is read at refresh time. See [PROVIDERS.md](PROVIDERS.md).
- The service handles one request at a time, so a long model call delays the rest of the interface.
- Quality scores before a check-up are estimates read from names. A check-up uses five questions, which is a small sample.
- Meters for providers that publish no limits show counted usage only. Provider quotas and account billing are the provider's and cannot be seen by the app. The app cannot tell whether a key's account has billing turned on.
- The historical evaluator's results are unchanged, and application checks are additional guards, not retroactive changes to evaluation scores.
- What was run and what was not is recorded in [VERIFICATION-0.3.md](VERIFICATION-0.3.md).


> Correction, 9 December 2026: since version 0.3 the app no longer calls `core::answer` directly. It builds the same prompt with `core::build_payload`, decodes the reply with `core::decode_completion`, and sends the request through the Conductor (`src/conductor.rs`). The evaluator still calls `core::answer`.

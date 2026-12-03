# Model services Study Coach knows

Every fact here was read from the service's own pages, or from the research reports in the lab, on **2026-12-01**. The date appears on every row because limits and plans change often. The same facts, with the same date, are in `src/engine/providers.rs` (`DOCS_CHECKED`). Where a page gave no answer, this file says "not stated" instead of guessing. No call to any of these services was made while checking; the numbers come from documentation and user reports, not from a live key.

Free means free of charge for a student without buying credit. Allowances are the provider's and can change. Study Coach cannot see your account's billing settings.

## How to read the "meter" column

Study Coach shows a meter for each model. Each number has a basis, and the order of trust is: the provider's own headers or key status, then a limit seen when the provider refused a request, then a documented limit, then plain counting. "Counted" means the app counted what it sent, which only matches the provider if you use the key nowhere else. "Limit not published" is shown where nothing better exists.

## Free model services the app offers

| Service | Free today | Card needed | What happens to what you send | Where the meter numbers come from | Source address | Checked |
|---|---|---|---|---|---|---|
| Groq | Yes, on the Free plan. The docs show only the Developer plan's base limits (30 requests a minute, 1,000 a day, 8,000 tokens a minute, 200,000 tokens a day for `openai/gpt-oss-120b`, `openai/gpt-oss-20b` and `qwen/qwen3.8-27b`). Your exact free limits are only in your account. | No. A card is only needed to move up to the Developer plan. | Not kept by default; inputs and outputs may be logged for up to 30 days. Training use on the free plan is not stated. | Provider headers on replies: the requests headers count the day, the tokens headers count the minute. Resets are duration strings. No limit is documented in the app for the free plan, so none is invented. | https://console.groq.com/docs/rate-limits , https://console.groq.com/docs/billing-faqs.md , https://console.groq.com/docs/your-data | 2026-12-01 |
| Google Gemini (OpenAI-compatible endpoint) | Yes, for the models the pricing page marks free: `gemini-4-hydrogen`, `gemini-3.8-flash`, `gemini-3.6-flash`, `gemini-3.5-flash-lite`, `gemini-3.1-flash-lite`, `gemini-3-flash-preview`, `gemini-2.5-flash-lite`. Google no longer prints per-model numbers in its docs. | No. Some free projects ask for a phone check (error `FREE_TIER_VERIFICATION_REQUIRED`), and accounts under 18 or unverified are sent to age verification. | On the free tier, Google may use what you send to improve its products and people may read it. Keep private notes out. | No documented headers. Counted usage, plus the error code that tells a per-minute limit from the daily quota. The day resets at midnight Pacific time. | https://aistudio.google.com/docs/openai.md , https://aistudio.google.com/docs/pricing.md , https://aistudio.google.com/docs/rate-limits.md , https://aistudio.google.com/docs/verification.md | 2026-12-01 |
| OpenRouter | Yes, for models whose id ends in `:free`: 20 requests a minute, and 50 a day (1,000 a day once you have bought 10 credits). Only about ten free models exist and the list changes quickly. | Not stated for free models. | Depends on the company that runs each free model. Your OpenRouter privacy settings decide which companies may be used. | Documented limit (20 a minute, 50 a day as the floor) plus the key status page, which reports the free requests used and left today. The `x-ratelimit-*` headers appear only on refusals. | https://openrouter.ai/docs/api-reference/limits , https://openrouter.ai/docs/guides/privacy/logging , https://openrouter.ai/api/v1/models | 2026-12-01 |
| NVIDIA (build.nvidia.com) | A free trial for prototyping, with a key from build.nvidia.com. About 40 requests a minute are reported by users; NVIDIA publishes no limits. Some accounts in a Personal organization can list models but are refused on chat. | Not stated. | Under NVIDIA's trial terms. How it handles what you send could not be confirmed. Keep private notes out. | No documented headers. Counted usage, and a refusal is read as "slow down". | https://docs.api.nvidia.com/nim/docs/api-quickstart , https://forums.developer.nvidia.com/t/api-rate-limit-increase-is-not-granted-by-requesting-it-here/368420 | 2026-12-01 |
| Cloudflare Workers AI | 10,000 Neurons a day (Cloudflare's unit of work), reset at 00:00 UTC. Up to 300 text requests a minute for models that need no paid plan. You also need your Cloudflare account ID. Which models are free-eligible was not verified. | Not stated. | Cloudflare says it does not train on what you send and does not keep it after the answer in normal use. | Documented 300 requests a minute plus counted usage. The daily Neuron pool is not a request or token count, so it is not metered. | https://developers.cloudflare.com/workers-ai/platform/pricing/ , https://developers.cloudflare.com/workers-ai/platform/limits/ , https://developers.cloudflare.com/workers-ai/platform/data-usage/ | 2026-12-01 |
| SambaNova | Without a payment method, `gpt-oss-120b` and `gemma-4-31B-it` get 20 requests a minute, 20 requests a day and 200,000 tokens a day. All its models are previews and can disappear at short notice. | Conflicting pages: the rate-limit page says free without a card, the plans page asks for a payment method and credit. Treated as not confirmed. | Not stated. Keep private notes out. | Documented limits for those two models plus counted usage. | https://docs.sambanova.ai/docs/en/models/rate-limits , https://cloud.sambanova.ai/plans | 2026-12-01 |
| Cohere (trial key) | A trial key allows 1,000 calls a month and 20 chat requests a minute. | Not stated. | Not confirmed for trial keys. | Documented 20 requests a minute. The monthly cap is not tracked, because it has no window in the meter. | https://docs.cohere.com/docs/rate-limits , https://docs.cohere.com/docs/compatibility-api | 2026-12-01 |
| OpenAI | No free allowance, as stated in the app's own provider table; OpenAI's pricing page was not rechecked for chat. You add credit and pay for use. The app lists it so you can connect a paid key; it is never added or used unless you saved a key. | Yes. | OpenAI's own data terms apply. | Provider headers, per minute, with duration-string resets. | https://developers.openai.com/api/docs/guides/rate-limits | 2026-12-01 |

Adding a free model needs only a key. For Groq, Google Gemini, OpenRouter, NVIDIA and OpenAI the app asks the service for its list of models. That request needs no model name and uses none of your allowance. "Find my models" saves the connection with the best model from that live list, judged by the app's quality estimate, and a refresh then adds the others under the usual caps. The app may only add models that are free to use: for OpenRouter that means names ending in `:free`, and for Google Gemini only the free models in the table above. A refused key gets one sentence about the key, network trouble gets a different sentence, and a missing model is never blamed on the key. OpenRouter and NVIDIA list their models without a key, so the list alone cannot show that a key works: OpenRouter's key status endpoint (which needs the key and costs nothing) checks it, and NVIDIA gets one tiny chat request with the chosen model. The learner sees a model name only after opening "Choose a different model".

A fixed starter name remains only where the app has no verified list address. Checked against the research reports on 2026-12-02. A test fails if any starter or suggested name is one the research marks retired or shut down.

| Service | Starter in the app | Where the name comes from |
|---|---|---|
| Cloudflare Workers AI | `@cf/meta/llama-3.3-70b-instruct-fp8-fast` | On Cloudflare's own model page and in its JSON-mode list. https://developers.cloudflare.com/workers-ai/models/llama-3.3-70b-instruct-fp8-fast/ |
| SambaNova | `gpt-oss-120b` | One of the two models its free tier names. https://docs.sambanova.ai/docs/en/models/rate-limits |
| Cohere | `command-r-plus` | The trial-limit table names Command R+, but the research could not confirm the exact id string, so it is not confirmed. A refused name is reported as a missing model, never as a wrong key. https://docs.cohere.com/docs/rate-limits |

Names removed from the app on 2026-12-02: `llama-3.3-70b-versatile` (Groq shutdown 2026-08-16), `gemini-2.5-flash` (Google shutdown 2026-12-01), `Meta-Llama-3.3-70B-Instruct` (not a SambaNova free-tier model), and the unlisted starters for OpenRouter, NVIDIA and OpenAI, which now come from the live list.

## Models on this PC

These run on your own computer. They cost no allowance, need no key and send nothing out. The app looks for them on `127.0.0.1` only, using a plain `GET` with a one-second wait.

| Runtime | Port probed | How the model list and context length are read | Source address | Checked |
|---|---|---|---|---|
| Ollama | 11434 | `GET /api/tags`; the default window is 4,096 tokens unless you changed it | https://docs.ollama.com/api/openai-compatibility | 2026-12-01 |
| LM Studio | 1234 | `GET /api/v1/models` (then the older `/api/v0/models`, then `/v1/models`) | https://lmstudio.ai/docs/developer/rest/list | 2026-12-01 |
| llama.cpp server | 9931 (older builds used 8080, which is not probed) | `GET /v1/models`, and `/props` for the window it really runs with | https://raw.githubusercontent.com/ggml-org/llama.cpp/master/tools/server/README.md | 2026-12-01 |
| Jan | 1337 | `GET /v1/models`; its health check and context field were not verified | https://docs.jan.ai/desktop/api-server | 2026-12-01 |
| GPT4All | 4891, only when its API server is switched on | `GET /v1/models` | https://docs.gpt4all.io/gpt4all_api_server/home.html | 2026-12-01 |
| Docker Model Runner | 12434, only when host access is switched on | `GET /engines/v1/models` | https://docs.docker.com/ai/model-runner/api-reference/ | 2026-12-01 |

Not probed: Microsoft Foundry Local (its port changes every run) and the browser's own built-in model.

## Listening on this PC

Dictation (hold a key, speak, the words appear at the cursor) can turn speech into text on your own computer, so nothing you say leaves it. You start the server yourself, and the owner installs it personally: Study Coach installs, downloads and starts nothing. When you press **Look again** in the Dictation settings (and once when the app opens, and on **Refresh free models**), the app asks `127.0.0.1` only, with a plain `GET` and a one-second wait, whether a speech server is answering. It never sends audio during that look.

A server counts when its transcription route, `/v1/audio/transcriptions`, answers a `GET` with "method not allowed" or "missing form" (HTTP 405, 422, 400 or 415), which shows that the route exists. The app then reads `GET /v1/models` and asks for the first model whose name contains whisper, parakeet, moonshine or transcri; with no list it asks for `whisper-1`. Your clips are then sent to `POST http://127.0.0.1:<port>/v1/audio/transcriptions` with no key, together with your language, a hint built from your note titles and the model name. If that server stops answering, the app says so and does not quietly send the clip to the cloud.

| Server | Port probed | What the pages say | Source address | Checked |
|---|---|---|---|---|
| Speaches (MIT, OpenAI-compatible, faster-whisper, CPU or GPU) | 8000 | Its speech-to-text page sets `SPEACHES_BASE_URL` to `http://localhost:8000` and serves `/v1/audio/transcriptions`; models are Systran faster-whisper builds such as `Systran/faster-whisper-small`. Installation is Docker or `uv`; the pages fetched do not state Windows support, and no model size was found. | https://speaches.ai/usage/speech-to-text/ , https://github.com/speaches-ai/speaches | 2026-12-02 |
| LocalAI | 8080 | Its README starts the server on port 8080 (`-p 8080:8080`). That it serves the OpenAI transcription route comes from a search summary of the Open WebUI documentation, not from a page fetched in full. | https://github.com/mudler/LocalAI , https://docs.openwebui.com/features/chat-conversations/audio/speech-to-text/self-hosted-stt.md | 2026-12-02 |
| whisper.cpp server | not used | It also defaults to port 8080 but answers on `/inference`, not on the OpenAI route, so the route check above never accepts it. A small adapter would be needed. | https://github.com/ggml-org/whisper.cpp/tree/master/examples/server | 2026-12-02 |

If nothing is found, dictation uses your saved Groq connection (Groq's `whisper-large-v3-turbo`, 25 MB a clip on the free tier, a recognition hint of at most 224 tokens; the app keeps its hint under 400 characters), and without one it uses your browser's own listening where the browser has it. In the second case the clip goes to Groq and is deleted from this computer once it is turned into text; in the third, depending on the browser, its maker's speech service may receive your voice. The Dictation settings and the listening panel say which of the three is in use in one line.

How this app behaves is modelled on the Hex dictation app (a Mac and Windows dictation program: hold a key, speak, the text appears at the cursor). No Hex code, asset or program is installed, called or copied.

## Voice services

| Service | Use | Free today | Data note | Source address | Checked |
|---|---|---|---|---|---|
| Gemini Live | The voice room's live speech to speech. The app uses a short-lived token so your key stays on this PC. A session lasts 15 minutes at most. | The pricing page lists the Live audio models as "Free of charge". Per-model rate limits are only visible inside AI Studio. | Your voice, the tutor's replies and the notes you tick travel to Google. Free-tier content may be used to improve Google products. | https://aistudio.google.com/docs/pricing.md.txt , https://aistudio.google.com/docs/live-api/get-started-websocket.md.txt | 2026-12-01 |
| Groq speech to text (`whisper-large-v3-turbo`) | Dictation clips and push-to-talk in the voice room | Offered by Groq. The table the research read shows 20 requests a minute and 2,000 a day, but it did not say which plan those numbers belong to, so the free-plan allowance for speech was not confirmed. | Each clip goes to Groq, then it is deleted from this PC. | https://console.groq.com/docs/speech-to-text , https://console.groq.com/docs/rate-limits | 2026-12-01 |

### Tutor voices

| Service | Use | What was read | Source address | Checked |
|---|---|---|---|---|
| Gemini Live voices (`gemini-3.8-live`) | The 30 prebuilt voices of the Tutor voice picker, in `LIVE_VOICES` in `src/engine/voice.rs`. | The Live capabilities page says the live model has "30 preset voices" and says its voice is set in `speech_config.voice_config.prebuilt_voice_config.voice_name`; on the wire that is `setup.generationConfig.speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName` (the API reference lists `speechConfig`, `voiceConfig`, `prebuiltVoiceConfig` and `voiceName` under the generation config). The Live pages do not name the 30 voices. The names and one-word descriptions are those of the 30 prebuilt voices in the speech generation guide (Zephyr, Puck, Charon, Kore and 26 more), which the Live page says differ slightly from the Live set. The default is Kore, the voice Google's own Live example uses. A newer model, `gemini-4-live`, lists more than 2,000 voices through `GET /v1beta/voices?type=prebuilt`; that call needs a key and was not made. | https://aistudio.google.com/docs/live-api/capabilities , https://aistudio.google.com/docs/speech-generation#voices , https://aistudio.google.com/api-reference/generate-content , https://aistudio.google.com/docs/models/gemini-3.8-live | 2026-12-02 |
| Groq text to speech (`canopylabs/orpheus-v1-english`) | Studio voices for the relay. | `POST https://api.groq.com/openai/v1/audio/speech`, input at most 200 characters, voices autumn, diana, hannah, austin, daniel, troy, `response_format` always sent (the Orpheus page says wav; the API reference lists several formats and a different default). Free-plan allowance for speech was not confirmed: the rate-limit table shows 10 requests a minute and 100 a day for Orpheus without saying which plan. Each sentence goes to Groq and the sound is dropped after it plays. | https://console.groq.com/docs/text-to-speech , https://console.groq.com/docs/text-to-speech/orpheus , research/speech.md | 2026-12-01 |

## No longer free, or not offered

| Service | Why it is not offered | Source address | Checked |
|---|---|---|---|
| GitHub Models | Fully retired on 2026-07-30. The catalog and the inference API are gone. | https://docs.github.com/en/github-models/prototyping-with-ai-models | 2026-12-01 |
| Mistral (La Plateforme) | Free mode has no API use. A key can be made, but chat requests fail with HTTP 402 (code 2314) until prepaid credit or a paid plan is added. | https://docs.mistral.ai/deployment/laplateforme/tier/ | 2026-12-01 |
| Cerebras | No permanent free tier. The 5 USD trial credit is only granted after you add a verified payment method, and it expires after 30 days. | https://inference-docs.cerebras.ai/support/rate-limits | 2026-12-01 |
| Hugging Face Inference Providers | Free accounts get no credits (the PRO plan gets 2 USD a month). | https://huggingface.co/docs/inference-providers/pricing | 2026-12-01 |
| Together AI | No general free tier. The one free chat model, `Prism-ML/Ternary-Bonsai-27B`, was not confirmed as usable without a balance. | https://docs.together.ai/docs/serverless-models | 2026-12-01 |
| OpenAI Realtime (voice) | Paid only, and not built into 0.3. | https://developers.openai.com/api/docs/pricing | 2026-12-01 |
| Keyless public endpoints (Pollinations, LLM7) | No account means no contract, no way to delete what you sent and no data-use promise. Limits are tiny (Pollinations: one request every 45 seconds, 100 a day) and the services can vanish. The app never sends your notes to one. | https://raw.githubusercontent.com/pollinations/pollinations/master/APIDOCS.md | 2026-12-01 |

A refresh adds models by itself only for Groq, NVIDIA, OpenRouter (`:free` models only) and Google Gemini (only the models in the free list above). It never adds OpenAI, and it never uses a service you did not connect.

## What could not be verified

- Groq's free-plan limits and its phone, region and age checks.
- NVIDIA's card, phone, rate limits and data terms from an official page.
- OpenRouter's card requirement and the data policy of each free model.
- Gemini's current per-model free limits (shown only in AI Studio) and which regions are supported.
- Cloudflare's card requirement and which models count against the free pool.
- SambaNova's card requirement, JSON mode and data policy; Cohere's data policy.
- Every number above came from documentation. Nothing was confirmed by a live request with a key.

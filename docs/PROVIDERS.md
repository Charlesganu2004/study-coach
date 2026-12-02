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

Starter models: the app fills in a starter model for each service so you never have to look up a name. Research on 1 December 2026 found some starters to be out of date or unconfirmed. Treat the starter as a suggestion and use "Refresh free models" to read the real list under your key.

| Service | Starter in the app | What the research found |
|---|---|---|
| Groq | `llama-3.3-70b-versatile` | Groq's deprecation page lists a shutdown of 16 August 2026 for it, yet its models page still lists it as production. The research default is `openai/gpt-oss-120b`. https://console.groq.com/docs/deprecations |
| Google Gemini | `gemini-2.5-flash` | Deprecated, with shutdown on 2026-12-01; Google routes it to `gemini-3.5-flash-lite`. https://aistudio.google.com/docs/deprecations.md |
| NVIDIA | `meta/llama-3.3-70b-instruct` | Not among the model ids the research confirmed in NVIDIA's list on that day. https://integrate.api.nvidia.com/v1/models |
| SambaNova | `Meta-Llama-3.3-70B-Instruct` | Not one of the two free-tier models above, so the free limits do not apply to it. https://docs.sambanova.ai/docs/en/models/rate-limits |
| OpenRouter, Cloudflare, Cohere, OpenAI | `openrouter/free`, `@cf/meta/llama-3.3-70b-instruct-fp8-fast`, `command-r-plus`, `gpt-4o-mini` | Not contradicted by the research, and not checked against a live list. |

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

## Voice services

| Service | Use | Free today | Data note | Source address | Checked |
|---|---|---|---|---|---|
| Gemini Live | The voice room's live speech to speech. The app uses a short-lived token so your key stays on this PC. A session lasts 15 minutes at most. | The pricing page lists the Live audio models as "Free of charge". Per-model rate limits are only visible inside AI Studio. | Your voice, the tutor's replies and the notes you tick travel to Google. Free-tier content may be used to improve Google products. | https://aistudio.google.com/docs/pricing.md.txt , https://aistudio.google.com/docs/live-api/get-started-websocket.md.txt | 2026-12-01 |
| Groq speech to text (`whisper-large-v3-turbo`) | Dictation clips and push-to-talk in the voice room | Offered by Groq. The table the research read shows 20 requests a minute and 2,000 a day, but it did not say which plan those numbers belong to, so the free-plan allowance for speech was not confirmed. | Each clip goes to Groq, then it is deleted from this PC. | https://console.groq.com/docs/speech-to-text , https://console.groq.com/docs/rate-limits | 2026-12-01 |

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

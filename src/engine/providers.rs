//! The provider table: parameter quirks, limit headers, failure classes, model lists and
//! documented limits with their source and date.
//!
//! Every fact here comes from the research reports in the lab (checked 2026-12-01). Where
//! a provider documents nothing, the code says nothing: an empty snapshot, no limit.

use super::types::{
    parse_duration_seconds, Allowance, Basis, Failure, HttpMeta, LimitSnapshot, ProviderKind,
    TokenUsage, Window,
};
use serde_json::{json, Value};

/// The day the limits and facts in this file were last checked against the providers' pages.
pub const DOCS_CHECKED: &str = "2026-12-01";

/// Whether a provider's free tier asks for a payment card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardNeed {
    No,
    Yes,
    NotStated,
}

impl CardNeed {
    /// "no", "yes" or "not-stated".
    pub fn as_str(self) -> &'static str {
        match self {
            CardNeed::No => "no",
            CardNeed::Yes => "yes",
            CardNeed::NotStated => "not-stated",
        }
    }
}

/// One provider the interface offers, with the words a learner sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    pub kind: ProviderKind,
    pub label: &'static str,
    /// The chat endpoint. Cloudflare's holds `{account_id}`; see `chat_endpoint_for`.
    pub chat_endpoint: &'static str,
    /// The page where a key is created.
    pub key_page: &'static str,
    pub card: CardNeed,
    /// One plain sentence on the free allowance.
    pub free_allowance: &'static str,
    /// One plain sentence on what the provider does with what you send.
    pub data_use: &'static str,
    /// A model name to start with, only for a provider that has no model list address, so
    /// a learner never has to look one up. A provider with a list gets its best model
    /// from the live list instead.
    pub starter_model: Option<&'static str>,
}

// Starter names are kept only for the three providers whose model list address is not
// verified. Checked 2026-12-02 against the research reports:
// - Cloudflare: `@cf/meta/llama-3.3-70b-instruct-fp8-fast` is on Cloudflare's own model
//   page and in its JSON-mode list (free-tiers-b.md, section 2).
// - SambaNova: `gpt-oss-120b` is one of the two models its free tier names
//   (free-tiers-b.md, section 4).
// - Cohere: the trial-limit table names Command R+ (free-tiers-b.md, section 6); the
//   report could not confirm the exact id string, so a refused name is reported as a
//   missing model, never as a wrong key.
static OFFERED: [ProviderInfo; 8] = [
    ProviderInfo {
        kind: ProviderKind::Groq,
        label: "Groq",
        chat_endpoint: "https://api.groq.com/openai/v1/chat/completions",
        key_page: "https://console.groq.com/keys",
        card: CardNeed::No,
        free_allowance: "Free with no card; your exact limits are shown in your Groq account and are at most about 30 requests a minute and 1,000 a day.",
        data_use: "Groq does not keep what you send by default, though it may log it for up to 30 days; whether free-plan text is used for training is not stated.",
        starter_model: None,
    },
    ProviderInfo {
        kind: ProviderKind::Gemini,
        label: "Google Gemini",
        chat_endpoint: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        key_page: "https://aistudio.google.com/apikey",
        card: CardNeed::No,
        free_allowance: "Free with no card for several models; Google does not publish the numbers, your limits are shown in AI Studio and reset at midnight Pacific time.",
        data_use: "On the free tier Google may use what you send to improve its products and people may read it, so keep private or sensitive notes out.",
        starter_model: None,
    },
    ProviderInfo {
        kind: ProviderKind::OpenRouter,
        label: "OpenRouter",
        chat_endpoint: "https://openrouter.ai/api/v1/chat/completions",
        key_page: "https://openrouter.ai/settings/keys",
        card: CardNeed::NotStated,
        free_allowance: "Free models only (their names end in :free): 20 requests a minute and 50 a day, with more each day once you have bought credit.",
        data_use: "What happens to your text depends on the company that runs each free model; your OpenRouter privacy settings decide which companies can be used.",
        starter_model: None,
    },
    ProviderInfo {
        kind: ProviderKind::Nvidia,
        label: "NVIDIA",
        chat_endpoint: "https://integrate.api.nvidia.com/v1/chat/completions",
        key_page: "https://build.nvidia.com/settings/api-keys",
        card: CardNeed::NotStated,
        free_allowance: "A free trial meant for prototyping; users report about 40 requests a minute, and NVIDIA does not publish limits.",
        data_use: "NVIDIA's trial terms apply; how it handles what you send could not be confirmed, so keep private notes out.",
        starter_model: None,
    },
    ProviderInfo {
        kind: ProviderKind::Cloudflare,
        label: "Cloudflare Workers AI",
        chat_endpoint: "https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1/chat/completions",
        key_page: "https://developers.cloudflare.com/workers-ai/get-started/rest-api/",
        card: CardNeed::NotStated,
        free_allowance: "10,000 Neurons a day free (Cloudflare's unit of work), reset at midnight UTC, and up to 300 requests a minute; you also need your Cloudflare account ID.",
        data_use: "Cloudflare says it does not train on what you send and does not keep it after the answer in normal use.",
        starter_model: Some("@cf/meta/llama-3.3-70b-instruct-fp8-fast"),
    },
    ProviderInfo {
        kind: ProviderKind::SambaNova,
        label: "SambaNova",
        chat_endpoint: "https://api.sambanova.ai/v1/chat/completions",
        key_page: "https://cloud.sambanova.ai/apis",
        card: CardNeed::NotStated,
        free_allowance: "Without a payment method, two models get 20 requests and 200,000 tokens a day; the models are previews and can disappear at short notice.",
        data_use: "SambaNova's data policy could not be confirmed, so keep private notes out.",
        starter_model: Some("gpt-oss-120b"),
    },
    ProviderInfo {
        kind: ProviderKind::Cohere,
        label: "Cohere",
        chat_endpoint: "https://api.cohere.ai/compatibility/v1/chat/completions",
        key_page: "https://dashboard.cohere.com/api-keys",
        card: CardNeed::NotStated,
        free_allowance: "A trial key allows 1,000 calls a month and 20 requests a minute.",
        data_use: "Cohere's data policy for trial keys could not be confirmed, so keep private notes out.",
        starter_model: Some("command-r-plus"),
    },
    ProviderInfo {
        kind: ProviderKind::OpenAi,
        label: "OpenAI",
        chat_endpoint: "https://api.openai.com/v1/chat/completions",
        key_page: "https://platform.openai.com/api-keys",
        card: CardNeed::Yes,
        free_allowance: "There is no free allowance: you add credit and pay for what you use.",
        data_use: "OpenAI's own data terms apply to what you send; read them before sending private notes.",
        starter_model: None,
    },
];

/// The eight providers the interface offers, in the order it shows them. GitHub Models,
/// Mistral, Cerebras, Hugging Face and Together are not offered as free options.
pub fn offered_providers() -> &'static [ProviderInfo] {
    &OFFERED
}

/// The table row for a provider, or `None` for one that is not offered.
pub fn provider_info(kind: ProviderKind) -> Option<&'static ProviderInfo> {
    OFFERED.iter().find(|info| info.kind == kind)
}

impl ProviderInfo {
    /// The chat endpoint to call. Cloudflare needs the account ID, which is part of its
    /// URL; every other provider ignores it.
    pub fn chat_endpoint_for(&self, account_id: Option<&str>) -> Result<String, String> {
        if !self.chat_endpoint.contains("{account_id}") {
            return Ok(self.chat_endpoint.to_owned());
        }
        match account_id.map(str::trim) {
            Some(id)
                if (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()) =>
            {
                Ok(self.chat_endpoint.replace("{account_id}", id))
            }
            _ => Err(format!(
                "{} needs your Cloudflare account ID: copy it from the page where you create the key.",
                self.label
            )),
        }
    }

    /// Whether the provider has a model list address, so a key can be checked and a model
    /// chosen without naming one.
    pub fn has_model_list(&self) -> bool {
        models_url(self.chat_endpoint).is_some()
    }

    /// The row as the entry of `providers` in `GET /api/models`: the words a learner reads
    /// when adding a free model. `needs_card` is `null` when the provider does not say.
    pub fn catalog_json(&self) -> Value {
        json!({
            "id": self.kind.id(),
            "label": self.label,
            "endpoint": self.chat_endpoint,
            "key_page": self.key_page,
            "needs_card": match self.card {
                CardNeed::Yes => json!(true),
                CardNeed::No => json!(false),
                CardNeed::NotStated => Value::Null,
            },
            "free_allowance": self.free_allowance,
            "data_note": self.data_use,
            "starter_model": self.starter_model,
        })
    }

    /// The row as the JSON the interface shows.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.kind.id(),
            "label": self.label,
            "chat_endpoint": self.chat_endpoint,
            "needs_account_id": self.chat_endpoint.contains("{account_id}"),
            "key_page": self.key_page,
            "card": self.card.as_str(),
            "free_allowance": self.free_allowance,
            "data_use": self.data_use,
        })
    }
}

/// Builds the body of a chat request in the form each provider accepts. `messages` is the
/// OpenAI message array. The output limit field is named per provider; Groq's
/// `openai/gpt-oss-` models are asked to leave their reasoning out of the reply, as
/// `core.rs` does; SambaNova rejects unknown parameters, so it gets only the standard
/// ones; OpenAI gets neither temperature nor top_p because reasoning models refuse them.
pub fn chat_payload(
    kind: ProviderKind,
    model: &str,
    messages: &Value,
    temperature: f64,
    max_output_tokens: u64,
) -> Value {
    let mut payload = json!({"model": model, "messages": messages, "stream": false});
    if kind != ProviderKind::OpenAi {
        payload["temperature"] = json!(temperature);
    }
    if !matches!(kind, ProviderKind::SambaNova | ProviderKind::OpenAi) {
        payload["top_p"] = json!(1.0);
    }
    match kind {
        ProviderKind::Groq => {
            payload["max_completion_tokens"] = json!(max_output_tokens);
            if model.starts_with("openai/gpt-oss-") {
                payload["include_reasoning"] = json!(false);
            }
        }
        ProviderKind::OpenRouter | ProviderKind::Cerebras | ProviderKind::OpenAi => {
            payload["max_completion_tokens"] = json!(max_output_tokens);
        }
        _ => payload["max_tokens"] = json!(max_output_tokens),
    }
    payload
}

/// Reads the rate-limit headers of a reply into a snapshot taken at `now` (Unix seconds).
/// Groq and OpenAI send `x-ratelimit-*` headers with duration resets; OpenRouter sends
/// `x-ratelimit-*` with an epoch-millisecond reset on refused requests. Providers that
/// document no headers give an empty snapshot.
pub fn rate_limit_snapshot(kind: ProviderKind, meta: &HttpMeta, now: u64) -> LimitSnapshot {
    let mut snapshot = LimitSnapshot {
        requests: Vec::new(),
        tokens: Vec::new(),
        observed_at: now,
    };
    match kind {
        // Groq: the "requests" headers count the day, the "tokens" headers the minute.
        ProviderKind::Groq => {
            snapshot
                .requests
                .extend(duration_allowance(meta, "requests", Window::Day, now));
            snapshot
                .tokens
                .extend(duration_allowance(meta, "tokens", Window::Minute, now));
        }
        ProviderKind::OpenAi => {
            snapshot
                .requests
                .extend(duration_allowance(meta, "requests", Window::Minute, now));
            snapshot
                .tokens
                .extend(duration_allowance(meta, "tokens", Window::Minute, now));
        }
        ProviderKind::OpenRouter => snapshot.requests.extend(openrouter_allowance(meta, now)),
        _ => {}
    }
    snapshot
}

fn header_count(meta: &HttpMeta, name: &str) -> Option<u64> {
    meta.header(name)?.trim().parse().ok()
}

/// The longest wait a header may ask for, in seconds: a week. A longer figure is a broken
/// header, and it must never overflow a sum with the clock or rest a model for good.
const MAX_HEADER_SECONDS: u64 = 7 * 86_400;

/// A duration read from a header, rounded up and held to a week.
fn header_seconds(seconds: f64) -> u64 {
    (seconds.ceil().clamp(0.0, MAX_HEADER_SECONDS as f64)) as u64
}

/// A reset time read from a header, held to a week after `now`.
fn bounded_reset(at: u64, now: u64) -> u64 {
    at.min(now.saturating_add(MAX_HEADER_SECONDS))
}

/// `x-ratelimit-{limit,remaining,reset}-{suffix}` as one allowance, when any is present.
fn duration_allowance(
    meta: &HttpMeta,
    suffix: &str,
    window: Window,
    now: u64,
) -> Option<Allowance> {
    let limit = header_count(meta, &format!("x-ratelimit-limit-{suffix}"));
    let remaining = header_count(meta, &format!("x-ratelimit-remaining-{suffix}"));
    let resets_at = meta
        .header(&format!("x-ratelimit-reset-{suffix}"))
        .and_then(parse_duration_seconds)
        .map(|seconds| now.saturating_add(header_seconds(seconds)));
    (limit.is_some() || remaining.is_some() || resets_at.is_some()).then_some(Allowance {
        window,
        limit,
        remaining,
        resets_at,
        basis: Basis::Provider,
    })
}

/// OpenRouter's `x-ratelimit-{limit,remaining,reset}`. The reset is epoch milliseconds.
/// The headers do not say which window they count, so a reset within two minutes is read
/// as the per-minute window and a later one as the daily window.
fn openrouter_allowance(meta: &HttpMeta, now: u64) -> Option<Allowance> {
    let limit = header_count(meta, "x-ratelimit-limit");
    let remaining = header_count(meta, "x-ratelimit-remaining");
    let resets_at = header_count(meta, "x-ratelimit-reset")
        .map(|millis| bounded_reset(millis.div_ceil(1000), now));
    if limit.is_none() && remaining.is_none() && resets_at.is_none() {
        return None;
    }
    let window = match resets_at {
        Some(at) if at.saturating_sub(now) > 120 => Window::Day,
        _ => Window::Minute,
    };
    Some(Allowance {
        window,
        limit,
        remaining,
        resets_at,
        basis: Basis::Provider,
    })
}

/// What the error body of a refused request says, flattened for matching.
struct ErrorInfo {
    /// The provider's message, trimmed and cut to 200 characters.
    message: String,
    /// Codes, types, statuses and the message in lower case, for substring checks.
    signals: String,
    /// OpenRouter's `error.metadata.limit_source`.
    limit_source: String,
}

fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn read_error(body: &[u8]) -> ErrorInfo {
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let root = match &parsed {
        Value::Array(items) => items.first().unwrap_or(&Value::Null),
        other => other,
    };
    let error = root.get("error").unwrap_or(root);
    let source = if root.get("error").is_some_and(Value::is_object) {
        error
    } else {
        root.get("errors")
            .and_then(|list| list.get(0))
            .unwrap_or(root)
    };
    let mut message = text_of(source.get("message"));
    if message.is_empty() {
        message = text_of(error.as_str().map(|_| error));
    }
    if message.is_empty() {
        message = text_of(root.get("message").or_else(|| root.get("detail")));
    }
    let metadata = source.get("metadata").unwrap_or(&Value::Null);
    let limit_source = text_of(metadata.get("limit_source")).to_ascii_lowercase();
    let mut signals = String::new();
    for part in [
        text_of(source.get("code")),
        text_of(source.get("type")),
        text_of(source.get("status")),
        text_of(metadata.get("error_type")),
        limit_source.clone(),
        text_of(root.get("title")),
        text_of(root.get("code")),
        message.clone(),
    ] {
        signals.push_str(&part.to_ascii_lowercase());
        signals.push(' ');
    }
    let message: String = message
        .chars()
        .filter(|ch| !ch.is_control())
        .take(200)
        .collect();
    ErrorInfo {
        message: message.trim().to_owned(),
        signals,
        limit_source,
    }
}

fn retry_after_header(meta: &HttpMeta) -> Option<u64> {
    let text = meta.header("retry-after")?.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    parse_duration_seconds(text).map(header_seconds)
}

/// Reads a refused or failed reply into a `Failure`, using the status, `retry-after`,
/// the rate-limit headers and the provider's error codes. A reply with a 2xx status is
/// not a failure and gives `None`. `now` is Unix seconds.
pub fn classify_failure(
    kind: ProviderKind,
    meta: &HttpMeta,
    body: &[u8],
    now: u64,
) -> Option<Failure> {
    let status = meta.status;
    if (200..300).contains(&status) {
        return None;
    }
    let info = read_error(body);
    let has = |word: &str| info.signals.contains(word);
    let missing_model = has("model_not_found")
        || has("model_decommissioned")
        || has("decommission")
        || has("does not exist")
        || has("no such model")
        || has("model not found");
    Some(match status {
        401 => Failure::Unauthorized,
        402 => {
            if info.limit_source == "openrouter_in_flight_budget" {
                Failure::RateLimited {
                    retry_after_seconds: retry_after_header(meta),
                }
            } else {
                Failure::CreditsExhausted
            }
        }
        403 => {
            if info.limit_source.contains("budget")
                || info.limit_source == "openrouter_key_limit"
                || info.limit_source == "openrouter_credits"
            {
                Failure::CreditsExhausted
            } else {
                Failure::Unauthorized
            }
        }
        404 => {
            if has("not found for account") {
                Failure::Unauthorized
            } else {
                Failure::ModelUnavailable
            }
        }
        408 => Failure::Timeout,
        429 => classify_limit(kind, meta, &info, now),
        400 | 413 | 415 | 422 => {
            if missing_model {
                Failure::ModelUnavailable
            } else if has("api key not valid") || has("api_key_invalid") {
                // Google answers a wrong key with a 400, not a 401.
                Failure::Unauthorized
            } else {
                Failure::RequestRejected(info.message)
            }
        }
        _ => Failure::ProviderError(status),
    })
}

/// Tells a per-minute limit from an exhausted daily quota or exhausted credit on a 429.
fn classify_limit(kind: ProviderKind, meta: &HttpMeta, info: &ErrorInfo, now: u64) -> Failure {
    let has = |word: &str| info.signals.contains(word);
    if has("insufficient_quota") || has("billing_hard_limit_reached") {
        return Failure::CreditsExhausted;
    }
    let retry = retry_after_header(meta);
    let reset_seconds = if kind == ProviderKind::OpenRouter {
        header_count(meta, "x-ratelimit-reset")
            .map(|millis| bounded_reset(millis.div_ceil(1000), now))
    } else {
        None
    };
    // Groq counts requests per day in its "requests" headers: none left means the day is gone.
    let groq_day_gone = kind == ProviderKind::Groq
        && header_count(meta, "x-ratelimit-remaining-requests") == Some(0);
    let daily = groq_day_gone
        || has("quota_exceeded")
        || has("per day")
        || has("per-day")
        || has("daily")
        || has("(tpd)")
        || has("(rpd)");
    if daily {
        let from_headers = if groq_day_gone {
            meta.header("x-ratelimit-reset-requests")
                .and_then(parse_duration_seconds)
                .map(|seconds| now.saturating_add(header_seconds(seconds)))
        } else {
            None
        };
        let resets_at = from_headers
            .or(reset_seconds)
            .or_else(|| retry.map(|seconds| now.saturating_add(seconds)))
            .unwrap_or_else(|| next_daily_reset(kind, now));
        return Failure::QuotaExhausted {
            resets_at: Some(resets_at),
        };
    }
    let retry_after_seconds = retry
        .or_else(|| reset_seconds.map(|at| at.saturating_sub(now)))
        .or_else(|| {
            meta.header("x-ratelimit-reset-tokens")
                .and_then(parse_duration_seconds)
                .map(header_seconds)
        });
    Failure::RateLimited {
        retry_after_seconds,
    }
}

/// Reads the token counts of a completion body (`usage.prompt_tokens` and
/// `usage.completion_tokens`, or `input_tokens` and `output_tokens`, also under Groq's
/// `x_groq.usage`). A side the provider did not report is `None`.
pub fn parse_usage(body: &Value) -> TokenUsage {
    let usage = body
        .get("usage")
        .filter(|usage| usage.is_object())
        .or_else(|| body.get("x_groq").and_then(|groq| groq.get("usage")))
        .unwrap_or(&Value::Null);
    let count = |names: [&str; 2]| names.iter().find_map(|name| usage.get(name)?.as_u64());
    TokenUsage {
        input: count(["prompt_tokens", "input_tokens"]),
        output: count(["completion_tokens", "output_tokens"]),
    }
}

/// One model found in a provider's model list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListedModel {
    pub id: String,
    /// The context window in tokens, when the list gives one.
    pub context_window: Option<u64>,
    /// `Some(true)` for a model the provider marks free, `None` when it does not say.
    pub free: Option<bool>,
}

/// The URL that lists the models behind a chat endpoint, or `None` when the endpoint is not
/// a `/chat/completions` URL or its provider has no verified list (Cloudflare, Cohere and
/// SambaNova, whose list endpoints the research could not confirm).
pub fn models_url(chat_endpoint: &str) -> Option<String> {
    let base = chat_endpoint.strip_suffix("/chat/completions")?;
    match ProviderKind::from_endpoint(chat_endpoint) {
        ProviderKind::Cloudflare | ProviderKind::Cohere | ProviderKind::SambaNova => None,
        _ => Some(format!("{base}/models")),
    }
}

/// Text inside a model id that marks a model that cannot chat. Used only when the
/// provider's own list says nothing about the model's kind (see `entry_cannot_chat`).
/// Speech: whisper, transcribe, speech, orpheus, parakeet. Embeddings and rerankers: embed,
/// rerank. Moderation and safety classifiers: moderation, shield. Image and video
/// generation: diffusion, imagen. Completion-only code models: starcoder, code-completion.
/// Other tools that do not hold a conversation: calibration. Entity extraction: gliner.
const NOT_CHAT_PARTS: [&str; 14] = [
    "whisper",
    "transcribe",
    "speech",
    "orpheus",
    "parakeet",
    "embed",
    "rerank",
    "moderation",
    "shield",
    "diffusion",
    "imagen",
    "starcoder",
    "code-completion",
    "gliner",
];
/// Whole words in a model id (split at anything that is not a letter or digit) that mark
/// one that cannot chat. Short words stay whole so that they never match inside a longer
/// name: speech (tts, audio, voice), safety classifiers (guard, safeguard, safety),
/// embeddings (bge), image and video generation (image, video, flux, sdxl), and other
/// non-chat tools (calibration, ocr, detect, parse, pii, ner).
const NOT_CHAT_WORDS: [&str; 17] = [
    "tts",
    "audio",
    "voice",
    "guard",
    "safeguard",
    "safety",
    "bge",
    "image",
    "video",
    "flux",
    "sdxl",
    "calibration",
    "ocr",
    "detect",
    "parse",
    "pii",
    "ner",
];

fn is_chat_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    !NOT_CHAT_PARTS.iter().any(|part| lower.contains(part))
        && !lower
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| NOT_CHAT_WORDS.contains(&word))
}

/// Text inside a cloud model id that names a family of chat models. A cloud list also holds
/// vision encoders, extractors and other tools that no refusal table can name in full, so a
/// cloud model is admitted only when its id carries a parameter size (see `has_size_word`)
/// or one of these family names. Models on this PC are not filtered this way.
const CHAT_FAMILIES: [&str; 40] = [
    "llama",
    "nemotron",
    "qwen",
    "qwq",
    "gemma",
    "gemini",
    "mistral",
    "mixtral",
    "ministral",
    "codestral",
    "devstral",
    "magistral",
    "kimi",
    "deepseek",
    "gpt",
    "phi",
    "granite",
    "command",
    "glm",
    "hermes",
    "claude",
    "grok",
    "minimax",
    "olmo",
    "smollm",
    "falcon",
    "jamba",
    "solar",
    "yi-",
    "dbrx",
    "arctic",
    "nova",
    "sonar",
    "allam",
    "ernie",
    "hunyuan",
    "internlm",
    "openrouter/",
    "compound",
    "step-",
];

/// Whether an id has a word that reads as a parameter size: "27b", "3b", "a55b", "e4b",
/// "7.2b" or "8x7b" (the id is split at anything that is not a letter or digit, so "3.5"
/// is the two words "3" and "5").
fn has_size_word(lower: &str) -> bool {
    lower
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|word| {
            let word = word
                .strip_prefix('a')
                .or_else(|| word.strip_prefix('e'))
                .unwrap_or(word);
            let Some(count) = word.strip_suffix('b') else {
                return false;
            };
            let mut parts = count.splitn(2, 'x');
            let first = parts.next().unwrap_or("");
            let all_digits =
                |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            all_digits(first) && parts.next().is_none_or(all_digits)
        })
}

/// Whether the entry's own `type`, `model_type` or `task` says it is a chat model. The
/// provider's word decides before the name does.
fn entry_says_chat(entry: &Value) -> bool {
    ["type", "model_type", "task"].iter().any(|field| {
        entry
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|text| {
                let lower = text.to_ascii_lowercase();
                ["chat", "llm", "vlm", "text-generation", "language"]
                    .iter()
                    .any(|part| lower.contains(part))
            })
    })
}

/// Only the cloud services this app knows are filtered by the look of the id. A service the
/// learner typed in by hand (`Other`) and every runtime on this PC list what the learner chose.
fn is_filtered_by_name(kind: ProviderKind) -> bool {
    !kind.on_this_pc() && kind != ProviderKind::Other
}

/// Whether a cloud model looks like one that can chat: the provider says so, or the id has
/// a parameter size or names a chat family.
fn looks_like_chat(id: &str, entry: &Value) -> bool {
    let lower = id.to_ascii_lowercase();
    entry_says_chat(entry)
        || has_size_word(&lower)
        || CHAT_FAMILIES.iter().any(|family| lower.contains(family))
}

/// Whether a model-list entry says, in its own fields, that the model cannot chat: a `type`
/// that is not a language model, `active: false`, or output modalities without text. What the
/// provider says wins over the name patterns above; vision-language chat models take images
/// in and text out, so they pass.
fn entry_cannot_chat(entry: &Value) -> bool {
    let not_text = |value: &Value| match value {
        Value::String(text) => {
            let lower = text.to_ascii_lowercase();
            [
                "embedding",
                "audio",
                "speech",
                "tts",
                "text-to-image",
                "image-generation",
                "text-to-video",
                "video-generation",
                "rerank",
                "moderation",
                "transcri",
            ]
            .iter()
            .any(|part| lower.contains(part))
        }
        _ => false,
    };
    let text_out = |list: &Value| {
        list.as_array().is_some_and(|items| {
            !items.is_empty()
                && !items.iter().any(|item| {
                    item.as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case("text"))
                })
        })
    };
    entry.get("active").and_then(Value::as_bool) == Some(false)
        || entry.get("type").is_some_and(not_text)
        || entry.get("model_type").is_some_and(not_text)
        || entry.get("task").is_some_and(not_text)
        || entry.get("output_modalities").is_some_and(text_out)
        || entry
            .get("architecture")
            .and_then(|architecture| architecture.get("output_modalities"))
            .is_some_and(text_out)
}

/// Ollama lists the models it forwards to ollama.com next to the ones it runs on this PC.
/// Their ids end in "-cloud" and the entry names the remote host. They are not on this PC,
/// so they are never listed as models of this PC.
fn is_forwarded_by_ollama(id: &str, entry: &Value) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.ends_with("-cloud")
        || lower.ends_with(":cloud")
        || entry.get("remote_host").is_some()
        || entry.get("remote_model").is_some()
}

/// Gemini models the pricing page lists with a free tier, as read on `DOCS_CHECKED`. A
/// model list does not say which models are free, so a refresh adds only these.
/// Source: https://aistudio.google.com/docs/pricing
const GEMINI_FREE_MODELS: [&str; 7] = [
    "gemini-4-hydrogen",
    "gemini-3.8-flash",
    "gemini-3.6-flash",
    "gemini-3.5-flash-lite",
    "gemini-3.1-flash-lite",
    "gemini-3-flash-preview",
    "gemini-2.5-flash-lite",
];

/// Whether a refresh may add a listed model on its own. OpenRouter marks its free models
/// with a ":free" id, and Gemini's free models come from its pricing page; for Groq and
/// NVIDIA the list is all the key can reach, and the learner is told it may cost money
/// when billing is on for the key.
pub fn free_to_add(kind: ProviderKind, id: &str) -> bool {
    match kind {
        ProviderKind::OpenRouter => id.ends_with(":free"),
        ProviderKind::Gemini => GEMINI_FREE_MODELS.contains(&id),
        _ => true,
    }
}

fn context_of(entry: &Value) -> Option<u64> {
    // LM Studio: the window a loaded copy runs with beats the model's maximum.
    let loaded = entry
        .get("loaded_instances")
        .and_then(|list| list.get(0))
        .and_then(|copy| copy.get("config")?.get("context_length")?.as_u64());
    let direct = [
        "context_window",
        "context_length",
        "max_context_length",
        "max_model_len",
    ]
    .iter()
    .find_map(|name| entry.get(name)?.as_u64());
    loaded
        .or(direct)
        .or_else(|| entry.get("meta")?.get("n_ctx_train")?.as_u64())
        .or_else(|| entry.get("top_provider")?.get("context_length")?.as_u64())
        .filter(|tokens| *tokens > 0)
}

/// Reads a model list into models: the OpenAI shape (`data`), or a `models` array as
/// Ollama and LM Studio send. Each entry gives its id, its context window when it has one
/// and, for OpenRouter, whether it is free (ids ending ":free", and the `openrouter/free`
/// router). Gemini's `models/` prefix is dropped. Embedding, speech and safety models are
/// left out. Returns `None` when the body is not a model list at all.
pub fn parse_model_list(kind: ProviderKind, body: &Value) -> Option<Vec<ListedModel>> {
    let entries = body
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| body.get("models").and_then(Value::as_array))
        .or_else(|| body.as_array())?;
    let mut models: Vec<ListedModel> = Vec::new();
    for entry in entries.iter().take(1000) {
        let raw = match entry {
            Value::String(text) => text.as_str(),
            _ => ["id", "key", "model", "name"]
                .iter()
                .find_map(|name| entry.get(name)?.as_str())
                .unwrap_or(""),
        };
        let id = if kind == ProviderKind::Gemini {
            raw.strip_prefix("models/").unwrap_or(raw)
        } else {
            raw
        };
        if id.is_empty()
            || id.len() > 256
            || !is_chat_id(id)
            || (is_filtered_by_name(kind) && !looks_like_chat(id, entry))
            || entry_cannot_chat(entry)
            || (kind == ProviderKind::Ollama && is_forwarded_by_ollama(id, entry))
            || models.iter().any(|model| model.id == id)
        {
            continue;
        }
        let free = (kind == ProviderKind::OpenRouter)
            .then(|| id.ends_with(":free") || id == "openrouter/free");
        models.push(ListedModel {
            id: id.to_owned(),
            context_window: context_of(entry),
            free,
        });
    }
    Some(models)
}

/// The URL of the key-status endpoint, which only OpenRouter has.
pub fn key_status_url(kind: ProviderKind) -> Option<&'static str> {
    (kind == ProviderKind::OpenRouter).then_some("https://openrouter.ai/api/v1/key")
}

/// What OpenRouter's key-status endpoint says about the key.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyStatus {
    pub is_free_tier: Option<bool>,
    /// Requests used and left today on free models, from `free_model_daily_requests`.
    pub free_requests: Option<Allowance>,
    /// Credit left on the key, when the key has a spending limit.
    pub credit_remaining: Option<f64>,
}

/// Reads the body of the key-status endpoint (`{"data": {...}}`). The free-model count is
/// per UTC day, so it resets at the next UTC midnight after `now`.
pub fn parse_key_status(body: &Value, now: u64) -> Option<KeyStatus> {
    let data = body.get("data")?;
    if !data.is_object() {
        return None;
    }
    let free = data.get("free_model_daily_requests");
    let free_requests = free.map(|free| Allowance {
        window: Window::Day,
        limit: free.get("limit").and_then(Value::as_u64),
        remaining: free.get("remaining").and_then(Value::as_u64),
        resets_at: Some(next_daily_reset(ProviderKind::OpenRouter, now)),
        basis: Basis::Provider,
    });
    Some(KeyStatus {
        is_free_tier: data.get("is_free_tier").and_then(Value::as_bool),
        free_requests,
        credit_remaining: data.get("limit_remaining").and_then(Value::as_f64),
    })
}

/// Where a documented limit comes from and the day it was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentedSource {
    pub url: &'static str,
    pub checked: &'static str,
}

/// The page behind a provider's documented limits, with the date it was checked, or
/// `None` for a provider whose limits are not documented here.
pub fn documented_source(kind: ProviderKind) -> Option<DocumentedSource> {
    let url = match kind {
        ProviderKind::OpenRouter => "https://openrouter.ai/docs/api-reference/limits",
        ProviderKind::SambaNova => "https://docs.sambanova.ai/docs/en/models/rate-limits",
        ProviderKind::Cloudflare => "https://developers.cloudflare.com/workers-ai/platform/limits/",
        ProviderKind::Cohere => "https://docs.cohere.com/docs/rate-limits",
        _ => return None,
    };
    Some(DocumentedSource {
        url,
        checked: DOCS_CHECKED,
    })
}

fn documented(window: Window, limit: u64, resets_at: Option<u64>) -> Allowance {
    Allowance {
        window,
        limit: Some(limit),
        remaining: None,
        resets_at,
        basis: Basis::Documented,
    }
}

/// The limits the provider's own pages document for this model, as a snapshot taken at
/// `now` with `Basis::Documented` and no remaining count. Only what the research verified:
/// OpenRouter free models (20 a minute, 50 a day as the floor), the two SambaNova free-tier
/// models (20 a minute, 20 a day, 200,000 tokens a day), Cloudflare text models (300 a
/// minute; the daily Neuron pool is not a request or token count, so it is left out) and
/// Cohere trial keys (20 a minute; the monthly cap of 1,000 has no window here).
pub fn documented_limits(kind: ProviderKind, model: &str, now: u64) -> Option<LimitSnapshot> {
    let day = Some(next_daily_reset(kind, now));
    let lower = model.to_ascii_lowercase();
    let (requests, tokens) = match kind {
        ProviderKind::OpenRouter if lower.ends_with(":free") || lower == "openrouter/free" => (
            vec![
                documented(Window::Minute, 20, None),
                documented(Window::Day, 50, day),
            ],
            Vec::new(),
        ),
        ProviderKind::SambaNova if matches!(lower.as_str(), "gpt-oss-120b" | "gemma-4-31b-it") => (
            vec![
                documented(Window::Minute, 20, None),
                documented(Window::Day, 20, day),
            ],
            vec![documented(Window::Day, 200_000, day)],
        ),
        ProviderKind::Cloudflare if lower.starts_with("@cf/") => {
            (vec![documented(Window::Minute, 300, None)], Vec::new())
        }
        ProviderKind::Cohere => (vec![documented(Window::Minute, 20, None)], Vec::new()),
        _ => return None,
    };
    Some(LimitSnapshot {
        requests,
        tokens,
        observed_at: now,
    })
}

const SECONDS_PER_DAY: u64 = 86_400;

/// The next moment a provider's daily allowance resets, in Unix seconds strictly after
/// `now`: midnight UTC for most, midnight Pacific time for Gemini (daylight saving by the
/// United States rule: second Sunday of March to first Sunday of November, both at 2:00
/// local time).
pub fn next_daily_reset(kind: ProviderKind, now: u64) -> u64 {
    if kind != ProviderKind::Gemini {
        return (now / SECONDS_PER_DAY + 1) * SECONDS_PER_DAY;
    }
    let local_now = now as i64 + pacific_offset(now);
    let local_midnight =
        (local_now.div_euclid(SECONDS_PER_DAY as i64) + 1) * SECONDS_PER_DAY as i64;
    // The offset can differ at the midnight itself (a switch happens at 2:00 local time),
    // so work it out again from the first guess.
    let guess = (local_midnight - pacific_offset(now)) as u64;
    (local_midnight - pacific_offset(guess)) as u64
}

/// Seconds to add to UTC to get Pacific time at a UTC instant: -7 h in daylight time, else -8 h.
fn pacific_offset(utc: u64) -> i64 {
    let year = civil_from_days((utc / SECONDS_PER_DAY) as i64).0;
    let start = nth_sunday(year, 3, 2) * SECONDS_PER_DAY as i64 + 10 * 3600;
    let end = nth_sunday(year, 11, 1) * SECONDS_PER_DAY as i64 + 9 * 3600;
    if (start..end).contains(&(utc as i64)) {
        -7 * 3600
    } else {
        -8 * 3600
    }
}

/// Days since 1970-01-01 of the `n`th Sunday of a month.
fn nth_sunday(year: i64, month: u32, n: i64) -> i64 {
    let first = days_from_civil(year, month, 1);
    let weekday = (first + 4).rem_euclid(7);
    first + (7 - weekday) % 7 + (n - 1) * 7
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(status: u16, headers: &[(&str, &str)]) -> HttpMeta {
        HttpMeta {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_ascii_lowercase(), (*value).to_owned()))
                .collect(),
            elapsed_ms: 1.0,
        }
    }

    fn utc(year: i64, month: u32, day: u32, hour: u64, minute: u64) -> u64 {
        days_from_civil(year, month, day) as u64 * SECONDS_PER_DAY + hour * 3600 + minute * 60
    }

    fn classify(kind: ProviderKind, status: u16, headers: &[(&str, &str)], body: &str) -> Failure {
        classify_failure(kind, &meta(status, headers), body.as_bytes(), 1_000_000).unwrap()
    }

    #[test]
    fn the_table_lists_the_eight_offered_providers_and_no_others() {
        let kinds: Vec<_> = offered_providers().iter().map(|info| info.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ProviderKind::Groq,
                ProviderKind::Gemini,
                ProviderKind::OpenRouter,
                ProviderKind::Nvidia,
                ProviderKind::Cloudflare,
                ProviderKind::SambaNova,
                ProviderKind::Cohere,
                ProviderKind::OpenAi,
            ]
        );
        for info in offered_providers() {
            assert_eq!(info.label, info.kind.label());
            assert!(info.chat_endpoint.starts_with("https://"));
            assert!(info.chat_endpoint.ends_with("/chat/completions"));
            assert!(info.key_page.starts_with("https://"));
            assert!(!info.free_allowance.is_empty() && !info.data_use.is_empty());
            assert!(info.free_allowance.ends_with('.') && info.data_use.ends_with('.'));
            let endpoint = info.chat_endpoint.replace("{account_id}", "abc12345");
            assert_eq!(
                ProviderKind::from_endpoint(&endpoint),
                info.kind,
                "{}",
                info.label
            );
            assert_eq!(provider_info(info.kind), Some(info));
        }
        for kind in [
            ProviderKind::Mistral,
            ProviderKind::Cerebras,
            ProviderKind::Other,
            ProviderKind::Ollama,
        ] {
            assert!(provider_info(kind).is_none());
        }
        let card: Vec<_> = offered_providers()
            .iter()
            .map(|i| i.card.as_str())
            .collect();
        assert_eq!(
            card,
            [
                "no",
                "no",
                "not-stated",
                "not-stated",
                "not-stated",
                "not-stated",
                "not-stated",
                "yes"
            ]
        );
    }

    #[test]
    fn cloudflare_needs_an_account_id_in_its_endpoint() {
        let cloudflare = provider_info(ProviderKind::Cloudflare).unwrap();
        assert!(cloudflare.chat_endpoint_for(None).is_err());
        assert!(cloudflare.chat_endpoint_for(Some("../x")).is_err());
        assert_eq!(
            cloudflare
                .chat_endpoint_for(Some(" 0123456789abcdef "))
                .unwrap(),
            "https://api.cloudflare.com/client/v4/accounts/0123456789abcdef/ai/v1/chat/completions"
        );
        let groq = provider_info(ProviderKind::Groq).unwrap();
        assert_eq!(groq.chat_endpoint_for(None).unwrap(), groq.chat_endpoint);
        assert_eq!(cloudflare.to_json()["needs_account_id"], true);
        assert_eq!(groq.to_json()["id"], "groq");
        assert_eq!(groq.to_json()["card"], "no");
    }

    #[test]
    fn payloads_follow_each_providers_quirks() {
        let messages = json!([{"role": "user", "content": "hi"}]);
        let groq = chat_payload(
            ProviderKind::Groq,
            "openai/gpt-oss-120b",
            &messages,
            0.2,
            512,
        );
        assert_eq!(groq["max_completion_tokens"], 512);
        assert_eq!(groq["include_reasoning"], false);
        assert!(groq.get("max_tokens").is_none());
        assert_eq!(groq["top_p"], 1.0);
        assert_eq!(groq["stream"], false);
        assert_eq!(groq["messages"], messages);
        let groq_llama = chat_payload(
            ProviderKind::Groq,
            "llama-3.3-70b-versatile",
            &messages,
            0.2,
            512,
        );
        assert!(groq_llama.get("include_reasoning").is_none());
        for kind in [ProviderKind::OpenRouter, ProviderKind::Cerebras] {
            let payload = chat_payload(kind, "m", &messages, 0.2, 100);
            assert_eq!(payload["max_completion_tokens"], 100);
            assert!(payload.get("max_tokens").is_none());
            assert!(payload.get("include_reasoning").is_none());
        }
        for kind in [
            ProviderKind::Gemini,
            ProviderKind::Nvidia,
            ProviderKind::Cloudflare,
            ProviderKind::Cohere,
            ProviderKind::Mistral,
            ProviderKind::Ollama,
            ProviderKind::Other,
        ] {
            let payload = chat_payload(kind, "m", &messages, 0.2, 100);
            assert_eq!(payload["max_tokens"], 100, "{kind:?}");
            assert!(payload.get("max_completion_tokens").is_none());
            assert_eq!(payload["temperature"], 0.2);
        }
        let samba = chat_payload(ProviderKind::SambaNova, "gpt-oss-120b", &messages, 0.2, 100);
        let mut names: Vec<_> = samba.as_object().unwrap().keys().cloned().collect();
        names.sort();
        assert_eq!(
            names,
            ["max_tokens", "messages", "model", "stream", "temperature"]
        );
        let openai = chat_payload(ProviderKind::OpenAi, "m", &messages, 0.2, 100);
        let mut names: Vec<_> = openai.as_object().unwrap().keys().cloned().collect();
        names.sort();
        assert_eq!(
            names,
            ["max_completion_tokens", "messages", "model", "stream"]
        );
    }

    #[test]
    fn groq_headers_count_requests_per_day_and_tokens_per_minute() {
        let reply = meta(
            200,
            &[
                ("x-ratelimit-limit-requests", "1000"),
                ("x-ratelimit-remaining-requests", "998"),
                ("x-ratelimit-reset-requests", "2m59.56s"),
                ("x-ratelimit-limit-tokens", "8000"),
                ("x-ratelimit-remaining-tokens", "7954"),
                ("x-ratelimit-reset-tokens", "7.66s"),
            ],
        );
        let snapshot = rate_limit_snapshot(ProviderKind::Groq, &reply, 5000);
        assert_eq!(snapshot.observed_at, 5000);
        assert_eq!(
            snapshot.requests,
            vec![Allowance {
                window: Window::Day,
                limit: Some(1000),
                remaining: Some(998),
                resets_at: Some(5000 + 180),
                basis: Basis::Provider,
            }]
        );
        assert_eq!(
            snapshot.tokens,
            vec![Allowance {
                window: Window::Minute,
                limit: Some(8000),
                remaining: Some(7954),
                resets_at: Some(5008),
                basis: Basis::Provider,
            }]
        );
    }

    #[test]
    fn openai_headers_are_per_minute_with_duration_resets() {
        let reply = meta(
            200,
            &[
                ("x-ratelimit-limit-requests", "60"),
                ("x-ratelimit-remaining-requests", "59"),
                ("x-ratelimit-reset-requests", "1s"),
                ("x-ratelimit-limit-tokens", "150000"),
                ("x-ratelimit-remaining-tokens", "149984"),
                ("x-ratelimit-reset-tokens", "6m0s"),
            ],
        );
        let snapshot = rate_limit_snapshot(ProviderKind::OpenAi, &reply, 100);
        assert_eq!(snapshot.requests[0].window, Window::Minute);
        assert_eq!(snapshot.requests[0].resets_at, Some(101));
        assert_eq!(snapshot.tokens[0].remaining, Some(149_984));
        assert_eq!(snapshot.tokens[0].resets_at, Some(460));
    }

    #[test]
    fn openrouter_reset_is_epoch_milliseconds_and_the_window_follows_its_distance() {
        let soon = meta(
            429,
            &[
                ("x-ratelimit-limit", "20"),
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "1000030500"),
            ],
        );
        let snapshot = rate_limit_snapshot(ProviderKind::OpenRouter, &soon, 1_000_000);
        assert_eq!(snapshot.requests[0].resets_at, Some(1_000_031));
        assert_eq!(snapshot.requests[0].window, Window::Minute);
        assert_eq!(snapshot.requests[0].remaining, Some(0));
        let later = meta(429, &[("x-ratelimit-reset", "1000043200000")]);
        let snapshot = rate_limit_snapshot(ProviderKind::OpenRouter, &later, 1_000_000_000);
        assert_eq!(snapshot.requests[0].window, Window::Day);
        assert_eq!(snapshot.requests[0].resets_at, Some(1_000_043_200));
        assert!(snapshot.tokens.is_empty());
    }

    #[test]
    fn providers_without_documented_headers_give_an_empty_snapshot() {
        let noisy = meta(
            200,
            &[
                ("x-ratelimit-limit-requests", "10"),
                ("x-ratelimit-remaining", "3"),
            ],
        );
        for kind in [
            ProviderKind::Gemini,
            ProviderKind::Nvidia,
            ProviderKind::Cloudflare,
            ProviderKind::SambaNova,
            ProviderKind::Cohere,
            ProviderKind::Ollama,
            ProviderKind::Other,
        ] {
            let snapshot = rate_limit_snapshot(kind, &noisy, 7);
            assert!(
                snapshot.requests.is_empty() && snapshot.tokens.is_empty(),
                "{kind:?}"
            );
            assert_eq!(snapshot.observed_at, 7);
        }
        let none = rate_limit_snapshot(ProviderKind::Groq, &meta(200, &[]), 7);
        assert!(none.requests.is_empty() && none.tokens.is_empty());
    }

    #[test]
    fn a_successful_reply_is_not_a_failure() {
        assert_eq!(
            classify_failure(ProviderKind::Groq, &meta(200, &[]), b"{}", 1),
            None
        );
        assert_eq!(
            classify_failure(ProviderKind::Groq, &meta(204, &[]), b"", 1),
            None
        );
    }

    #[test]
    fn groq_429_with_no_requests_left_is_the_daily_quota() {
        let failure = classify(
            ProviderKind::Groq,
            429,
            &[
                ("retry-after", "30"),
                ("x-ratelimit-remaining-requests", "0"),
                ("x-ratelimit-reset-requests", "2m59.56s"),
            ],
            r#"{"error":{"message":"Rate limit reached","type":"tokens"}}"#,
        );
        assert_eq!(
            failure,
            Failure::QuotaExhausted {
                resets_at: Some(1_000_180)
            }
        );
    }

    #[test]
    fn groq_429_with_requests_left_is_a_short_wait() {
        let failure = classify(
            ProviderKind::Groq,
            429,
            &[
                ("retry-after", "7"),
                ("x-ratelimit-remaining-requests", "400"),
                ("x-ratelimit-remaining-tokens", "0"),
            ],
            r#"{"error":{"message":"Rate limit reached","type":"tokens"}}"#,
        );
        assert_eq!(
            failure,
            Failure::RateLimited {
                retry_after_seconds: Some(7)
            }
        );
        let no_header = classify(
            ProviderKind::Groq,
            429,
            &[("x-ratelimit-reset-tokens", "7.66s")],
            "{}",
        );
        assert_eq!(
            no_header,
            Failure::RateLimited {
                retry_after_seconds: Some(8)
            }
        );
    }

    #[test]
    fn a_daily_token_message_is_the_daily_quota() {
        let failure = classify(
            ProviderKind::Groq,
            429,
            &[("retry-after", "600")],
            r#"{"error":{"message":"Rate limit reached on tokens per day (TPD): Limit 200000"}}"#,
        );
        assert_eq!(
            failure,
            Failure::QuotaExhausted {
                resets_at: Some(1_000_600)
            }
        );
    }

    #[test]
    fn google_answers_a_wrong_key_with_a_400_that_means_the_key_was_not_accepted() {
        let failure = classify(
            ProviderKind::Gemini,
            400,
            &[],
            r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}]"#,
        );
        assert_eq!(failure, Failure::Unauthorized);
        let other = classify(
            ProviderKind::Gemini,
            400,
            &[],
            r#"[{"error":{"code":400,"message":"Request contains an invalid argument.","status":"INVALID_ARGUMENT"}}]"#,
        );
        assert!(matches!(other, Failure::RequestRejected(_)), "{other:?}");
    }

    #[test]
    fn only_a_provider_without_a_model_list_keeps_a_starter_model() {
        for info in offered_providers() {
            assert_eq!(
                info.starter_model.is_some(),
                !info.has_model_list(),
                "{}",
                info.label
            );
            assert_eq!(
                info.catalog_json()["starter_model"],
                json!(info.starter_model)
            );
        }
        let without_list: Vec<&str> = offered_providers()
            .iter()
            .filter(|info| !info.has_model_list())
            .map(|info| info.label)
            .collect();
        assert_eq!(
            without_list,
            ["Cloudflare Workers AI", "SambaNova", "Cohere"]
        );
    }

    /// Model names the research reports mark retired, shut down or re-routed, each with the
    /// report and section that says so. None may be a starter or a suggested model.
    const RETIRED_MODELS: [(&str, &str); 26] = [
        ("llama-3.3-70b-versatile", "free-tiers-a.md section 1: Groq shut down 2026-08-16"),
        ("llama-3.1-8b-instant", "free-tiers-a.md section 1: Groq shut down 2026-08-16"),
        ("meta-llama/llama-guard-4-12b", "free-tiers-a.md section 1: Groq shut down 2026-03-05"),
        ("meta-llama/llama-4-maverick-17b-128e-instruct", "free-tiers-a.md section 1: Groq shut down 2026-03-09"),
        ("moonshotai/kimi-k2-instruct-0905", "free-tiers-a.md section 1: Groq shut down 2026-04-15"),
        ("qwen/qwen3-32b", "free-tiers-a.md section 1: Groq shut down 2026-07-17"),
        ("meta-llama/llama-4-scout-17b-16e-instruct", "free-tiers-a.md section 1: Groq shut down 2026-07-17"),
        ("qwen/qwen3.6-27b", "free-tiers-a.md section 1: Groq shut down 2026-09-14"),
        ("groq/compound", "free-tiers-a.md section 1: Groq shut down 2026-09-21"),
        ("groq/compound-mini", "free-tiers-a.md section 1: Groq shut down 2026-09-21"),
        ("gemini-2.5-flash", "free-tiers-a.md section 4: Gemini shutdown 2026-12-01, routes to gemini-3.5-flash-lite"),
        ("gemini-2.5-pro", "free-tiers-a.md section 4: Gemini re-routed to gemini-3.8-flash from 2026-12-01"),
        ("gemini-3.7-flash", "free-tiers-a.md section 4: Gemini no longer available"),
        ("gemini-3.5-flash", "free-tiers-a.md section 4: Gemini no longer available"),
        ("gemini-3-pro-preview", "free-tiers-a.md section 4: Gemini shut down 2026-03-09"),
        ("gemini-2.0-flash", "free-tiers-b.md, Changes during 2026: roundup says shut down 2026-06-01"),
        ("qwen-3-32b", "free-tiers-a.md section 5: Cerebras deprecated 2026-02-16"),
        ("llama-3.3-70b", "free-tiers-a.md section 5: Cerebras deprecated 2026-02-16"),
        ("llama3.1-8b", "free-tiers-a.md section 5: Cerebras deprecated 2026-05-27"),
        ("qwen-3-235b-a22b-instruct-2507", "free-tiers-a.md section 5: Cerebras deprecated 2026-05-27"),
        ("zai-glm-4.7", "free-tiers-a.md section 5: Cerebras deprecated 2026-08-17"),
        ("gemma-4-31b", "free-tiers-a.md section 5: Cerebras removed 2026-09-03"),
        ("mistral-small-2506", "free-tiers-a.md section 6: Mistral retired 2026-07-31"),
        ("open-mistral-nemo", "free-tiers-a.md section 6: Mistral retired 2026-07-31"),
        ("mistral-large-2411", "free-tiers-a.md section 6: Mistral retired 2026-05-31"),
        ("Meta-Llama-3.3-70B-Instruct", "free-tiers-b.md section 4: not one of SambaNova's two free-tier models"),
    ];

    #[test]
    fn no_starter_or_suggested_model_is_one_the_research_marks_retired() {
        let mut names: Vec<String> = GEMINI_FREE_MODELS
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        for info in offered_providers() {
            let from_catalog = info.catalog_json()["starter_model"]
                .as_str()
                .map(str::to_owned);
            assert_eq!(from_catalog.as_deref(), info.starter_model);
            names.extend(info.starter_model.map(str::to_owned));
        }
        for name in &names {
            for (retired, report) in RETIRED_MODELS {
                assert!(
                    !name.eq_ignore_ascii_case(retired),
                    "{name} is retired: {report}"
                );
            }
        }
        assert!(names.len() >= 10, "{names:?}");
    }

    #[test]
    fn gemini_codes_tell_minute_limits_from_the_daily_quota() {
        let minute = classify(
            ProviderKind::Gemini,
            429,
            &[],
            r#"[{"error":{"code":"rate_limit_exceeded","message":"Too many requests","status":"RESOURCE_EXHAUSTED"}}]"#,
        );
        assert_eq!(
            minute,
            Failure::RateLimited {
                retry_after_seconds: None
            }
        );
        let daily = classify(
            ProviderKind::Gemini,
            429,
            &[],
            r#"{"error":{"code":"quota_exceeded","message":"You exceeded your current quota","status":"RESOURCE_EXHAUSTED"}}"#,
        );
        assert_eq!(
            daily,
            Failure::QuotaExhausted {
                resets_at: Some(next_daily_reset(ProviderKind::Gemini, 1_000_000))
            }
        );
    }

    #[test]
    fn openrouter_errors_use_limit_sources_and_epoch_reset_headers() {
        let minute = classify(
            ProviderKind::OpenRouter,
            429,
            &[("x-ratelimit-reset", "1000042000")],
            r#"{"error":{"code":429,"message":"Rate limit exceeded","metadata":{"error_type":"rate_limit_exceeded"}}}"#,
        );
        assert_eq!(
            minute,
            Failure::RateLimited {
                retry_after_seconds: Some(42)
            }
        );
        let daily = classify(
            ProviderKind::OpenRouter,
            429,
            &[("x-ratelimit-reset", "1086400000")],
            r#"{"error":{"code":429,"message":"Rate limit exceeded: free-models-per-day","metadata":{"error_type":"rate_limit_exceeded"}}}"#,
        );
        assert_eq!(
            daily,
            Failure::QuotaExhausted {
                resets_at: Some(1_086_400)
            }
        );
        let credits = classify(
            ProviderKind::OpenRouter,
            402,
            &[],
            r#"{"error":{"code":402,"message":"Insufficient credits","metadata":{"limit_source":"openrouter_credits"}}}"#,
        );
        assert_eq!(credits, Failure::CreditsExhausted);
        let in_flight = classify(
            ProviderKind::OpenRouter,
            402,
            &[("retry-after", "5")],
            r#"{"error":{"code":402,"metadata":{"limit_source":"openrouter_in_flight_budget"}}}"#,
        );
        assert_eq!(
            in_flight,
            Failure::RateLimited {
                retry_after_seconds: Some(5)
            }
        );
        let key_limit = classify(
            ProviderKind::OpenRouter,
            403,
            &[],
            r#"{"error":{"code":403,"metadata":{"limit_source":"openrouter_key_limit"}}}"#,
        );
        assert_eq!(key_limit, Failure::CreditsExhausted);
        let guardrail = classify(
            ProviderKind::OpenRouter,
            403,
            &[],
            r#"{"error":{"code":403,"metadata":{"limit_source":"openrouter_guardrail_budget"}}}"#,
        );
        assert_eq!(guardrail, Failure::CreditsExhausted);
        let forbidden = classify(
            ProviderKind::OpenRouter,
            403,
            &[],
            r#"{"error":{"code":403,"message":"Forbidden"}}"#,
        );
        assert_eq!(forbidden, Failure::Unauthorized);
    }

    #[test]
    fn nvidia_errors_follow_the_forum_reports() {
        let limited = classify(
            ProviderKind::Nvidia,
            429,
            &[],
            r#"{"status":429,"title":"Too Many Requests"}"#,
        );
        assert_eq!(
            limited,
            Failure::RateLimited {
                retry_after_seconds: None
            }
        );
        let account = classify(
            ProviderKind::Nvidia,
            404,
            &[],
            r#"{"status":404,"title":"Not Found","detail":"Function not found for account"}"#,
        );
        assert_eq!(account, Failure::Unauthorized);
        let model = classify(ProviderKind::Nvidia, 404, &[], r#"{"detail":"Not found"}"#);
        assert_eq!(model, Failure::ModelUnavailable);
        assert_eq!(
            classify(ProviderKind::Nvidia, 401, &[], ""),
            Failure::Unauthorized
        );
    }

    #[test]
    fn openai_quota_codes_mean_no_credit() {
        let quota = classify(
            ProviderKind::OpenAi,
            429,
            &[],
            r#"{"error":{"message":"You exceeded your current quota","type":"insufficient_quota","code":"insufficient_quota"}}"#,
        );
        assert_eq!(quota, Failure::CreditsExhausted);
        let slow = classify(
            ProviderKind::OpenAi,
            429,
            &[("retry-after", "2")],
            r#"{"error":{"type":"rate_limit_error","code":"slow_down"}}"#,
        );
        assert_eq!(
            slow,
            Failure::RateLimited {
                retry_after_seconds: Some(2)
            }
        );
        assert_eq!(
            classify(
                ProviderKind::OpenAi,
                503,
                &[],
                r#"{"error":{"code":"server_is_overloaded"}}"#
            ),
            Failure::ProviderError(503)
        );
    }

    #[test]
    fn payment_and_missing_model_errors_are_told_apart() {
        for body in [
            r#"{"object":"error","message":"Plan includes no API usage","code":"2314"}"#,
            r#"{"error":{"message":"payment required"}}"#,
            "",
        ] {
            assert_eq!(
                classify(ProviderKind::Mistral, 402, &[], body),
                Failure::CreditsExhausted
            );
        }
        assert_eq!(
            classify(
                ProviderKind::Groq,
                404,
                &[],
                r#"{"error":{"code":"model_not_found","message":"The model `x` does not exist"}}"#
            ),
            Failure::ModelUnavailable
        );
        assert_eq!(
            classify(
                ProviderKind::Groq,
                400,
                &[],
                r#"{"error":{"code":"model_decommissioned","message":"The model has been decommissioned"}}"#
            ),
            Failure::ModelUnavailable
        );
        assert_eq!(
            classify(
                ProviderKind::Groq,
                400,
                &[],
                r#"{"error":{"message":"n must be 1"}}"#
            ),
            Failure::RequestRejected("n must be 1".into())
        );
        assert!(matches!(
            classify(ProviderKind::Cloudflare, 400, &[], r#"{"success":false,"errors":[{"code":5006,"message":"bad input"}]}"#),
            Failure::RequestRejected(text) if text == "bad input"
        ));
        assert_eq!(classify(ProviderKind::Groq, 408, &[], ""), Failure::Timeout);
        assert_eq!(
            classify(ProviderKind::Groq, 500, &[], "oops"),
            Failure::ProviderError(500)
        );
        assert_eq!(
            classify(ProviderKind::Groq, 502, &[], "<html>"),
            Failure::ProviderError(502)
        );
        assert_eq!(
            classify(ProviderKind::Groq, 302, &[], ""),
            Failure::ProviderError(302)
        );
        assert_eq!(
            classify(ProviderKind::Groq, 401, &[], "{}"),
            Failure::Unauthorized
        );
        assert_eq!(
            classify(
                ProviderKind::Gemini,
                403,
                &[],
                r#"{"error":{"status":"FREE_TIER_VERIFICATION_REQUIRED"}}"#
            ),
            Failure::Unauthorized
        );
    }

    #[test]
    fn a_rejected_message_is_cut_short_and_has_no_control_characters() {
        let long = "x".repeat(500);
        let body = format!(r#"{{"error":{{"message":"line\nbreak {long}"}}}}"#);
        let Failure::RequestRejected(text) = classify(ProviderKind::Groq, 400, &[], &body) else {
            panic!("not rejected");
        };
        assert!(text.chars().count() <= 200 && !text.contains('\n'));
    }

    #[test]
    fn usage_is_read_from_the_common_shapes() {
        let usage = |text: &str| parse_usage(&serde_json::from_str(text).unwrap());
        let full = TokenUsage {
            input: Some(12),
            output: Some(34),
        };
        assert_eq!(
            usage(r#"{"usage":{"prompt_tokens":12,"completion_tokens":34,"total_tokens":46}}"#),
            full
        );
        assert_eq!(
            usage(r#"{"usage":{"input_tokens":12,"output_tokens":34}}"#),
            full
        );
        assert_eq!(
            usage(
                r#"{"choices":[],"x_groq":{"usage":{"prompt_tokens":12,"completion_tokens":34}}}"#
            ),
            full
        );
        assert_eq!(
            usage(r#"{"usage":{"prompt_tokens":12}}"#),
            TokenUsage {
                input: Some(12),
                output: None
            }
        );
        assert_eq!(
            usage(r#"{"usage":null}"#),
            TokenUsage {
                input: None,
                output: None
            }
        );
        assert_eq!(
            usage("{}"),
            TokenUsage {
                input: None,
                output: None
            }
        );
    }

    #[test]
    fn model_list_urls_come_from_the_chat_endpoint() {
        for (chat, list) in [
            (
                "https://api.groq.com/openai/v1/chat/completions",
                "https://api.groq.com/openai/v1/models",
            ),
            (
                "https://openrouter.ai/api/v1/chat/completions",
                "https://openrouter.ai/api/v1/models",
            ),
            (
                "https://integrate.api.nvidia.com/v1/chat/completions",
                "https://integrate.api.nvidia.com/v1/models",
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
                "https://generativelanguage.googleapis.com/v1beta/openai/models",
            ),
            (
                "https://api.openai.com/v1/chat/completions",
                "https://api.openai.com/v1/models",
            ),
            (
                "http://127.0.0.1:12434/engines/v1/chat/completions",
                "http://127.0.0.1:12434/engines/v1/models",
            ),
            (
                "http://localhost:11434/v1/chat/completions",
                "http://localhost:11434/v1/models",
            ),
            (
                "https://example.com/custom/chat/completions",
                "https://example.com/custom/models",
            ),
        ] {
            assert_eq!(models_url(chat).as_deref(), Some(list));
        }
        for chat in [
            "https://api.cloudflare.com/client/v4/accounts/abc/ai/v1/chat/completions",
            "https://api.cohere.ai/compatibility/v1/chat/completions",
            "https://api.sambanova.ai/v1/chat/completions",
            "https://example.com/v1/responses",
        ] {
            assert_eq!(models_url(chat), None, "{chat}");
        }
    }

    fn list(kind: ProviderKind, text: &str) -> Vec<ListedModel> {
        parse_model_list(kind, &serde_json::from_str(text).unwrap()).unwrap()
    }

    fn model(id: &str, context_window: Option<u64>, free: Option<bool>) -> ListedModel {
        ListedModel {
            id: id.into(),
            context_window,
            free,
        }
    }

    #[test]
    fn groq_lists_carry_context_windows_and_drop_speech_models() {
        let models = list(
            ProviderKind::Groq,
            r#"{"object":"list","data":[
              {"id":"openai/gpt-oss-120b","object":"model","active":true,"context_window":131072,"public_apps":null},
              {"id":"whisper-large-v3","object":"model","context_window":448},
              {"id":"openai/gpt-oss-safeguard-20b","context_window":131072},
              {"id":"llama-3.1-8b-instant","context_window":131072},
              {"id":"openai/gpt-oss-120b","context_window":1}]}"#,
        );
        assert_eq!(
            models,
            vec![
                model("openai/gpt-oss-120b", Some(131_072), None),
                model("llama-3.1-8b-instant", Some(131_072), None),
            ]
        );
    }

    #[test]
    fn a_cloud_model_needs_a_size_or_a_chat_family_but_one_on_this_pc_does_not() {
        let body = r#"{"data":[{"id":"vendor/mystery-model"},{"id":"vendor/mystery-chat","type":"chat"},{"id":"vendor/mystery-embed","type":"chat"}]}"#;
        let ids = |kind| -> Vec<String> { list(kind, body).into_iter().map(|m| m.id).collect() };
        assert_eq!(ids(ProviderKind::Nvidia), ["vendor/mystery-chat"]);
        assert_eq!(
            ids(ProviderKind::Ollama),
            ["vendor/mystery-model", "vendor/mystery-chat"]
        );
    }

    #[test]
    fn discovery_keeps_chat_models_and_refuses_the_rest() {
        let wrong = [
            "canopylabs/orpheus-arabic-saudi",
            "canopylabs/orpheus-v1-english",
            "nvidia/ising-calibration-1.5-31b",
            "bigcode/starcoder2-15b",
            "fastino/gliner2-pii",
            "nvidia/nvclip",
        ];
        let right = [
            "qwen/qwen3.8-27b",
            "allam-2-7b",
            "nvidia/nemotron-3-ultra-550b-a55b",
            "nvidia/nemotron-3.5-super-vl-120b-a12b",
            "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
            "google/gemma-3-12b-it",
            "mistralai/mistral-large-4-1t-a52b",
            "moonshotai/kimi-k3.1-pro",
            "nvidia/nemotron-3.5-bolt-e4b",
        ];
        let body = |ids: &[&str]| {
            let entries: Vec<String> = ids.iter().map(|id| format!(r#"{{"id":"{id}"}}"#)).collect();
            format!(r#"{{"data":[{}]}}"#, entries.join(","))
        };
        for kind in [ProviderKind::Groq, ProviderKind::Nvidia] {
            assert!(list(kind, &body(&wrong)).is_empty());
            let kept: Vec<String> = list(kind, &body(&right))
                .into_iter()
                .map(|m| m.id)
                .collect();
            assert_eq!(kept, right);
        }
        let others = [
            "whisper-large-v3-turbo",
            "playai-tts",
            "meta/llama-guard-4-12b",
            "google/shieldgemma-9b",
            "nvidia/llama-3.1-nemoguard-8b-content-safety",
            "baai/bge-m3",
            "nvidia/nv-rerankqa-mistral-4b-v3",
            "stabilityai/stable-diffusion-xl",
            "black-forest-labs/flux.1-dev",
            "nvidia/nemoretriever-ocr-v1",
            "nvidia/parakeet-ctc-1.1b-asr",
            "google/gemini-2.5-flash-audio-preview",
            "nvidia/nemoretriever-parse",
            "bigcode/code-completion-7b",
        ];
        assert!(list(ProviderKind::Nvidia, &body(&others)).is_empty());
    }

    #[test]
    fn a_lists_own_fields_decide_before_name_patterns() {
        let models = list(
            ProviderKind::Groq,
            r#"{"data":[
              {"id":"plain-chat-model","type":"llm"},
              {"id":"vision-chat-model","type":"vlm","architecture":{"output_modalities":["text"]}},
              {"id":"mystery-maker-a","type":"text-to-speech"},
              {"id":"mystery-maker-b","architecture":{"output_modalities":["image"]}},
              {"id":"retired-chat-model","active":false}]}"#,
        );
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["plain-chat-model", "vision-chat-model"]);
    }

    #[test]
    fn openrouter_lists_flag_free_models() {
        let models = list(
            ProviderKind::OpenRouter,
            r#"{"data":[
              {"id":"nvidia/nemotron-3-ultra-550b-a55b:free","context_length":1000000,"pricing":{"prompt":"0"}},
              {"id":"anthropic/claude-paid-model","context_length":200000,"top_provider":{"context_length":100000}},
              {"id":"openrouter/free","context_length":200000},
              {"id":"vendor/other-70b","top_provider":{"context_length":32000}}]}"#,
        );
        assert_eq!(
            models,
            vec![
                model(
                    "nvidia/nemotron-3-ultra-550b-a55b:free",
                    Some(1_000_000),
                    Some(true)
                ),
                model("anthropic/claude-paid-model", Some(200_000), Some(false)),
                model("openrouter/free", Some(200_000), Some(true)),
                model("vendor/other-70b", Some(32_000), Some(false)),
            ]
        );
    }

    #[test]
    fn plain_openai_style_lists_give_ids_only() {
        let models = list(
            ProviderKind::Nvidia,
            r#"{"object":"list","data":[{"id":"nvidia/nemotron-3-ultra-550b-a55b","object":"model","owned_by":"nvidia"},{"id":"nvidia/nv-embedqa-e5-v5"}]}"#,
        );
        assert_eq!(
            models,
            vec![model("nvidia/nemotron-3-ultra-550b-a55b", None, None)]
        );
        let openai = list(
            ProviderKind::OpenAi,
            r#"{"data":[{"id":"gpt-x","created":1,"object":"model","owned_by":"openai"},{"id":"text-embedding-3-small"},{"id":"tts-1-hd"},{"id":"omni-moderation-latest"}]}"#,
        );
        assert_eq!(openai, vec![model("gpt-x", None, None)]);
    }

    #[test]
    fn gemini_ids_lose_the_models_prefix() {
        let models = list(
            ProviderKind::Gemini,
            r#"{"data":[{"id":"models/gemini-4-hydrogen","object":"model","owned_by":"google"},{"id":"gemini-3.5-flash-lite"}]}"#,
        );
        assert_eq!(
            models,
            vec![
                model("gemini-4-hydrogen", None, None),
                model("gemini-3.5-flash-lite", None, None)
            ]
        );
    }

    #[test]
    fn mistral_and_runtime_lists_report_context_where_given() {
        let mistral = list(
            ProviderKind::Mistral,
            r#"{"data":[{"id":"mistral-large-4","max_context_length":131072,"capabilities":{},"aliases":[]}]}"#,
        );
        assert_eq!(mistral, vec![model("mistral-large-4", Some(131_072), None)]);
        let llama_cpp = list(
            ProviderKind::LlamaCpp,
            r#"{"object":"list","data":[{"id":"qwen.gguf","object":"model","meta":{"n_ctx_train":32768}}]}"#,
        );
        assert_eq!(llama_cpp, vec![model("qwen.gguf", Some(32_768), None)]);
        let loading = list(
            ProviderKind::LlamaCpp,
            r#"{"data":[{"id":"qwen.gguf","meta":null}]}"#,
        );
        assert_eq!(loading, vec![model("qwen.gguf", None, None)]);
        let ollama = list(
            ProviderKind::Ollama,
            r#"{"models":[{"name":"llama3.2:3b","model":"llama3.2:3b","size":1,"details":{"family":"llama"}},{"name":"nomic-embed-text:latest","model":"nomic-embed-text:latest"}]}"#,
        );
        assert_eq!(ollama, vec![model("llama3.2:3b", None, None)]);
        let lm_studio = list(
            ProviderKind::LmStudio,
            r#"{"models":[{"key":"qwen/qwen3-8b","type":"llm","max_context_length":40960,"loaded_instances":[]},{"key":"text-embedding-nomic","type":"embedding","max_context_length":2048}]}"#,
        );
        assert_eq!(lm_studio, vec![model("qwen/qwen3-8b", Some(40_960), None)]);
        assert_eq!(list(ProviderKind::Ollama, r#"{"models":[]}"#), vec![]);
        assert_eq!(
            list(ProviderKind::Other, r#"["a","b"]"#),
            vec![model("a", None, None), model("b", None, None)]
        );
    }

    #[test]
    fn ollama_models_that_run_on_ollama_com_are_not_models_of_this_pc() {
        let body = r#"{"models":[
            {"name":"llama3.2:3b","model":"llama3.2:3b"},
            {"name":"gpt-oss:120b-cloud","model":"gpt-oss:120b-cloud"},
            {"name":"qwen3-coder:cloud","model":"qwen3-coder:cloud"},
            {"name":"big:480b","model":"big:480b","remote_model":"big:480b","remote_host":"https://ollama.com:443"}
        ]}"#;
        let ids: Vec<String> = list(ProviderKind::Ollama, body)
            .into_iter()
            .map(|model| model.id)
            .collect();
        assert_eq!(ids, ["llama3.2:3b"]);
        // Other runtimes and services keep every model they list.
        let kept = list(ProviderKind::LmStudio, body);
        assert_eq!(kept.len(), 4);
    }

    #[test]
    fn a_refresh_adds_only_models_a_provider_documents_as_free() {
        assert!(free_to_add(ProviderKind::OpenRouter, "meta/x:free"));
        assert!(!free_to_add(ProviderKind::OpenRouter, "meta/x"));
        for id in GEMINI_FREE_MODELS {
            assert!(free_to_add(ProviderKind::Gemini, id), "{id}");
        }
        for id in ["gemini-4-carbon", "gemini-3.1-pro-preview", "gemini-pro-x"] {
            assert!(!free_to_add(ProviderKind::Gemini, id), "{id}");
        }
        assert!(free_to_add(ProviderKind::Groq, "openai/gpt-oss-120b"));
    }

    #[test]
    fn a_huge_header_value_never_overflows_the_clock() {
        // retry-after beyond any real wait is held to a week.
        let failure = classify(
            ProviderKind::Gemini,
            429,
            &[("retry-after", "99999999999999999999")],
            r#"{"error":{"status":"RESOURCE_EXHAUSTED","message":"quota_exceeded per day"}}"#,
        );
        assert_eq!(
            failure,
            Failure::QuotaExhausted {
                resets_at: Some(1_000_000 + MAX_HEADER_SECONDS)
            }
        );
        let limited = classify(
            ProviderKind::Groq,
            429,
            &[("retry-after", "99999999999999999999")],
            r#"{"error":{"message":"Rate limit reached on tokens per minute (TPM)"}}"#,
        );
        assert_eq!(
            limited,
            Failure::RateLimited {
                retry_after_seconds: Some(MAX_HEADER_SECONDS)
            }
        );

        // A reset header on a success is read with a sum that cannot wrap either.
        let ok = meta(
            200,
            &[
                ("x-ratelimit-reset-requests", "99999999999999999999s"),
                ("x-ratelimit-remaining-requests", "5"),
            ],
        );
        let snapshot = rate_limit_snapshot(ProviderKind::Groq, &ok, 1_000_000);
        assert_eq!(
            snapshot.requests[0].resets_at,
            Some(1_000_000 + MAX_HEADER_SECONDS)
        );
        let late = rate_limit_snapshot(ProviderKind::Groq, &ok, u64::MAX - 10);
        assert_eq!(late.requests[0].resets_at, Some(u64::MAX));

        let daily = classify_failure(
            ProviderKind::Groq,
            &meta(
                429,
                &[
                    ("x-ratelimit-remaining-requests", "0"),
                    ("x-ratelimit-reset-requests", "99999999999999999999s"),
                ],
            ),
            b"{}",
            u64::MAX - 10,
        );
        assert_eq!(
            daily,
            Some(Failure::QuotaExhausted {
                resets_at: Some(u64::MAX)
            })
        );

        let router_reset = rate_limit_snapshot(
            ProviderKind::OpenRouter,
            &meta(200, &[("x-ratelimit-reset", "99999999999999999")]),
            1_000_000,
        );
        assert_eq!(
            router_reset.requests[0].resets_at,
            Some(1_000_000 + MAX_HEADER_SECONDS)
        );
    }

    #[test]
    fn something_that_is_not_a_list_is_not_a_model_list() {
        for text in [
            r#"{"status":"ok"}"#,
            r#"{"error":{"message":"x"}}"#,
            r#""text""#,
            "null",
        ] {
            let value: Value = serde_json::from_str(text).unwrap();
            assert_eq!(
                parse_model_list(ProviderKind::Other, &value),
                None,
                "{text}"
            );
        }
    }

    #[test]
    fn openrouter_key_status_gives_the_free_requests_left_today() {
        assert_eq!(
            key_status_url(ProviderKind::OpenRouter),
            Some("https://openrouter.ai/api/v1/key")
        );
        assert_eq!(key_status_url(ProviderKind::Groq), None);
        let body: Value = serde_json::from_str(
            r#"{"data":{"label":"sk-or-...abc","is_free_tier":true,"limit":null,"limit_remaining":null,"usage":0,"free_model_daily_requests":{"used":12,"limit":50,"remaining":38}}}"#,
        )
        .unwrap();
        let now = utc(2026, 12, 2, 10, 0);
        let status = parse_key_status(&body, now).unwrap();
        assert_eq!(status.is_free_tier, Some(true));
        assert_eq!(status.credit_remaining, None);
        assert_eq!(
            status.free_requests,
            Some(Allowance {
                window: Window::Day,
                limit: Some(50),
                remaining: Some(38),
                resets_at: Some(utc(2026, 12, 3, 0, 0)),
                basis: Basis::Provider,
            })
        );
        let credit: Value = serde_json::from_str(r#"{"data":{"limit_remaining":3.5}}"#).unwrap();
        let status = parse_key_status(&credit, now).unwrap();
        assert_eq!(status.credit_remaining, Some(3.5));
        assert_eq!(status.free_requests, None);
        assert_eq!(parse_key_status(&json!({"error": {}}), now), None);
        assert_eq!(parse_key_status(&json!({"data": 3}), now), None);
    }

    #[test]
    fn documented_limits_exist_only_for_the_four_verified_cases() {
        let now = utc(2026, 12, 2, 10, 0);
        let midnight = utc(2026, 12, 3, 0, 0);
        let router =
            documented_limits(ProviderKind::OpenRouter, "google/gemma-4-31b-it:free", now).unwrap();
        assert_eq!(router.requests.len(), 2);
        assert_eq!(router.requests[0], documented(Window::Minute, 20, None));
        assert_eq!(
            router.requests[1],
            documented(Window::Day, 50, Some(midnight))
        );
        assert!(router.tokens.is_empty());
        assert!(documented_limits(ProviderKind::OpenRouter, "anthropic/paid", now).is_none());
        assert!(documented_limits(ProviderKind::OpenRouter, "openrouter/free", now).is_some());
        let samba = documented_limits(ProviderKind::SambaNova, "gpt-oss-120b", now).unwrap();
        assert_eq!(
            samba.requests[1],
            documented(Window::Day, 20, Some(midnight))
        );
        assert_eq!(
            samba.tokens,
            vec![documented(Window::Day, 200_000, Some(midnight))]
        );
        assert!(documented_limits(ProviderKind::SambaNova, "gemma-4-31B-it", now).is_some());
        assert!(documented_limits(ProviderKind::SambaNova, "MiniMax-M3.1-Flash", now).is_none());
        let cloudflare =
            documented_limits(ProviderKind::Cloudflare, "@cf/openai/gpt-oss-120b", now).unwrap();
        assert_eq!(
            cloudflare.requests,
            vec![documented(Window::Minute, 300, None)]
        );
        let cohere = documented_limits(ProviderKind::Cohere, "command-r7b", now).unwrap();
        assert_eq!(cohere.requests, vec![documented(Window::Minute, 20, None)]);
        for kind in [
            ProviderKind::Groq,
            ProviderKind::Gemini,
            ProviderKind::Nvidia,
            ProviderKind::OpenAi,
            ProviderKind::Ollama,
        ] {
            assert!(documented_limits(kind, "any", now).is_none(), "{kind:?}");
            assert!(documented_source(kind).is_none(), "{kind:?}");
        }
        for allowance in router.requests.iter().chain(&samba.tokens) {
            assert_eq!(allowance.basis, Basis::Documented);
            assert_eq!(allowance.remaining, None);
        }
        for kind in [
            ProviderKind::OpenRouter,
            ProviderKind::SambaNova,
            ProviderKind::Cloudflare,
            ProviderKind::Cohere,
        ] {
            let source = documented_source(kind).unwrap();
            assert!(source.url.starts_with("https://"));
            assert_eq!(source.checked, "2026-12-01");
        }
    }

    #[test]
    fn the_date_helpers_agree_with_known_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 2), 20_789);
        for days in [0, 59, 60, 365, 11_016, 20_789, 20_900, 30_000] {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
        assert_eq!(civil_from_days(20_789), (2026, 12, 2));
        assert_eq!(nth_sunday(2026, 3, 2), days_from_civil(2026, 3, 8));
        assert_eq!(nth_sunday(2026, 11, 1), days_from_civil(2026, 11, 1));
        assert_eq!(nth_sunday(2025, 3, 2), days_from_civil(2025, 3, 9));
        assert_eq!(nth_sunday(2025, 11, 1), days_from_civil(2025, 11, 2));
    }

    #[test]
    fn utc_providers_reset_at_the_next_utc_midnight() {
        let now = utc(2026, 12, 2, 23, 59);
        for kind in [
            ProviderKind::Groq,
            ProviderKind::OpenRouter,
            ProviderKind::Cloudflare,
        ] {
            assert_eq!(next_daily_reset(kind, now), utc(2026, 12, 3, 0, 0));
        }
        assert_eq!(
            next_daily_reset(ProviderKind::Groq, utc(2026, 12, 3, 0, 0)),
            utc(2026, 12, 4, 0, 0)
        );
    }

    #[test]
    fn gemini_resets_at_pacific_midnight_with_daylight_saving_by_rule() {
        let gemini = |now| next_daily_reset(ProviderKind::Gemini, now);
        // Winter: 2026-12-02 06:00 UTC is 22:00 PST on Dec 1; midnight PST is 08:00 UTC.
        assert_eq!(gemini(utc(2026, 12, 2, 6, 0)), utc(2026, 12, 2, 8, 0));
        // Summer: midnight PDT is 07:00 UTC.
        assert_eq!(gemini(utc(2026, 7, 1, 12, 0)), utc(2026, 7, 2, 7, 0));
        // 2026-03-08 09:00 UTC is 01:00 PST, an hour before clocks jump; the next midnight is PDT.
        assert_eq!(gemini(utc(2026, 3, 8, 9, 0)), utc(2026, 3, 9, 7, 0));
        // 2026-11-01 07:30 UTC is 00:30 PDT, before clocks fall back; the next midnight is PST.
        assert_eq!(gemini(utc(2026, 11, 1, 7, 30)), utc(2026, 11, 2, 8, 0));
        // Exactly at a reset, the next one is a full day away.
        assert_eq!(gemini(utc(2026, 12, 2, 8, 0)), utc(2026, 12, 3, 8, 0));
        // The days either side of the spring switch.
        assert_eq!(gemini(utc(2026, 3, 7, 12, 0)), utc(2026, 3, 8, 8, 0));
        assert_eq!(gemini(utc(2026, 3, 8, 12, 0)), utc(2026, 3, 9, 7, 0));
        for now in [
            utc(2026, 1, 1, 0, 0),
            utc(2026, 3, 8, 10, 0),
            utc(2026, 11, 1, 9, 0),
            utc(2027, 6, 15, 3, 3),
        ] {
            let reset = gemini(now);
            assert!(reset > now && reset - now <= 25 * 3600, "{now} {reset}");
        }
    }
}

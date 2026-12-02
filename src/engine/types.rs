//! The shared vocabulary of the model engine: data types and small pure helpers.
//! Nothing here reads files, talks to the network or takes a lock. The router is
//! written against the `Headroom` and `QualityBook` traits so it can be built and
//! tested before the usage ledger and the quality book exist.

use serde_json::{json, Value};

/// Declares a field-less enum whose variants each have one fixed string form, with
/// `as_str`, `parse` and an `ALL` list in declaration order.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The string form used in the API and on disk.
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            /// The variant for a string form, or `None` when the text is not one of them.
            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($text => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

/// The service behind a model: one of the known cloud providers, one of the seven
/// runtimes that run on this PC, or any other service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Groq,
    Nvidia,
    OpenRouter,
    Gemini,
    Cloudflare,
    SambaNova,
    Cohere,
    OpenAi,
    Cerebras,
    Mistral,
    Ollama,
    LmStudio,
    LlamaCpp,
    Jan,
    Gpt4All,
    DockerModelRunner,
    FoundryLocal,
    Other,
}

impl ProviderKind {
    /// Every provider kind, in declaration order.
    pub const ALL: &'static [ProviderKind] = &[
        ProviderKind::Groq,
        ProviderKind::Nvidia,
        ProviderKind::OpenRouter,
        ProviderKind::Gemini,
        ProviderKind::Cloudflare,
        ProviderKind::SambaNova,
        ProviderKind::Cohere,
        ProviderKind::OpenAi,
        ProviderKind::Cerebras,
        ProviderKind::Mistral,
        ProviderKind::Ollama,
        ProviderKind::LmStudio,
        ProviderKind::LlamaCpp,
        ProviderKind::Jan,
        ProviderKind::Gpt4All,
        ProviderKind::DockerModelRunner,
        ProviderKind::FoundryLocal,
        ProviderKind::Other,
    ];

    /// The short identifier used in the API and on disk.
    pub fn id(self) -> &'static str {
        match self {
            ProviderKind::Groq => "groq",
            ProviderKind::Nvidia => "nvidia",
            ProviderKind::OpenRouter => "openrouter",
            ProviderKind::Gemini => "gemini",
            ProviderKind::Cloudflare => "cloudflare",
            ProviderKind::SambaNova => "sambanova",
            ProviderKind::Cohere => "cohere",
            ProviderKind::OpenAi => "openai",
            ProviderKind::Cerebras => "cerebras",
            ProviderKind::Mistral => "mistral",
            ProviderKind::Ollama => "ollama",
            ProviderKind::LmStudio => "lm-studio",
            ProviderKind::LlamaCpp => "llama-cpp",
            ProviderKind::Jan => "jan",
            ProviderKind::Gpt4All => "gpt4all",
            ProviderKind::DockerModelRunner => "docker-model-runner",
            ProviderKind::FoundryLocal => "foundry-local",
            ProviderKind::Other => "other",
        }
    }

    /// The name shown to the learner.
    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::Groq => "Groq",
            ProviderKind::Nvidia => "NVIDIA",
            ProviderKind::OpenRouter => "OpenRouter",
            ProviderKind::Gemini => "Google Gemini",
            ProviderKind::Cloudflare => "Cloudflare Workers AI",
            ProviderKind::SambaNova => "SambaNova",
            ProviderKind::Cohere => "Cohere",
            ProviderKind::OpenAi => "OpenAI",
            ProviderKind::Cerebras => "Cerebras",
            ProviderKind::Mistral => "Mistral",
            ProviderKind::Ollama => "Ollama",
            ProviderKind::LmStudio => "LM Studio",
            ProviderKind::LlamaCpp => "llama.cpp",
            ProviderKind::Jan => "Jan",
            ProviderKind::Gpt4All => "GPT4All",
            ProviderKind::DockerModelRunner => "Docker Model Runner",
            ProviderKind::FoundryLocal => "Foundry Local",
            ProviderKind::Other => "Other service",
        }
    }

    /// The provider kind for an identifier, or `None` when it is not one of them.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.id() == id)
    }

    /// Guesses the provider kind from an endpoint URL by its host name. The loopback
    /// ports 11434, 1234, 9931, 1337, 4891 and 12434 map to Ollama, LM Studio,
    /// llama.cpp, Jan, GPT4All and Docker Model Runner in that order. Anything else,
    /// Foundry Local included because it picks a different port each run, is `Other`.
    pub fn from_endpoint(endpoint: &str) -> Self {
        let Some((host, port)) = host_and_port(endpoint) else {
            return ProviderKind::Other;
        };
        if matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]") {
            return match port {
                Some(11434) => ProviderKind::Ollama,
                Some(1234) => ProviderKind::LmStudio,
                Some(9931) => ProviderKind::LlamaCpp,
                Some(1337) => ProviderKind::Jan,
                Some(4891) => ProviderKind::Gpt4All,
                Some(12434) => ProviderKind::DockerModelRunner,
                _ => ProviderKind::Other,
            };
        }
        const CLOUD: &[(&str, ProviderKind)] = &[
            ("groq.com", ProviderKind::Groq),
            ("nvidia.com", ProviderKind::Nvidia),
            ("openrouter.ai", ProviderKind::OpenRouter),
            ("googleapis.com", ProviderKind::Gemini),
            ("cloudflare.com", ProviderKind::Cloudflare),
            ("sambanova.ai", ProviderKind::SambaNova),
            ("cohere.com", ProviderKind::Cohere),
            ("cohere.ai", ProviderKind::Cohere),
            ("openai.com", ProviderKind::OpenAi),
            ("cerebras.ai", ProviderKind::Cerebras),
            ("mistral.ai", ProviderKind::Mistral),
        ];
        CLOUD
            .iter()
            .find(|(domain, _)| {
                host == *domain
                    || host
                        .strip_suffix(domain)
                        .is_some_and(|rest| rest.ends_with('.'))
            })
            .map_or(ProviderKind::Other, |&(_, kind)| kind)
    }

    /// True for the seven runtimes that run on this PC.
    pub fn on_this_pc(self) -> bool {
        matches!(
            self,
            ProviderKind::Ollama
                | ProviderKind::LmStudio
                | ProviderKind::LlamaCpp
                | ProviderKind::Jan
                | ProviderKind::Gpt4All
                | ProviderKind::DockerModelRunner
                | ProviderKind::FoundryLocal
        )
    }
}

/// Splits an endpoint URL into a lower-case host and an optional port. Credentials,
/// the path, the query and the fragment are ignored.
fn host_and_port(endpoint: &str) -> Option<(String, Option<u16>)> {
    let rest = endpoint
        .split_once("://")
        .map_or(endpoint, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')?;
        (&authority[..=end], authority[end + 1..].strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    if host.is_empty() {
        return None;
    }
    Some((
        host.to_ascii_lowercase(),
        port.and_then(|port| port.parse().ok()),
    ))
}

string_enum! {
    /// Where a model runs.
    Location { Cloud => "cloud", ThisPc => "this-pc" }
}

string_enum! {
    /// How a model came to be in the list.
    Origin { Bundled => "bundled", Saved => "saved", Discovered => "discovered" }
}

string_enum! {
    /// The kind of work a request asks of a model.
    Task {
        Answer => "answer",
        QuizGenerate => "quiz",
        QuizGrade => "grade",
        Material => "material",
        TutorChat => "tutor",
        VoiceTurn => "voice",
        CheckUp => "check-up",
    }
}

string_enum! {
    /// How the Conductor trades quality against speed and allowance.
    Preference {
        Quality => "quality",
        Balanced => "balanced",
        Fastest => "fastest",
        SaveAllowance => "save",
    }
}

string_enum! {
    /// Whether a model can be used right now.
    ModelState {
        Ready => "ready",
        Cooling => "cooling",
        NeedsKey => "needs-key",
        Offline => "offline",
        Disabled => "disabled",
    }
}

string_enum! {
    /// How much of an allowance is left.
    MeterState {
        Ok => "ok",
        Low => "low",
        Critical => "critical",
        Empty => "empty",
        Unknown => "unknown",
    }
}

string_enum! {
    /// The period an allowance covers.
    Window { Minute => "minute", Day => "day" }
}

string_enum! {
    /// Where a usage number came from.
    Basis {
        Provider => "provider",
        Documented => "documented",
        Observed => "observed",
        Counted => "counted",
    }
}

string_enum! {
    /// Where a quality score came from.
    QualityBasis { Estimate => "estimate", CheckUp => "check-up", Results => "results" }
}

/// One model the Conductor may use. It never holds the key itself, only whether one
/// is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub provider_label: String,
    pub model: String,
    pub endpoint: String,
    pub origin: Origin,
    pub location: Location,
    pub enabled: bool,
    pub has_key: bool,
    pub context_window: Option<u64>,
    pub min_interval_ms: u64,
}

/// What one request asks for, as the Conductor sees it before choosing a model.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub task: Task,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub strict_json: bool,
    pub pinned: Option<String>,
}

/// One allowance of one kind in one window. Times are Unix seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Allowance {
    pub window: Window,
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    pub resets_at: Option<u64>,
    pub basis: Basis,
}

/// The request and token allowances known for a model at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitSnapshot {
    pub requests: Vec<Allowance>,
    pub tokens: Vec<Allowance>,
    pub observed_at: u64,
}

/// Why a model call did not produce a usable answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    RateLimited { retry_after_seconds: Option<u64> },
    QuotaExhausted { resets_at: Option<u64> },
    CreditsExhausted,
    Unauthorized,
    ModelUnavailable,
    RequestRejected(String),
    ProviderError(u16),
    Timeout,
    Transport(String),
    FailedCheck(String),
}

impl Failure {
    /// The outcome word recorded in route reports and the usage ledger: "limit" for
    /// the three allowance failures, "timeout", "failed-check", otherwise "error".
    pub fn outcome(&self) -> &'static str {
        match self {
            Failure::RateLimited { .. }
            | Failure::QuotaExhausted { .. }
            | Failure::CreditsExhausted => "limit",
            Failure::Timeout => "timeout",
            Failure::FailedCheck(_) => "failed-check",
            _ => "error",
        }
    }

    /// True when the model should rest before it is tried again: a limit, a refused
    /// key or a model that is gone. Other failures say nothing about later requests.
    pub fn cools_down(&self) -> bool {
        matches!(
            self,
            Failure::RateLimited { .. }
                | Failure::QuotaExhausted { .. }
                | Failure::CreditsExhausted
                | Failure::Unauthorized
                | Failure::ModelUnavailable
        )
    }

    /// True when the provider says this model cannot hold a chat at all: it is not found,
    /// or the request is refused as unsupported for chat or completions. A refusal about one
    /// setting of a request says nothing about the model, so it does not count.
    pub fn cannot_chat(&self) -> bool {
        match self {
            Failure::ModelUnavailable => true,
            Failure::RequestRejected(text) => {
                let lower = text.to_ascii_lowercase();
                [
                    "not supported",
                    "unsupported",
                    "does not support",
                    "not a chat",
                ]
                .iter()
                .any(|phrase| lower.contains(phrase))
                    && (lower.contains("chat") || lower.contains("completion"))
            }
            _ => false,
        }
    }

    /// One plain sentence for a learner. It never shows a status code, provider text
    /// or any key material, so the details held by some variants stay out of it.
    pub fn sentence(&self, model_name: &str) -> String {
        match self {
            Failure::RateLimited {
                retry_after_seconds: Some(seconds),
            } => format!(
                "{model_name} is asking for a short break. It can be used again in about {}.",
                wait_phrase(*seconds)
            ),
            Failure::RateLimited {
                retry_after_seconds: None,
            } => format!(
                "{model_name} is asking for a short break. Try again in a minute or use another model."
            ),
            Failure::QuotaExhausted { .. } => format!(
                "{model_name} has used all of its free allowance for now. It works again after the allowance resets, or you can connect another model."
            ),
            Failure::CreditsExhausted => format!(
                "{model_name} has run out of credit. Add credit on the provider's website or use another model."
            ),
            Failure::Unauthorized => format!(
                "{model_name} did not accept the saved key. Check the key in Connections or paste a new one."
            ),
            Failure::ModelUnavailable => format!(
                "{model_name} is not available right now. Pick another model or try again later."
            ),
            Failure::RequestRejected(_) => format!(
                "{model_name} could not accept this request. Try a shorter question or fewer sources."
            ),
            Failure::ProviderError(_) => format!(
                "{model_name} had a problem on its side. Try again in a moment or use another model."
            ),
            Failure::Timeout => format!(
                "{model_name} took too long to answer. Try again or use a faster model."
            ),
            Failure::Transport(_) => format!(
                "Study Coach could not reach {model_name}. Check your internet connection, or start the program if it runs on this PC."
            ),
            Failure::FailedCheck(_) => format!(
                "{model_name} gave an answer that did not pass the quality check, so another model was asked."
            ),
        }
    }
}

/// A wait in seconds as words a learner can read.
fn wait_phrase(seconds: u64) -> String {
    match seconds {
        0..=59 => format!(
            "{} second{}",
            seconds.max(1),
            if seconds > 1 { "s" } else { "" }
        ),
        60..=3599 => {
            let minutes = seconds.div_ceil(60);
            format!("{minutes} minute{}", if minutes > 1 { "s" } else { "" })
        }
        _ => {
            let hours = seconds.div_ceil(3600);
            format!("{hours} hour{}", if hours > 1 { "s" } else { "" })
        }
    }
}

/// The status and headers of one HTTP response, with header names in lower case.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpMeta {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub elapsed_ms: f64,
}

impl HttpMeta {
    /// The value of a header, found by name without regard to case.
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Token counts reported by a provider; a side is `None` when it reported nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenUsage {
    pub input: Option<u64>,
    pub output: Option<u64>,
}

/// One model tried for a request, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub model_id: String,
    pub outcome: &'static str,
    pub reason: String,
    pub ms: f64,
}

/// What the Conductor did for one request: the model that answered, why it was
/// chosen and every attempt on the way.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteReport {
    pub model_id: String,
    pub model: String,
    pub provider_label: String,
    pub why: String,
    pub attempts: Vec<Attempt>,
    pub usage: TokenUsage,
    pub context_used: u64,
    pub context_window: Option<u64>,
}

impl RouteReport {
    /// The "route" object attached to every response from a model-calling route.
    /// Token counts and the context window are `null` when they are not known.
    pub fn to_json(&self) -> Value {
        let attempts: Vec<Value> = self
            .attempts
            .iter()
            .map(|attempt| {
                json!({
                    "model_id": attempt.model_id,
                    "outcome": attempt.outcome,
                    "reason": attempt.reason,
                })
            })
            .collect();
        json!({
            "model_id": self.model_id,
            "model": self.model,
            "provider_label": self.provider_label,
            "why": self.why,
            "attempts": attempts,
            "usage": {
                "input_tokens": self.usage.input,
                "output_tokens": self.usage.output,
            },
            "context": {
                "used": self.context_used,
                "window": self.context_window,
            },
        })
    }
}

/// One finished or failed call, as written to the usage ledger.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageEvent {
    pub at: u64,
    pub task: Task,
    pub model_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub ms: f64,
    pub outcome: &'static str,
    pub reason: Option<String>,
}

/// How much allowance a model has left and, when it is blocked, until when.
#[derive(Clone, Debug, PartialEq)]
pub struct Left {
    pub state: MeterState,
    pub fraction: Option<f64>,
    pub blocked_until: Option<u64>,
}

/// A quality score from 0 to 1, where it came from and how many results back it.
#[derive(Clone, Debug, PartialEq)]
pub struct Quality {
    pub score: f64,
    pub basis: QualityBasis,
    pub samples: u32,
}

/// Answers how much allowance a model has left at a moment given in Unix seconds.
pub trait Headroom {
    fn left(&self, model_id: &str, now: u64) -> Left;
}

/// Answers how good and how fast a model is for a task.
pub trait QualityBook {
    fn quality(&self, model: &ModelEntry, task: Task) -> Quality;
    fn typical_ms(&self, model_id: &str, task: Task) -> Option<f64>;
}

/// A rough token count for a text of the given size: four bytes per token, rounded up.
pub fn estimate_tokens(bytes: usize) -> u64 {
    (bytes as u64).div_ceil(4)
}

/// Reads a duration such as "2m59.56s", "7.66s", "1h2m3s", "250ms" or "6m0s" into
/// seconds. A bare number such as "12" counts as seconds. Anything else is `None`.
pub fn parse_duration_seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return text.parse().ok();
    }
    let mut rest = text;
    let mut total = 0.0;
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let value: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let unit = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        total += value
            * match &rest[..unit] {
                "h" => 3600.0,
                "m" => 60.0,
                "s" => 1.0,
                "ms" => 0.001,
                _ => return None,
            };
        rest = &rest[unit..];
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trips<T>(all: &[T], as_str: fn(T) -> &'static str, parse: fn(&str) -> Option<T>)
    where
        T: Copy + PartialEq + std::fmt::Debug,
    {
        for &value in all {
            assert_eq!(parse(as_str(value)), Some(value), "{value:?}");
        }
        assert_eq!(parse("no-such-form"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn every_string_enum_round_trips() {
        round_trips(Location::ALL, Location::as_str, Location::parse);
        round_trips(Origin::ALL, Origin::as_str, Origin::parse);
        round_trips(Task::ALL, Task::as_str, Task::parse);
        round_trips(Preference::ALL, Preference::as_str, Preference::parse);
        round_trips(ModelState::ALL, ModelState::as_str, ModelState::parse);
        round_trips(MeterState::ALL, MeterState::as_str, MeterState::parse);
        round_trips(Window::ALL, Window::as_str, Window::parse);
        round_trips(Basis::ALL, Basis::as_str, Basis::parse);
        round_trips(QualityBasis::ALL, QualityBasis::as_str, QualityBasis::parse);
        round_trips(ProviderKind::ALL, ProviderKind::id, ProviderKind::from_id);
    }

    #[test]
    fn string_forms_match_the_contract() {
        let forms: Vec<&str> = Task::ALL.iter().map(|task| task.as_str()).collect();
        assert_eq!(
            forms,
            ["answer", "quiz", "grade", "material", "tutor", "voice", "check-up"]
        );
        let forms: Vec<&str> = Preference::ALL.iter().map(|p| p.as_str()).collect();
        assert_eq!(forms, ["quality", "balanced", "fastest", "save"]);
        let forms: Vec<&str> = ModelState::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            forms,
            ["ready", "cooling", "needs-key", "offline", "disabled"]
        );
        let forms: Vec<&str> = ProviderKind::ALL.iter().map(|kind| kind.id()).collect();
        assert_eq!(
            forms,
            [
                "groq",
                "nvidia",
                "openrouter",
                "gemini",
                "cloudflare",
                "sambanova",
                "cohere",
                "openai",
                "cerebras",
                "mistral",
                "ollama",
                "lm-studio",
                "llama-cpp",
                "jan",
                "gpt4all",
                "docker-model-runner",
                "foundry-local",
                "other"
            ]
        );
        let labels: Vec<&str> = ProviderKind::ALL.iter().map(|kind| kind.label()).collect();
        assert_eq!(
            labels,
            [
                "Groq",
                "NVIDIA",
                "OpenRouter",
                "Google Gemini",
                "Cloudflare Workers AI",
                "SambaNova",
                "Cohere",
                "OpenAI",
                "Cerebras",
                "Mistral",
                "Ollama",
                "LM Studio",
                "llama.cpp",
                "Jan",
                "GPT4All",
                "Docker Model Runner",
                "Foundry Local",
                "Other service"
            ]
        );
    }

    #[test]
    fn exactly_seven_runtimes_run_on_this_pc() {
        let local: Vec<ProviderKind> = ProviderKind::ALL
            .iter()
            .copied()
            .filter(|kind| kind.on_this_pc())
            .collect();
        assert_eq!(local.len(), 7);
        assert!(!ProviderKind::Other.on_this_pc());
        assert!(!ProviderKind::Groq.on_this_pc());
    }

    #[test]
    fn endpoints_map_to_providers() {
        for (url, kind) in [
            ("https://api.groq.com/openai/v1", ProviderKind::Groq),
            ("https://integrate.api.nvidia.com/v1", ProviderKind::Nvidia),
            ("https://openrouter.ai/api/v1", ProviderKind::OpenRouter),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai",
                ProviderKind::Gemini,
            ),
            (
                "https://api.cloudflare.com/client/v4/accounts/abc/ai/v1",
                ProviderKind::Cloudflare,
            ),
            ("https://api.sambanova.ai/v1", ProviderKind::SambaNova),
            (
                "https://api.cohere.com/compatibility/v1",
                ProviderKind::Cohere,
            ),
            ("https://api.openai.com/v1", ProviderKind::OpenAi),
            ("https://api.cerebras.ai/v1", ProviderKind::Cerebras),
            ("https://api.mistral.ai/v1", ProviderKind::Mistral),
            ("http://127.0.0.1:11434/v1", ProviderKind::Ollama),
            ("http://localhost:1234/v1", ProviderKind::LmStudio),
            ("http://127.0.0.1:9931/v1", ProviderKind::LlamaCpp),
            ("http://127.0.0.1:1337/v1", ProviderKind::Jan),
            ("http://localhost:4891/v1", ProviderKind::Gpt4All),
            (
                "http://[::1]:12434/engines/v1",
                ProviderKind::DockerModelRunner,
            ),
            ("http://127.0.0.1:8080/v1", ProviderKind::Other),
            ("https://models.example.org/v1", ProviderKind::Other),
            ("https://notgroq.com/v1", ProviderKind::Other),
            ("https://groq.com.evil.example/v1", ProviderKind::Other),
            ("", ProviderKind::Other),
        ] {
            assert_eq!(ProviderKind::from_endpoint(url), kind, "{url}");
        }
    }

    #[test]
    fn durations_parse_in_every_documented_form() {
        for (text, seconds) in [
            ("2m59.56s", 179.56),
            ("7.66s", 7.66),
            ("1h2m3s", 3723.0),
            ("250ms", 0.25),
            ("6m0s", 360.0),
            ("12", 12.0),
        ] {
            let parsed = parse_duration_seconds(text).unwrap();
            assert!((parsed - seconds).abs() < 1e-9, "{text} gave {parsed}");
        }
        for text in ["", "abc", "5x", "1m30", "s", "-5s"] {
            assert_eq!(parse_duration_seconds(text), None, "{text:?}");
        }
    }

    #[test]
    fn token_estimates_round_up_at_four_bytes_per_token() {
        for (bytes, tokens) in [(0, 0), (1, 1), (4, 1), (5, 2)] {
            assert_eq!(estimate_tokens(bytes), tokens, "{bytes}");
        }
    }

    fn every_failure() -> Vec<Failure> {
        vec![
            Failure::RateLimited {
                retry_after_seconds: Some(42),
            },
            Failure::RateLimited {
                retry_after_seconds: None,
            },
            Failure::QuotaExhausted {
                resets_at: Some(1_800_000_000),
            },
            Failure::QuotaExhausted { resets_at: None },
            Failure::CreditsExhausted,
            Failure::Unauthorized,
            Failure::ModelUnavailable,
            Failure::RequestRejected("status 400 bad request".into()),
            Failure::ProviderError(503),
            Failure::Timeout,
            Failure::Transport("status 502 test-key-123".into()),
            Failure::FailedCheck("status 422 empty".into()),
        ]
    }

    #[test]
    fn failures_have_an_outcome_and_a_cooldown_rule() {
        for (failure, outcome, cools) in [
            (
                Failure::RateLimited {
                    retry_after_seconds: None,
                },
                "limit",
                true,
            ),
            (Failure::QuotaExhausted { resets_at: None }, "limit", true),
            (Failure::CreditsExhausted, "limit", true),
            (Failure::Unauthorized, "error", true),
            (Failure::ModelUnavailable, "error", true),
            (Failure::RequestRejected("x".into()), "error", false),
            (Failure::ProviderError(500), "error", false),
            (Failure::Timeout, "timeout", false),
            (Failure::Transport("x".into()), "error", false),
            (Failure::FailedCheck("x".into()), "failed-check", false),
        ] {
            assert_eq!(failure.outcome(), outcome, "{failure:?}");
            assert_eq!(failure.cools_down(), cools, "{failure:?}");
        }
    }

    #[test]
    fn failure_sentences_name_the_model_and_hide_codes_and_keys() {
        for failure in every_failure() {
            let sentence = failure.sentence("Test model");
            assert!(sentence.contains("Test model"), "{sentence}");
            assert!(sentence.ends_with('.'), "{sentence}");
            assert!(!sentence.contains("test-key-123"), "{sentence}");
            let digits = sentence
                .as_bytes()
                .windows(3)
                .any(|run| run.iter().all(u8::is_ascii_digit));
            assert!(!digits, "a status code leaked into: {sentence}");
        }
        assert!(Failure::RateLimited {
            retry_after_seconds: Some(42)
        }
        .sentence("M")
        .contains("42 seconds"));
        assert!(Failure::RateLimited {
            retry_after_seconds: Some(130)
        }
        .sentence("M")
        .contains("3 minutes"));
    }

    #[test]
    fn headers_are_found_without_regard_to_case() {
        let meta = HttpMeta {
            status: 200,
            headers: vec![("x-ratelimit-remaining-requests".into(), "7".into())],
            elapsed_ms: 12.5,
        };
        assert_eq!(meta.header("X-RateLimit-Remaining-Requests"), Some("7"));
        assert_eq!(meta.header("retry-after"), None);
    }

    #[test]
    fn route_report_json_matches_the_api_contract() {
        let report = RouteReport {
            model_id: "custom-1".into(),
            model: "openai/gpt-oss-120b".into(),
            provider_label: "Groq".into(),
            why: "Best quality with allowance left.".into(),
            attempts: vec![
                Attempt {
                    model_id: "x".into(),
                    outcome: "limit",
                    reason: "X is asking for a short break.".into(),
                    ms: 40.0,
                },
                Attempt {
                    model_id: "custom-1".into(),
                    outcome: "ok",
                    reason: "Answered.".into(),
                    ms: 900.0,
                },
            ],
            usage: TokenUsage {
                input: Some(120),
                output: Some(45),
            },
            context_used: 165,
            context_window: Some(131072),
        };
        assert_eq!(
            report.to_json(),
            json!({
                "model_id": "custom-1",
                "model": "openai/gpt-oss-120b",
                "provider_label": "Groq",
                "why": "Best quality with allowance left.",
                "attempts": [
                    { "model_id": "x", "outcome": "limit", "reason": "X is asking for a short break." },
                    { "model_id": "custom-1", "outcome": "ok", "reason": "Answered." }
                ],
                "usage": { "input_tokens": 120, "output_tokens": 45 },
                "context": { "used": 165, "window": 131072 }
            })
        );
        let unknown = RouteReport {
            usage: TokenUsage {
                input: None,
                output: None,
            },
            context_window: None,
            ..report
        };
        let value = unknown.to_json();
        assert!(value["usage"]["input_tokens"].is_null());
        assert!(value["context"]["window"].is_null());
    }
}

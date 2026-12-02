//! The glue between the app and the model engine. It holds the Conductor's book
//! (`router.json`), builds the need for a request, plans, sends each attempt through the
//! engine transport with the provider's own payload and headers, and records what
//! happened in the usage ledger, the cooldown book and the learned results.
//!
//! Nothing here reads a key from disk. The caller hands in a key lookup that is asked at
//! call time, so a key is never stored in the model pool or in the book.

use crate::core::{self, Completion};
use crate::engine::discovery::Fetch;
use crate::engine::providers;
use crate::engine::quality::QualityStore;
use crate::engine::router::{
    self, Clock, CooldownChange, Cooldowns, Pacer, Plan, PlanInput, RunInput, RunResult, Success,
    Unavailable,
};
use crate::engine::transport::Request;
use crate::engine::types::{
    estimate_tokens, Failure, LimitSnapshot, ModelEntry, ModelState, Need, Origin, Preference,
    ProviderKind, RouteReport, Task, TokenUsage, Window,
};
use crate::engine::usage::{Resource, UsageLedger};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ROUTER_FILE: &str = "router.json";
pub const USAGE_FILE: &str = "usage.json";
/// The saved book must stay under this many bytes.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// Models found by a refresh: at most this many in total and for one provider.
pub const MAX_DISCOVERED: usize = 24;
pub const MAX_DISCOVERED_PER_PROVIDER: usize = 8;

const FORMAT_VERSION: u64 = 1;
const MAX_ENTRIES: usize = 128;
const MAX_ID_CHARS: usize = 128;
const MAX_PINS: usize = 8;
/// A wait on a refused request with no stated time is read as a per-minute limit up to here.
const LONGEST_MINUTE_WAIT_SECONDS: u64 = 3600;

/// The current time in Unix seconds.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |value| value.as_secs())
}

/// Where the key for a found model comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// A runtime on this PC, which needs no key.
    ThisPc,
    /// The provider key kept in the app's credentials file.
    Env,
    /// A saved connection, by its id.
    Connection(String),
}

impl Via {
    pub fn as_text(&self) -> &str {
        match self {
            Via::ThisPc => "this-pc",
            Via::Env => "env",
            Via::Connection(id) => id,
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "this-pc" => Some(Via::ThisPc),
            "env" => Some(Via::Env),
            other if other.starts_with("custom-") && other.len() <= MAX_ID_CHARS => {
                Some(Via::Connection(other.to_owned()))
            }
            _ => None,
        }
    }
}

/// A model that a refresh found, kept in `router.json` so it survives a restart.
#[derive(Clone, Debug, PartialEq)]
pub struct Discovered {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub model: String,
    pub endpoint: String,
    pub via: Via,
    pub context_window: Option<u64>,
}

/// Where a model's key comes from at call time. The key itself is looked up then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeySource {
    None,
    Env(ProviderKind),
    Connection(String),
}

/// Everything the Conductor remembers between requests: rests, pacing, learned quality,
/// the user's preference and switches, and the models a refresh found.
#[derive(Clone, Debug)]
pub struct RouterState {
    pub cooldowns: Cooldowns,
    pub pacer: Pacer,
    pub quality: QualityStore,
    pub preference: Preference,
    pub enabled: BTreeMap<String, bool>,
    /// A model the user wants first for a task, by the task's word.
    pub pins: BTreeMap<String, String>,
    pub discovered: Vec<Discovered>,
    /// Found models the provider refused as unable to chat, each with the sentence its card
    /// shows. They stay in the list, switched off, so a refresh never adds them back.
    pub cannot_chat: BTreeMap<String, String>,
    /// Context windows learned from model lists, for models that are not discovered.
    pub context_windows: BTreeMap<String, u64>,
    pub last_refresh: Option<u64>,
    /// The runtimes on this PC that answered the last refresh. `None` until one ran.
    pub seen_runtimes: Option<BTreeSet<&'static str>>,
    /// Why the last request found no model to answer it, or `None` when it was answered.
    /// Kept only for the reply to that request; it is never saved.
    pub last_unavailable: Option<Unavailable>,
    /// Models whose daily window anchor was set in this run of the app.
    anchored: BTreeSet<String>,
}

impl Default for RouterState {
    fn default() -> Self {
        Self::new()
    }
}

impl RouterState {
    pub fn new() -> Self {
        Self {
            cooldowns: Cooldowns::new(),
            pacer: Pacer::new(),
            quality: QualityStore::new(),
            preference: Preference::Quality,
            enabled: BTreeMap::new(),
            pins: BTreeMap::new(),
            discovered: Vec::new(),
            cannot_chat: BTreeMap::new(),
            context_windows: BTreeMap::new(),
            last_refresh: None,
            seen_runtimes: None,
            last_unavailable: None,
            anchored: BTreeSet::new(),
        }
    }

    /// Models are on unless the user switched one off.
    pub fn is_enabled(&self, model_id: &str) -> bool {
        self.enabled.get(model_id).copied().unwrap_or(true)
    }

    /// Remember that the provider refused a found model as one that cannot chat. Models
    /// that came with the app or that the learner added keep their usual behaviour.
    pub fn mark_cannot_chat(&mut self, model: &ModelEntry) {
        if model.origin == Origin::Discovered && self.cannot_chat.len() < MAX_ENTRIES {
            self.cannot_chat.entry(model.id.clone()).or_insert_with(|| {
                format!(
                    "{} cannot hold a study conversation, so Study Coach switched it off and will not use it again.",
                    model.name
                )
            });
        }
    }

    /// The text of `router.json`, under 256 KiB.
    pub fn to_json(&self) -> String {
        let discovered: Vec<Value> = self
            .discovered
            .iter()
            .map(|found| {
                json!({
                    "id": found.id,
                    "name": found.name,
                    "provider": found.kind.id(),
                    "model": found.model,
                    "endpoint": found.endpoint,
                    "via": found.via.as_text(),
                    "context_window": found.context_window,
                })
            })
            .collect();
        let quality: Value =
            serde_json::from_str(&self.quality.to_json()).unwrap_or_else(|_| json!({}));
        json!({
            "version": FORMAT_VERSION,
            "preference": self.preference.as_str(),
            "enabled": self.enabled,
            "pins": self.pins,
            "cooldowns": self.cooldowns.to_json(),
            "discovered": discovered,
            "cannot_chat": self.cannot_chat,
            "context_windows": self.context_windows,
            "last_refresh": self.last_refresh,
            "quality": quality,
        })
        .to_string()
    }

    /// Reads the text of `router.json`. Anything malformed or over the caps is refused
    /// with a sentence that says what is wrong and what to do, never repaired quietly.
    pub fn from_json(text: &str) -> Result<RouterState, String> {
        if text.len() >= MAX_FILE_BYTES {
            return Err(refuse("it is larger than 256 KiB"));
        }
        let value: Value = serde_json::from_str(text).map_err(|error| {
            refuse(&format!(
                "it is not valid JSON (line {}, column {})",
                error.line(),
                error.column()
            ))
        })?;
        let root = value
            .as_object()
            .ok_or_else(|| refuse("the top level is not an object"))?;
        if root.get("version").and_then(Value::as_u64) != Some(FORMAT_VERSION) {
            return Err(refuse(
                "its version is missing or not one this release understands",
            ));
        }
        let mut state = RouterState::new();
        state.preference = root
            .get("preference")
            .and_then(Value::as_str)
            .and_then(Preference::parse)
            .ok_or_else(|| refuse("its model preference is missing or unknown"))?;

        let enabled = root
            .get("enabled")
            .and_then(Value::as_object)
            .filter(|items| items.len() <= MAX_ENTRIES)
            .ok_or_else(|| refuse("its list of switched models is missing or too long"))?;
        for (id, flag) in enabled {
            let flag = flag
                .as_bool()
                .filter(|_| valid_id(id))
                .ok_or_else(|| refuse("a model switch is not true or false"))?;
            state.enabled.insert(id.clone(), flag);
        }

        let pins = root
            .get("pins")
            .and_then(Value::as_object)
            .filter(|items| items.len() <= MAX_PINS)
            .ok_or_else(|| refuse("its list of chosen models is missing or too long"))?;
        for (task, id) in pins {
            let id = id
                .as_str()
                .filter(|id| valid_id(id) && Task::parse(task).is_some())
                .ok_or_else(|| refuse("a chosen model names an unknown task or model"))?;
            state.pins.insert(task.clone(), id.to_owned());
        }

        state.cooldowns = Cooldowns::from_json(
            root.get("cooldowns")
                .ok_or_else(|| refuse("the list of resting models is missing"))?,
        )?;

        let discovered = root
            .get("discovered")
            .and_then(Value::as_array)
            .filter(|items| items.len() <= MAX_DISCOVERED)
            .ok_or_else(|| refuse("the list of found models is missing or too long"))?;
        for item in discovered {
            let found = parse_discovered(item)?;
            if state.discovered.iter().any(|known| known.id == found.id) {
                return Err(refuse("a found model appears twice"));
            }
            state.discovered.push(found);
        }

        if let Some(marked) = root.get("cannot_chat") {
            let marked = marked
                .as_object()
                .filter(|items| items.len() <= MAX_ENTRIES)
                .ok_or_else(|| refuse("its list of models that cannot chat is too long"))?;
            for (id, sentence) in marked {
                let sentence = sentence
                    .as_str()
                    .filter(|text| valid_id(id) && !text.is_empty() && text.chars().count() <= 400)
                    .ok_or_else(|| refuse("a model that cannot chat has no sentence"))?;
                state.cannot_chat.insert(id.clone(), sentence.to_owned());
            }
        }

        let windows = root
            .get("context_windows")
            .and_then(Value::as_object)
            .filter(|items| items.len() <= MAX_ENTRIES)
            .ok_or_else(|| refuse("its list of context sizes is missing or too long"))?;
        for (id, window) in windows {
            let window = window
                .as_u64()
                .filter(|window| *window > 0 && valid_id(id))
                .ok_or_else(|| refuse("a context size is not a positive number"))?;
            state.context_windows.insert(id.clone(), window);
        }

        state.last_refresh = match root.get("last_refresh") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .ok_or_else(|| refuse("the time of the last refresh is not a number"))?,
            ),
        };

        state.quality = QualityStore::from_json(
            &root
                .get("quality")
                .ok_or_else(|| refuse("the learned quality results are missing"))?
                .to_string(),
        )?;
        Ok(state)
    }
}

fn refuse(detail: &str) -> String {
    format!(
        "The saved model settings could not be read because {detail}. Move router.json out of the data folder to start with the default settings, then open Study Coach again."
    )
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= MAX_ID_CHARS && !id.chars().any(char::is_control)
}

fn parse_discovered(item: &Value) -> Result<Discovered, String> {
    let text = |name: &str, limit: usize| {
        item.get(name)
            .and_then(Value::as_str)
            .filter(|text| {
                !text.trim().is_empty()
                    && text.chars().count() <= limit
                    && !text.chars().any(char::is_control)
            })
            .map(str::to_owned)
            .ok_or_else(|| refuse(&format!("a found model has an invalid {name}")))
    };
    let id = text("id", MAX_ID_CHARS)?;
    let kind = ProviderKind::from_id(&text("provider", 64)?)
        .ok_or_else(|| refuse("a found model names an unknown provider"))?;
    let endpoint = text("endpoint", 2048)?;
    let local = core::validate_endpoint(&endpoint)
        .map_err(|_| refuse("a found model has an endpoint that is not allowed"))?;
    let via = Via::parse(&text("via", MAX_ID_CHARS)?)
        .ok_or_else(|| refuse("a found model names an unknown key source"))?;
    let consistent = match &via {
        Via::ThisPc => local,
        Via::Env => matches!(kind, ProviderKind::Groq | ProviderKind::Nvidia) && !local,
        Via::Connection(_) => true,
    };
    if !consistent {
        return Err(refuse("a found model does not match its key source"));
    }
    let context_window = match item.get("context_window") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .filter(|window| *window > 0)
                .ok_or_else(|| refuse("a found model has an invalid context size"))?,
        ),
    };
    Ok(Discovered {
        id,
        name: text("name", 160)?,
        kind,
        model: text("model", 256)?,
        endpoint,
        via,
        context_window,
    })
}

/// The models a request may use, with the state of each and where each key comes from.
#[derive(Clone, Debug, Default)]
pub struct Pool {
    pub models: Vec<ModelEntry>,
    pub states: HashMap<String, ModelState>,
    pub keys: HashMap<String, KeySource>,
}

impl Pool {
    /// The models that are connected: those that already have the key they need. A model
    /// that still needs a key is listed on the Models page but left out of a plan, so a
    /// sentence about an empty pool speaks only of models the learner can actually use.
    pub fn connected(&self) -> Pool {
        let keep = |id: &String| self.states.get(id) != Some(&ModelState::NeedsKey);
        Pool {
            models: self
                .models
                .iter()
                .filter(|model| keep(&model.id))
                .cloned()
                .collect(),
            states: self
                .states
                .iter()
                .filter(|(id, _)| keep(id))
                .map(|(id, state)| (id.clone(), *state))
                .collect(),
            keys: self
                .keys
                .iter()
                .filter(|(id, _)| keep(id))
                .map(|(id, source)| (id.clone(), source.clone()))
                .collect(),
        }
    }

    /// A pool with one model only, for a request that must go to exactly that model.
    pub fn only(&self, model_id: &str) -> Pool {
        Pool {
            models: self
                .models
                .iter()
                .filter(|model| model.id == model_id)
                .cloned()
                .collect(),
            states: self
                .states
                .iter()
                .filter(|(id, _)| id.as_str() == model_id)
                .map(|(id, state)| (id.clone(), *state))
                .collect(),
            keys: self
                .keys
                .iter()
                .filter(|(id, _)| id.as_str() == model_id)
                .map(|(id, source)| (id.clone(), source.clone()))
                .collect(),
        }
    }
}

/// One model call as the Conductor sees it.
pub struct Call<'a> {
    pub task: Task,
    pub messages: &'a Value,
    pub strict_json: bool,
    pub pin: Option<&'a str>,
    pub temperature: f64,
    pub max_tokens: u64,
    pub timeout_seconds: u64,
    /// How many times a model that failed in passing (a timeout or a server error) is
    /// asked again before the request moves on. The learner's setting, at most three.
    pub retries: u32,
}

/// The need of a call and the plan made for it.
pub struct Prepared {
    pub need: Need,
    pub plan: Plan,
}

/// Work out the need from the request size and rank the pool for it.
pub fn prepare(
    router: &RouterState,
    usage: &UsageLedger,
    pool: &Pool,
    call: &Call<'_>,
    now: u64,
) -> Prepared {
    let need = Need {
        task: call.task,
        input_tokens: estimate_tokens(call.messages.to_string().len()),
        output_tokens: call.max_tokens,
        strict_json: call.strict_json,
        pinned: call.pin.map(str::to_owned),
    };
    let plan = router::plan(&PlanInput {
        models: &pool.models,
        states: &pool.states,
        need: &need,
        headroom: usage,
        quality: &router.quality,
        cooldowns: &router.cooldowns,
        preference: router.preference,
        now,
    });
    Prepared { need, plan }
}

/// What one attempt learned besides its answer: the provider's limit headers and, when
/// the provider refused, which allowance ran out.
struct Side {
    snapshot: Option<LimitSnapshot>,
    refusal: Option<Refusal>,
    /// False when the attempt used nothing of the provider's allowance: the request never
    /// arrived, timed out, or was turned away for a key the provider did not accept.
    counted: bool,
    /// True when the provider refused the model as one that cannot chat.
    cannot_chat: bool,
    /// The tokens the provider reported for a reply, kept for an attempt whose answer then
    /// failed the output check: the provider counted them all the same.
    usage: Option<TokenUsage>,
}

impl Default for Side {
    fn default() -> Self {
        Side {
            snapshot: None,
            refusal: None,
            counted: true,
            cannot_chat: false,
            usage: None,
        }
    }
}

/// Whether a failed attempt may have used some of the provider's allowance.
fn reached_provider(failure: &Failure) -> bool {
    !matches!(
        failure,
        Failure::Transport(_) | Failure::Timeout | Failure::Unauthorized
    )
}

struct Refusal {
    resource: Resource,
    window: Window,
    resets_at: Option<u64>,
}

/// A run and the notes taken during it. Hand it to `commit` whether or not it succeeded.
pub struct Executed<T> {
    pub result: RunResult<T>,
    sides: Vec<Side>,
    models: Vec<ModelEntry>,
}

/// Which allowance a refusal is about: the headers say when they report nothing left, and
/// otherwise the provider's own words ("tokens per minute", "requests per day").
fn refused_resource(snapshot: &LimitSnapshot, body: &[u8]) -> Resource {
    if snapshot
        .tokens
        .iter()
        .any(|allowance| allowance.remaining == Some(0))
    {
        return Resource::Tokens;
    }
    if snapshot
        .requests
        .iter()
        .any(|allowance| allowance.remaining == Some(0))
    {
        return Resource::Requests;
    }
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    match (text.find("token"), text.find("request")) {
        (Some(token), Some(request)) if token < request => Resource::Tokens,
        (Some(_), None) => Resource::Tokens,
        _ => Resource::Requests,
    }
}

fn refusal_for(
    failure: &Failure,
    snapshot: &LimitSnapshot,
    body: &[u8],
    now: u64,
) -> Option<Refusal> {
    let resource = refused_resource(snapshot, body);
    match failure {
        Failure::RateLimited {
            retry_after_seconds,
        } => Some(Refusal {
            resource,
            window: match retry_after_seconds {
                Some(seconds) if *seconds > LONGEST_MINUTE_WAIT_SECONDS => Window::Day,
                _ => Window::Minute,
            },
            resets_at: retry_after_seconds.map(|seconds| now.saturating_add(seconds)),
        }),
        Failure::QuotaExhausted { resets_at } => Some(Refusal {
            resource,
            window: Window::Day,
            resets_at: *resets_at,
        }),
        _ => None,
    }
}

/// Try the planned models in order. Each attempt sends one request through the engine
/// transport with the provider's payload, reads usage and limit headers, classifies a
/// refusal, and runs `check` (the output guard) on a good reply: a check that returns an
/// error is a failed check, which the run retries once and then moves past.
#[allow(clippy::too_many_arguments)]
pub fn execute<T>(
    prepared: &Prepared,
    cooldowns: &Cooldowns,
    pacer: &mut Pacer,
    clock: &(dyn Clock + Sync),
    fetch: &Fetch<'_>,
    key_of: &(dyn Fn(&ModelEntry) -> Option<String> + Sync),
    call: &Call<'_>,
    check: &(dyn Fn(&Completion) -> Result<T, String> + Sync),
) -> Executed<T> {
    let mut sides: Vec<Side> = Vec::new();
    let result = router::run(
        &RunInput {
            plan: &prepared.plan,
            need: &prepared.need,
            cooldowns,
            clock,
            retries: call.retries,
        },
        pacer,
        &mut |model: &ModelEntry| -> Result<Success<T>, Failure> {
            let key = key_of(model);
            let payload = providers::chat_payload(
                model.kind,
                &model.model,
                call.messages,
                call.temperature,
                call.max_tokens,
            );
            let request = Request::post(&model.endpoint, &payload)
                .with_key(key.as_deref())
                .with_timeout(call.timeout_seconds);
            let reply = match fetch(&request) {
                Ok(reply) => reply,
                Err(failure) => {
                    sides.push(Side {
                        counted: reached_provider(&failure),
                        cannot_chat: failure.cannot_chat(),
                        ..Side::default()
                    });
                    return Err(failure);
                }
            };
            let now = unix_now();
            let snapshot = providers::rate_limit_snapshot(model.kind, &reply.meta, now);
            let failure = providers::classify_failure(model.kind, &reply.meta, &reply.body, now);
            sides.push(Side {
                refusal: failure
                    .as_ref()
                    .and_then(|failure| refusal_for(failure, &snapshot, &reply.body, now)),
                counted: failure.as_ref().is_none_or(reached_provider),
                cannot_chat: failure.as_ref().is_some_and(Failure::cannot_chat),
                usage: None,
                snapshot: Some(snapshot),
            });
            if let Some(failure) = failure {
                return Err(failure);
            }
            let completion = core::decode_completion(&reply.body, reply.meta.elapsed_ms, 1)
                .map_err(|_| Failure::ProviderError(reply.meta.status))?;
            let usage = reply
                .json()
                .map(|body| providers::parse_usage(&body))
                .unwrap_or(TokenUsage {
                    input: None,
                    output: None,
                });
            if let Some(side) = sides.last_mut() {
                side.usage = Some(usage.clone());
            }
            let value = check(&completion).map_err(Failure::FailedCheck)?;
            Ok(Success {
                value,
                usage,
                ms: reply.meta.elapsed_ms,
            })
        },
    );
    Executed {
        result,
        sides,
        models: prepared
            .plan
            .candidates
            .iter()
            .map(|candidate| candidate.model.clone())
            .collect(),
    }
}

impl<T> Executed<T> {
    /// Record the run: every attempt in the usage ledger, the provider's limits, the
    /// cooldowns it set, and what it taught the quality book.
    pub fn commit(&self, router: &mut RouterState, usage: &mut UsageLedger, now: u64) {
        let mut seen = BTreeSet::new();
        for attempt in &self.result.attempts {
            seen.insert(attempt.model_id.clone());
        }
        for model_id in seen {
            self.note_known_limits(router, usage, &model_id, now);
        }
        for (index, event) in self.result.events.iter().enumerate() {
            let side = self.sides.get(index);
            if let Some(refusal) = side.and_then(|side| side.refusal.as_ref()) {
                usage.observe_refusal(
                    &event.model_id,
                    refusal.resource,
                    refusal.window,
                    event.at,
                    refusal.resets_at,
                );
            }
            let mut event = event.clone();
            if event.outcome == "failed" && event.input_tokens == 0 && event.output_tokens == 0 {
                if let Some(reported) = side.and_then(|side| side.usage.as_ref()) {
                    event.input_tokens = reported.input.unwrap_or(0);
                    event.output_tokens = reported.output.unwrap_or(0);
                }
            }
            if side.is_none_or(|side| side.counted) {
                usage.record(&event);
            } else {
                usage.record_uncounted(&event);
            }
            if side.is_some_and(|side| side.cannot_chat) {
                if let Some(model) = self.models.iter().find(|model| model.id == event.model_id) {
                    router.mark_cannot_chat(model);
                }
            }
            if let Some(snapshot) = side.and_then(|side| side.snapshot.as_ref()) {
                usage.apply_snapshot(&event.model_id, snapshot);
                router.pacer.observe(&event.model_id, snapshot);
                if let Some(limit) = router::per_minute_from(snapshot) {
                    router.pacer.set_per_minute(&event.model_id, Some(limit));
                }
            }
        }
        for change in &self.result.cooldown_changes {
            router.cooldowns.apply(change);
            if let CooldownChange::Set {
                model_id, until, ..
            } = change
            {
                usage.block_until(model_id, *until, now);
            }
        }
        for update in &self.result.learning {
            router.quality.record_result(
                &update.model_id,
                update.task,
                update.passed,
                Some(update.ms),
            );
        }
    }

    fn note_known_limits(
        &self,
        router: &mut RouterState,
        usage: &mut UsageLedger,
        model_id: &str,
        now: u64,
    ) {
        if let Some(model) = self.models.iter().find(|model| model.id == model_id) {
            record_documented(router, usage, model, now);
        }
    }
}

/// Store a model's documented limits, and for Gemini the day its allowance resets, in the
/// ledger. Documented numbers stay under their own basis; a provider's headers replace
/// nothing here.
pub fn record_documented(
    router: &mut RouterState,
    usage: &mut UsageLedger,
    model: &ModelEntry,
    now: u64,
) {
    if model.kind == ProviderKind::Gemini && router.anchored.insert(model.id.clone()) {
        usage.set_day_anchor(&model.id, providers::next_daily_reset(model.kind, now), now);
    }
    if let Some(snapshot) = providers::documented_limits(model.kind, &model.model, now) {
        usage.apply_snapshot(&model.id, &snapshot);
    }
}

/// Plan, run and record one call on a pool, one after the other. `check` is the output
/// guard. The error is a sentence for the learner.
#[allow(clippy::too_many_arguments)]
pub fn conduct<T>(
    router: &mut RouterState,
    usage: &mut UsageLedger,
    pool: &Pool,
    call: &Call<'_>,
    clock: &(dyn Clock + Sync),
    fetch: &Fetch<'_>,
    key_of: &(dyn Fn(&ModelEntry) -> Option<String> + Sync),
    check: &(dyn Fn(&Completion) -> Result<T, String> + Sync),
) -> (Result<T, String>, Option<RouteReport>) {
    let now = unix_now();
    router.cooldowns.expire(now);
    let prepared = prepare(router, usage, pool, call, now);
    let mut pacer = std::mem::take(&mut router.pacer);
    let executed = execute(
        &prepared,
        &router.cooldowns,
        &mut pacer,
        clock,
        fetch,
        key_of,
        call,
        check,
    );
    router.pacer = pacer;
    executed.commit(router, usage, unix_now());
    router.last_unavailable = executed.result.unavailable;
    (executed.result.value, executed.result.report)
}

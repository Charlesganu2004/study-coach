//! The model pool and the routes that manage it: which models exist, what state each is
//! in, how to refresh them, the usage meters, the context estimate and the check-up. The
//! helpers that send every model call through the Conductor live here too.

use super::*;
use crate::conductor::{
    self, unix_now, Call, Discovered, KeySource, Pool, Via, ROUTER_FILE, USAGE_FILE,
};
use crate::engine::providers;
use crate::engine::router::{self, duration_phrase, SystemClock};
use crate::engine::transport;
use crate::engine::types::{
    estimate_tokens, Location, ModelEntry, ModelState, Need, Origin, Preference, ProviderKind,
    QualityBook, RouteReport, Task, TokenUsage,
};
use std::collections::HashMap;

/// The runtimes a refresh looks for on this PC.
pub(super) const SCANNED: [ProviderKind; 6] = [
    ProviderKind::Ollama,
    ProviderKind::LmStudio,
    ProviderKind::LlamaCpp,
    ProviderKind::Jan,
    ProviderKind::Gpt4All,
    ProviderKind::DockerModelRunner,
];
const DISCOVERED_INTERVAL_MS: u64 = 2000;
const MAX_CONTEXT_TEXT: usize = 1024 * 1024;

/// What the output guard decided about a reply that passed the shape checks.
pub(super) enum Checked<V> {
    /// The reply is usable.
    Done(V),
    /// The model correctly declined, for example because the notes do not cover the topic.
    /// The message is shown to the learner and is not a failed check.
    Declined(String),
}

/// The output guard of one kind of call: it reads a reply and either accepts it, declines on
/// the model's behalf, or fails the check.
pub(super) type Check<'a, V> =
    dyn Fn(&Completion, &Guard<'_>) -> Result<Checked<V>, String> + Sync + 'a;

/// Looks for a saved key in text. Built from the fields a model call may not touch.
pub(super) struct Guard<'a> {
    pub keys: &'a Keys,
    pub connections: &'a connections::Connections,
}

impl Guard<'_> {
    pub(super) fn contains_secret(&self, text: &str) -> bool {
        self.keys.contains_secret(text) || self.connections.contains_secret(text)
    }

    /// True when a reply holds a saved key in its text or in the JSON read from it.
    pub(super) fn leaks(&self, completion: &Completion) -> bool {
        self.contains_secret(&completion.text)
            || completion
                .parsed
                .as_ref()
                .is_some_and(|output| self.contains_secret(&output.to_string()))
    }
}

const LEAK_MESSAGE: &str = "The provider response contained a local credential and was suppressed.";

impl Guard<'_> {
    pub(super) fn leak_error(&self, completion: &Completion) -> Result<(), String> {
        if self.leaks(completion) {
            Err(LEAK_MESSAGE.into())
        } else {
            Ok(())
        }
    }
}

/// A key lookup that is asked at call time. It reads the keys where they already live and
/// never copies them into the pool.
pub(super) fn key_lookup<'a>(
    keys: &'a Keys,
    connections: &'a connections::Connections,
    sources: &'a HashMap<String, KeySource>,
) -> impl Fn(&ModelEntry) -> Option<String> + Sync + 'a {
    move |model: &ModelEntry| {
        let key = match sources.get(&model.id)? {
            KeySource::None => return None,
            KeySource::Env(ProviderKind::Groq) => keys.groq.as_str(),
            KeySource::Env(ProviderKind::Nvidia) => keys.nvidia.as_str(),
            KeySource::Env(_) => return None,
            KeySource::Connection(id) => connections.credentials(id)?.1,
        };
        (!key.is_empty()).then(|| key.to_owned())
    }
}

/// A short name a learner can read: "groq-120b" becomes "Groq 120B".
fn friendly_name(id: &str, kind: ProviderKind) -> String {
    let rest = id
        .strip_prefix(kind.id())
        .map_or(id, |rest| rest.trim_start_matches('-'));
    let mut words = vec![kind.label().to_owned()];
    for word in rest.split('-').filter(|word| !word.is_empty()) {
        let size = word.len() > 1
            && word.ends_with(['b', 'B'])
            && word[..word.len() - 1]
                .chars()
                .all(|ch| ch.is_ascii_digit() || ch == '.');
        if size {
            words.push(word.to_ascii_uppercase());
        } else {
            let mut letters = word.chars();
            if let Some(first) = letters.next() {
                words.push(first.to_uppercase().chain(letters).collect());
            }
        }
    }
    words.join(" ")
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// One RouteReport that covers several calls in a row, such as the batches of one quiz.
pub(super) fn merge_reports(mut reports: Vec<RouteReport>) -> Option<RouteReport> {
    let mut merged = reports.pop()?;
    let mut attempts = Vec::new();
    let mut input = merged.usage.input;
    let mut output = merged.usage.output;
    for earlier in reports {
        attempts.extend(earlier.attempts);
        input = add_known(input, earlier.usage.input);
        output = add_known(output, earlier.usage.output);
    }
    attempts.append(&mut merged.attempts);
    merged.attempts = attempts;
    merged.usage = TokenUsage { input, output };
    Some(merged)
}

fn add_known(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
    }
}

impl App {
    fn runtime_offline(&self, kind: ProviderKind) -> bool {
        SCANNED.contains(&kind)
            && self
                .router
                .seen_runtimes
                .as_ref()
                .is_some_and(|seen| !seen.contains(kind.id()))
    }

    fn push_model(&self, pool: &mut Pool, mut entry: ModelEntry, source: KeySource) {
        if pool.models.iter().any(|known| known.id == entry.id) {
            return;
        }
        entry.enabled = self.router.is_enabled(&entry.id)
            && !(entry.origin == Origin::Discovered
                && self.router.cannot_chat.contains_key(&entry.id));
        if entry.context_window.is_none() {
            entry.context_window = self.router.context_windows.get(&entry.id).copied();
        }
        let loopback = core::validate_endpoint(&entry.endpoint).unwrap_or(false);
        let state = if !entry.enabled {
            ModelState::Disabled
        } else if !entry.has_key && !loopback {
            ModelState::NeedsKey
        } else if self.runtime_offline(entry.kind) {
            ModelState::Offline
        } else {
            ModelState::Ready
        };
        pool.states.insert(entry.id.clone(), state);
        pool.keys.insert(entry.id.clone(), source);
        pool.models.push(entry);
    }

    fn bundled_entry(
        &self,
        profile: &Value,
        id: &str,
        provider: &str,
        model: &str,
    ) -> Option<(ModelEntry, KeySource)> {
        let kind = ProviderKind::from_id(provider)?;
        let key = match kind {
            ProviderKind::Groq => &self.keys.groq,
            ProviderKind::Nvidia => &self.keys.nvidia,
            _ => return None,
        };
        let info = providers::provider_info(kind)?;
        Some((
            ModelEntry {
                id: id.to_owned(),
                name: friendly_name(id, kind),
                kind,
                provider_label: kind.label().to_owned(),
                model: model.to_owned(),
                endpoint: info.chat_endpoint.to_owned(),
                origin: Origin::Bundled,
                location: Location::Cloud,
                enabled: true,
                has_key: !key.is_empty(),
                context_window: None,
                min_interval_ms: profile["min_interval_ms"].as_u64().unwrap_or(0),
            },
            KeySource::Env(kind),
        ))
    }

    fn saved_entry(
        &self,
        profile: &Value,
        id: &str,
        model: &str,
    ) -> Option<(ModelEntry, KeySource)> {
        let endpoint = profile["endpoint"].as_str()?;
        let kind = ProviderKind::from_endpoint(endpoint);
        let loopback = core::validate_endpoint(endpoint).unwrap_or(false);
        Some((
            ModelEntry {
                id: id.to_owned(),
                name: profile["name"].as_str().unwrap_or(id).to_owned(),
                kind,
                provider_label: profile["provider_label"]
                    .as_str()
                    .unwrap_or(kind.label())
                    .to_owned(),
                model: model.to_owned(),
                endpoint: endpoint.to_owned(),
                origin: Origin::Saved,
                location: if kind.on_this_pc() || loopback {
                    Location::ThisPc
                } else {
                    Location::Cloud
                },
                enabled: true,
                has_key: profile["key_configured"].as_bool().unwrap_or(false),
                context_window: None,
                min_interval_ms: 0,
            },
            KeySource::Connection(id.to_owned()),
        ))
    }

    fn found_entry(&self, found: &Discovered) -> Option<(ModelEntry, KeySource)> {
        let (has_key, source) = match &found.via {
            Via::ThisPc => (false, KeySource::None),
            Via::Env => {
                let info = providers::provider_info(found.kind)?;
                let key = match found.kind {
                    ProviderKind::Groq => &self.keys.groq,
                    ProviderKind::Nvidia => &self.keys.nvidia,
                    _ => return None,
                };
                if info.chat_endpoint != found.endpoint {
                    return None;
                }
                (!key.is_empty(), KeySource::Env(found.kind))
            }
            // A key is only ever sent to the exact endpoint it was saved with.
            Via::Connection(id) => {
                let (endpoint, key) = self.connections.credentials(id)?;
                if endpoint != found.endpoint {
                    return None;
                }
                (!key.is_empty(), KeySource::Connection(id.clone()))
            }
        };
        let this_pc = found.via == Via::ThisPc;
        Some((
            ModelEntry {
                id: found.id.clone(),
                name: found.name.clone(),
                kind: found.kind,
                provider_label: found.kind.label().to_owned(),
                model: found.model.clone(),
                endpoint: found.endpoint.clone(),
                origin: Origin::Discovered,
                location: if this_pc {
                    Location::ThisPc
                } else {
                    Location::Cloud
                },
                enabled: true,
                has_key,
                context_window: found.context_window,
                min_interval_ms: if this_pc { 0 } else { DISCOVERED_INTERVAL_MS },
            },
            source,
        ))
    }

    /// Every model a request may use: the bundled profiles, the saved connections and the
    /// models a refresh found, each with its state. Keys are not part of it.
    pub(super) fn model_pool(&self) -> Pool {
        let mut pool = Pool::default();
        for profile in self.profiles.as_array().into_iter().flatten() {
            let (Some(id), Some(provider), Some(model)) = (
                profile["id"].as_str(),
                profile["provider"].as_str(),
                profile["model"].as_str(),
            ) else {
                continue;
            };
            let built = if provider == "openai-compatible" {
                self.saved_entry(profile, id, model)
            } else {
                self.bundled_entry(profile, id, provider, model)
            };
            if let Some((entry, source)) = built {
                self.push_model(&mut pool, entry, source);
            }
        }
        for found in &self.router.discovered {
            if let Some((entry, source)) = self.found_entry(found) {
                self.push_model(&mut pool, entry, source);
            }
        }
        pool
    }

    /// Temperature, output allowance and timeout for a model call.
    pub(super) fn call_numbers(&self) -> (f64, u64, u64) {
        (
            self.settings["temperature"].as_f64().unwrap_or(0.2),
            self.settings["max_tokens"].as_u64().unwrap_or(2048),
            self.settings["timeout_seconds"].as_u64().unwrap_or(90),
        )
    }

    /// How many times a model that timed out or hit a server error is asked again, from the
    /// learner's setting. At most three.
    pub(super) fn call_retries(&self) -> u32 {
        self.settings["retries"].as_u64().unwrap_or(0).min(3) as u32
    }

    /// The messages of a source-grounded request: the system prompt and the notes with the
    /// question. The size limit and the prompt text come from the core, unchanged.
    pub(super) fn grounded_messages(
        &self,
        input: &str,
        notes: &Value,
    ) -> Result<Value, (u16, String)> {
        let (temperature, max_tokens, timeout_seconds) = self.call_numbers();
        let settings = Settings {
            provider: "openai-compatible".into(),
            model: "conductor".into(),
            approach: self.approach.clone(),
            temperature,
            max_tokens,
            timeout_seconds,
            retries: 0,
        };
        core::validate_generation(&settings).map_err(|error| (502, error))?;
        let payload = core::build_payload(input, notes, &settings).map_err(|error| (502, error))?;
        Ok(payload["messages"].clone())
    }

    /// The model a request asks for first: the `profile` it names, else the learner's
    /// choice for the task. `None` leaves the choice to the Conductor.
    pub(super) fn pin_for(
        &self,
        body: &Value,
        task: Task,
        pool: &Pool,
    ) -> Result<Option<String>, (u16, String)> {
        let known = |id: &str| pool.models.iter().any(|model| model.id == id);
        if let Some(profile) = body.get("profile").and_then(Value::as_str) {
            if !known(profile) {
                return Err((400, "Choose one of the available model profiles.".into()));
            }
            return Ok(Some(profile.to_owned()));
        }
        Ok(self
            .router
            .pins
            .get(task.as_str())
            .filter(|id| known(id))
            .cloned())
    }

    /// Send one call through the Conductor and record it. A call that nothing could
    /// answer is HTTP 503 with the Conductor's sentence.
    pub(super) fn route<V>(
        &mut self,
        task: Task,
        messages: &Value,
        strict_json: bool,
        pin: Option<&str>,
        check: &Check<'_, V>,
    ) -> Result<(Checked<V>, RouteReport), (u16, String)> {
        let pool = self.model_pool().connected();
        let (temperature, max_tokens, timeout_seconds) = self.call_numbers();
        let call = Call {
            task,
            messages,
            strict_json,
            pin,
            temperature,
            max_tokens,
            timeout_seconds,
            retries: self.call_retries(),
        };
        let guard = Guard {
            keys: &self.keys,
            connections: &self.connections,
        };
        let guarded = |completion: &Completion| check(completion, &guard);
        let key_of = key_lookup(&self.keys, &self.connections, &pool.keys);
        let (value, report) = conductor::conduct(
            &mut self.router,
            &mut self.usage,
            &pool,
            &call,
            &SystemClock,
            &transport::send,
            &key_of,
            &guarded,
        );
        let saved = self.save_engine();
        match (value, report) {
            (Ok(checked), Some(report)) => {
                saved.map_err(|error| (500, error))?;
                Ok((checked, report))
            }
            (Err(sentence), _) => Err((503, sentence)),
            (Ok(_), None) => Err((500, "The model route could not be recorded.".into())),
        }
    }

    /// Write `usage.json` and `router.json`.
    pub(super) fn save_engine(&self) -> Result<(), String> {
        atomic_write(&self.directory, USAGE_FILE, self.usage.to_json().as_bytes())?;
        atomic_write(
            &self.directory,
            ROUTER_FILE,
            self.router.to_json().as_bytes(),
        )
    }

    /// The word the older pages know a model's service by.
    pub(super) fn provider_word(&self, model_id: &str) -> String {
        self.profiles
            .as_array()
            .into_iter()
            .flatten()
            .find(|profile| profile["id"] == model_id)
            .and_then(|profile| profile["provider"].as_str())
            .unwrap_or("openai-compatible")
            .to_owned()
    }

    /// Forget what the book holds about a model that was removed.
    pub(super) fn forget_model(&mut self, model_id: &str) -> Result<(), (u16, String)> {
        self.router.enabled.remove(model_id);
        self.router.cannot_chat.remove(model_id);
        self.router.pins.retain(|_, id| id != model_id);
        self.router.context_windows.remove(model_id);
        self.router.discovered.retain(|found| {
            found.id != model_id && found.via != Via::Connection(model_id.to_owned())
        });
        self.save_engine().map_err(|error| (500, error))
    }

    pub(super) fn model_json(&self, entry: &ModelEntry, pool: &Pool, now: u64) -> Value {
        let base = pool
            .states
            .get(&entry.id)
            .copied()
            .unwrap_or(ModelState::Ready);
        let resting = self
            .router
            .cooldowns
            .active(&entry.id, now)
            .map(|rest| rest.until);
        let blocked = self
            .usage
            .meters(&entry.id, now)
            .available_at
            .filter(|until| *until > now);
        let cooling = resting.or(blocked);
        let name = &entry.name;
        let (state, reason, until) = match base {
            ModelState::Disabled => (
                "disabled",
                Some(
                    self.router
                        .cannot_chat
                        .get(&entry.id)
                        .cloned()
                        .unwrap_or_else(|| format!("{name} is switched off.")),
                ),
                None,
            ),
            ModelState::NeedsKey => (
                "needs-key",
                Some(format!("{name} needs a key. Add one in Models.")),
                None,
            ),
            ModelState::Offline => (
                "offline",
                Some(format!("{name} cannot be reached right now.")),
                None,
            ),
            _ => match cooling {
                Some(until) => (
                    "cooling",
                    Some(format!(
                        "{name} is taking a break and can be used again in {}.",
                        duration_phrase(until.saturating_sub(now))
                    )),
                    Some(until),
                ),
                None => ("ready", None, None),
            },
        };
        let quality = self.router.quality.quality(entry, Task::Answer);
        json!({
            "id": entry.id,
            "name": entry.name,
            "provider": entry.kind.id(),
            "provider_label": entry.provider_label,
            "model": entry.model,
            "origin": entry.origin.as_str(),
            "location": entry.location.as_str(),
            "enabled": entry.enabled,
            "state": state,
            "state_reason": reason,
            "cooldown_until": until,
            "context_window": entry.context_window,
            "quality": {
                "score": round3(quality.score),
                "basis": quality.basis.as_str(),
                "samples": quality.samples,
            },
        })
    }

    /// The body of GET /api/models.
    pub(super) fn models_body(&self) -> Value {
        let now = unix_now();
        let pool = self.model_pool();
        json!({
            "models": pool.models.iter().map(|entry| self.model_json(entry, &pool, now)).collect::<Vec<_>>(),
            "preference": self.router.preference.as_str(),
            "last_refresh": self.router.last_refresh,
            "providers": providers::offered_providers()
                .iter()
                .map(providers::ProviderInfo::catalog_json)
                .collect::<Vec<_>>(),
        })
    }

    /// The body of GET /api/usage.
    pub(super) fn usage_body(&self) -> Value {
        let pool = self.model_pool();
        self.usage.usage_json(&pool.models, unix_now())
    }

    /// POST /api/models/preferences.
    pub(super) fn save_model_preferences(&mut self, body: &Value) -> Result<Value, (u16, String)> {
        let pool = self.model_pool();
        let known = |id: &str| pool.models.iter().any(|model| model.id == id);
        let mut next = self.router.clone();
        if let Some(value) = body.get("preference") {
            next.preference = value.as_str().and_then(Preference::parse).ok_or((
                400,
                "Choose quality, balanced, fastest or save for the model preference.".into(),
            ))?;
        }
        if let Some(value) = body.get("enabled") {
            let switches = value.as_object().ok_or((
                400,
                "Send model switches as an object of true or false.".into(),
            ))?;
            for (id, flag) in switches {
                let flag = flag
                    .as_bool()
                    .filter(|_| known(id))
                    .ok_or((400, "Switch only models from your list on or off.".into()))?;
                next.enabled.insert(id.clone(), flag);
            }
        }
        if let Some(value) = body.get("pins") {
            let pins = value
                .as_object()
                .ok_or((400, "Send chosen models as an object of tasks.".into()))?;
            for (task, id) in pins {
                let task = Task::parse(task).ok_or((
                    400,
                    "Choose a model for answer, quiz, grade, material, tutor or voice tasks."
                        .into(),
                ))?;
                match id {
                    Value::Null => {
                        next.pins.remove(task.as_str());
                    }
                    Value::String(id) if known(id) => {
                        next.pins.insert(task.as_str().to_owned(), id.clone());
                    }
                    _ => return Err((400, "Choose a model from your list for this task.".into())),
                }
            }
        }
        atomic_write(&self.directory, ROUTER_FILE, next.to_json().as_bytes())
            .map_err(|error| (500, error))?;
        self.router = next;
        Ok(self.models_body())
    }

    /// POST /api/context: how much of a model's window a request would fill.
    pub(super) fn context_estimate(&self, body: &Value) -> Result<Value, (u16, String)> {
        let task = body["task"].as_str().and_then(Task::parse).ok_or((
            400,
            "Choose a task: answer, quiz, grade, material, tutor or voice.".into(),
        ))?;
        let text = match body.get("text") {
            None | Some(Value::Null) => "",
            Some(value) => value
                .as_str()
                .filter(|text| text.len() <= MAX_CONTEXT_TEXT)
                .ok_or((400, "Send text of at most 1 MiB to estimate.".into()))?,
        };
        let grounded = matches!(
            task,
            Task::Answer | Task::QuizGenerate | Task::QuizGrade | Task::Material | Task::CheckUp
        );
        let mut bytes = text.len();
        if grounded || body.get("source_ids").is_some() {
            bytes += self.selected_sources(body)?.to_string().len();
        }
        if grounded {
            bytes +=
                core::prompt_fingerprint_material(&self.approach).map_or(0, |prompt| prompt.len());
        }
        let input = estimate_tokens(bytes);
        let (_, output, _) = self.call_numbers();
        let pool = self.model_pool();
        let entry = match body.get("model_id") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_str()
                    .and_then(|id| pool.models.iter().find(|model| model.id == id))
                    .ok_or((
                        400,
                        "That model was not found. Refresh the list in Models.".into(),
                    ))?,
            ),
        };
        let planned;
        let entry = match entry {
            Some(entry) => Some(entry),
            None => {
                let need = Need {
                    task,
                    input_tokens: input,
                    output_tokens: output,
                    strict_json: grounded,
                    pinned: None,
                };
                let plan = router::plan(&router::PlanInput {
                    models: &pool.models,
                    states: &pool.states,
                    need: &need,
                    headroom: &self.usage,
                    quality: &self.router.quality,
                    cooldowns: &self.router.cooldowns,
                    preference: self.router.preference,
                    now: unix_now(),
                });
                planned = plan
                    .candidates
                    .first()
                    .map(|candidate| candidate.model.clone());
                planned.as_ref()
            }
        };
        let window = entry.and_then(|model| model.context_window);
        let wanted = input.saturating_add(output);
        let percent = window.map(|window| wanted.saturating_mul(100).div_ceil(window.max(1)));
        let fits =
            window.is_none_or(|window| wanted.saturating_mul(11) <= window.saturating_mul(10));
        Ok(json!({
            "estimated_tokens": input,
            "window": window,
            "percent": percent,
            "fits": fits,
            "model_id": entry.map(|model| model.id.clone()),
        }))
    }
}

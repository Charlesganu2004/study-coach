//! "Refresh free models" and the short quality check-up: the two routes that talk to
//! model services for the Models page rather than for a study request.

use super::models::{key_lookup, Guard, SCANNED};
use super::*;
use crate::conductor::{
    self, unix_now, Call, Discovered, KeySource, Via, MAX_DISCOVERED, MAX_DISCOVERED_PER_PROVIDER,
};
use crate::engine::discovery::{self, Fetch};
use crate::engine::providers::{self, ListedModel};
use crate::engine::quality::estimate_score;
use crate::engine::router::SystemClock;
use crate::engine::transport::{self, Request};
use crate::engine::types::{Failure, LimitSnapshot, ModelEntry, Origin, ProviderKind, Task};
use crate::eval;
use std::collections::BTreeSet;

/// The five questions of the check-up, from the repository's own evaluation data. Each
/// has one citable source, the status "answer" and the concepts a right answer names.
const CHECKUP_QUESTIONS: [&str; 5] = ["E01", "E04", "E06", "E08", "E10"];
/// Providers whose model lists a refresh may add from: their free tiers are documented.
/// OpenAI and other endpoints that bill by default are never added automatically.
const AUTO_ADD: [ProviderKind; 4] = [
    ProviderKind::Groq,
    ProviderKind::Nvidia,
    ProviderKind::OpenRouter,
    ProviderKind::Gemini,
];
const DISCOVERED_PROVIDER_LABEL_LIMIT: usize = 160;
const KEY_STATUS_SECONDS: u64 = 20;

/// A service whose model list a refresh reads with a key the learner already saved.
struct Lister {
    kind: ProviderKind,
    endpoint: String,
    key: String,
    via: Via,
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The id a found model gets, stable across refreshes.
fn found_id(kind: ProviderKind, model: &str) -> Option<String> {
    let id = format!("found-{}-{model}", kind.id());
    (id.chars().count() <= 110 && !id.chars().any(char::is_control)).then_some(id)
}

fn free_on_openrouter(kind: ProviderKind, model: &str) -> bool {
    kind == ProviderKind::OpenRouter && (model.ends_with(":free") || model == "openrouter/free")
}

/// Words in a model id that mark one a chat cannot use: images, speech, search tools and
/// the oldest completion models. Only a provider that lists everything it sells needs this.
const NOT_FOR_CHAT: [&str; 8] = [
    "image", "audio", "realtime", "dall-e", "davinci", "babbage", "search", "instruct",
];

/// The model a new connection starts with: the highest quality estimate among the listed
/// models the app is allowed to add for that provider.
pub(super) fn best_free_model(kind: ProviderKind, models: &[ListedModel]) -> Option<String> {
    models
        .iter()
        .filter(|model| {
            providers::free_to_add(kind, &model.id)
                && !NOT_FOR_CHAT.iter().any(|part| model.id.contains(part))
        })
        .max_by(|a, b| {
            estimate_score(&a.id)
                .total_cmp(&estimate_score(&b.id))
                .then_with(|| b.id.cmp(&a.id))
        })
        .map(|model| model.id.clone())
}

/// What one probe of a key found.
enum Check {
    Accepted,
    /// The answer for the learner: `ok` false, why, and one sentence.
    Refused(Value),
}

fn refusal(reason: &str, message: String) -> Value {
    json!({"ok": false, "reason": reason, "message": message})
}

/// One sentence per kind of refusal. A refused key is about the key, network trouble is
/// about the connection, and a missing model is never blamed on the key.
fn refusal_for(failure: &Failure, kind: ProviderKind) -> Value {
    let label = kind.label();
    match failure {
        Failure::Unauthorized => refusal(
            "key",
            "This key was not accepted. Copy it again from the key page and paste it here."
                .into(),
        ),
        Failure::Transport(_) | Failure::Timeout => refusal(
            "network",
            format!("Study Coach could not reach {label}. Check your internet connection and try again."),
        ),
        Failure::ModelUnavailable => refusal(
            "model",
            "That model was not found. Clear the box so Study Coach chooses one, or copy another name from your provider.".into(),
        ),
        other => refusal("other", other.sentence(label)),
    }
}

/// One request to a service. A busy service still accepted the key.
fn chat_check(fetch: &Fetch<'_>, request: &Request<'_>, kind: ProviderKind, now: u64) -> Check {
    let failure = match fetch(request) {
        Err(failure) => Some(failure),
        Ok(reply) => providers::classify_failure(kind, &reply.meta, &reply.body, now),
    };
    match failure {
        None | Some(Failure::RateLimited { .. }) | Some(Failure::QuotaExhausted { .. }) => {
            Check::Accepted
        }
        Some(failure) => Check::Refused(refusal_for(&failure, kind)),
    }
}

/// Checks a key through the provider's model list and picks the model to start with.
/// OpenRouter and NVIDIA list their models without a key, so a list alone proves nothing
/// there: OpenRouter's key status needs the key and costs nothing, and NVIDIA gets one
/// tiny chat request with the model that was chosen.
fn check_key_with_list(
    fetch: &Fetch<'_>,
    kind: ProviderKind,
    endpoint: &str,
    key: &str,
    chosen: Option<&str>,
    now: u64,
) -> Value {
    let models = match discovery::list_models(fetch, endpoint, Some(key), now) {
        Ok(models) => models,
        Err(failure) => return refusal_for(&failure, kind),
    };
    if let Some(status_url) = providers::key_status_url(kind) {
        let request = Request::get(status_url)
            .with_key(Some(key))
            .with_timeout(KEY_STATUS_SECONDS);
        if let Check::Refused(answer) = chat_check(fetch, &request, kind, now) {
            return answer;
        }
    }
    let model = match chosen {
        Some(name) if models.iter().any(|model| model.id == name) => name.to_owned(),
        Some(_) => return refusal_for(&Failure::ModelUnavailable, kind),
        None => match best_free_model(kind, &models) {
            Some(best) => best,
            None => {
                return refusal(
                    "model",
                    format!(
                        "Your key works, but {} lists no free model Study Coach can add yet. Try again later, or open Choose a different model.",
                        kind.label()
                    ),
                )
            }
        },
    };
    if kind == ProviderKind::Nvidia {
        let messages = json!([{"role": "user", "content": "Reply with the single word: ready."}]);
        let payload = providers::chat_payload(kind, &model, &messages, 0.0, 16);
        let request = Request::post(endpoint, &payload)
            .with_key(Some(key))
            .with_timeout(KEY_STATUS_SECONDS);
        if let Check::Refused(answer) = chat_check(fetch, &request, kind, now) {
            return answer;
        }
    }
    json!({"ok": true, "model": model, "models": models.len()})
}

impl App {
    /// POST /api/models/refresh: everything that costs no allowance. Clears finished
    /// rests, looks for runtimes on this PC, lists models under keys the learner saved,
    /// reads key status where a provider has it, and says what changed in sentences.
    pub(super) fn refresh_models(&mut self, fetch: &Fetch<'_>) -> Result<Value, (u16, String)> {
        let now = unix_now();
        let mut changes: Vec<String> = Vec::new();
        let before = self.model_pool();
        for id in self.router.cooldowns.expire(now) {
            if let Some(model) = before.models.iter().find(|model| model.id == id) {
                changes.push(format!("{} is ready again.", model.name));
            }
        }
        let fixed: Vec<&ModelEntry> = before
            .models
            .iter()
            .filter(|model| model.origin != Origin::Discovered)
            .collect();
        let previous = self.router.discovered.clone();
        let mut next: Vec<Discovered> = Vec::new();

        let found = discovery::scan_local(fetch);
        let speech_before = self.dictation.speech.clone();
        self.dictation.speech = discovery::scan_speech(fetch);
        match (&speech_before, &self.dictation.speech) {
            (None, Some(speech)) => changes.push(format!(
                "{} is running on this PC, so dictation now stays on this computer.",
                speech.name
            )),
            (Some(old), None) => changes.push(format!(
                "{} did not answer on this PC. Start it, then refresh again; dictation uses your other service meanwhile.",
                old.name
            )),
            _ => {}
        }
        let seen: BTreeSet<&'static str> = found.iter().map(|runtime| runtime.kind.id()).collect();
        // A runtime that did not answer keeps its models in the list, marked offline.
        next.extend(
            previous
                .iter()
                .filter(|old| old.via == Via::ThisPc && !seen.contains(old.kind.id()))
                .cloned(),
        );
        for kind in SCANNED {
            let known = previous
                .iter()
                .any(|old| old.via == Via::ThisPc && old.kind == kind)
                || fixed
                    .iter()
                    .any(|model| model.origin == Origin::Saved && model.kind == kind);
            if known && !seen.contains(kind.id()) {
                changes.push(format!(
                    "{} did not answer on this PC. Start it, then refresh again; its models stay in your list as offline.",
                    kind.label()
                ));
            }
        }
        for runtime in &found {
            let label = runtime.kind.label();
            if runtime.needs_key {
                changes.push(format!(
                    "{label} is running on this PC but asks for a key, so its models cannot be listed. Turn off its key requirement, then refresh again."
                ));
                continue;
            }
            if runtime.models.is_empty() {
                changes.push(format!(
                    "{label} is running on this PC but has no model yet. Download one in {label}, then refresh again."
                ));
                continue;
            }
            let mut listed = runtime.models.clone();
            listed.sort_by(|a, b| {
                estimate_score(&b.id)
                    .total_cmp(&estimate_score(&a.id))
                    .then_with(|| a.id.cmp(&b.id))
            });
            let mut kept = 0;
            let mut added = 0;
            for model in &listed {
                if kept >= MAX_DISCOVERED_PER_PROVIDER || next.len() >= MAX_DISCOVERED {
                    break;
                }
                let duplicate = fixed
                    .iter()
                    .any(|entry| entry.kind == runtime.kind && entry.model == model.id);
                let Some(id) = found_id(runtime.kind, &model.id).filter(|_| !duplicate) else {
                    continue;
                };
                if !previous.iter().any(|old| old.id == id) {
                    added += 1;
                }
                next.push(Discovered {
                    id,
                    name: format!("{label} {}", model.id)
                        .chars()
                        .take(DISCOVERED_PROVIDER_LABEL_LIMIT)
                        .collect(),
                    kind: runtime.kind,
                    model: model.id.clone(),
                    endpoint: runtime.chat_endpoint.clone(),
                    via: Via::ThisPc,
                    context_window: model.context_window,
                });
                kept += 1;
            }
            let gone = previous
                .iter()
                .filter(|old| {
                    old.via == Via::ThisPc
                        && old.kind == runtime.kind
                        && !next.iter().any(|now| now.id == old.id)
                })
                .count();
            if added > 0 {
                changes.push(format!(
                    "Found {label} on this PC. Added {}.",
                    plural(added, "model", "models")
                ));
            } else {
                changes.push(format!(
                    "{label} is running on this PC with {}.",
                    plural(kept, "model", "models")
                ));
            }
            if gone > 0 {
                changes.push(format!(
                    "{} no longer in {label} left your list.",
                    plural(gone, "model", "models")
                ));
            }
        }

        let listers = self.listers(&before.models);
        let mut windows: Vec<(String, u64)> = Vec::new();
        for lister in &listers {
            let label = lister.kind.label();
            match discovery::list_models(fetch, &lister.endpoint, Some(&lister.key), now) {
                Err(failure) => {
                    changes.push(failure.sentence(label));
                    // The old list stays: a failed refresh must not empty it. What an
                    // earlier lister of this refresh already added is not added twice, and
                    // the caps hold.
                    for old in previous
                        .iter()
                        .filter(|old| old.kind == lister.kind && old.via == lister.via)
                    {
                        let for_kind = next
                            .iter()
                            .filter(|found| found.kind == lister.kind)
                            .count();
                        let known = next.iter().any(|found| found.id == old.id);
                        if !known
                            && for_kind < MAX_DISCOVERED_PER_PROVIDER
                            && next.len() < MAX_DISCOVERED
                        {
                            next.push(old.clone());
                        }
                    }
                }
                Ok(models) => {
                    for entry in &fixed {
                        let listing = models
                            .iter()
                            .find(|model| entry.kind == lister.kind && model.id == entry.model);
                        if let Some(window) = listing.and_then(|model| model.context_window) {
                            windows.push((entry.id.clone(), window));
                        }
                    }
                    let mut candidates: Vec<_> = models
                        .iter()
                        .filter(|model| providers::free_to_add(lister.kind, &model.id))
                        .collect();
                    candidates.sort_by(|a, b| {
                        estimate_score(&b.id)
                            .total_cmp(&estimate_score(&a.id))
                            .then_with(|| a.id.cmp(&b.id))
                    });
                    let mut added = 0;
                    let mut kept = 0;
                    for model in candidates {
                        let for_kind = next
                            .iter()
                            .filter(|found| found.kind == lister.kind)
                            .count();
                        if for_kind >= MAX_DISCOVERED_PER_PROVIDER || next.len() >= MAX_DISCOVERED {
                            break;
                        }
                        let duplicate = fixed
                            .iter()
                            .any(|entry| entry.kind == lister.kind && entry.model == model.id)
                            || next
                                .iter()
                                .any(|found| found.kind == lister.kind && found.model == model.id);
                        let Some(id) = found_id(lister.kind, &model.id).filter(|_| !duplicate)
                        else {
                            continue;
                        };
                        if !previous.iter().any(|old| old.id == id) {
                            added += 1;
                        }
                        next.push(Discovered {
                            id,
                            name: format!("{label} {}", model.id)
                                .chars()
                                .take(DISCOVERED_PROVIDER_LABEL_LIMIT)
                                .collect(),
                            kind: lister.kind,
                            model: model.id.clone(),
                            endpoint: lister.endpoint.clone(),
                            via: lister.via.clone(),
                            context_window: model.context_window,
                        });
                        kept += 1;
                    }
                    let gone = previous
                        .iter()
                        .filter(|old| {
                            old.kind == lister.kind
                                && old.via == lister.via
                                && !next.iter().any(|found| found.id == old.id)
                        })
                        .count();
                    if added > 0 {
                        changes.push(format!(
                            "Added {} from {label}.",
                            plural(added, "free model", "free models")
                        ));
                        if lister.kind != ProviderKind::OpenRouter {
                            changes.push(format!(
                                "{label} lists these models as free only while billing is off for your key. If you turned billing on at {label}, using them can cost money."
                            ));
                        }
                    } else if kept == 0 && gone == 0 {
                        changes.push(format!(
                            "{label} has no new free models for this key right now."
                        ));
                    }
                    if gone > 0 {
                        changes.push(format!(
                            "{} no longer listed by {label} left your list.",
                            plural(gone, "model", "models")
                        ));
                    }
                }
            }
        }

        self.router.discovered = next;
        let listed = &self.router.discovered;
        self.router
            .cannot_chat
            .retain(|id, _| listed.iter().any(|found| &found.id == id));
        for (id, window) in windows {
            self.router.context_windows.insert(id, window);
        }
        self.router.seen_runtimes = Some(seen);
        self.router.last_refresh = Some(now);

        let pool = self.model_pool();
        for lister in &listers {
            self.read_key_status(fetch, lister, &pool, now, &mut changes);
        }
        for model in &pool.models {
            conductor::record_documented(&mut self.router, &mut self.usage, model, now);
        }
        self.save_engine().map_err(|error| (500, error))?;
        let mut body = self.models_body();
        body["changes"] = json!(changes);
        Ok(body)
    }

    /// The services a refresh may list: the provider keys in the credentials file and the
    /// saved connections that hold a key, limited to providers with a documented free tier.
    fn listers(&self, models: &[ModelEntry]) -> Vec<Lister> {
        let mut listers = Vec::new();
        for (kind, key) in [
            (ProviderKind::Groq, &self.keys.groq),
            (ProviderKind::Nvidia, &self.keys.nvidia),
        ] {
            if let (false, Some(info)) = (key.is_empty(), providers::provider_info(kind)) {
                listers.push(Lister {
                    kind,
                    endpoint: info.chat_endpoint.to_owned(),
                    key: key.clone(),
                    via: Via::Env,
                });
            }
        }
        for model in models.iter().filter(|model| model.origin == Origin::Saved) {
            let Some((endpoint, key)) = self.connections.credentials(&model.id) else {
                continue;
            };
            if !key.is_empty() && AUTO_ADD.contains(&model.kind) {
                listers.push(Lister {
                    kind: model.kind,
                    endpoint: endpoint.to_owned(),
                    key: key.to_owned(),
                    via: Via::Connection(model.id.clone()),
                });
            }
        }
        listers
    }

    /// OpenRouter says how many free requests a key has left today. Store that under the
    /// provider basis for the free models that use the key.
    fn read_key_status(
        &mut self,
        fetch: &Fetch<'_>,
        lister: &Lister,
        pool: &conductor::Pool,
        now: u64,
        changes: &mut Vec<String>,
    ) {
        let Some(url) = providers::key_status_url(lister.kind) else {
            return;
        };
        let request = Request::get(url)
            .with_key(Some(&lister.key))
            .with_timeout(KEY_STATUS_SECONDS);
        let Ok(reply) = fetch(&request) else {
            return;
        };
        if !(200..300).contains(&reply.meta.status) {
            return;
        }
        let Some(allowance) = reply
            .json()
            .and_then(|body| providers::parse_key_status(&body, now))
            .and_then(|status| status.free_requests)
        else {
            return;
        };
        let source = match &lister.via {
            Via::Connection(id) => KeySource::Connection(id.clone()),
            _ => return,
        };
        let snapshot = LimitSnapshot {
            requests: vec![allowance.clone()],
            tokens: Vec::new(),
            observed_at: now,
        };
        for model in &pool.models {
            if free_on_openrouter(model.kind, &model.model)
                && pool.keys.get(&model.id) == Some(&source)
            {
                self.usage.apply_snapshot(&model.id, &snapshot);
            }
        }
        if let Some(remaining) = allowance.remaining {
            changes.push(match allowance.limit {
                Some(limit) => format!(
                    "{} reports {remaining} of {limit} free requests left today.",
                    lister.kind.label()
                ),
                None => format!(
                    "{} reports {remaining} free requests left today.",
                    lister.kind.label()
                ),
            });
        }
    }

    /// POST /api/connections/test: checks a key that is not saved yet, so a wrong key is
    /// found before anything is kept. A provider with a model list is asked for that list,
    /// which needs no model name and spends no allowance, and the answer names the best
    /// model the app may add. A provider without a list gets one tiny chat request. Nothing
    /// is stored and the answer never holds the key.
    pub(super) fn test_connection(
        &mut self,
        body: &Value,
        fetch: &Fetch<'_>,
    ) -> Result<Value, (u16, String)> {
        let text = |name: &str| {
            body[name]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        let (Some(endpoint), Some(key)) = (text("endpoint"), text("api_key")) else {
            return Err((400, "Paste your key first.".into()));
        };
        let chosen = text("model");
        if self.contains_secret(endpoint) || chosen.is_some_and(|model| self.contains_secret(model))
        {
            return Err((
                400,
                "A configured credential cannot appear in connection details.".into(),
            ));
        }
        let kind = text("provider")
            .and_then(ProviderKind::from_id)
            .unwrap_or_else(|| ProviderKind::from_endpoint(endpoint));
        let info = providers::provider_info(kind);
        let now = unix_now();
        if info.is_some() && providers::models_url(endpoint).is_some() {
            return Ok(check_key_with_list(fetch, kind, endpoint, key, chosen, now));
        }
        let Some(model) = chosen.or_else(|| info.and_then(|info| info.starter_model)) else {
            return Err((400, "Paste your key and choose a model first.".into()));
        };
        let messages = json!([{"role": "user", "content": "Reply with the single word: ready."}]);
        let payload = providers::chat_payload(kind, model, &messages, 0.0, 16);
        let (_, _, timeout_seconds) = self.call_numbers();
        let request = Request::post(endpoint, &payload)
            .with_key(Some(key))
            .with_timeout(timeout_seconds.min(30));
        Ok(match chat_check(fetch, &request, kind, now) {
            Check::Accepted => json!({"ok": true, "model": model}),
            Check::Refused(answer) => answer,
        })
    }

    /// POST /api/models/checkup: ask one model the five fixed questions and keep how many
    /// of its answers the output guard accepted.
    pub(super) fn checkup_model(&mut self, body: &Value) -> Result<Value, (u16, String)> {
        let id = body["id"]
            .as_str()
            .ok_or((400, "Choose a model to check.".into()))?
            .to_owned();
        let full = self.model_pool();
        if !full.models.iter().any(|model| model.id == id) {
            return Err((
                400,
                "That model was not found. Refresh the list in Models.".into(),
            ));
        }
        let notes: Value = serde_json::from_str(include_str!("../../data/notes.json"))
            .map_err(|_| (500, "The bundled check-up notes are invalid.".to_owned()))?;
        let cases: Value =
            serde_json::from_str(include_str!("../../data/eval.json")).map_err(|_| {
                (
                    500,
                    "The bundled check-up questions are invalid.".to_owned(),
                )
            })?;
        let questions: Vec<(String, &Value)> = CHECKUP_QUESTIONS
            .iter()
            .filter_map(|wanted| {
                let case = cases
                    .as_array()?
                    .iter()
                    .find(|case| case["id"] == *wanted)?;
                Some((case["input"].as_str()?.to_owned(), case))
            })
            .collect();
        if questions.len() != CHECKUP_QUESTIONS.len() {
            return Err((500, "The bundled check-up questions are incomplete.".into()));
        }

        let (temperature, max_tokens, timeout_seconds) = self.call_numbers();
        let mut passed = 0u32;
        let mut requests = 0usize;
        for (question, case) in &questions {
            let messages = self.grounded_messages(question, &notes)?;
            let pool = self.model_pool().only(&id);
            let call = Call {
                task: Task::CheckUp,
                messages: &messages,
                strict_json: true,
                pin: Some(&id),
                temperature,
                max_tokens,
                timeout_seconds,
                retries: self.call_retries(),
            };
            let now = unix_now();
            self.router.cooldowns.expire(now);
            let prepared = conductor::prepare(&self.router, &self.usage, &pool, &call, now);
            let guard = Guard {
                keys: &self.keys,
                connections: &self.connections,
            };
            let notes_ref = &notes;
            let check = |completion: &Completion| -> Result<(), String> {
                guard.leak_error(completion)?;
                let output = checked_output(completion, notes_ref, guard.keys)?;
                if output["status"] != "answer" {
                    return Err("The model did not answer a question its notes cover.".into());
                }
                // A guarded reply is not yet a right one: the known answer decides.
                if eval::score(case, Some(&output), notes_ref)["pass"] == true {
                    Ok(())
                } else {
                    Err("The model's answer left out what its notes say.".into())
                }
            };
            let key_of = key_lookup(&self.keys, &self.connections, &pool.keys);
            let mut pacer = std::mem::take(&mut self.router.pacer);
            let executed = conductor::execute(
                &prepared,
                &self.router.cooldowns,
                &mut pacer,
                &SystemClock,
                &transport::send,
                &key_of,
                &call,
                &check,
            );
            self.router.pacer = pacer;
            executed.commit(&mut self.router, &mut self.usage, unix_now());
            requests += executed.result.attempts.len();
            let only_failed_checks = !executed.result.attempts.is_empty()
                && executed
                    .result
                    .attempts
                    .iter()
                    .all(|attempt| attempt.outcome == "failed-check");
            match executed.result.value {
                Ok(()) => passed += 1,
                Err(_) if only_failed_checks => {}
                Err(sentence) => {
                    self.router.last_unavailable = executed.result.unavailable;
                    let _ = self.save_engine();
                    return Err((503, sentence));
                }
            }
        }
        self.router
            .quality
            .record_checkup(&id, passed, CHECKUP_QUESTIONS.len() as u32);
        self.save_engine().map_err(|error| (500, error))?;
        let pool = self.model_pool();
        let entry = pool
            .models
            .iter()
            .find(|model| model.id == id)
            .ok_or((500, "The checked model is no longer listed.".to_owned()))?;
        let mut result = self.model_json(entry, &pool, unix_now());
        result["checkup"] =
            json!({"asked": CHECKUP_QUESTIONS.len(), "passed": passed, "requests": requests});
        Ok(result)
    }
}

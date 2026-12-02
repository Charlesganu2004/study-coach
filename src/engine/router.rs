//! The Conductor: need, pool, ranking, pacing, fallback and the route report for every request.
//!
//! Everything here is pure. The clock, the sleeping and the model call itself are passed
//! in, so each rule of the Conductor can be tested without a network or a real wait.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use super::types::{
    Allowance, Attempt, Failure, Headroom, Left, LimitSnapshot, Location, MeterState, ModelEntry,
    ModelState, Need, Preference, Quality, QualityBook, RouteReport, Task, TokenUsage, UsageEvent,
    Window,
};

/// Quality scores this close count as equal, so allowance and speed can decide.
const QUALITY_TOLERANCE: f64 = 0.05;
/// Under this score a model is only a last resort when the preference is to save allowance.
const GOOD_ENOUGH: f64 = 0.5;
/// The longest pacing wait that is simply taken, in milliseconds.
const MAX_WAIT_MS: u64 = 8_000;
/// The longest pause the Conductor will sit through before one call, in milliseconds: one
/// minute-window. A model that must wait longer is passed over for this request, so one
/// slow model cannot hold up everything else the app does.
const MAX_SLEEP_MS: u64 = 60_000;
/// The longest fixed gap a profile's minimum interval may ask for between two calls, in
/// milliseconds. It only applies when the provider has said nothing about its allowance.
pub const MAX_INTERVAL_MS: u64 = 3_000;
/// The pause before the first and each later retry of a model that failed in passing.
const RETRY_BACKOFF_MS: [u64; 3] = [1_000, 2_000, 4_000];
/// Rest after consecutive limit-type failures when the provider states no reset, in seconds.
const BACKOFF_SECONDS: [u64; 4] = [30, 120, 600, 1800];
/// The most cooldown entries a book holds or accepts from disk.
const MAX_COOLDOWN_ENTRIES: usize = 512;
/// How many models a sentence names before it stops listing them.
const SENTENCE_NAMES: usize = 3;

const ADVICE_MORE: &str = "Add another free connection in Models, or start a model on this PC.";

/// Time and sleeping, injected so waits can be tested without waiting.
pub trait Clock {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
    /// Pause the current thread for this many milliseconds.
    fn sleep_ms(&self, ms: u64);
}

/// The real clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0)
    }

    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

// ---------------------------------------------------------------------------------------
// Cooldowns
// ---------------------------------------------------------------------------------------

/// A model's rest period and the failures that led to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Cooldown {
    /// Unix seconds when the model may be used again; 0 once the rest has ended.
    pub until: u64,
    /// One plain sentence saying why the model is resting.
    pub reason: String,
    /// Consecutive limit-type failures since the last success.
    pub failures: u32,
}

/// One change to the cooldown book, for the caller to apply with `Cooldowns::apply`.
#[derive(Clone, Debug, PartialEq)]
pub enum CooldownChange {
    Set {
        model_id: String,
        until: u64,
        reason: String,
        failures: u32,
    },
    Clear {
        model_id: String,
    },
}

/// Model id to blocked-until, with the reason and the failure count that grows the rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cooldowns {
    entries: BTreeMap<String, Cooldown>,
}

impl Cooldowns {
    pub fn new() -> Self {
        Self::default()
    }

    /// The entry for a model, resting or not.
    pub fn get(&self, model_id: &str) -> Option<&Cooldown> {
        self.entries.get(model_id)
    }

    /// The entry for a model only while its rest has not ended at `now` (Unix seconds).
    pub fn active(&self, model_id: &str, now: u64) -> Option<&Cooldown> {
        self.entries
            .get(model_id)
            .filter(|cooldown| cooldown.until > now)
    }

    /// The change a failure causes, without applying it. `None` when the failure says
    /// nothing about later requests. The rest ends at the provider's stated reset or
    /// retry-after when there is one, otherwise it grows 30 s, 2 min, 10 min, 30 min with
    /// each consecutive failure.
    pub fn change_for(
        &self,
        model_id: &str,
        model_name: &str,
        failure: &Failure,
        now: u64,
    ) -> Option<CooldownChange> {
        if !failure.cools_down() {
            return None;
        }
        let failures = self
            .entries
            .get(model_id)
            .map_or(0, |cooldown| cooldown.failures)
            .saturating_add(1);
        let stated = match failure {
            Failure::RateLimited {
                retry_after_seconds: Some(seconds),
            } => Some(now.saturating_add((*seconds).max(1))),
            Failure::QuotaExhausted {
                resets_at: Some(at),
            } if *at > now => Some(*at),
            _ => None,
        };
        let step = (failures as usize - 1).min(BACKOFF_SECONDS.len() - 1);
        let until = stated.unwrap_or_else(|| now.saturating_add(BACKOFF_SECONDS[step]));
        Some(CooldownChange::Set {
            model_id: model_id.to_string(),
            until,
            reason: failure.sentence(model_name),
            failures,
        })
    }

    /// Record a failure and return the change it caused, if any.
    pub fn record_failure(
        &mut self,
        model_id: &str,
        model_name: &str,
        failure: &Failure,
        now: u64,
    ) -> Option<CooldownChange> {
        let change = self.change_for(model_id, model_name, failure, now)?;
        self.apply(&change);
        Some(change)
    }

    /// A success clears the rest and the failure count. Returns true when there was an entry.
    pub fn record_success(&mut self, model_id: &str) -> bool {
        self.entries.remove(model_id).is_some()
    }

    /// Apply a change returned by `change_for`, `record_failure` or a run.
    pub fn apply(&mut self, change: &CooldownChange) {
        match change {
            CooldownChange::Set {
                model_id,
                until,
                reason,
                failures,
            } => {
                self.entries.insert(
                    model_id.clone(),
                    Cooldown {
                        until: *until,
                        reason: reason.clone(),
                        failures: *failures,
                    },
                );
            }
            CooldownChange::Clear { model_id } => {
                self.entries.remove(model_id);
            }
        }
    }

    /// End every rest that is over at `now`. The failure count stays, so the next failure
    /// still grows the rest until a success clears it. Returns the models that were freed.
    pub fn expire(&mut self, now: u64) -> Vec<String> {
        let mut freed = Vec::new();
        for (model_id, cooldown) in self.entries.iter_mut() {
            if cooldown.until != 0 && cooldown.until <= now {
                cooldown.until = 0;
                freed.push(model_id.clone());
            }
        }
        freed
    }

    /// `{ "<model id>": { "until": 0, "reason": "...", "failures": 0 } }`.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        for (model_id, cooldown) in &self.entries {
            object.insert(
                model_id.clone(),
                json!({
                    "until": cooldown.until,
                    "reason": cooldown.reason,
                    "failures": cooldown.failures,
                }),
            );
        }
        Value::Object(object)
    }

    /// Read what `to_json` wrote. A malformed value is refused with a sentence, never
    /// repaired silently.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or_else(|| {
            "The cooldown list is damaged: it should be an object keyed by model. Remove router.json from the data folder to start fresh.".to_string()
        })?;
        if object.len() > MAX_COOLDOWN_ENTRIES {
            return Err(format!(
                "The cooldown list is too long: it holds {} models and the limit is {MAX_COOLDOWN_ENTRIES}. Remove router.json from the data folder to start fresh.",
                object.len()
            ));
        }
        let mut entries = BTreeMap::new();
        for (model_id, entry) in object {
            let damaged = || {
                format!("The cooldown entry for \"{model_id}\" is damaged. Remove router.json from the data folder to start fresh.")
            };
            let fields = entry.as_object().ok_or_else(damaged)?;
            let until = fields
                .get("until")
                .and_then(Value::as_u64)
                .ok_or_else(damaged)?;
            let reason = fields
                .get("reason")
                .and_then(Value::as_str)
                .ok_or_else(damaged)?
                .to_string();
            let failures = fields
                .get("failures")
                .and_then(Value::as_u64)
                .and_then(|count| u32::try_from(count).ok())
                .ok_or_else(damaged)?;
            entries.insert(
                model_id.clone(),
                Cooldown {
                    until,
                    reason,
                    failures,
                },
            );
        }
        Ok(Self { entries })
    }
}

// ---------------------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------------------

/// Why a model is not in the pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipKind {
    Disabled,
    NeedsKey,
    Offline,
    Cooling,
    ContextTooSmall,
    AllowanceEmpty,
}

/// A model left out of the pool, with one plain sentence saying why.
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    pub model_id: String,
    pub name: String,
    pub kind: SkipKind,
    pub reason: String,
    /// Seconds until the model may return, when that is known.
    pub wait_seconds: Option<u64>,
}

/// One model in the pool, in the order it will be tried.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub model: ModelEntry,
    /// One plain sentence saying why this model sits where it does.
    pub reason: String,
    pub quality: Quality,
    /// Quality band, 0 for the best. Models in one band count as equal in quality.
    pub band: usize,
}

/// The ordered candidates and the models that were left out.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub candidates: Vec<Candidate>,
    pub skipped: Vec<Skipped>,
}

/// Everything `plan` reads. A model missing from `states` counts as ready.
pub struct PlanInput<'a> {
    pub models: &'a [ModelEntry],
    pub states: &'a HashMap<String, ModelState>,
    pub need: &'a Need,
    pub headroom: &'a dyn Headroom,
    pub quality: &'a dyn QualityBook,
    pub cooldowns: &'a Cooldowns,
    pub preference: Preference,
    pub now: u64,
}

struct Pooled<'a> {
    model: &'a ModelEntry,
    quality: Quality,
    fraction: f64,
    ms: Option<f64>,
    on_pc: bool,
}

/// Build the pool and rank it under the preference. A pinned model goes first when it is
/// usable. Models that cannot be used come back in `skipped` with their reasons.
pub fn plan(input: &PlanInput) -> Plan {
    let need = input.need;
    let mut skipped = Vec::new();
    let mut pool = Vec::new();
    for model in input.models {
        match screen(input, model) {
            Err(skip) => skipped.push(skip),
            Ok(left) => pool.push(Pooled {
                model,
                quality: input.quality.quality(model, need.task),
                fraction: left.fraction.unwrap_or(0.5).clamp(0.0, 1.0),
                ms: input.quality.typical_ms(&model.id, need.task),
                on_pc: model.location == Location::ThisPc,
            }),
        }
    }

    let scores: Vec<f64> = pool.iter().map(|row| row.quality.score).collect();
    let quality_bands = bands(&scores);
    let combined: Vec<f64> = pool
        .iter()
        .map(|row| 0.5 * row.quality.score + 0.5 * row.fraction)
        .collect();
    let combined_bands = bands(&combined);

    let mut order: Vec<usize> = (0..pool.len()).collect();
    order.sort_by(|&a, &b| {
        compare(
            input.preference,
            (&pool[a], quality_bands[a], combined_bands[a]),
            (&pool[b], quality_bands[b], combined_bands[b]),
        )
    });

    let mut candidates: Vec<Candidate> = order
        .iter()
        .enumerate()
        .map(|(position, &index)| {
            let row = &pool[index];
            Candidate {
                model: row.model.clone(),
                reason: reason_for(
                    input.preference,
                    position,
                    quality_bands[index] == quality_bands[order[0]],
                    row,
                ),
                quality: row.quality.clone(),
                band: quality_bands[index],
            }
        })
        .collect();

    if let Some(pinned) = need.pinned.as_deref() {
        if let Some(position) = candidates
            .iter()
            .position(|candidate| candidate.model.id == pinned)
        {
            let mut candidate = candidates.remove(position);
            candidate.reason = format!("You chose {} for this task.", candidate.model.name);
            candidates.insert(0, candidate);
        }
    }

    Plan {
        candidates,
        skipped,
    }
}

/// Decide whether a model enters the pool; the error says why not.
fn screen(input: &PlanInput, model: &ModelEntry) -> Result<Left, Skipped> {
    let state = input
        .states
        .get(&model.id)
        .copied()
        .unwrap_or(ModelState::Ready);
    let now = input.now;
    let skip = |kind: SkipKind, reason: String, wait_seconds: Option<u64>| Skipped {
        model_id: model.id.clone(),
        name: model.name.clone(),
        kind,
        reason,
        wait_seconds,
    };
    let name = &model.name;

    if !model.enabled || state == ModelState::Disabled {
        return Err(skip(
            SkipKind::Disabled,
            format!("{name} is switched off."),
            None,
        ));
    }
    if state == ModelState::NeedsKey {
        return Err(skip(
            SkipKind::NeedsKey,
            format!("{name} needs a key. Add one in Models."),
            None,
        ));
    }
    if state == ModelState::Offline {
        return Err(skip(
            SkipKind::Offline,
            format!("{name} cannot be reached right now."),
            None,
        ));
    }

    let left = input.headroom.left(&model.id, now);
    let future_block = left.blocked_until.filter(|until| *until > now);
    let resting_until = input
        .cooldowns
        .active(&model.id, now)
        .map(|cooldown| cooldown.until);
    if let Some(until) = resting_until {
        return Err(cooling(&skip, name, Some(until - now)));
    }
    if left.state == MeterState::Empty {
        let wait = future_block.map(|until| until - now);
        let reason = match wait {
            Some(seconds) => format!(
                "{name} has used its allowance. It resets in {}.",
                duration_phrase(seconds)
            ),
            None => format!("{name} has used its allowance."),
        };
        return Err(skip(SkipKind::AllowanceEmpty, reason, wait));
    }
    if let Some(until) = future_block {
        return Err(cooling(&skip, name, Some(until - now)));
    }
    if state == ModelState::Cooling {
        return Err(cooling(&skip, name, None));
    }

    if let Some(window) = model.context_window {
        let wanted = input
            .need
            .input_tokens
            .saturating_add(input.need.output_tokens);
        if wanted.saturating_mul(11) > window.saturating_mul(10) {
            return Err(skip(
                SkipKind::ContextTooSmall,
                format!(
                    "{name} cannot hold this much text at once. Choose fewer sources or shorter material."
                ),
                None,
            ));
        }
    }
    Ok(left)
}

fn cooling(
    skip: &dyn Fn(SkipKind, String, Option<u64>) -> Skipped,
    name: &str,
    wait: Option<u64>,
) -> Skipped {
    let reason = match wait {
        Some(seconds) => format!(
            "{name} is taking a break and can be used again in {}.",
            duration_phrase(seconds)
        ),
        None => format!("{name} is taking a break."),
    };
    skip(SkipKind::Cooling, reason, wait)
}

/// Group scores into bands: the best score opens band 0 and everything within the
/// tolerance of a band's leader joins it. Returns the band of each input, in input order.
fn bands(scores: &[f64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|&a, &b| scores[b].partial_cmp(&scores[a]).unwrap_or(Ordering::Equal));
    let mut result = vec![0; scores.len()];
    let mut band = 0;
    let mut leader = f64::NAN;
    for (place, &index) in order.iter().enumerate() {
        if place > 0 && leader - scores[index] > QUALITY_TOLERANCE + 1e-9 {
            band += 1;
            leader = scores[index];
        } else if place == 0 {
            leader = scores[index];
        }
        result[index] = band;
    }
    result
}

type Ranked<'a, 'b> = (&'b Pooled<'a>, usize, usize);

fn compare(preference: Preference, a: Ranked, b: Ranked) -> Ordering {
    let (row_a, quality_a, combined_a) = a;
    let (row_b, quality_b, combined_b) = b;
    let by_quality = || {
        quality_a
            .cmp(&quality_b)
            .then_with(|| by_fraction(row_a, row_b))
            .then_with(|| by_latency(row_a, row_b))
            .then_with(|| by_place(row_a, row_b))
    };
    match preference {
        Preference::Quality => by_quality(),
        Preference::Balanced => combined_a
            .cmp(&combined_b)
            .then_with(|| by_latency(row_a, row_b))
            .then_with(|| by_place(row_a, row_b))
            .then_with(|| by_score(row_a, row_b)),
        Preference::Fastest => by_latency(row_a, row_b)
            .then_with(|| quality_a.cmp(&quality_b))
            .then_with(|| by_fraction(row_a, row_b))
            .then_with(|| by_place(row_a, row_b)),
        Preference::SaveAllowance => {
            let good_a = row_a.quality.score >= GOOD_ENOUGH;
            let good_b = row_b.quality.score >= GOOD_ENOUGH;
            match (good_a, good_b) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => by_quality(),
                (true, true) => by_place(row_a, row_b)
                    .then_with(|| by_fraction(row_a, row_b))
                    .then_with(|| quality_a.cmp(&quality_b))
                    .then_with(|| by_latency(row_a, row_b)),
            }
        }
    }
}

fn by_fraction(a: &Pooled, b: &Pooled) -> Ordering {
    b.fraction
        .partial_cmp(&a.fraction)
        .unwrap_or(Ordering::Equal)
}

fn by_score(a: &Pooled, b: &Pooled) -> Ordering {
    b.quality
        .score
        .partial_cmp(&a.quality.score)
        .unwrap_or(Ordering::Equal)
}

/// Lower typical latency first; a model with no measurement comes after measured ones.
fn by_latency(a: &Pooled, b: &Pooled) -> Ordering {
    match (a.ms, b.ms) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Models on this PC before cloud models.
fn by_place(a: &Pooled, b: &Pooled) -> Ordering {
    b.on_pc.cmp(&a.on_pc)
}

fn reason_for(preference: Preference, position: usize, top_band: bool, row: &Pooled) -> String {
    let text = match (preference, position) {
        (Preference::Quality, 0) => "Best quality available for this task.",
        (Preference::Quality, _) if top_band => "Close to the best in quality.",
        (Preference::Quality, _) => "Lower quality, kept as a backup.",
        (Preference::Balanced, 0) => "Best balance of quality and allowance left.",
        (Preference::Balanced, _) => "A backup with a weaker balance of quality and allowance.",
        (Preference::Fastest, 0) => "Usually the quickest to answer.",
        (Preference::Fastest, _) => "A slower backup.",
        (Preference::SaveAllowance, _) if row.quality.score < GOOD_ENOUGH => {
            "Lower quality, kept as a last resort."
        }
        (Preference::SaveAllowance, 0) if row.on_pc => {
            "Runs on this PC, so it spends no online allowance."
        }
        (Preference::SaveAllowance, 0) => "Has the most allowance left among the good models.",
        (Preference::SaveAllowance, _) => "A backup that spends more allowance.",
    };
    text.to_string()
}

// ---------------------------------------------------------------------------------------
// Pacing
// ---------------------------------------------------------------------------------------

/// What the provider's last reply said was left of a model's per-minute allowances: the
/// amount still available and the moment, in Unix milliseconds, the allowance renews.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MinuteLeft {
    requests: Option<(u64, u64)>,
    tokens: Option<(u64, u64)>,
}

/// Why a model has to wait before its next call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseKind {
    /// The provider's own per-minute allowance is too low for the request.
    Limit,
    /// The profile's fixed gap between two calls.
    Interval,
}

/// How long a model must wait, and what for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pause {
    pub wait_ms: u64,
    pub kind: PauseKind,
}

/// Remembers when each model was last called and works out the earliest next call. When
/// the provider's last reply carried per-minute allowances, a call waits only if the
/// request needs more than is left, and then only until the allowance renews. With no such
/// data the profile's minimum interval applies, capped at `MAX_INTERVAL_MS`, together with
/// any requests-per-minute limit. Times are Unix milliseconds.
#[derive(Clone, Debug, Default)]
pub struct Pacer {
    calls: HashMap<String, Vec<u64>>,
    per_minute: HashMap<String, u64>,
    minute_left: HashMap<String, MinuteLeft>,
}

impl Pacer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set or clear a model's requests-per-minute allowance.
    pub fn set_per_minute(&mut self, model_id: &str, limit: Option<u64>) {
        match limit {
            Some(limit) => {
                self.per_minute.insert(model_id.to_string(), limit);
            }
            None => {
                self.per_minute.remove(model_id);
            }
        }
    }

    /// Remember what a reply said was left of the per-minute allowances. A reply that
    /// carried none clears what was remembered, so old figures never outlive the reply
    /// that replaced them.
    pub fn observe(&mut self, model_id: &str, snapshot: &LimitSnapshot) {
        let tightest = |allowances: &[Allowance]| {
            allowances
                .iter()
                .filter(|allowance| allowance.window == Window::Minute)
                .filter_map(|allowance| {
                    Some((
                        allowance.remaining?,
                        allowance.resets_at?.saturating_mul(1000),
                    ))
                })
                .min_by_key(|(remaining, _)| *remaining)
        };
        let left = MinuteLeft {
            requests: tightest(&snapshot.requests),
            tokens: tightest(&snapshot.tokens),
        };
        if left == MinuteLeft::default() {
            self.minute_left.remove(model_id);
        } else {
            self.minute_left.insert(model_id.to_string(), left);
        }
    }

    /// Remember a call made at `at_ms`. Calls older than a minute are forgotten, and so are
    /// calls dated after `at_ms`, which a clock that was set back leaves behind.
    pub fn record_call(&mut self, model_id: &str, at_ms: u64) {
        let calls = self.calls.entry(model_id.to_string()).or_default();
        calls.retain(|call| *call <= at_ms && call.saturating_add(60_000) > at_ms);
        calls.push(at_ms);
    }

    /// How long the model must wait from `now_ms` before a request that needs about
    /// `need_tokens` tokens, and what the wait is for. A wait of zero means go ahead.
    pub fn pause(
        &self,
        model_id: &str,
        min_interval_ms: u64,
        need_tokens: u64,
        now_ms: u64,
    ) -> Pause {
        let live = |left: Option<(u64, u64)>| left.filter(|(_, reset)| *reset > now_ms);
        if let Some(left) = self.minute_left.get(model_id) {
            let (requests, tokens) = (live(left.requests), live(left.tokens));
            if requests.is_some() || tokens.is_some() {
                let renews = [
                    requests.filter(|(remaining, _)| *remaining < 1),
                    tokens.filter(|(remaining, _)| *remaining < need_tokens),
                ]
                .into_iter()
                .flatten()
                .map(|(_, reset)| reset)
                .max();
                return Pause {
                    wait_ms: renews.map_or(0, |reset| reset - now_ms),
                    kind: PauseKind::Limit,
                };
            }
        }
        let wait_ms = self
            .earliest_by_count(model_id, min_interval_ms.min(MAX_INTERVAL_MS), now_ms)
            .saturating_sub(now_ms);
        Pause {
            wait_ms,
            kind: PauseKind::Interval,
        }
    }

    /// Milliseconds to wait from `now_ms` before the model may be called.
    pub fn wait_ms(
        &self,
        model_id: &str,
        min_interval_ms: u64,
        need_tokens: u64,
        now_ms: u64,
    ) -> u64 {
        self.pause(model_id, min_interval_ms, need_tokens, now_ms)
            .wait_ms
    }

    /// The earliest moment, in Unix milliseconds, the interval and the counted
    /// requests-per-minute limit allow another call. Zero when nothing holds it back.
    fn earliest_by_count(&self, model_id: &str, min_interval_ms: u64, now_ms: u64) -> u64 {
        let Some(calls) = self.calls.get(model_id) else {
            return 0;
        };
        // A call dated in the future can only come from a clock that was set back; it says
        // nothing about when the model was last used.
        let recent: Vec<u64> = calls
            .iter()
            .copied()
            .filter(|call| *call <= now_ms && call.saturating_add(60_000) > now_ms)
            .collect();
        let mut earliest = recent
            .last()
            .map_or(0, |last| last.saturating_add(min_interval_ms));
        if let Some(limit) = self.per_minute.get(model_id) {
            let limit = (*limit).max(1) as usize;
            if recent.len() >= limit {
                earliest = earliest.max(recent[recent.len() - limit].saturating_add(60_000));
            }
        }
        earliest
    }
}

/// The requests-per-minute limit in a limit snapshot, when it names one.
pub fn per_minute_from(snapshot: &LimitSnapshot) -> Option<u64> {
    snapshot
        .requests
        .iter()
        .filter(|allowance| allowance.window == Window::Minute)
        .filter_map(|allowance| allowance.limit)
        .min()
}

// ---------------------------------------------------------------------------------------
// Run
// ---------------------------------------------------------------------------------------

/// What a successful model call hands back.
#[derive(Clone, Debug, PartialEq)]
pub struct Success<T> {
    pub value: T,
    pub usage: TokenUsage,
    /// Elapsed milliseconds of the call.
    pub ms: f64,
}

/// One result for the learned-results book: did this call pass the output guard.
#[derive(Clone, Debug, PartialEq)]
pub struct LearningUpdate {
    pub model_id: String,
    pub task: Task,
    pub passed: bool,
    pub ms: f64,
}

/// Everything `run` reads.
pub struct RunInput<'a> {
    pub plan: &'a Plan,
    pub need: &'a Need,
    pub cooldowns: &'a Cooldowns,
    pub clock: &'a dyn Clock,
    /// How many times a model that timed out or answered with a server error is asked
    /// again before the run moves on. At most three are used.
    pub retries: u32,
}

/// Why a request found no model to answer it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnavailableReason {
    /// No model has a key or a running local runtime.
    NeedsSetup,
    /// Every usable model is cooling down or out of allowance.
    AllResting,
    /// Every model that could be asked was asked, and each failed.
    AllFailed,
    /// Every model that could be used is switched off.
    NoModels,
}

impl UnavailableReason {
    pub fn as_str(self) -> &'static str {
        match self {
            UnavailableReason::NeedsSetup => "needs-setup",
            UnavailableReason::AllResting => "all-resting",
            UnavailableReason::AllFailed => "all-failed",
            UnavailableReason::NoModels => "no-models",
        }
    }
}

/// The reason behind the sentence of a run that ended without an answer, and when the
/// first model that is resting comes back (Unix seconds), when that is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unavailable {
    pub reason: UnavailableReason,
    pub next_ready_at: Option<u64>,
}

/// What a run produced. On success `value` holds the model's value and `report` the route
/// report; otherwise `value` holds the sentence for the learner and `report` is `None`.
/// The caller records `events`, applies `cooldown_changes` with `Cooldowns::apply` and
/// feeds `learning` to the quality book, whether or not the run succeeded.
#[derive(Debug)]
pub struct RunResult<T> {
    pub value: Result<T, String>,
    pub report: Option<RouteReport>,
    pub attempts: Vec<Attempt>,
    pub events: Vec<UsageEvent>,
    pub cooldown_changes: Vec<CooldownChange>,
    pub learning: Vec<LearningUpdate>,
    /// Set exactly when `value` is an error.
    pub unavailable: Option<Unavailable>,
}

struct Ledger {
    /// Models passed over because their pacing wait was longer than a call may sit through,
    /// with the wait in seconds.
    paced_out: Vec<(String, u64)>,
    /// One sentence for each pause taken before a call, in order.
    waited: Vec<String>,
    attempts: Vec<Attempt>,
    events: Vec<UsageEvent>,
    changes: Vec<CooldownChange>,
    learning: Vec<LearningUpdate>,
    scratch: Cooldowns,
}

/// Try the candidates in order until one succeeds. `attempt` makes one call to a model.
/// A failed check retries the same model once and then moves on. A failure that cools a
/// model down sets the cooldown and moves on; any other failure just moves on. Before
/// each call the model's pacing wait is taken through the clock when it is at most eight
/// seconds; a longer wait moves to the next candidate of the same quality band when there
/// is one, and is taken otherwise, because quality outranks speed.
pub fn run<T>(
    input: &RunInput,
    pacer: &mut Pacer,
    attempt: &mut dyn FnMut(&ModelEntry) -> Result<Success<T>, Failure>,
) -> RunResult<T> {
    let clock = input.clock;
    let need = input.need;
    let need_tokens = need.input_tokens.saturating_add(need.output_tokens);
    let mut ledger = Ledger {
        paced_out: Vec::new(),
        waited: Vec::new(),
        attempts: Vec::new(),
        events: Vec::new(),
        changes: Vec::new(),
        learning: Vec::new(),
        scratch: input.cooldowns.clone(),
    };
    let mut pending: Vec<usize> = (0..input.plan.candidates.len()).collect();
    let mut last_other_failure: Option<String> = None;

    while !pending.is_empty() {
        let (position, deferral) = pick(input.plan, &pending, pacer, need_tokens, clock.now_ms());
        let index = pending.remove(position);
        let candidate = &input.plan.candidates[index];
        let model = &candidate.model;
        let mut retried = false;
        let mut transient_retries = 0;

        loop {
            let pause = pacer.pause(
                &model.id,
                model.min_interval_ms,
                need_tokens,
                clock.now_ms(),
            );
            let wait = pause.wait_ms;
            if wait > MAX_SLEEP_MS {
                ledger
                    .paced_out
                    .push((model.name.clone(), wait.div_ceil(1000)));
                if retried || transient_retries > 0 {
                    last_other_failure = ledger.attempts.last().map(|last| last.reason.clone());
                }
                break;
            }
            if (retried || transient_retries > 0) && wait > MAX_WAIT_MS {
                last_other_failure = ledger.attempts.last().map(|last| last.reason.clone());
                break;
            }
            if wait > 0 {
                clock.sleep_ms(wait);
                ledger.waited.push(waited_sentence(model, pause));
            }
            let started = clock.now_ms();
            pacer.record_call(&model.id, started);
            let outcome = attempt(model);
            let finished = clock.now_ms();
            match outcome {
                Ok(success) => {
                    let fallback = last_other_failure.is_some();
                    let mut why = match &last_other_failure {
                        Some(reason) => format!("{} took over because {reason}", model.name),
                        None => candidate.reason.clone(),
                    };
                    if retried {
                        why.push_str(" It passed on the second try.");
                    }
                    if let Some((name, wait_ms)) = deferral {
                        why.push_str(&format!(
                            " {name} had to wait {} first, so this model went ahead.",
                            duration_phrase(wait_ms.div_ceil(1000))
                        ));
                    }
                    for (name, wait) in &ledger.paced_out {
                        why.push_str(&format!(
                            " {name} had to wait {} first, so this model went ahead.",
                            duration_phrase(*wait)
                        ));
                    }
                    for sentence in &ledger.waited {
                        why.push(' ');
                        why.push_str(sentence);
                    }
                    ledger.succeeded(
                        input,
                        model,
                        &success,
                        if fallback { Some(why.clone()) } else { None },
                    );
                    let usage = success.usage.clone();
                    let report = RouteReport {
                        model_id: model.id.clone(),
                        model: model.model.clone(),
                        provider_label: model.provider_label.clone(),
                        why,
                        attempts: ledger.attempts.clone(),
                        context_used: usage
                            .input
                            .unwrap_or(need.input_tokens)
                            .saturating_add(usage.output.unwrap_or(0)),
                        context_window: model.context_window,
                        usage,
                    };
                    return RunResult {
                        value: Ok(success.value),
                        report: Some(report),
                        attempts: ledger.attempts,
                        events: ledger.events,
                        cooldown_changes: ledger.changes,
                        learning: ledger.learning,
                        unavailable: None,
                    };
                }
                Err(failure) => {
                    let ms = finished.saturating_sub(started) as f64;
                    let reason = ledger.failed(input, model, &failure, ms, clock.now_ms() / 1000);
                    if matches!(failure, Failure::FailedCheck(_)) && !retried {
                        retried = true;
                        continue;
                    }
                    if passing_failure(&failure) && transient_retries < input.retries.min(3) {
                        clock.sleep_ms(RETRY_BACKOFF_MS[transient_retries as usize]);
                        transient_retries += 1;
                        continue;
                    }
                    last_other_failure = Some(reason);
                    break;
                }
            }
        }
    }

    let message = give_up_sentence(input, &ledger);
    let unavailable = Some(unavailable_for(input, &ledger));
    RunResult {
        value: Err(message),
        report: None,
        attempts: ledger.attempts,
        events: ledger.events,
        cooldown_changes: ledger.changes,
        learning: ledger.learning,
        unavailable,
    }
}

/// A failure that says nothing about the model itself: a call that timed out, or a server
/// that answered with an error of its own. Asking again soon may well work.
fn passing_failure(failure: &Failure) -> bool {
    matches!(
        failure,
        Failure::Timeout | Failure::ProviderError(500 | 502 | 503 | 504)
    )
}

/// The words for a pause that was taken: what it was for and how long it lasted.
fn waited_sentence(model: &ModelEntry, pause: Pause) -> String {
    let time = duration_phrase(pause.wait_ms.div_ceil(1000));
    match pause.kind {
        PauseKind::Limit => format!(
            "It waited {time} for {}'s per-minute limit.",
            model.provider_label
        ),
        PauseKind::Interval => format!(
            "It waited {time} to keep a steady pace with {}.",
            model.provider_label
        ),
    }
}

impl Ledger {
    fn succeeded<T>(
        &mut self,
        input: &RunInput,
        model: &ModelEntry,
        success: &Success<T>,
        fallback_reason: Option<String>,
    ) {
        let now = input.clock.now_ms() / 1000;
        self.attempts.push(Attempt {
            model_id: model.id.clone(),
            outcome: "ok",
            reason: "Answered the request.".to_string(),
            ms: success.ms,
        });
        self.events.push(UsageEvent {
            at: now,
            task: input.need.task,
            model_id: model.id.clone(),
            input_tokens: success.usage.input.unwrap_or(input.need.input_tokens),
            output_tokens: success.usage.output.unwrap_or(0),
            ms: success.ms,
            outcome: if fallback_reason.is_some() {
                "fallback"
            } else {
                "ok"
            },
            reason: fallback_reason,
        });
        self.learning.push(LearningUpdate {
            model_id: model.id.clone(),
            task: input.need.task,
            passed: true,
            ms: success.ms,
        });
        if self.scratch.record_success(&model.id) {
            self.changes.push(CooldownChange::Clear {
                model_id: model.id.clone(),
            });
        }
    }

    /// Record one failed call and return the sentence that explains it.
    fn failed(
        &mut self,
        input: &RunInput,
        model: &ModelEntry,
        failure: &Failure,
        ms: f64,
        now: u64,
    ) -> String {
        let reason = failure.sentence(&model.name);
        self.attempts.push(Attempt {
            model_id: model.id.clone(),
            outcome: failure.outcome(),
            reason: reason.clone(),
            ms,
        });
        self.events.push(UsageEvent {
            at: now,
            task: input.need.task,
            model_id: model.id.clone(),
            input_tokens: 0,
            output_tokens: 0,
            ms,
            outcome: "failed",
            reason: Some(reason.clone()),
        });
        if matches!(failure, Failure::FailedCheck(_)) {
            self.learning.push(LearningUpdate {
                model_id: model.id.clone(),
                task: input.need.task,
                passed: false,
                ms,
            });
        }
        if let Some(change) = self
            .scratch
            .record_failure(&model.id, &model.name, failure, now)
        {
            self.changes.push(change);
        }
        reason
    }
}

/// Choose which pending candidate to call next. The first in order goes unless it must
/// wait longer than the limit and a later candidate of the same quality band does not; the
/// second value then names the model passed over and how long it must wait, in ms.
fn pick<'a>(
    plan: &'a Plan,
    pending: &[usize],
    pacer: &Pacer,
    need_tokens: u64,
    now_ms: u64,
) -> (usize, Option<(&'a str, u64)>) {
    let wait_of = |index: usize| {
        let model = &plan.candidates[index].model;
        pacer.wait_ms(&model.id, model.min_interval_ms, need_tokens, now_ms)
    };
    let first = pending[0];
    let first_wait = wait_of(first);
    if first_wait <= MAX_WAIT_MS {
        return (0, None);
    }
    let band = plan.candidates[first].band;
    match pending
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, &index)| plan.candidates[index].band == band && wait_of(index) <= MAX_WAIT_MS)
    {
        Some((position, _)) => (
            position,
            Some((plan.candidates[first].model.name.as_str(), first_wait)),
        ),
        None => (0, None),
    }
}

// ---------------------------------------------------------------------------------------
// Sentences for an empty pool or a run that ended without an answer
// ---------------------------------------------------------------------------------------

/// A duration as short words: "45 s", "12 min", "2 h 10 min".
pub fn duration_phrase(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{} s", seconds.max(1)),
        60..=3599 => format!("{} min", seconds.div_ceil(60)),
        _ => {
            let minutes = seconds.div_ceil(60);
            let (hours, rest) = (minutes / 60, minutes % 60);
            if rest == 0 {
                format!("{hours} h")
            } else {
                format!("{hours} h {rest} min")
            }
        }
    }
}

/// The one sentence for a request that has nothing to run on: built from why each model
/// was left out, with waits as durations.
pub fn empty_pool_sentence(skipped: &[Skipped]) -> String {
    if skipped.is_empty() {
        return "No models are connected yet. Open Models, add a free connection or start a model on this PC, then try again.".to_string();
    }
    let all = |kinds: &[SkipKind]| skipped.iter().all(|skip| kinds.contains(&skip.kind));
    if all(&[SkipKind::Disabled]) {
        return "Every model is switched off. Turn one on in Models and try again.".to_string();
    }
    if all(&[SkipKind::NeedsKey]) {
        return "Every connected model still needs a key. Add a key in Models, or start a model on this PC, then try again.".to_string();
    }
    if all(&[SkipKind::Offline]) {
        return "Every model is offline right now. Check your internet connection or start a model on this PC, then try again.".to_string();
    }
    if all(&[SkipKind::ContextTooSmall]) {
        return "This request is too large for any connected model. Choose fewer sources or shorter material and try again.".to_string();
    }
    if all(&[SkipKind::Cooling, SkipKind::AllowanceEmpty]) {
        let lead = if all(&[SkipKind::AllowanceEmpty]) {
            "Every connected model has used today's free allowance."
        } else if all(&[SkipKind::Cooling]) {
            "Every connected model is taking a break."
        } else {
            "Every connected model is taking a break or has used its free allowance."
        };
        let mut waits: Vec<(&str, u64)> = skipped
            .iter()
            .filter_map(|skip| skip.wait_seconds.map(|wait| (skip.name.as_str(), wait)))
            .collect();
        return with_waits(lead, &mut waits, "resets in", ADVICE_MORE);
    }
    let reasons: Vec<&str> = skipped
        .iter()
        .take(SENTENCE_NAMES)
        .map(|skip| skip.reason.as_str())
        .collect();
    format!(
        "No connected model can take this request right now. {} Open Models to switch one on or add a key, add a free connection, or start a model on this PC.",
        reasons.join(" ")
    )
}

fn with_waits(lead: &str, waits: &mut [(&str, u64)], verb: &str, advice: &str) -> String {
    waits.sort_by_key(|(_, wait)| *wait);
    let mut sentence = lead.to_string();
    for (name, wait) in waits.iter().take(SENTENCE_NAMES) {
        sentence.push_str(&format!(" {name} {verb} {}.", duration_phrase(*wait)));
    }
    sentence.push(' ');
    sentence.push_str(advice);
    sentence
}

/// The sentence for a run in which every candidate was tried and failed, or none could be.
fn give_up_sentence(input: &RunInput, ledger: &Ledger) -> String {
    if ledger.attempts.is_empty() {
        if !ledger.paced_out.is_empty() {
            let mut waits: Vec<(&str, u64)> = ledger
                .paced_out
                .iter()
                .map(|(name, wait)| (name.as_str(), *wait))
                .collect();
            return with_waits(
                "Every connected model has to pause before its next request.",
                &mut waits,
                "is ready again in",
                &format!("Try again then, or {}", lower_first(ADVICE_MORE)),
            );
        }
        return empty_pool_sentence(&input.plan.skipped);
    }
    let now = input.clock.now_ms() / 1000;
    let mut latest: Vec<(&str, &str)> = Vec::new();
    for attempt in &ledger.attempts {
        match latest
            .iter_mut()
            .find(|(model_id, _)| *model_id == attempt.model_id)
        {
            Some(slot) => slot.1 = &attempt.reason,
            None => latest.push((&attempt.model_id, &attempt.reason)),
        }
    }
    let reasons: Vec<&str> = latest
        .iter()
        .take(SENTENCE_NAMES)
        .map(|(_, reason)| *reason)
        .collect();

    let mut waits: Vec<(&str, u64)> = ledger
        .changes
        .iter()
        .filter_map(|change| match change {
            CooldownChange::Set {
                model_id, until, ..
            } => {
                let name = input
                    .plan
                    .candidates
                    .iter()
                    .find(|candidate| candidate.model.id == *model_id)
                    .map_or(model_id.as_str(), |candidate| candidate.model.name.as_str());
                Some((name, until.saturating_sub(now)))
            }
            CooldownChange::Clear { .. } => None,
        })
        .collect();
    waits.extend(
        input
            .plan
            .skipped
            .iter()
            .filter_map(|skip| skip.wait_seconds.map(|wait| (skip.name.as_str(), wait))),
    );
    waits.extend(
        ledger
            .paced_out
            .iter()
            .map(|(name, wait)| (name.as_str(), *wait)),
    );
    waits.sort_by_key(|(_, wait)| *wait);

    let mut sentence = format!(
        "None of the connected models could answer this time. {}",
        reasons.join(" ")
    );
    match waits.first() {
        Some((name, wait)) => sentence.push_str(&format!(
            " {name} is the first to come back, in {}. Try again then, or {}",
            duration_phrase(*wait),
            lower_first(ADVICE_MORE)
        )),
        None => sentence.push_str(&format!(
            " Try again in a moment. If it keeps happening, {}",
            lower_first(ADVICE_MORE)
        )),
    }
    sentence
}

/// Why a run ended without an answer, from what was skipped, what was tried and what had
/// to pause. A request too large for every model counts as failed, since waiting will not
/// help it.
fn unavailable_for(input: &RunInput, ledger: &Ledger) -> Unavailable {
    let now = input.clock.now_ms() / 1000;
    let skipped = &input.plan.skipped;
    let reason = if !ledger.attempts.is_empty() {
        UnavailableReason::AllFailed
    } else if !ledger.paced_out.is_empty() {
        UnavailableReason::AllResting
    } else {
        let usable: Vec<&Skipped> = skipped
            .iter()
            .filter(|skip| !matches!(skip.kind, SkipKind::Offline | SkipKind::NeedsKey))
            .collect();
        if usable.is_empty() {
            UnavailableReason::NeedsSetup
        } else if usable.iter().all(|skip| skip.kind == SkipKind::Disabled) {
            UnavailableReason::NoModels
        } else if usable
            .iter()
            .any(|skip| matches!(skip.kind, SkipKind::Cooling | SkipKind::AllowanceEmpty))
        {
            UnavailableReason::AllResting
        } else {
            UnavailableReason::AllFailed
        }
    };
    let next_ready_at = match reason {
        UnavailableReason::NeedsSetup | UnavailableReason::NoModels => None,
        UnavailableReason::AllResting | UnavailableReason::AllFailed => skipped
            .iter()
            .filter_map(|skip| skip.wait_seconds.map(|wait| now.saturating_add(wait)))
            .chain(
                ledger
                    .paced_out
                    .iter()
                    .map(|(_, wait)| now.saturating_add(*wait)),
            )
            .chain(ledger.changes.iter().filter_map(|change| match change {
                CooldownChange::Set { until, .. } => Some(*until),
                CooldownChange::Clear { .. } => None,
            }))
            .min(),
    };
    Unavailable {
        reason,
        next_ready_at,
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::super::types::{Basis, Origin, ProviderKind};
    use super::*;

    const NOW: u64 = 1_000_000;

    struct FakeClock {
        now_ms: Cell<u64>,
        sleeps: RefCell<Vec<u64>>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                now_ms: Cell::new(NOW * 1000),
                sleeps: RefCell::new(Vec::new()),
            }
        }
    }

    impl Clock for FakeClock {
        fn now_ms(&self) -> u64 {
            self.now_ms.get()
        }
        fn sleep_ms(&self, ms: u64) {
            self.sleeps.borrow_mut().push(ms);
            self.now_ms.set(self.now_ms.get() + ms);
        }
    }

    #[derive(Default)]
    struct Book {
        scores: HashMap<String, f64>,
        ms: HashMap<String, f64>,
        fractions: HashMap<String, f64>,
        empty: Vec<String>,
        blocked: HashMap<String, u64>,
    }

    impl QualityBook for Book {
        fn quality(&self, model: &ModelEntry, _task: Task) -> Quality {
            Quality {
                score: self.scores.get(&model.id).copied().unwrap_or(0.5),
                basis: super::super::types::QualityBasis::Estimate,
                samples: 0,
            }
        }
        fn typical_ms(&self, model_id: &str, _task: Task) -> Option<f64> {
            self.ms.get(model_id).copied()
        }
    }

    impl Headroom for Book {
        fn left(&self, model_id: &str, _now: u64) -> Left {
            Left {
                state: if self.empty.iter().any(|id| id == model_id) {
                    MeterState::Empty
                } else {
                    MeterState::Ok
                },
                fraction: self.fractions.get(model_id).copied(),
                blocked_until: self.blocked.get(model_id).copied(),
            }
        }
    }

    fn model(id: &str, pc: bool) -> ModelEntry {
        ModelEntry {
            id: id.to_string(),
            name: id.to_uppercase(),
            kind: if pc {
                ProviderKind::Ollama
            } else {
                ProviderKind::Groq
            },
            provider_label: if pc { "Ollama" } else { "Groq" }.to_string(),
            model: format!("{id}-model"),
            endpoint: "https://example.test/v1".to_string(),
            origin: Origin::Saved,
            location: if pc {
                Location::ThisPc
            } else {
                Location::Cloud
            },
            enabled: true,
            has_key: true,
            context_window: Some(100_000),
            min_interval_ms: 0,
        }
    }

    /// What a reply said was left of the per-minute allowances, renewing `resets_in` seconds
    /// after the fake clock starts.
    fn minute_left(requests: Option<u64>, tokens: Option<u64>, resets_in: u64) -> LimitSnapshot {
        let allowance = |remaining: u64| Allowance {
            window: Window::Minute,
            limit: Some(6000),
            remaining: Some(remaining),
            resets_at: Some(NOW + resets_in),
            basis: Basis::Provider,
        };
        LimitSnapshot {
            requests: requests.map(allowance).into_iter().collect(),
            tokens: tokens.map(allowance).into_iter().collect(),
            observed_at: NOW,
        }
    }

    fn need() -> Need {
        Need {
            task: Task::Answer,
            input_tokens: 1000,
            output_tokens: 500,
            strict_json: false,
            pinned: None,
        }
    }

    fn make_plan(
        models: &[ModelEntry],
        book: &Book,
        preference: Preference,
        need: &Need,
        cooldowns: &Cooldowns,
        states: &HashMap<String, ModelState>,
    ) -> Plan {
        plan(&PlanInput {
            models,
            states,
            need,
            headroom: book,
            quality: book,
            cooldowns,
            preference,
            now: NOW,
        })
    }

    fn order(plan: &Plan) -> Vec<&str> {
        plan.candidates
            .iter()
            .map(|candidate| candidate.model.id.as_str())
            .collect()
    }

    fn simple(models: &[ModelEntry], book: &Book, preference: Preference) -> Plan {
        make_plan(
            models,
            book,
            preference,
            &need(),
            &Cooldowns::new(),
            &HashMap::new(),
        )
    }

    fn book(entries: &[(&str, f64)]) -> Book {
        let mut book = Book::default();
        for (id, score) in entries {
            book.scores.insert(id.to_string(), *score);
        }
        book
    }

    // ---- ranking -------------------------------------------------------------------

    #[test]
    fn quality_ranks_by_score_first() {
        let models = [model("a", false), model("b", false), model("c", false)];
        let mut book = book(&[("a", 0.6), ("b", 0.9), ("c", 0.75)]);
        book.fractions.insert("a".into(), 1.0);
        let plan = simple(&models, &book, Preference::Quality);
        assert_eq!(order(&plan), ["b", "c", "a"]);
        assert_eq!(
            plan.candidates[0].reason,
            "Best quality available for this task."
        );
        assert_eq!(
            plan.candidates[2].reason,
            "Lower quality, kept as a backup."
        );
    }

    #[test]
    fn scores_within_five_hundredths_count_as_equal_so_allowance_decides() {
        let models = [model("a", false), model("b", false)];
        let mut book = book(&[("a", 0.90), ("b", 0.86)]);
        book.fractions.insert("a".into(), 0.2);
        book.fractions.insert("b".into(), 0.9);
        let plan = simple(&models, &book, Preference::Quality);
        assert_eq!(order(&plan), ["b", "a"]);
        assert_eq!(plan.candidates[0].band, plan.candidates[1].band);
        assert_eq!(
            plan.candidates[0].reason,
            "Best quality available for this task."
        );
        assert_eq!(plan.candidates[1].reason, "Close to the best in quality.");

        let mut wider = book;
        wider.scores.insert("b".into(), 0.80);
        let plan = simple(&models, &wider, Preference::Quality);
        assert_eq!(order(&plan), ["a", "b"]);
        assert_ne!(plan.candidates[0].band, plan.candidates[1].band);
    }

    #[test]
    fn equal_quality_and_allowance_fall_back_to_latency_then_this_pc() {
        let models = [
            model("slow", false),
            model("quick", false),
            model("home", true),
        ];
        let mut book = book(&[("slow", 0.8), ("quick", 0.8), ("home", 0.8)]);
        book.ms.insert("slow".into(), 4000.0);
        book.ms.insert("quick".into(), 900.0);
        book.ms.insert("home".into(), 900.0);
        let plan = simple(&models, &book, Preference::Quality);
        assert_eq!(order(&plan), ["home", "quick", "slow"]);
    }

    #[test]
    fn unmeasured_latency_comes_after_measured() {
        let models = [model("unknown", false), model("known", false)];
        let mut book = book(&[("unknown", 0.8), ("known", 0.8)]);
        book.ms.insert("known".into(), 3000.0);
        let plan = simple(&models, &book, Preference::Quality);
        assert_eq!(order(&plan), ["known", "unknown"]);
    }

    #[test]
    fn balanced_weighs_quality_and_allowance_equally() {
        let models = [model("smart", false), model("roomy", false)];
        let mut book = book(&[("smart", 0.95), ("roomy", 0.70)]);
        book.fractions.insert("smart".into(), 0.05);
        book.fractions.insert("roomy".into(), 0.95);
        // smart: 0.50, roomy: 0.825
        let plan = simple(&models, &book, Preference::Balanced);
        assert_eq!(order(&plan), ["roomy", "smart"]);
        assert_eq!(
            plan.candidates[0].reason,
            "Best balance of quality and allowance left."
        );
        let plan = simple(&models, &book, Preference::Quality);
        assert_eq!(order(&plan), ["smart", "roomy"]);
    }

    #[test]
    fn fastest_puts_latency_first() {
        let models = [
            model("smart", false),
            model("quick", false),
            model("blank", false),
        ];
        let mut book = book(&[("smart", 0.95), ("quick", 0.55), ("blank", 0.99)]);
        book.ms.insert("smart".into(), 5000.0);
        book.ms.insert("quick".into(), 400.0);
        let plan = simple(&models, &book, Preference::Fastest);
        assert_eq!(order(&plan), ["quick", "smart", "blank"]);
        assert_eq!(plan.candidates[0].reason, "Usually the quickest to answer.");
    }

    #[test]
    fn save_allowance_prefers_this_pc_then_most_allowance_among_good_models() {
        let models = [
            model("cloud-low", false),
            model("cloud-full", false),
            model("home", true),
            model("home-weak", true),
        ];
        let mut book = book(&[
            ("cloud-low", 0.95),
            ("cloud-full", 0.7),
            ("home", 0.6),
            ("home-weak", 0.3),
        ]);
        book.fractions.insert("cloud-low".into(), 0.1);
        book.fractions.insert("cloud-full".into(), 0.9);
        let plan = simple(&models, &book, Preference::SaveAllowance);
        assert_eq!(
            order(&plan),
            ["home", "cloud-full", "cloud-low", "home-weak"]
        );
        assert_eq!(
            plan.candidates[0].reason,
            "Runs on this PC, so it spends no online allowance."
        );
        assert_eq!(
            plan.candidates[3].reason,
            "Lower quality, kept as a last resort."
        );
    }

    #[test]
    fn save_allowance_without_a_local_model_picks_the_most_allowance() {
        let models = [model("a", false), model("b", false)];
        let mut book = book(&[("a", 0.9), ("b", 0.6)]);
        book.fractions.insert("a".into(), 0.2);
        book.fractions.insert("b".into(), 0.8);
        let plan = simple(&models, &book, Preference::SaveAllowance);
        assert_eq!(order(&plan), ["b", "a"]);
        assert_eq!(
            plan.candidates[0].reason,
            "Has the most allowance left among the good models."
        );
    }

    // ---- pins ----------------------------------------------------------------------

    #[test]
    fn a_usable_pinned_model_goes_first() {
        let models = [model("a", false), model("b", false)];
        let book = book(&[("a", 0.9), ("b", 0.4)]);
        let mut pinned = need();
        pinned.pinned = Some("b".into());
        let plan = make_plan(
            &models,
            &book,
            Preference::Quality,
            &pinned,
            &Cooldowns::new(),
            &HashMap::new(),
        );
        assert_eq!(order(&plan), ["b", "a"]);
        assert_eq!(plan.candidates[0].reason, "You chose B for this task.");
        assert_eq!(
            plan.candidates[1].reason,
            "Best quality available for this task."
        );
    }

    #[test]
    fn an_unusable_pin_is_skipped_and_the_rest_rank_normally() {
        let models = [model("a", false), model("b", false), model("c", false)];
        let book = book(&[("a", 0.5), ("b", 0.4), ("c", 0.8)]);
        let mut pinned = need();
        pinned.pinned = Some("b".into());
        let mut states = HashMap::new();
        states.insert("b".to_string(), ModelState::Offline);
        let plan = make_plan(
            &models,
            &book,
            Preference::Quality,
            &pinned,
            &Cooldowns::new(),
            &states,
        );
        assert_eq!(order(&plan), ["c", "a"]);
        assert_eq!(plan.skipped.len(), 1);
        assert_eq!(plan.skipped[0].kind, SkipKind::Offline);
    }

    // ---- pool and skip reasons -----------------------------------------------------

    #[test]
    fn every_skip_reason_is_plain_and_complete() {
        let mut disabled = model("off", false);
        disabled.enabled = false;
        let mut small = model("small", false);
        small.context_window = Some(1000);
        let models = [
            disabled,
            model("keyless", false),
            model("away", false),
            model("resting", false),
            model("drained", false),
            small,
            model("fine", false),
        ];
        let mut book = book(&[]);
        book.empty.push("drained".into());
        book.blocked.insert("drained".into(), NOW + 7800);
        let mut cooldowns = Cooldowns::new();
        cooldowns.apply(&CooldownChange::Set {
            model_id: "resting".into(),
            until: NOW + 150,
            reason: "x".into(),
            failures: 1,
        });
        let mut states = HashMap::new();
        states.insert("keyless".to_string(), ModelState::NeedsKey);
        states.insert("away".to_string(), ModelState::Offline);
        let plan = make_plan(
            &models,
            &book,
            Preference::Quality,
            &need(),
            &cooldowns,
            &states,
        );
        assert_eq!(order(&plan), ["fine"]);
        let by_id = |id: &str| {
            plan.skipped
                .iter()
                .find(|skip| skip.model_id == id)
                .unwrap()
        };
        assert_eq!(by_id("off").kind, SkipKind::Disabled);
        assert_eq!(by_id("off").reason, "OFF is switched off.");
        assert_eq!(by_id("keyless").kind, SkipKind::NeedsKey);
        assert_eq!(
            by_id("keyless").reason,
            "KEYLESS needs a key. Add one in Models."
        );
        assert_eq!(by_id("away").kind, SkipKind::Offline);
        assert_eq!(by_id("away").reason, "AWAY cannot be reached right now.");
        assert_eq!(by_id("resting").kind, SkipKind::Cooling);
        assert_eq!(
            by_id("resting").reason,
            "RESTING is taking a break and can be used again in 3 min."
        );
        assert_eq!(by_id("resting").wait_seconds, Some(150));
        assert_eq!(by_id("drained").kind, SkipKind::AllowanceEmpty);
        assert_eq!(
            by_id("drained").reason,
            "DRAINED has used its allowance. It resets in 2 h 10 min."
        );
        assert_eq!(by_id("small").kind, SkipKind::ContextTooSmall);
        assert!(by_id("small")
            .reason
            .starts_with("SMALL cannot hold this much text"));
    }

    #[test]
    fn a_cooling_state_without_a_known_time_is_still_skipped() {
        let models = [model("a", false), model("b", false)];
        let mut states = HashMap::new();
        states.insert("a".to_string(), ModelState::Cooling);
        let plan = make_plan(
            &models,
            &book(&[]),
            Preference::Quality,
            &need(),
            &Cooldowns::new(),
            &states,
        );
        assert_eq!(order(&plan), ["b"]);
        assert_eq!(plan.skipped[0].reason, "A is taking a break.");
        assert_eq!(plan.skipped[0].wait_seconds, None);
    }

    #[test]
    fn an_expired_cooldown_does_not_block() {
        let models = [model("a", false)];
        let mut cooldowns = Cooldowns::new();
        cooldowns.apply(&CooldownChange::Set {
            model_id: "a".into(),
            until: NOW,
            reason: "x".into(),
            failures: 2,
        });
        let plan = make_plan(
            &models,
            &book(&[]),
            Preference::Quality,
            &need(),
            &cooldowns,
            &HashMap::new(),
        );
        assert_eq!(order(&plan), ["a"]);
    }

    #[test]
    fn context_needs_a_ten_percent_margin() {
        let mut tight = model("tight", false);
        tight.context_window = Some(1650); // 1500 * 1.1 = 1650 fits exactly
        let mut tighter = model("tighter", false);
        tighter.context_window = Some(1649);
        let mut unknown = model("unknown", false);
        unknown.context_window = None;
        let models = [tight, tighter, unknown];
        let plan = simple(&models, &book(&[]), Preference::Quality);
        let mut kept = order(&plan);
        kept.sort_unstable();
        assert_eq!(kept, ["tight", "unknown"]);
        assert_eq!(plan.skipped[0].model_id, "tighter");
    }

    #[test]
    fn disabled_models_never_enter_even_when_pinned() {
        let mut off = model("off", false);
        off.enabled = false;
        let models = [off, model("on", false)];
        let mut pinned = need();
        pinned.pinned = Some("off".into());
        let plan = make_plan(
            &models,
            &book(&[]),
            Preference::Quality,
            &pinned,
            &Cooldowns::new(),
            &HashMap::new(),
        );
        assert_eq!(order(&plan), ["on"]);
    }

    // ---- cooldowns -----------------------------------------------------------------

    #[test]
    fn backoff_grows_with_consecutive_failures_and_success_resets() {
        let mut book = Cooldowns::new();
        let failure = Failure::ProviderError(500);
        assert!(book.record_failure("a", "A", &failure, NOW).is_none());

        let limited = Failure::RateLimited {
            retry_after_seconds: None,
        };
        let expected = [30, 120, 600, 1800, 1800];
        for (round, seconds) in expected.iter().enumerate() {
            let change = book.record_failure("a", "A", &limited, NOW).unwrap();
            match change {
                CooldownChange::Set {
                    until, failures, ..
                } => {
                    assert_eq!(until, NOW + seconds, "round {round}");
                    assert_eq!(failures, round as u32 + 1);
                }
                CooldownChange::Clear { .. } => panic!("expected a set"),
            }
        }
        assert!(book.record_success("a"));
        assert!(book.get("a").is_none());
        match book.record_failure("a", "A", &limited, NOW).unwrap() {
            CooldownChange::Set { until, .. } => assert_eq!(until, NOW + 30),
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }
        assert!(!book.record_success("never-failed"));
    }

    #[test]
    fn a_stated_reset_or_retry_after_wins_over_the_backoff() {
        let mut book = Cooldowns::new();
        match book
            .record_failure(
                "a",
                "A",
                &Failure::RateLimited {
                    retry_after_seconds: Some(45),
                },
                NOW,
            )
            .unwrap()
        {
            CooldownChange::Set { until, .. } => assert_eq!(until, NOW + 45),
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }
        match book
            .record_failure(
                "b",
                "B",
                &Failure::QuotaExhausted {
                    resets_at: Some(NOW + 7800),
                },
                NOW,
            )
            .unwrap()
        {
            CooldownChange::Set { until, reason, .. } => {
                assert_eq!(until, NOW + 7800);
                assert!(reason.starts_with("B "));
            }
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }
        // A stated reset in the past is useless; the backoff applies.
        match book
            .record_failure(
                "c",
                "C",
                &Failure::QuotaExhausted {
                    resets_at: Some(NOW - 5),
                },
                NOW,
            )
            .unwrap()
        {
            CooldownChange::Set { until, .. } => assert_eq!(until, NOW + 30),
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }
        for failure in [
            Failure::CreditsExhausted,
            Failure::Unauthorized,
            Failure::ModelUnavailable,
        ] {
            assert!(book.change_for("d", "D", &failure, NOW).is_some());
        }
        for failure in [
            Failure::Timeout,
            Failure::Transport("x".into()),
            Failure::RequestRejected("x".into()),
            Failure::FailedCheck("x".into()),
        ] {
            assert!(book.change_for("d", "D", &failure, NOW).is_none());
        }
    }

    #[test]
    fn cooldowns_expire_but_keep_their_count() {
        let mut book = Cooldowns::new();
        let limited = Failure::RateLimited {
            retry_after_seconds: Some(30),
        };
        book.record_failure("a", "A", &limited, NOW);
        assert!(book.active("a", NOW + 29).is_some());
        assert!(book.active("a", NOW + 30).is_none());
        assert!(book.expire(NOW + 29).is_empty());
        assert_eq!(book.expire(NOW + 30), ["a"]);
        assert!(book.expire(NOW + 31).is_empty());
        assert_eq!(book.get("a").unwrap().failures, 1);
        match book
            .record_failure("a", "A", &Failure::Unauthorized, NOW + 40)
            .unwrap()
        {
            CooldownChange::Set {
                until, failures, ..
            } => {
                assert_eq!(failures, 2);
                assert_eq!(until, NOW + 40 + 120);
            }
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }
    }

    #[test]
    fn cooldowns_round_trip_through_json() {
        let mut book = Cooldowns::new();
        book.record_failure("a", "A", &Failure::CreditsExhausted, NOW);
        book.record_failure(
            "b",
            "B",
            &Failure::RateLimited {
                retry_after_seconds: Some(9),
            },
            NOW,
        );
        let json = book.to_json();
        assert_eq!(json["b"]["until"], NOW + 9);
        assert_eq!(json["a"]["failures"], 1);
        assert_eq!(Cooldowns::from_json(&json).unwrap(), book);
        assert_eq!(Cooldowns::from_json(&json!({})).unwrap(), Cooldowns::new());
    }

    #[test]
    fn malformed_cooldown_json_is_refused_with_a_sentence() {
        for bad in [
            json!([]),
            json!({ "a": 3 }),
            json!({ "a": { "until": "soon", "reason": "x", "failures": 1 } }),
            json!({ "a": { "until": 1, "failures": 1 } }),
            json!({ "a": { "until": 1, "reason": "x", "failures": -1 } }),
            json!({ "a": { "until": 1, "reason": "x", "failures": 99999999999u64 } }),
        ] {
            let message = Cooldowns::from_json(&bad).unwrap_err();
            assert!(message.contains("router.json"), "{message}");
        }
        let mut huge = Map::new();
        for number in 0..=MAX_COOLDOWN_ENTRIES {
            huge.insert(
                format!("m{number}"),
                json!({ "until": 1, "reason": "x", "failures": 1 }),
            );
        }
        assert!(Cooldowns::from_json(&Value::Object(huge))
            .unwrap_err()
            .contains("too long"));
    }

    // ---- pacing --------------------------------------------------------------------

    #[test]
    fn pacer_uses_the_capped_interval_and_the_counted_per_minute_limit() {
        let mut pacer = Pacer::new();
        assert_eq!(pacer.wait_ms("a", 1000, 0, 5000), 0);
        pacer.record_call("a", 10_000);
        assert_eq!(pacer.wait_ms("a", 2000, 0, 10_500), 1500);
        assert_eq!(pacer.wait_ms("a", 2000, 0, 12_000), 0);
        // a profile's long interval is cut to the cap
        assert_eq!(pacer.wait_ms("a", 25_000, 0, 10_500), MAX_INTERVAL_MS - 500);
        assert_eq!(pacer.wait_ms("a", 25_000, 0, 13_000), 0);

        pacer.set_per_minute("a", Some(2));
        pacer.record_call("a", 20_000);
        // two calls inside the minute: the third waits until the first falls out
        assert_eq!(pacer.wait_ms("a", 0, 0, 30_000), 40_000);
        // the capped interval is the looser one here
        assert_eq!(pacer.wait_ms("a", 60_000, 0, 30_000), 40_000);
        // after the minute passes nothing holds the model back
        assert_eq!(pacer.wait_ms("a", 0, 0, 80_000), 0);
        pacer.set_per_minute("a", None);
        assert_eq!(pacer.wait_ms("a", 0, 0, 30_000), 0);
    }

    #[test]
    fn what_the_provider_said_is_left_replaces_the_fixed_interval() {
        let mut pacer = Pacer::new();
        let now = NOW * 1000;
        pacer.record_call("a", now - 100);
        // plenty left: the call just made does not hold the next one back
        pacer.observe("a", &minute_left(Some(10), Some(5000), 30));
        assert_eq!(pacer.pause("a", 25_000, 1500, now).wait_ms, 0);
        // too little left for the request: wait until the allowance renews
        pacer.observe("a", &minute_left(Some(10), Some(900), 12));
        let pause = pacer.pause("a", 25_000, 1500, now);
        assert_eq!(
            pause,
            Pause {
                wait_ms: 12_000,
                kind: PauseKind::Limit
            }
        );
        // a smaller request fits in what is left
        assert_eq!(pacer.pause("a", 25_000, 800, now).wait_ms, 0);
        // no requests left: wait for the later of the two renewals
        pacer.observe("a", &minute_left(Some(0), Some(900), 20));
        assert_eq!(pacer.pause("a", 0, 1500, now).wait_ms, 20_000);
        // once the renewal has passed the figures say nothing and the interval applies
        let later = now + 21_000;
        pacer.record_call("a", later - 500);
        let pause = pacer.pause("a", 25_000, 1500, later);
        assert_eq!(
            pause,
            Pause {
                wait_ms: MAX_INTERVAL_MS - 500,
                kind: PauseKind::Interval
            }
        );
        // a reply with no per-minute figures clears what was known
        pacer.observe("a", &minute_left(None, Some(0), 20));
        pacer.observe(
            "a",
            &LimitSnapshot {
                requests: vec![],
                tokens: vec![],
                observed_at: NOW,
            },
        );
        assert_eq!(pacer.pause("a", 0, 1500, now).kind, PauseKind::Interval);
    }

    #[test]
    fn only_per_minute_figures_with_a_renewal_time_count() {
        let mut pacer = Pacer::new();
        let now = NOW * 1000;
        let day = LimitSnapshot {
            requests: vec![Allowance {
                window: Window::Day,
                limit: Some(1000),
                remaining: Some(0),
                resets_at: Some(NOW + 3600),
                basis: Basis::Provider,
            }],
            tokens: vec![Allowance {
                window: Window::Minute,
                limit: Some(6000),
                remaining: Some(0),
                resets_at: None,
                basis: Basis::Provider,
            }],
            observed_at: NOW,
        };
        pacer.observe("a", &day);
        assert_eq!(pacer.pause("a", 0, 1500, now).wait_ms, 0);
    }

    #[test]
    fn per_minute_comes_from_the_request_allowance() {
        let snapshot = LimitSnapshot {
            requests: vec![
                Allowance {
                    window: Window::Day,
                    limit: Some(1000),
                    remaining: None,
                    resets_at: None,
                    basis: Basis::Documented,
                },
                Allowance {
                    window: Window::Minute,
                    limit: Some(30),
                    remaining: None,
                    resets_at: None,
                    basis: Basis::Documented,
                },
            ],
            tokens: Vec::new(),
            observed_at: 0,
        };
        assert_eq!(per_minute_from(&snapshot), Some(30));
        let none = LimitSnapshot {
            requests: Vec::new(),
            tokens: Vec::new(),
            observed_at: 0,
        };
        assert_eq!(per_minute_from(&none), None);
    }

    // ---- run -----------------------------------------------------------------------

    fn ok(value: &'static str) -> Result<Success<&'static str>, Failure> {
        Ok(Success {
            value,
            usage: TokenUsage {
                input: Some(1200),
                output: Some(300),
            },
            ms: 800.0,
        })
    }

    fn run_with(
        plan: &Plan,
        clock: &FakeClock,
        pacer: &mut Pacer,
        cooldowns: &Cooldowns,
        script: &mut dyn FnMut(&ModelEntry) -> Result<Success<&'static str>, Failure>,
    ) -> RunResult<&'static str> {
        let need = need();
        run(
            &RunInput {
                plan,
                need: &need,
                cooldowns,
                clock,
                retries: 0,
            },
            pacer,
            script,
        )
    }

    fn three() -> Plan {
        let models = [model("a", false), model("b", false), model("c", false)];
        simple(
            &models,
            &book(&[("a", 0.9), ("b", 0.7), ("c", 0.5)]),
            Preference::Quality,
        )
    }

    #[test]
    fn first_success_reports_the_candidates_own_reason() {
        let plan = three();
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("hi")
        });
        assert_eq!(result.value, Ok("hi"));
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "a");
        assert_eq!(report.model, "a-model");
        assert_eq!(report.provider_label, "Groq");
        assert_eq!(report.why, "Best quality available for this task.");
        assert_eq!(report.attempts.len(), 1);
        assert_eq!(report.attempts[0].outcome, "ok");
        assert_eq!(report.context_used, 1500);
        assert_eq!(report.context_window, Some(100_000));
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].outcome, "ok");
        assert_eq!(result.events[0].input_tokens, 1200);
        assert_eq!(result.events[0].output_tokens, 300);
        assert_eq!(result.events[0].at, NOW);
        assert_eq!(result.learning.len(), 1);
        assert!(result.learning[0].passed);
        assert!(result.cooldown_changes.is_empty());
    }

    #[test]
    fn two_step_fallback_names_who_took_over_and_why() {
        let plan = three();
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let mut calls = Vec::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            calls.push(model.id.clone());
            match model.id.as_str() {
                "a" => Err(Failure::RateLimited {
                    retry_after_seconds: Some(40),
                }),
                "b" => Err(Failure::ModelUnavailable),
                _ => ok("from c"),
            }
        });
        assert_eq!(calls, ["a", "b", "c"]);
        assert_eq!(result.value, Ok("from c"));
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "c");
        assert_eq!(
            report.why,
            format!(
                "C took over because {}",
                Failure::ModelUnavailable.sentence("B")
            )
        );
        let outcomes: Vec<(&str, &str)> = report
            .attempts
            .iter()
            .map(|attempt| (attempt.model_id.as_str(), attempt.outcome))
            .collect();
        assert_eq!(outcomes, [("a", "limit"), ("b", "error"), ("c", "ok")]);
        let event_outcomes: Vec<&str> = result.events.iter().map(|event| event.outcome).collect();
        assert_eq!(event_outcomes, ["failed", "failed", "fallback"]);
        assert_eq!(
            result.events[2].reason.as_deref(),
            Some(report.why.as_str())
        );
        assert_eq!(result.cooldown_changes.len(), 2);
        match &result.cooldown_changes[0] {
            CooldownChange::Set {
                model_id, until, ..
            } => {
                assert_eq!(model_id, "a");
                assert_eq!(*until, NOW + 40);
            }
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }
        // the changes apply cleanly to the caller's book
        let mut book = Cooldowns::new();
        for change in &result.cooldown_changes {
            book.apply(change);
        }
        assert!(book.active("a", NOW).is_some());
        assert!(book.active("b", NOW).is_some());
        assert!(book.active("c", NOW).is_none());
        assert!(result.learning.iter().all(|update| update.passed));
    }

    #[test]
    fn a_failed_check_retries_the_same_model_once() {
        let plan = three();
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let mut calls = Vec::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            calls.push(model.id.clone());
            if calls.len() == 1 {
                Err(Failure::FailedCheck("not json".into()))
            } else {
                ok("second try")
            }
        });
        assert_eq!(calls, ["a", "a"]);
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "a");
        assert!(report.why.ends_with("It passed on the second try."));
        assert!(!report.why.contains("took over"));
        assert_eq!(report.attempts[0].outcome, "failed-check");
        assert_eq!(report.attempts[1].outcome, "ok");
        assert_eq!(result.events[1].outcome, "ok");
        let passed: Vec<bool> = result.learning.iter().map(|update| update.passed).collect();
        assert_eq!(passed, [false, true]);
        assert!(result.cooldown_changes.is_empty());
    }

    #[test]
    fn a_second_failed_check_moves_on_without_a_cooldown() {
        let plan = three();
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let mut calls = Vec::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            calls.push(model.id.clone());
            if model.id == "a" {
                Err(Failure::FailedCheck("bad".into()))
            } else {
                ok("b answered")
            }
        });
        assert_eq!(calls, ["a", "a", "b"]);
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "b");
        assert!(report.why.starts_with("B took over because A "));
        assert!(result.cooldown_changes.is_empty());
        assert_eq!(result.learning.iter().filter(|u| !u.passed).count(), 2);
    }

    #[test]
    fn a_failure_that_does_not_cool_down_just_moves_on() {
        let plan = three();
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            if model.id == "a" {
                Err(Failure::Timeout)
            } else {
                ok("b")
            }
        });
        assert!(result.cooldown_changes.is_empty());
        assert_eq!(result.attempts[0].outcome, "timeout");
        assert_eq!(result.report.unwrap().model_id, "b");
    }

    #[test]
    fn repeated_limits_grow_the_cooldown_and_success_clears_it() {
        let plan = three();
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let mut book = Cooldowns::new();
        book.record_failure(
            "a",
            "A",
            &Failure::RateLimited {
                retry_after_seconds: None,
            },
            NOW - 1000,
        );
        book.expire(NOW);
        let result = run_with(&plan, &clock, &mut pacer, &book, &mut |model| {
            if model.id == "a" {
                Err(Failure::RateLimited {
                    retry_after_seconds: None,
                })
            } else {
                ok("b")
            }
        });
        match &result.cooldown_changes[0] {
            CooldownChange::Set {
                until, failures, ..
            } => {
                assert_eq!(*failures, 2);
                assert_eq!(*until, NOW + 120);
            }
            CooldownChange::Clear { .. } => panic!("expected a set"),
        }

        // a later success on a model with a remembered failure clears it
        let plan = simple(&[model("a", false)], &book_none(), Preference::Quality);
        let result = run_with(&plan, &clock, &mut pacer, &book, &mut |_| ok("fine"));
        assert_eq!(
            result.cooldown_changes,
            [CooldownChange::Clear {
                model_id: "a".into()
            }]
        );
    }

    fn book_none() -> Book {
        book(&[])
    }

    #[test]
    fn a_clock_set_back_does_not_hold_a_model_for_an_hour() {
        let mut pacer = Pacer::new();
        // A call stamped an hour ahead of the clock now in force.
        pacer.record_call("a", 3_610_000);
        assert_eq!(pacer.wait_ms("a", 2000, 0, 10_000), 0);
        // The next call forgets what lies ahead of it.
        pacer.record_call("a", 10_000);
        assert_eq!(pacer.wait_ms("a", 2000, 0, 10_500), 1500);
    }

    #[test]
    fn a_wait_longer_than_a_minute_is_never_slept_through() {
        let slow = vec![model("a", false)];
        let plan = simple(&slow, &book_none(), Preference::Quality);
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.observe("a", &minute_left(None, Some(0), 90));
        let mut asked = 0;
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            asked += 1;
            ok("x")
        });
        assert!(clock.sleeps.borrow().is_empty());
        assert_eq!(asked, 0);
        let sentence = result.value.unwrap_err();
        assert!(
            sentence.starts_with("Every connected model has to pause before its next request."),
            "{sentence}"
        );
        assert!(
            sentence.contains("A is ready again in 2 min."),
            "{sentence}"
        );
        assert!(sentence.contains("Try again then"), "{sentence}");

        // With another model to ask, the request goes there instead of waiting.
        let models = vec![model("a", false), model("b", false)];
        let plan = simple(
            &models,
            &book(&[("a", 0.9), ("b", 0.4)]),
            Preference::Quality,
        );
        let mut pacer = Pacer::new();
        pacer.observe("a", &minute_left(None, Some(0), 90));
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("x")
        });
        assert!(clock.sleeps.borrow().is_empty());
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "b");
        assert!(
            report.why.contains("A had to wait 2 min first"),
            "{}",
            report.why
        );
    }

    fn run_retrying(
        plan: &Plan,
        clock: &FakeClock,
        retries: u32,
        script: &mut dyn FnMut(&ModelEntry) -> Result<Success<&'static str>, Failure>,
    ) -> RunResult<&'static str> {
        let need = need();
        run(
            &RunInput {
                plan,
                need: &need,
                cooldowns: &Cooldowns::new(),
                clock,
                retries,
            },
            &mut Pacer::new(),
            script,
        )
    }

    #[test]
    fn a_timeout_or_server_error_is_retried_on_the_same_model_up_to_the_setting() {
        let plan = simple(&[model("a", false)], &book_none(), Preference::Quality);
        let flaky = |calls: &mut u32| {
            *calls += 1;
            match *calls {
                1 => Err(Failure::ProviderError(503)),
                2 => Err(Failure::Timeout),
                _ => ok("x"),
            }
        };

        let clock = FakeClock::new();
        let mut calls = 0;
        let result = run_retrying(&plan, &clock, 2, &mut |_| flaky(&mut calls));
        assert_eq!(calls, 3);
        assert_eq!(*clock.sleeps.borrow(), [1000, 2000]);
        let outcomes: Vec<&str> = result.attempts.iter().map(|a| a.outcome).collect();
        assert_eq!(outcomes, ["error", "timeout", "ok"]);
        assert_eq!(result.report.unwrap().model_id, "a");
        assert!(result.cooldown_changes.is_empty());

        // One retry is not enough for this model, and the run says so in a sentence.
        let clock = FakeClock::new();
        let mut calls = 0;
        let result = run_retrying(&plan, &clock, 1, &mut |_| flaky(&mut calls));
        assert_eq!(calls, 2);
        assert!(result.value.is_err());

        // With the setting at zero nothing is asked twice.
        let clock = FakeClock::new();
        let mut calls = 0;
        let result = run_retrying(&plan, &clock, 0, &mut |_| flaky(&mut calls));
        assert_eq!(calls, 1);
        assert!(result.value.is_err());
        assert!(clock.sleeps.borrow().is_empty());
    }

    #[test]
    fn a_failure_that_is_not_passing_is_not_retried() {
        let plan = simple(&[model("a", false)], &book_none(), Preference::Quality);
        for failure in [
            Failure::Transport("down".into()),
            Failure::ProviderError(404),
            Failure::RequestRejected("no".into()),
            Failure::RateLimited {
                retry_after_seconds: Some(5),
            },
        ] {
            let clock = FakeClock::new();
            let mut calls = 0;
            let result = run_retrying(&plan, &clock, 3, &mut |_| {
                calls += 1;
                Err(failure.clone())
            });
            assert_eq!(calls, 1, "{failure:?}");
            assert!(result.value.is_err());
        }
    }

    #[test]
    fn a_short_pacing_wait_is_slept_through_the_clock() {
        let models = [model("a", false)];
        let mut slow = models.to_vec();
        slow[0].min_interval_ms = 25_000;
        let plan = simple(&slow, &book_none(), Preference::Quality);
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.record_call("a", clock.now_ms() - 2000);
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("x")
        });
        // the long interval is cut to the cap, and the route says what the wait was for
        assert_eq!(*clock.sleeps.borrow(), [1000]);
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "a");
        assert!(
            report
                .why
                .contains("It waited 1 s to keep a steady pace with Groq."),
            "{}",
            report.why
        );
    }

    #[test]
    fn a_wait_for_the_providers_limit_is_slept_and_named_in_the_reason() {
        let mut models = vec![model("a", false)];
        models[0].min_interval_ms = 25_000;
        let plan = simple(&models, &book_none(), Preference::Quality);
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.record_call("a", clock.now_ms() - 100);
        // too little left for this request, renewing in 6 seconds
        pacer.observe("a", &minute_left(Some(5), Some(100), 6));
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("x")
        });
        assert_eq!(*clock.sleeps.borrow(), [6000]);
        let report = result.report.unwrap();
        assert!(
            report
                .why
                .contains("It waited 6 s for Groq's per-minute limit."),
            "{}",
            report.why
        );

        // enough left: no wait at all, whatever the profile's interval says
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.record_call("a", clock.now_ms() - 100);
        pacer.observe("a", &minute_left(Some(5), Some(5000), 6));
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("x")
        });
        assert!(clock.sleeps.borrow().is_empty());
        assert!(!result.report.unwrap().why.contains("waited"));
    }

    #[test]
    fn a_long_wait_moves_to_the_next_model_in_the_same_band() {
        let models = vec![model("a", false), model("b", false), model("c", false)];
        let plan = simple(
            &models,
            &book(&[("a", 0.90), ("b", 0.88), ("c", 0.40)]),
            Preference::Quality,
        );
        assert_eq!(order(&plan), ["a", "b", "c"]);
        assert_eq!(plan.candidates[0].band, plan.candidates[1].band);
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.observe("a", &minute_left(None, Some(0), 29));
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("x")
        });
        assert!(clock.sleeps.borrow().is_empty());
        let report = result.report.unwrap();
        assert_eq!(report.model_id, "b");
        assert!(report
            .why
            .contains("A had to wait 29 s first, so this model went ahead."));
        assert!(!report.why.contains("took over"));
    }

    #[test]
    fn a_long_wait_with_no_band_mate_is_taken_because_quality_comes_first() {
        let models = vec![model("a", false), model("b", false)];
        let plan = simple(
            &models,
            &book(&[("a", 0.9), ("b", 0.4)]),
            Preference::Quality,
        );
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.observe("a", &minute_left(None, Some(0), 20));
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            ok("x")
        });
        assert_eq!(*clock.sleeps.borrow(), [20_000]);
        assert_eq!(result.report.unwrap().model_id, "a");
    }

    #[test]
    fn a_deferred_model_is_still_tried_after_its_band_mate_fails() {
        let models = vec![model("a", false), model("b", false)];
        let plan = simple(
            &models,
            &book(&[("a", 0.9), ("b", 0.9)]),
            Preference::Quality,
        );
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        pacer.observe("a", &minute_left(None, Some(0), 30));
        let mut calls = Vec::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            calls.push(model.id.clone());
            if model.id == "b" {
                Err(Failure::Unauthorized)
            } else {
                ok("a after waiting")
            }
        });
        assert_eq!(calls, ["b", "a"]);
        assert_eq!(*clock.sleeps.borrow(), [30_000]);
        assert_eq!(result.report.unwrap().model_id, "a");
    }

    #[test]
    fn the_retry_is_skipped_when_pacing_would_make_it_wait_too_long() {
        let models = vec![model("a", false), model("b", false)];
        let plan = simple(
            &models,
            &book(&[("a", 0.9), ("b", 0.4)]),
            Preference::Quality,
        );
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        // one request a minute: a second call to the same model would wait a whole minute
        pacer.set_per_minute("a", Some(1));
        let mut calls = Vec::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            calls.push(model.id.clone());
            if model.id == "a" {
                Err(Failure::FailedCheck("bad".into()))
            } else {
                ok("b")
            }
        });
        assert_eq!(calls, ["a", "b"]);
        assert_eq!(result.report.unwrap().model_id, "b");
    }

    // ---- sentences -----------------------------------------------------------------

    fn skip(kind: SkipKind, name: &str, reason: &str, wait: Option<u64>) -> Skipped {
        Skipped {
            model_id: name.to_lowercase(),
            name: name.to_string(),
            kind,
            reason: reason.to_string(),
            wait_seconds: wait,
        }
    }

    #[test]
    fn empty_pool_sentences() {
        assert_eq!(
            empty_pool_sentence(&[]),
            "No models are connected yet. Open Models, add a free connection or start a model on this PC, then try again."
        );
        assert_eq!(
            empty_pool_sentence(&[skip(SkipKind::Disabled, "A", "A is switched off.", None)]),
            "Every model is switched off. Turn one on in Models and try again."
        );
        assert_eq!(
            empty_pool_sentence(&[skip(SkipKind::NeedsKey, "A", "x", None)]),
            "Every connected model still needs a key. Add a key in Models, or start a model on this PC, then try again."
        );
        assert_eq!(
            empty_pool_sentence(&[skip(SkipKind::Offline, "A", "x", None)]),
            "Every model is offline right now. Check your internet connection or start a model on this PC, then try again."
        );
        assert_eq!(
            empty_pool_sentence(&[skip(SkipKind::ContextTooSmall, "A", "x", None)]),
            "This request is too large for any connected model. Choose fewer sources or shorter material and try again."
        );
    }

    #[test]
    fn the_allowance_sentence_matches_the_spec_example() {
        assert_eq!(
            empty_pool_sentence(&[skip(SkipKind::AllowanceEmpty, "Groq", "x", Some(7800))]),
            "Every connected model has used today's free allowance. Groq resets in 2 h 10 min. Add another free connection in Models, or start a model on this PC."
        );
    }

    #[test]
    fn cooling_and_mixed_sentences_list_the_soonest_waits_first() {
        let cooling = [
            skip(SkipKind::Cooling, "Slow", "x", Some(1800)),
            skip(SkipKind::Cooling, "Quick", "x", Some(45)),
        ];
        assert_eq!(
            empty_pool_sentence(&cooling),
            "Every connected model is taking a break. Quick resets in 45 s. Slow resets in 30 min. Add another free connection in Models, or start a model on this PC."
        );
        let both = [
            skip(SkipKind::Cooling, "A", "x", Some(60)),
            skip(SkipKind::AllowanceEmpty, "B", "x", None),
        ];
        assert!(empty_pool_sentence(&both)
            .starts_with("Every connected model is taking a break or has used its free allowance. A resets in 1 min."));
        let mixed = [
            skip(SkipKind::Disabled, "A", "A is switched off.", None),
            skip(
                SkipKind::NeedsKey,
                "B",
                "B needs a key. Add one in Models.",
                None,
            ),
        ];
        assert_eq!(
            empty_pool_sentence(&mixed),
            "No connected model can take this request right now. A is switched off. B needs a key. Add one in Models. Open Models to switch one on or add a key, add a free connection, or start a model on this PC."
        );
    }

    #[test]
    fn run_with_an_empty_pool_returns_the_sentence_and_no_report() {
        let models = [model("a", false)];
        let mut states = HashMap::new();
        states.insert("a".to_string(), ModelState::NeedsKey);
        let plan = make_plan(
            &models,
            &book_none(),
            Preference::Quality,
            &need(),
            &Cooldowns::new(),
            &states,
        );
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let mut called = false;
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            called = true;
            ok("never")
        });
        assert!(!called);
        assert!(result.report.is_none());
        assert_eq!(
            result.value.unwrap_err(),
            "Every connected model still needs a key. Add a key in Models, or start a model on this PC, then try again."
        );
        assert!(result.events.is_empty());
    }

    #[test]
    fn when_every_candidate_fails_the_sentence_gives_reasons_and_the_first_return() {
        let models = [model("a", false), model("b", false)];
        let plan = simple(
            &models,
            &book(&[("a", 0.9), ("b", 0.7)]),
            Preference::Quality,
        );
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |model| {
            if model.id == "a" {
                Err(Failure::RateLimited {
                    retry_after_seconds: Some(130),
                })
            } else {
                Err(Failure::QuotaExhausted {
                    resets_at: Some(NOW + 7800),
                })
            }
        });
        assert!(result.report.is_none());
        let message = result.value.unwrap_err();
        assert!(message.starts_with("None of the connected models could answer this time. "));
        assert!(message.contains(
            &Failure::RateLimited {
                retry_after_seconds: Some(130)
            }
            .sentence("A")
        ));
        assert!(message.contains("A is the first to come back, in 3 min. Try again then, or add another free connection in Models, or start a model on this PC."));
        assert_eq!(result.attempts.len(), 2);
        assert_eq!(result.cooldown_changes.len(), 2);
        assert!(!message.contains("took over"));
    }

    #[test]
    fn when_nothing_cools_down_the_sentence_says_to_try_again() {
        let models = [model("a", false)];
        let plan = simple(&models, &book_none(), Preference::Quality);
        let clock = FakeClock::new();
        let mut pacer = Pacer::new();
        let result = run_with(&plan, &clock, &mut pacer, &Cooldowns::new(), &mut |_| {
            Err(Failure::Timeout)
        });
        let message = result.value.unwrap_err();
        assert!(message.ends_with(
            "Try again in a moment. If it keeps happening, add another free connection in Models, or start a model on this PC."
        ));
        assert_eq!(result.events[0].outcome, "failed");
    }

    #[test]
    fn durations_read_as_short_words() {
        assert_eq!(duration_phrase(0), "1 s");
        assert_eq!(duration_phrase(45), "45 s");
        assert_eq!(duration_phrase(60), "1 min");
        assert_eq!(duration_phrase(61), "2 min");
        assert_eq!(duration_phrase(3600), "1 h");
        assert_eq!(duration_phrase(7800), "2 h 10 min");
    }

    #[test]
    fn the_system_clock_moves_forward() {
        let clock = SystemClock;
        let before = clock.now_ms();
        clock.sleep_ms(2);
        assert!(clock.now_ms() >= before + 2);
    }

    // ---- why no model answered -----------------------------------------------------

    fn unavailable_of(
        models: &[ModelEntry],
        states: &HashMap<String, ModelState>,
        cooldowns: &Cooldowns,
        pacer: &mut Pacer,
        failure: Option<Failure>,
    ) -> Unavailable {
        let plan = make_plan(
            models,
            &book_none(),
            Preference::Quality,
            &need(),
            cooldowns,
            states,
        );
        let clock = FakeClock::new();
        let result = run_with(&plan, &clock, pacer, cooldowns, &mut |_| match &failure {
            Some(failure) => Err(failure.clone()),
            None => ok("x"),
        });
        assert_eq!(result.value.is_err(), result.unavailable.is_some());
        result.unavailable.unwrap_or(Unavailable {
            reason: UnavailableReason::AllFailed,
            next_ready_at: Some(0),
        })
    }

    #[test]
    fn a_run_without_an_answer_says_which_of_four_reasons_applies() {
        let one = [model("a", false)];
        let two = [model("a", false), model("b", false)];
        let none = HashMap::new();
        let free = Cooldowns::new();

        // no model has a key, or its runtime is not running
        let keyless = HashMap::from([("a".to_string(), ModelState::NeedsKey)]);
        let found = unavailable_of(&one, &keyless, &free, &mut Pacer::new(), None);
        assert_eq!(found.reason, UnavailableReason::NeedsSetup);
        assert_eq!(found.reason.as_str(), "needs-setup");
        assert_eq!(found.next_ready_at, None);
        let offline = HashMap::from([("a".to_string(), ModelState::Offline)]);
        let found = unavailable_of(&one, &offline, &free, &mut Pacer::new(), None);
        assert_eq!(found.reason, UnavailableReason::NeedsSetup);
        let nothing = unavailable_of(&[], &none, &free, &mut Pacer::new(), None);
        assert_eq!(nothing.reason, UnavailableReason::NeedsSetup);

        // every usable model is switched off
        let mut off = two.to_vec();
        off.iter_mut().for_each(|entry| entry.enabled = false);
        let found = unavailable_of(&off, &none, &free, &mut Pacer::new(), None);
        assert_eq!(found.reason.as_str(), "no-models");
        assert_eq!(found.next_ready_at, None);
        // a switched-off model beside one that has no key still leaves nothing to use
        let mixed = HashMap::from([("b".to_string(), ModelState::NeedsKey)]);
        let pair = [off[0].clone(), model("b", false)];
        let found = unavailable_of(&pair, &mixed, &free, &mut Pacer::new(), None);
        assert_eq!(found.reason, UnavailableReason::NoModels);

        // every usable model is resting: the earliest return is named
        let mut resting = Cooldowns::new();
        for (id, until) in [("a", NOW + 90), ("b", NOW + 40)] {
            resting.apply(&CooldownChange::Set {
                model_id: id.to_string(),
                until,
                reason: "x".to_string(),
                failures: 1,
            });
        }
        let found = unavailable_of(&two, &none, &resting, &mut Pacer::new(), None);
        assert_eq!(found.reason.as_str(), "all-resting");
        assert_eq!(found.next_ready_at, Some(NOW + 40));
        // a pause longer than a call may sit through counts as resting too
        let mut pacer = Pacer::new();
        pacer.observe("a", &minute_left(None, Some(0), 90));
        let found = unavailable_of(&one, &none, &free, &mut pacer, None);
        assert_eq!(found.reason, UnavailableReason::AllResting);
        assert_eq!(found.next_ready_at, Some(NOW + 90));

        // every model was asked and each failed
        let found = unavailable_of(
            &two,
            &none,
            &free,
            &mut Pacer::new(),
            Some(Failure::Timeout),
        );
        assert_eq!(found.reason.as_str(), "all-failed");
        assert_eq!(found.next_ready_at, None);
        let limited = Failure::RateLimited {
            retry_after_seconds: Some(130),
        };
        let found = unavailable_of(&two, &none, &free, &mut Pacer::new(), Some(limited));
        assert_eq!(found.reason, UnavailableReason::AllFailed);
        assert_eq!(found.next_ready_at, Some(NOW + 130));

        // an answer leaves nothing to explain
        let plan = simple(&one, &book_none(), Preference::Quality);
        let result = run_with(
            &plan,
            &FakeClock::new(),
            &mut Pacer::new(),
            &free,
            &mut |_| ok("x"),
        );
        assert!(result.unavailable.is_none());
    }

    // ---- plain words ---------------------------------------------------------------

    /// What a learner must never meet in a sentence: a status code, or the words of a
    /// developer. The word "key" is allowed.
    fn jargon_in(sentence: &str) -> Option<String> {
        let lower = sentence.to_lowercase();
        let words: Vec<&str> = lower
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        if let Some(code) = words
            .iter()
            .find(|word| word.len() >= 3 && word.chars().all(|ch| ch.is_ascii_digit()))
        {
            return Some(format!("the code {code}"));
        }
        for banned in ["http", "endpoint", "token"] {
            if lower.contains(banned) {
                return Some(format!("the word {banned}"));
            }
        }
        words.contains(&"api").then(|| "the word API".to_string())
    }

    #[test]
    fn the_scan_for_jargon_catches_codes_and_developer_words() {
        for bad in [
            "The provider answered 429.",
            "HTTP trouble.",
            "Check the endpoint.",
            "Too many tokens.",
            "The API said no.",
        ] {
            assert!(jargon_in(bad).is_some(), "{bad}");
        }
        for good in [
            "Groq did not accept the saved key.",
            "It can be used again in about 30 seconds.",
            "It resets in 2 h 10 min.",
        ] {
            assert_eq!(jargon_in(good), None, "{good}");
        }
    }

    #[test]
    fn every_failure_and_every_skip_reason_is_plain_language() {
        let details = "HTTP 429 token API endpoint 503 curl: (7)".to_string();
        let failures = vec![
            Failure::RateLimited {
                retry_after_seconds: Some(1),
            },
            Failure::RateLimited {
                retry_after_seconds: Some(45),
            },
            Failure::RateLimited {
                retry_after_seconds: Some(130),
            },
            Failure::RateLimited {
                retry_after_seconds: Some(7200),
            },
            Failure::RateLimited {
                retry_after_seconds: None,
            },
            Failure::QuotaExhausted {
                resets_at: Some(NOW + 600),
            },
            Failure::QuotaExhausted { resets_at: None },
            Failure::CreditsExhausted,
            Failure::Unauthorized,
            Failure::ModelUnavailable,
            Failure::RequestRejected(details.clone()),
            Failure::ProviderError(500),
            Failure::ProviderError(503),
            Failure::Timeout,
            Failure::Transport(details.clone()),
            Failure::FailedCheck(details),
        ];
        for failure in &failures {
            for name in ["Groq 120B", "Llama on this PC"] {
                let sentence = failure.sentence(name);
                assert_eq!(jargon_in(&sentence), None, "{failure:?}: {sentence}");
            }
        }

        // Every way the plan can leave a model out, with and without a known wait.
        let mut models: Vec<ModelEntry> = [
            "off", "keyless", "away", "resting", "waiting", "drained", "spent", "small",
        ]
        .iter()
        .map(|id| model(id, false))
        .collect();
        models[0].enabled = false;
        models[7].context_window = Some(1000);
        let states = HashMap::from([
            ("keyless".to_string(), ModelState::NeedsKey),
            ("away".to_string(), ModelState::Offline),
            ("waiting".to_string(), ModelState::Cooling),
        ]);
        let mut cooldowns = Cooldowns::new();
        cooldowns.apply(&CooldownChange::Set {
            model_id: "resting".to_string(),
            until: NOW + 90,
            reason: "x".to_string(),
            failures: 1,
        });
        let shelf = Book {
            empty: vec!["drained".to_string(), "spent".to_string()],
            blocked: HashMap::from([("drained".to_string(), NOW + 7800)]),
            ..Book::default()
        };
        let plan = make_plan(
            &models,
            &shelf,
            Preference::Quality,
            &need(),
            &cooldowns,
            &states,
        );
        let kinds: Vec<SkipKind> = plan.skipped.iter().map(|skip| skip.kind).collect();
        for kind in [
            SkipKind::Disabled,
            SkipKind::NeedsKey,
            SkipKind::Offline,
            SkipKind::Cooling,
            SkipKind::AllowanceEmpty,
            SkipKind::ContextTooSmall,
        ] {
            assert!(kinds.contains(&kind), "{kind:?} was not produced");
        }
        for skip in &plan.skipped {
            assert_eq!(jargon_in(&skip.reason), None, "{}", skip.reason);
            assert_eq!(
                jargon_in(&empty_pool_sentence(std::slice::from_ref(skip))),
                None,
                "{}",
                skip.reason
            );
        }
        let together = empty_pool_sentence(&plan.skipped);
        assert_eq!(jargon_in(&together), None, "{together}");

        // The sentence for a run in which every model failed.
        let clock = FakeClock::new();
        let tried = [model("a", false), model("b", false)];
        let plan = simple(&tried, &book_none(), Preference::Quality);
        for failure in failures {
            let result = run_with(
                &plan,
                &clock,
                &mut Pacer::new(),
                &Cooldowns::new(),
                &mut |_| Err(failure.clone()),
            );
            let message = result.value.unwrap_err();
            assert_eq!(jargon_in(&message), None, "{failure:?}: {message}");
        }
    }
}

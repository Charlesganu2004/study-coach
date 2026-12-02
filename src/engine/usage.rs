//! The usage ledger and the meters that report requests, tokens and context for each model.
//!
//! The ledger knows nothing about providers. It counts what the app sends, keeps the
//! limits it is told about (the provider's own headers or key status, documented
//! allowances, limits observed when a provider refused) and answers how much is left.
//! Day windows roll over at a reset time the caller supplies for each model.

use std::collections::{BTreeMap, VecDeque};

use serde_json::{json, Map, Value};

use super::types::{
    Allowance, Basis, Headroom, Left, LimitSnapshot, Location, MeterState, ModelEntry, Task,
    UsageEvent, Window,
};

/// Most recent events kept in memory and in `usage.json`.
pub const MAX_EVENTS: usize = 200;
/// Most models kept in memory and in `usage.json`. The least recently used one makes room.
pub const MAX_MODELS: usize = 64;
/// `usage.json` must be smaller than this many bytes.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// How many recent events `usage_json` returns.
pub const RECENT_IN_REPLY: usize = 50;

const MAX_ID_CHARS: usize = 128;
const MAX_REASON_CHARS: usize = 240;
const MAX_LIMITS_PER_MODEL: usize = 16;
const MAX_MINUTE_ENTRIES: usize = 1024;
const DAY_SECONDS: u64 = 86_400;
const MINUTE_SECONDS: u64 = 60;
const FORMAT_VERSION: u64 = 1;

/// What an allowance counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Resource {
    Requests,
    Tokens,
}

impl Resource {
    /// The string form used on disk.
    pub fn as_str(self) -> &'static str {
        match self {
            Resource::Requests => "requests",
            Resource::Tokens => "tokens",
        }
    }

    /// The resource for a string form, or `None`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "requests" => Some(Resource::Requests),
            "tokens" => Some(Resource::Tokens),
            _ => None,
        }
    }
}

/// One allowance as the meters show it, with how much of it has been used in its window.
#[derive(Clone, Debug, PartialEq)]
pub struct Meter {
    pub allowance: Allowance,
    pub used: u64,
}

/// Everything the app shows for one model.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelMeter {
    pub requests: Meter,
    pub tokens: Meter,
    /// The tightest known allowance decides: Low under 20 percent left, Critical under
    /// 5 percent, Empty at zero or while the model is blocked, Unknown with no known limit.
    pub state: MeterState,
    /// Share left (0 to 1) of the tightest allowance with a known limit.
    pub fraction: Option<f64>,
    /// Share left (0 to 1) of the tightest known allowance that covers the whole day. A
    /// per-minute window never counts here: it refills in a minute and says nothing about
    /// what is left today.
    pub day_fraction: Option<f64>,
    /// Share left (0 to 1) of the tightest known per-minute allowance, and when it refills.
    pub minute_fraction: Option<f64>,
    pub minute_resets_at: Option<u64>,
    /// When the model can be used again, set only while the state is Empty and a time is known.
    pub available_at: Option<u64>,
    pub note: Option<String>,
}

/// The state of all enabled models together, with one sentence for a learner.
#[derive(Clone, Debug, PartialEq)]
pub struct Overall {
    pub state: MeterState,
    pub headline: String,
    /// Mean share left across models whose limit is known, 0 to 100.
    pub percent_left: Option<u8>,
    /// How many of the usable models are not used up right now.
    pub models_ready: usize,
    /// How many models can be used at all: switched on, and with a key or on this PC.
    pub models_total: usize,
    /// Unix seconds when the first used-up model comes back, when that is known.
    pub next_reset_at: Option<u64>,
}

#[derive(Clone, Debug)]
struct StoredLimit {
    resource: Resource,
    allowance: Allowance,
    observed_at: u64,
    used_at_observation: u64,
}

#[derive(Clone, Debug, Default)]
struct ModelLedger {
    day_anchor: u64,
    day_resets_at: u64,
    day_requests: u64,
    day_input: u64,
    day_output: u64,
    blocked_until: Option<u64>,
    last_used: u64,
    minute: VecDeque<(u64, u64)>,
    limits: Vec<StoredLimit>,
}

struct Counts {
    minute_requests: u64,
    minute_tokens: u64,
    minute_first: Option<u64>,
    day_requests: u64,
    day_input: u64,
    day_output: u64,
}

impl Counts {
    fn used(&self, resource: Resource, window: Window) -> u64 {
        match (resource, window) {
            (Resource::Requests, Window::Minute) => self.minute_requests,
            (Resource::Tokens, Window::Minute) => self.minute_tokens,
            (Resource::Requests, Window::Day) => self.day_requests,
            (Resource::Tokens, Window::Day) => self.day_input + self.day_output,
        }
    }
}

struct Candidate {
    allowance: Allowance,
    used: u64,
}

/// The next day boundary after `now` for windows that start at `anchor` and repeat daily.
fn next_reset(anchor: u64, now: u64) -> u64 {
    let day = i128::from(DAY_SECONDS);
    let passed = (i128::from(now) - i128::from(anchor)).div_euclid(day);
    (i128::from(anchor) + (passed + 1) * day) as u64
}

fn basis_rank(basis: Basis) -> u8 {
    match basis {
        Basis::Provider => 0,
        Basis::Observed => 1,
        Basis::Documented => 2,
        Basis::Counted => 3,
    }
}

fn state_rank(state: MeterState) -> u8 {
    match state {
        MeterState::Empty => 0,
        MeterState::Critical => 1,
        MeterState::Low => 2,
        MeterState::Ok => 3,
        MeterState::Unknown => 4,
    }
}

/// The state for a share of an allowance left: Empty at zero, Critical under 5 percent,
/// Low under 20 percent. Compared in whole numbers so 20 percent exactly is still Ok.
fn state_for_amounts(remaining: u64, limit: u64) -> MeterState {
    let (remaining, limit) = (u128::from(remaining), u128::from(limit));
    if remaining == 0 || limit == 0 {
        MeterState::Empty
    } else if remaining * 100 < limit * 5 {
        MeterState::Critical
    } else if remaining * 100 < limit * 20 {
        MeterState::Low
    } else {
        MeterState::Ok
    }
}

fn state_for_fraction(fraction: f64) -> MeterState {
    if fraction <= 0.0 {
        MeterState::Empty
    } else if fraction < 0.05 {
        MeterState::Critical
    } else if fraction < 0.20 {
        MeterState::Low
    } else {
        MeterState::Ok
    }
}

fn allowance_state(allowance: &Allowance) -> MeterState {
    match (allowance.limit, allowance.remaining) {
        (Some(limit), Some(remaining)) => state_for_amounts(remaining.min(limit), limit),
        (Some(0), None) | (None, Some(0)) => MeterState::Empty,
        _ => MeterState::Unknown,
    }
}

fn allowance_fraction(allowance: &Allowance) -> Option<f64> {
    match (allowance.limit, allowance.remaining) {
        (Some(limit), Some(remaining)) if limit > 0 => {
            Some(remaining.min(limit) as f64 / limit as f64)
        }
        (Some(0), _) | (None, Some(0)) => Some(0.0),
        _ => None,
    }
}

fn compare_candidates(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    let by_basis = basis_rank(a.allowance.basis).cmp(&basis_rank(b.allowance.basis));
    by_basis.then_with(|| {
        let (fa, fb) = (
            allowance_fraction(&a.allowance),
            allowance_fraction(&b.allowance),
        );
        match (fa, fb) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    })
}

/// A short wait in words: seconds under a minute, otherwise as `format_wait`.
fn format_short_wait(seconds: u64) -> String {
    if seconds < 60 {
        format!("{} s", seconds.max(1))
    } else {
        format_wait(seconds)
    }
}

/// A length of time for a learner: "a moment", "7 min", "2 h 10 min", "1 d 3 h".
/// Rounds up to the next whole minute, so a wait is never understated.
pub fn format_wait(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    if minutes == 0 {
        return "a moment".to_string();
    }
    if minutes < 60 {
        return format!("{minutes} min");
    }
    let (hours, rest) = (minutes / 60, minutes % 60);
    if hours < 24 {
        return if rest == 0 {
            format!("{hours} h")
        } else {
            format!("{hours} h {rest} min")
        };
    }
    let (days, rest_hours) = (hours / 24, hours % 24);
    if rest_hours == 0 {
        format!("{days} d")
    } else {
        format!("{days} d {rest_hours} h")
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl ModelLedger {
    fn new(anchor: u64) -> Self {
        ModelLedger {
            day_anchor: anchor,
            ..ModelLedger::default()
        }
    }

    /// Moves the counters to the day window that contains `now`, zeroing them when a day
    /// boundary has passed, and forgets minute entries and limits that no longer apply.
    fn roll(&mut self, now: u64) {
        let next = next_reset(self.day_anchor, now);
        if self.day_resets_at != next {
            self.day_resets_at = next;
            self.day_requests = 0;
            self.day_input = 0;
            self.day_output = 0;
        }
        while self
            .minute
            .front()
            .is_some_and(|(at, _)| at + MINUTE_SECONDS <= now)
        {
            self.minute.pop_front();
        }
        self.limits.retain(|stored| match stored.allowance.basis {
            Basis::Provider => stored.allowance.resets_at.is_none_or(|resets| resets > now),
            Basis::Observed => !observed_expired(stored, now),
            Basis::Documented | Basis::Counted => true,
        });
    }

    /// The counters as they stand at `now`, without changing anything.
    fn counts(&self, now: u64) -> Counts {
        let in_day = self.day_resets_at == next_reset(self.day_anchor, now);
        let live: Vec<&(u64, u64)> = self
            .minute
            .iter()
            .filter(|(at, _)| *at <= now && at + MINUTE_SECONDS > now)
            .collect();
        Counts {
            minute_requests: live.len() as u64,
            minute_tokens: live.iter().map(|(_, tokens)| tokens).sum(),
            minute_first: live.iter().map(|(at, _)| *at).min(),
            day_requests: if in_day { self.day_requests } else { 0 },
            day_input: if in_day { self.day_input } else { 0 },
            day_output: if in_day { self.day_output } else { 0 },
        }
    }

    fn counted_candidate(&self, resource: Resource, counts: &Counts, now: u64) -> Candidate {
        Candidate {
            allowance: Allowance {
                window: Window::Day,
                limit: None,
                remaining: None,
                resets_at: Some(next_reset(self.day_anchor, now)),
                basis: Basis::Counted,
            },
            used: counts.used(resource, Window::Day),
        }
    }

    /// The allowance a stored limit stands for at `now`, or `None` when it has expired or
    /// says nothing usable. Documented and observed limits are counted against what the
    /// ledger has seen; a provider's own remaining figure is trusted as it was reported.
    fn candidate(&self, stored: &StoredLimit, counts: &Counts, now: u64) -> Option<Candidate> {
        let given = &stored.allowance;
        let used = counts.used(stored.resource, given.window);
        let computed_reset = match given.window {
            Window::Day => Some(next_reset(self.day_anchor, now)),
            Window::Minute => counts.minute_first.map(|first| first + MINUTE_SECONDS),
        };
        let (limit, remaining, resets_at) = match given.basis {
            Basis::Provider => {
                let expired = match given.resets_at {
                    Some(resets) => resets <= now,
                    None => match given.window {
                        Window::Day => {
                            next_reset(self.day_anchor, stored.observed_at)
                                != next_reset(self.day_anchor, now)
                        }
                        Window::Minute => stored.observed_at + MINUTE_SECONDS <= now,
                    },
                };
                if expired {
                    return None;
                }
                let remaining = match (given.remaining, given.limit) {
                    (Some(remaining), _) if given.window == Window::Day => {
                        remaining.saturating_sub(used.saturating_sub(stored.used_at_observation))
                    }
                    (Some(remaining), _) => remaining,
                    (None, Some(limit)) => limit.saturating_sub(used),
                    (None, None) => return None,
                };
                let remaining = given.limit.map_or(remaining, |limit| remaining.min(limit));
                (given.limit, remaining, given.resets_at.or(computed_reset))
            }
            Basis::Observed | Basis::Documented => {
                if given.basis == Basis::Observed && observed_expired(stored, now) {
                    return None;
                }
                let limit = given.limit?;
                let resets = given
                    .resets_at
                    .filter(|resets| *resets > now)
                    .or(computed_reset);
                (Some(limit), limit.saturating_sub(used), resets)
            }
            Basis::Counted => return None,
        };
        Some(Candidate {
            allowance: Allowance {
                window: given.window,
                limit,
                remaining: Some(remaining),
                resets_at,
                basis: given.basis,
            },
            used,
        })
    }

    /// For one resource, the most trustworthy allowance of each window (the tighter one
    /// when two share a basis).
    fn winners(&self, resource: Resource, counts: &Counts, now: u64) -> Vec<Candidate> {
        [Window::Minute, Window::Day]
            .into_iter()
            .filter_map(|window| {
                self.limits
                    .iter()
                    .filter(|stored| {
                        stored.resource == resource && stored.allowance.window == window
                    })
                    .filter_map(|stored| self.candidate(stored, counts, now))
                    .min_by(compare_candidates)
            })
            .collect()
    }

    fn put_limit(
        &mut self,
        resource: Resource,
        allowance: Allowance,
        observed_at: u64,
        counts: &Counts,
    ) {
        let used_at_observation = counts.used(resource, allowance.window);
        self.limits.retain(|stored| {
            !(stored.resource == resource
                && stored.allowance.window == allowance.window
                && stored.allowance.basis == allowance.basis)
        });
        self.limits.push(StoredLimit {
            resource,
            allowance,
            observed_at,
            used_at_observation,
        });
    }
}

/// A refusal says little about the size of a window, so what it taught is kept for one
/// window only; the next refusal teaches it again.
fn observed_expired(stored: &StoredLimit, now: u64) -> bool {
    let window = match stored.allowance.window {
        Window::Minute => MINUTE_SECONDS,
        Window::Day => DAY_SECONDS,
    };
    stored.observed_at.saturating_add(window) <= now
}

/// Counts what each model used and what each model may still use.
#[derive(Clone, Debug, Default)]
pub struct UsageLedger {
    models: BTreeMap<String, ModelLedger>,
    events: VecDeque<UsageEvent>,
}

fn clean_id(model_id: &str) -> String {
    model_id.chars().take(MAX_ID_CHARS).collect()
}

impl UsageLedger {
    /// An empty ledger.
    pub fn new() -> Self {
        UsageLedger::default()
    }

    fn model_mut(&mut self, model_id: &str, now: u64) -> &mut ModelLedger {
        let id = clean_id(model_id);
        if !self.models.contains_key(&id) && self.models.len() >= MAX_MODELS {
            let oldest = self
                .models
                .iter()
                .min_by_key(|(_, ledger)| ledger.last_used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.models.remove(&oldest);
            }
        }
        let ledger = self.models.entry(id).or_insert_with(|| ModelLedger::new(0));
        ledger.roll(now);
        ledger
    }

    /// Sets the instant (Unix seconds) at which this model's daily window resets. Windows
    /// repeat every 24 hours from it, so one call is enough for good.
    pub fn set_day_anchor(&mut self, model_id: &str, anchor: u64, now: u64) {
        let ledger = self.model_mut(model_id, now);
        if ledger.day_anchor != anchor {
            ledger.day_anchor = anchor;
            ledger.roll(now);
        }
    }

    /// Stores the allowances of a snapshot, each under its own basis. Provider headers and
    /// key status carry `Basis::Provider`, documented limits `Basis::Documented`. A new
    /// allowance replaces the earlier one with the same resource, window and basis.
    /// Allowances with the counted basis, or with neither a limit nor a remaining figure,
    /// are ignored.
    pub fn apply_snapshot(&mut self, model_id: &str, snapshot: &LimitSnapshot) {
        let ledger = self.model_mut(model_id, snapshot.observed_at);
        let counts = ledger.counts(snapshot.observed_at);
        let sets = [
            (Resource::Requests, &snapshot.requests),
            (Resource::Tokens, &snapshot.tokens),
        ];
        for (resource, allowances) in sets {
            for allowance in allowances {
                let usable = allowance.basis != Basis::Counted
                    && (allowance.limit.is_some() || allowance.remaining.is_some());
                if usable {
                    ledger.put_limit(resource, allowance.clone(), snapshot.observed_at, &counts);
                }
            }
        }
        ledger.limits.truncate(MAX_LIMITS_PER_MODEL);
    }

    /// Notes that a provider refused a call after this many requests or tokens in the
    /// window, and keeps that count as an observed limit. Call it before `record` writes
    /// the refused call itself, so the count holds only calls that went through. Does
    /// nothing when nothing was used yet, because then the count says nothing about a limit.
    pub fn observe_refusal(
        &mut self,
        model_id: &str,
        resource: Resource,
        window: Window,
        now: u64,
        resets_at: Option<u64>,
    ) {
        let ledger = self.model_mut(model_id, now);
        let counts = ledger.counts(now);
        let used = counts.used(resource, window);
        if used == 0 {
            return;
        }
        let allowance = Allowance {
            window,
            limit: Some(used),
            remaining: Some(0),
            resets_at,
            basis: Basis::Observed,
        };
        ledger.put_limit(resource, allowance, now, &counts);
    }

    /// Marks a model as blocked until a Unix time: the meters report it as Empty until then.
    pub fn block_until(&mut self, model_id: &str, until: u64, now: u64) {
        self.model_mut(model_id, now).blocked_until = Some(until);
    }

    /// Counts one call and keeps it in the recent list.
    pub fn record(&mut self, event: &UsageEvent) {
        let tokens = event.input_tokens.saturating_add(event.output_tokens);
        let ledger = self.model_mut(&event.model_id, event.at);
        ledger.day_requests = ledger.day_requests.saturating_add(1);
        ledger.day_input = ledger.day_input.saturating_add(event.input_tokens);
        ledger.day_output = ledger.day_output.saturating_add(event.output_tokens);
        ledger.last_used = ledger.last_used.max(event.at);
        ledger.minute.push_back((event.at, tokens));
        while ledger.minute.len() > MAX_MINUTE_ENTRIES {
            ledger.minute.pop_front();
        }
        self.keep_event(event);
    }

    /// Keeps an attempt in the recent list without counting it against any allowance: a
    /// call that never reached the provider, or one it turned away for a bad key, used
    /// nothing of what the meters measure.
    pub fn record_uncounted(&mut self, event: &UsageEvent) {
        self.keep_event(event);
    }

    fn keep_event(&mut self, event: &UsageEvent) {
        let mut kept = event.clone();
        kept.model_id = clean_id(&event.model_id);
        kept.reason = event
            .reason
            .as_ref()
            .map(|reason| reason.chars().take(MAX_REASON_CHARS).collect());
        if !kept.ms.is_finite() || kept.ms < 0.0 {
            kept.ms = 0.0;
        }
        self.events.push_back(kept);
        while self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
    }

    /// The newest recorded events first, at most `count` of them.
    pub fn recent(&self, count: usize) -> Vec<&UsageEvent> {
        self.events.iter().rev().take(count).collect()
    }

    /// The meters for one model at `now`. A model the ledger has never seen reads as
    /// unknown with nothing used.
    pub fn meters(&self, model_id: &str, now: u64) -> ModelMeter {
        let empty = ModelLedger::new(0);
        let ledger = self.models.get(&clean_id(model_id)).unwrap_or(&empty);
        let counts = ledger.counts(now);
        let mut shown = Vec::new();
        let mut binding: Vec<(Resource, Candidate)> = Vec::new();
        for resource in [Resource::Requests, Resource::Tokens] {
            let mut winners = ledger.winners(resource, &counts, now);
            let pick = winners
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| compare_candidates(a, b))
                .map(|(index, _)| index);
            let chosen = match pick {
                Some(index) => {
                    let candidate = &winners[index];
                    Candidate {
                        allowance: candidate.allowance.clone(),
                        used: candidate.used,
                    }
                }
                None => ledger.counted_candidate(resource, &counts, now),
            };
            shown.push(Meter {
                allowance: chosen.allowance,
                used: chosen.used,
            });
            binding.extend(winners.drain(..).map(|candidate| (resource, candidate)));
        }
        let blocked = ledger.blocked_until.filter(|until| *until > now);
        let mut state = binding
            .iter()
            .map(|(_, candidate)| allowance_state(&candidate.allowance))
            .filter(|state| *state != MeterState::Unknown)
            .min_by_key(|state| state_rank(*state))
            .unwrap_or(MeterState::Unknown);
        let tightest = binding
            .iter()
            .filter_map(|(resource, candidate)| {
                allowance_fraction(&candidate.allowance)
                    .map(|fraction| (fraction, *resource, candidate))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let fraction_in = |window: Window| {
            binding
                .iter()
                .filter(|(_, candidate)| candidate.allowance.window == window)
                .filter_map(|(_, candidate)| {
                    allowance_fraction(&candidate.allowance)
                        .map(|fraction| (fraction, candidate.allowance.resets_at))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let mut day_fraction = fraction_in(Window::Day).map(|(fraction, _)| fraction);
        let minute = fraction_in(Window::Minute);
        let mut fraction = tightest.map(|(fraction, _, _)| fraction);
        if blocked.is_some() {
            state = MeterState::Empty;
            fraction = Some(0.0);
            day_fraction = Some(0.0);
        }
        let available_at = if state == MeterState::Empty {
            let resets = binding
                .iter()
                .filter(|(_, candidate)| allowance_state(&candidate.allowance) == MeterState::Empty)
                .filter_map(|(_, candidate)| candidate.allowance.resets_at);
            resets.chain(blocked).max()
        } else {
            None
        };
        let note = Self::note(state, available_at, now, tightest, &shown, &binding);
        let tokens = shown.remove(1);
        let requests = shown.remove(0);
        ModelMeter {
            requests,
            tokens,
            state,
            fraction,
            day_fraction,
            minute_fraction: minute.map(|(fraction, _)| fraction),
            minute_resets_at: minute.and_then(|(_, resets_at)| resets_at),
            available_at,
            note,
        }
    }

    fn note(
        state: MeterState,
        available_at: Option<u64>,
        now: u64,
        tightest: Option<(f64, Resource, &Candidate)>,
        shown: &[Meter],
        binding: &[(Resource, Candidate)],
    ) -> Option<String> {
        match state {
            MeterState::Empty => Some(match available_at {
                Some(at) => format!(
                    "Used up for now. It can be used again in {}.",
                    format_wait(at.saturating_sub(now))
                ),
                None => {
                    "Used up for now. Study Coach tries it again after a short wait.".to_string()
                }
            }),
            MeterState::Low | MeterState::Critical => {
                tightest.map(|(fraction, resource, candidate)| {
                    let what = match resource {
                        Resource::Requests => "requests",
                        Resource::Tokens => "tokens",
                    };
                    let when = match candidate.allowance.window {
                        Window::Day => "today",
                        Window::Minute => "this minute",
                    };
                    let percent = (fraction * 100.0).ceil().max(1.0) as u64;
                    format!("Only about {percent}% of the {what} allowed {when} is left.")
                })
            }
            MeterState::Unknown => Some(
                "Limit not published, so only the use counted by Study Coach is shown.".to_string(),
            ),
            MeterState::Ok => {
                let learned = shown
                    .iter()
                    .any(|meter| meter.allowance.basis == Basis::Observed)
                    || binding
                        .iter()
                        .any(|(_, candidate)| candidate.allowance.basis == Basis::Observed);
                learned.then(|| {
                    "This limit was learned when the service refused a request, so the real one may be higher."
                        .to_string()
                })
            }
        }
    }

    /// The state of all enabled models together. Models that are switched off, or that are
    /// cloud models with no saved key, are left out because they cannot be used.
    pub fn overall(&self, models: &[ModelEntry], now: u64) -> Overall {
        let usable: Vec<(&ModelEntry, ModelMeter)> = models
            .iter()
            .filter(|entry| entry.enabled && (entry.location == Location::ThisPc || entry.has_key))
            .map(|entry| (entry, self.meters(&entry.id, now)))
            .collect();
        if usable.is_empty() {
            return Overall {
                state: MeterState::Unknown,
                headline:
                    "No models are connected yet. Add a free connection in Models to get started."
                        .to_string(),
                percent_left: None,
                models_ready: 0,
                models_total: 0,
                next_reset_at: None,
            };
        }
        let known: Vec<f64> = usable
            .iter()
            .filter_map(|(_, meter)| meter.day_fraction)
            .collect();
        let mean = (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64);
        let state = mean.map_or(MeterState::Unknown, state_for_fraction);
        let percent_left = mean.map(|mean| (mean * 100.0).round().clamp(0.0, 100.0) as u8);
        let exhausted: Vec<&(&ModelEntry, ModelMeter)> = usable
            .iter()
            .filter(|(_, meter)| meter.state == MeterState::Empty)
            .collect();
        let mut headline = if !exhausted.is_empty() {
            Self::exhausted_headline(&exhausted, usable.len() - exhausted.len(), now)
        } else if state == MeterState::Unknown {
            let requests: u64 = usable.iter().map(|(_, meter)| meter.requests.used).sum();
            let (models, calls) = (
                usable.len(),
                plural(requests as usize, "request", "requests"),
            );
            format!(
                "The free allowance for your {} is not published, so Study Coach only counts what you use: {calls} today.",
                plural(models, "model", "models")
            )
        } else {
            let lead = match state {
                MeterState::Critical => "Almost out. About",
                MeterState::Low => "Running low. About",
                _ => "About",
            };
            let percent = percent_left.unwrap_or(0);
            let mut text = format!(
                "{lead} {percent}% of today's free allowance is left across {}.",
                plural(known.len(), "model", "models")
            );
            let unpublished = usable.len() - known.len();
            if unpublished > 0 {
                text.push_str(&format!(
                    " {} no published limit.",
                    if unpublished == 1 {
                        "1 other model has".to_string()
                    } else {
                        format!("{unpublished} other models have")
                    }
                ));
            }
            text
        };
        if exhausted.is_empty() {
            if let Some(sentence) = Self::minute_sentence(&usable, now) {
                headline.push(' ');
                headline.push_str(&sentence);
            }
        }
        Overall {
            state,
            headline,
            percent_left,
            models_ready: usable.len() - exhausted.len(),
            models_total: usable.len(),
            next_reset_at: exhausted
                .iter()
                .filter_map(|(_, meter)| meter.available_at)
                .min(),
        }
    }

    /// One sentence about models whose per-minute allowance is nearly gone, apart from the
    /// day's allowance: they refill within a minute, so they never lower "today".
    fn minute_sentence(usable: &[(&ModelEntry, ModelMeter)], now: u64) -> Option<String> {
        let near: Vec<(&str, Option<u64>)> = usable
            .iter()
            .filter(|(_, meter)| {
                meter
                    .minute_fraction
                    .is_some_and(|fraction| state_for_fraction(fraction) != MeterState::Ok)
            })
            .map(|(entry, meter)| (entry.name.as_str(), meter.minute_resets_at))
            .collect();
        let soonest = near
            .iter()
            .filter_map(|(_, resets_at)| *resets_at)
            .filter(|at| *at > now)
            .min()
            .map(|at| format_short_wait(at - now));
        let ready = soonest.map_or_else(
            || "Study Coach spaces out the requests.".to_string(),
            |wait| format!("It will be ready again in {wait}."),
        );
        match near.as_slice() {
            [] => None,
            [(name, _)] => Some(format!("{name} is near its per-minute limit. {ready}")),
            many => Some(format!(
                "{} are near their per-minute limit. {ready}",
                plural(many.len(), "model", "models")
            )),
        }
    }

    fn exhausted_headline(
        exhausted: &[&(&ModelEntry, ModelMeter)],
        ready: usize,
        now: u64,
    ) -> String {
        let soonest = exhausted
            .iter()
            .filter_map(|(_, meter)| meter.available_at)
            .min()
            .map(|at| format_wait(at.saturating_sub(now)));
        let names: Vec<&str> = exhausted
            .iter()
            .map(|(entry, _)| entry.name.as_str())
            .collect();
        let mut text = match (names.as_slice(), &soonest) {
            ([only], Some(wait)) => format!("{only} is used up for {wait}."),
            ([only], None) => format!("{only} is used up for now."),
            ([first, second], soonest) => {
                let tail = soonest.as_ref().map_or(String::new(), |wait| {
                    format!(" The first is back in {wait}.")
                });
                format!("{first} and {second} are used up.{tail}")
            }
            (many, soonest) => {
                let tail = soonest.as_ref().map_or(String::new(), |wait| {
                    format!(" The first is back in {wait}.")
                });
                format!(
                    "{} are used up.{tail}",
                    plural(many.len(), "model", "models")
                )
            }
        };
        if ready == 0 {
            text = match &soonest {
                Some(wait) => format!(
                    "Every connected model has used its free allowance. The first is back in {wait}."
                ),
                None => "Every connected model has used its free allowance.".to_string(),
            };
            text.push_str(" Add another free connection in Models, or start a model on this PC.");
        } else {
            let others = if ready == 1 {
                "1 other model is".to_string()
            } else {
                format!("{ready} other models are")
            };
            text.push_str(&format!(" {others} ready."));
        }
        text
    }

    fn today(&self, now: u64) -> (u64, u64, u64) {
        self.models.values().fold((0, 0, 0), |sum, ledger| {
            let counts = ledger.counts(now);
            (
                sum.0 + counts.day_requests,
                sum.1 + counts.day_input,
                sum.2 + counts.day_output,
            )
        })
    }

    /// The exact body of `GET /api/usage`: the meters of every model in `models`, the
    /// overall headline, today's totals and the most recent calls.
    pub fn usage_json(&self, models: &[ModelEntry], now: u64) -> Value {
        let overall = self.overall(models, now);
        let meters: Vec<Value> = models
            .iter()
            .map(|entry| {
                let meter = self.meters(&entry.id, now);
                json!({
                    "id": entry.id,
                    "requests": meter_json(&meter.requests),
                    "tokens": meter_json(&meter.tokens),
                    "state": meter.state.as_str(),
                    "note": meter.note,
                })
            })
            .collect();
        let (requests, input_tokens, output_tokens) = self.today(now);
        let recent: Vec<Value> = self
            .recent(RECENT_IN_REPLY)
            .into_iter()
            .map(|event| {
                json!({
                    "at": event.at,
                    "task": event.task.as_str(),
                    "model_id": event.model_id,
                    "input_tokens": event.input_tokens,
                    "output_tokens": event.output_tokens,
                    "ms": event.ms.round() as u64,
                    "outcome": event.outcome,
                    "reason": event.reason,
                })
            })
            .collect();
        json!({
            "now": now,
            "overall": {
                "state": overall.state.as_str(),
                "headline": overall.headline,
                "percent_left": overall.percent_left,
                "models_ready": overall.models_ready,
                "models_total": overall.models_total,
                "next_reset_at": overall.next_reset_at,
            },
            "models": meters,
            "today": {
                "requests": requests,
                "input_tokens": input_tokens,
                "output_tokens": output_tokens,
            },
            "recent": recent,
        })
    }

    /// The text of `usage.json`: at most 200 recent events and 64 models, under 256 KiB.
    /// Minute counts are left out because they expire within a minute. When the text would
    /// reach the size cap, the oldest events are left out until it fits.
    pub fn to_json(&self) -> String {
        let mut skipped = 0;
        loop {
            let text = self.render(skipped);
            if text.len() < MAX_FILE_BYTES || skipped >= self.events.len() {
                return text;
            }
            skipped += 10;
        }
    }

    fn render(&self, skipped_events: usize) -> String {
        let events: Vec<Value> = self
            .events
            .iter()
            .skip(skipped_events)
            .map(|event| {
                json!({
                    "at": event.at,
                    "task": event.task.as_str(),
                    "model_id": event.model_id,
                    "input_tokens": event.input_tokens,
                    "output_tokens": event.output_tokens,
                    "ms": event.ms,
                    "outcome": event.outcome,
                    "reason": event.reason,
                })
            })
            .collect();
        let mut models = Map::new();
        for (id, ledger) in &self.models {
            let limits: Vec<Value> = ledger
                .limits
                .iter()
                .map(|stored| {
                    json!({
                        "resource": stored.resource.as_str(),
                        "window": stored.allowance.window.as_str(),
                        "basis": stored.allowance.basis.as_str(),
                        "limit": stored.allowance.limit,
                        "remaining": stored.allowance.remaining,
                        "resets_at": stored.allowance.resets_at,
                        "observed_at": stored.observed_at,
                        "used_at_observation": stored.used_at_observation,
                    })
                })
                .collect();
            models.insert(
                id.clone(),
                json!({
                    "day_anchor": ledger.day_anchor,
                    "day_resets_at": ledger.day_resets_at,
                    "day_requests": ledger.day_requests,
                    "day_input_tokens": ledger.day_input,
                    "day_output_tokens": ledger.day_output,
                    "blocked_until": ledger.blocked_until,
                    "last_used": ledger.last_used,
                    "limits": limits,
                }),
            );
        }
        json!({ "version": FORMAT_VERSION, "events": events, "models": models }).to_string()
    }

    /// Reads the text of `usage.json`. Anything malformed or over the caps is refused with
    /// a sentence that says what is wrong and what to do, never repaired quietly.
    pub fn from_json(text: &str) -> Result<UsageLedger, String> {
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
        let events = root
            .get("events")
            .and_then(Value::as_array)
            .ok_or_else(|| refuse("the list of events is missing"))?;
        if events.len() > MAX_EVENTS {
            return Err(refuse("it holds more than 200 events"));
        }
        let models = root
            .get("models")
            .and_then(Value::as_object)
            .ok_or_else(|| refuse("the list of models is missing"))?;
        if models.len() > MAX_MODELS {
            return Err(refuse("it holds more than 64 models"));
        }
        let mut ledger = UsageLedger::new();
        for (index, event) in events.iter().enumerate() {
            ledger.events.push_back(parse_event(event, index + 1)?);
        }
        for (id, model) in models {
            if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
                return Err(refuse("a model has an empty or overlong id"));
            }
            ledger.models.insert(id.clone(), parse_model(id, model)?);
        }
        Ok(ledger)
    }
}

impl Headroom for UsageLedger {
    fn left(&self, model_id: &str, now: u64) -> Left {
        let meter = self.meters(model_id, now);
        Left {
            state: meter.state,
            fraction: meter.fraction,
            blocked_until: meter.available_at,
        }
    }
}

fn meter_json(meter: &Meter) -> Value {
    json!({
        "used": meter.used,
        "limit": meter.allowance.limit,
        "remaining": meter.allowance.remaining,
        "window": meter.allowance.window.as_str(),
        "resets_at": meter.allowance.resets_at,
        "basis": meter.allowance.basis.as_str(),
    })
}

fn refuse(detail: &str) -> String {
    format!(
        "The saved usage history could not be read because {detail}. Move usage.json out of the data folder to start with an empty history, then open Study Coach again."
    )
}

fn field_u64(object: &Map<String, Value>, key: &str, what: &str) -> Result<u64, String> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| refuse(&format!("{what} has no valid \"{key}\"")))
}

fn field_optional_u64(
    object: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<u64>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| refuse(&format!("{what} has an invalid \"{key}\""))),
    }
}

fn field_str<'a>(object: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| refuse(&format!("{what} has no valid \"{key}\"")))
}

fn parse_event(value: &Value, number: usize) -> Result<UsageEvent, String> {
    let what = format!("event {number}");
    let object = value
        .as_object()
        .ok_or_else(|| refuse(&format!("{what} is not an object")))?;
    let task = Task::parse(field_str(object, "task", &what)?)
        .ok_or_else(|| refuse(&format!("{what} has an unknown task")))?;
    let model_id = field_str(object, "model_id", &what)?;
    if model_id.is_empty() || model_id.chars().count() > MAX_ID_CHARS {
        return Err(refuse(&format!("{what} has an empty or overlong model id")));
    }
    let outcome = match field_str(object, "outcome", &what)? {
        "ok" => "ok",
        "fallback" => "fallback",
        "failed" => "failed",
        _ => return Err(refuse(&format!("{what} has an unknown outcome"))),
    };
    let ms = object
        .get("ms")
        .and_then(Value::as_f64)
        .filter(|ms| ms.is_finite() && *ms >= 0.0)
        .ok_or_else(|| refuse(&format!("{what} has no valid \"ms\"")))?;
    let reason = match object.get("reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.chars().count() <= MAX_REASON_CHARS => Some(text.clone()),
        Some(_) => return Err(refuse(&format!("{what} has an invalid reason"))),
    };
    Ok(UsageEvent {
        at: field_u64(object, "at", &what)?,
        task,
        model_id: model_id.to_string(),
        input_tokens: field_u64(object, "input_tokens", &what)?,
        output_tokens: field_u64(object, "output_tokens", &what)?,
        ms,
        outcome,
        reason,
    })
}

fn parse_model(id: &str, value: &Value) -> Result<ModelLedger, String> {
    let what = "a model entry";
    let object = value
        .as_object()
        .ok_or_else(|| refuse(&format!("the entry for model {id} is not an object")))?;
    let mut ledger = ModelLedger {
        day_anchor: field_u64(object, "day_anchor", what)?,
        day_resets_at: field_u64(object, "day_resets_at", what)?,
        day_requests: field_u64(object, "day_requests", what)?,
        day_input: field_u64(object, "day_input_tokens", what)?,
        day_output: field_u64(object, "day_output_tokens", what)?,
        blocked_until: field_optional_u64(object, "blocked_until", what)?,
        last_used: field_u64(object, "last_used", what)?,
        ..ModelLedger::default()
    };
    let limits = object
        .get("limits")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(&format!("the entry for model {id} has no list of limits")))?;
    if limits.len() > MAX_LIMITS_PER_MODEL {
        return Err(refuse(&format!("model {id} holds too many limits")));
    }
    for limit in limits {
        let stored = parse_limit(id, limit)?;
        let duplicate = ledger.limits.iter().any(|other| {
            other.resource == stored.resource
                && other.allowance.window == stored.allowance.window
                && other.allowance.basis == stored.allowance.basis
        });
        if duplicate {
            return Err(refuse(&format!("model {id} lists the same limit twice")));
        }
        ledger.limits.push(stored);
    }
    Ok(ledger)
}

fn parse_limit(id: &str, value: &Value) -> Result<StoredLimit, String> {
    let what = format!("a limit of model {id}");
    let object = value
        .as_object()
        .ok_or_else(|| refuse(&format!("{what} is not an object")))?;
    let resource = Resource::parse(field_str(object, "resource", &what)?)
        .ok_or_else(|| refuse(&format!("{what} has an unknown resource")))?;
    let window = Window::parse(field_str(object, "window", &what)?)
        .ok_or_else(|| refuse(&format!("{what} has an unknown window")))?;
    let basis = Basis::parse(field_str(object, "basis", &what)?)
        .filter(|basis| *basis != Basis::Counted)
        .ok_or_else(|| refuse(&format!("{what} has an unknown basis")))?;
    let limit = field_optional_u64(object, "limit", &what)?;
    let remaining = field_optional_u64(object, "remaining", &what)?;
    if limit.is_none() && remaining.is_none() {
        return Err(refuse(&format!(
            "{what} has neither a limit nor a remaining amount"
        )));
    }
    if basis != Basis::Provider && limit.is_none() {
        return Err(refuse(&format!("{what} has no limit")));
    }
    if matches!((limit, remaining), (Some(limit), Some(remaining)) if remaining > limit) {
        return Err(refuse(&format!("{what} has more remaining than its limit")));
    }
    Ok(StoredLimit {
        resource,
        allowance: Allowance {
            window,
            limit,
            remaining,
            resets_at: field_optional_u64(object, "resets_at", &what)?,
            basis,
        },
        observed_at: field_u64(object, "observed_at", &what)?,
        used_at_observation: field_u64(object, "used_at_observation", &what)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::types::{Origin, ProviderKind};

    const DAY: u64 = DAY_SECONDS;

    fn entry(id: &str, name: &str) -> ModelEntry {
        ModelEntry {
            id: id.to_string(),
            name: name.to_string(),
            kind: ProviderKind::Groq,
            provider_label: "Groq".to_string(),
            model: "openai/gpt-oss-120b".to_string(),
            endpoint: "https://api.groq.com/openai/v1".to_string(),
            origin: Origin::Saved,
            location: Location::Cloud,
            enabled: true,
            has_key: true,
            context_window: Some(131_072),
            min_interval_ms: 0,
        }
    }

    fn event(at: u64, model: &str, input: u64, output: u64) -> UsageEvent {
        UsageEvent {
            at,
            task: Task::Answer,
            model_id: model.to_string(),
            input_tokens: input,
            output_tokens: output,
            ms: 420.4,
            outcome: "ok",
            reason: None,
        }
    }

    fn allowance(
        window: Window,
        limit: u64,
        remaining: u64,
        resets_at: Option<u64>,
        basis: Basis,
    ) -> Allowance {
        Allowance {
            window,
            limit: Some(limit),
            remaining: Some(remaining),
            resets_at,
            basis,
        }
    }

    fn snapshot(requests: Vec<Allowance>, tokens: Vec<Allowance>, at: u64) -> LimitSnapshot {
        LimitSnapshot {
            requests,
            tokens,
            observed_at: at,
        }
    }

    /// A ledger where one model has `remaining` of `limit` requests left today, per the provider.
    fn with_remaining(id: &str, limit: u64, remaining: u64) -> UsageLedger {
        let mut ledger = UsageLedger::new();
        let day = allowance(
            Window::Day,
            limit,
            remaining,
            Some(DAY * 10),
            Basis::Provider,
        );
        ledger.apply_snapshot(id, &snapshot(vec![day], vec![], 100));
        ledger
    }

    #[test]
    fn minute_window_rolls_over() {
        let mut ledger = UsageLedger::new();
        let documented = allowance(Window::Minute, 30, 30, None, Basis::Documented);
        ledger.apply_snapshot("m", &snapshot(vec![documented], vec![], 0));
        ledger.record(&event(1000, "m", 10, 5));
        ledger.record(&event(1010, "m", 10, 5));
        let busy = ledger.meters("m", 1030);
        assert_eq!(busy.requests.used, 2);
        assert_eq!(
            busy.tokens.used, 30,
            "tokens have no minute limit, so the day count shows"
        );
        assert_eq!(busy.requests.allowance.remaining, Some(28));
        assert_eq!(busy.requests.allowance.resets_at, Some(1060));
        let later = ledger.meters("m", 1065);
        assert_eq!(
            later.requests.used, 1,
            "the call at 1000 left the rolling minute"
        );
        let quiet = ledger.meters("m", 1071);
        assert_eq!(quiet.requests.used, 0);
        assert_eq!(quiet.requests.allowance.remaining, Some(30));
    }

    #[test]
    fn minute_tokens_count_input_and_output() {
        let mut ledger = UsageLedger::new();
        let documented = allowance(Window::Minute, 1000, 1000, None, Basis::Documented);
        ledger.apply_snapshot("m", &snapshot(vec![], vec![documented], 0));
        ledger.record(&event(500, "m", 300, 200));
        let meter = ledger.meters("m", 510);
        assert_eq!(meter.tokens.used, 500);
        assert_eq!(meter.tokens.allowance.remaining, Some(500));
    }

    #[test]
    fn day_window_rolls_over_at_the_supplied_reset_time() {
        let mut ledger = UsageLedger::new();
        // Resets at 07:00 UTC for this model.
        let anchor = 7 * 3600;
        ledger.set_day_anchor("m", anchor, 0);
        let documented = allowance(Window::Day, 50, 50, None, Basis::Documented);
        ledger.apply_snapshot("m", &snapshot(vec![documented], vec![], 0));
        ledger.record(&event(anchor + 100, "m", 10, 10));
        ledger.record(&event(anchor + 200, "m", 10, 10));
        let same_day = ledger.meters("m", anchor + DAY - 1);
        assert_eq!(same_day.requests.used, 2);
        assert_eq!(same_day.requests.allowance.resets_at, Some(anchor + DAY));
        let next_day = ledger.meters("m", anchor + DAY);
        assert_eq!(next_day.requests.used, 0);
        assert_eq!(next_day.requests.allowance.remaining, Some(50));
        ledger.record(&event(anchor + DAY + 5, "m", 1, 1));
        assert_eq!(ledger.meters("m", anchor + DAY + 6).requests.used, 1);
    }

    #[test]
    fn day_window_before_the_anchor_still_resets_on_the_anchor() {
        let mut ledger = UsageLedger::new();
        ledger.set_day_anchor("m", 50_000, 0);
        ledger.record(&event(10, "m", 1, 1));
        let meter = ledger.meters("m", 20);
        assert_eq!(meter.requests.allowance.resets_at, Some(50_000));
    }

    #[test]
    fn basis_precedence_is_provider_then_observed_then_documented_then_counted() {
        let mut ledger = UsageLedger::new();
        ledger.record(&event(10, "m", 5, 5));
        let counted = ledger.meters("m", 20);
        assert_eq!(counted.requests.allowance.basis, Basis::Counted);
        assert_eq!(counted.requests.allowance.limit, None);
        assert_eq!(counted.state, MeterState::Unknown);

        let documented = allowance(Window::Day, 100, 100, None, Basis::Documented);
        ledger.apply_snapshot("m", &snapshot(vec![documented], vec![], 20));
        let meter = ledger.meters("m", 30);
        assert_eq!(meter.requests.allowance.basis, Basis::Documented);
        assert_eq!(meter.requests.allowance.limit, Some(100));
        assert_eq!(meter.requests.allowance.remaining, Some(99));

        ledger.observe_refusal("m", Resource::Requests, Window::Day, 40, None);
        let meter = ledger.meters("m", 41);
        assert_eq!(meter.requests.allowance.basis, Basis::Observed);
        assert_eq!(meter.requests.allowance.limit, Some(1));
        assert_eq!(meter.state, MeterState::Empty);

        let provider = allowance(Window::Day, 200, 150, Some(DAY * 5), Basis::Provider);
        ledger.apply_snapshot("m", &snapshot(vec![provider], vec![], 50));
        let meter = ledger.meters("m", 51);
        assert_eq!(meter.requests.allowance.basis, Basis::Provider);
        assert_eq!(meter.requests.allowance.limit, Some(200));
        assert_eq!(meter.requests.allowance.remaining, Some(150));
    }

    #[test]
    fn provider_remaining_drops_with_calls_made_after_the_snapshot() {
        let mut ledger = with_remaining("m", 100, 40);
        ledger.record(&event(200, "m", 1, 1));
        ledger.record(&event(210, "m", 1, 1));
        assert_eq!(
            ledger.meters("m", 220).requests.allowance.remaining,
            Some(38)
        );
    }

    #[test]
    fn provider_snapshot_expires_at_its_reset_time() {
        let mut ledger = UsageLedger::new();
        let minute = allowance(Window::Minute, 30, 0, Some(160), Basis::Provider);
        ledger.apply_snapshot("m", &snapshot(vec![minute], vec![], 100));
        assert_eq!(ledger.meters("m", 150).state, MeterState::Empty);
        let after = ledger.meters("m", 160);
        assert_eq!(after.state, MeterState::Unknown);
        assert_eq!(after.requests.allowance.basis, Basis::Counted);
    }

    #[test]
    fn provider_snapshot_without_reset_lasts_one_minute_or_one_day() {
        let mut ledger = UsageLedger::new();
        let minute = allowance(Window::Minute, 30, 0, None, Basis::Provider);
        let day = allowance(Window::Day, 100, 0, None, Basis::Provider);
        ledger.apply_snapshot("a", &snapshot(vec![minute], vec![], 100));
        ledger.apply_snapshot("b", &snapshot(vec![day], vec![], 100));
        assert_eq!(ledger.meters("a", 159).state, MeterState::Empty);
        assert_eq!(ledger.meters("a", 160).state, MeterState::Unknown);
        assert_eq!(ledger.meters("b", DAY - 1).state, MeterState::Empty);
        assert_eq!(ledger.meters("b", DAY).state, MeterState::Unknown);
    }

    #[test]
    fn the_tighter_window_decides_the_state() {
        let mut ledger = UsageLedger::new();
        let day = allowance(Window::Day, 1000, 900, Some(DAY), Basis::Provider);
        let minute = allowance(Window::Minute, 30, 1, Some(160), Basis::Provider);
        ledger.apply_snapshot("m", &snapshot(vec![day, minute], vec![], 100));
        let meter = ledger.meters("m", 110);
        assert_eq!(meter.state, MeterState::Critical);
        assert!(meter.note.unwrap().contains("this minute"));
    }

    #[test]
    fn every_meter_state_threshold() {
        let cases = [
            (100, MeterState::Ok),
            (21, MeterState::Ok),
            (20, MeterState::Ok),
            (19, MeterState::Low),
            (5, MeterState::Low),
            (4, MeterState::Critical),
            (1, MeterState::Critical),
            (0, MeterState::Empty),
        ];
        for (remaining, expected) in cases {
            let ledger = with_remaining("m", 100, remaining);
            assert_eq!(
                ledger.meters("m", 200).state,
                expected,
                "{remaining} of 100 left"
            );
        }
        let ledger = UsageLedger::new();
        assert_eq!(ledger.meters("never-seen", 200).state, MeterState::Unknown);
    }

    #[test]
    fn a_blocked_model_is_empty_until_the_block_ends() {
        let mut ledger = with_remaining("m", 100, 90);
        ledger.block_until("m", 7_300, 100);
        let meter = ledger.meters("m", 100);
        assert_eq!(meter.state, MeterState::Empty);
        assert_eq!(meter.fraction, Some(0.0));
        assert_eq!(meter.available_at, Some(7_300));
        assert!(meter.note.unwrap().contains("2 h"));
        let left = ledger.left("m", 100);
        assert_eq!(left.state, MeterState::Empty);
        assert_eq!(left.blocked_until, Some(7_300));
        let after = ledger.meters("m", 7_300);
        assert_eq!(after.state, MeterState::Ok);
        assert_eq!(ledger.left("m", 7_300).blocked_until, None);
    }

    #[test]
    fn observed_refusal_with_nothing_used_stores_no_limit() {
        let mut ledger = UsageLedger::new();
        ledger.observe_refusal("m", Resource::Requests, Window::Day, 10, None);
        assert_eq!(
            ledger.meters("m", 11).requests.allowance.basis,
            Basis::Counted
        );
    }

    #[test]
    fn observed_limit_frees_up_after_the_window_rolls() {
        let mut ledger = UsageLedger::new();
        for second in 0..5 {
            ledger.record(&event(100 + second, "m", 1, 1));
        }
        ledger.observe_refusal("m", Resource::Requests, Window::Day, 110, Some(DAY));
        let blocked = ledger.meters("m", 111);
        assert_eq!(blocked.requests.allowance.limit, Some(5));
        assert_eq!(blocked.state, MeterState::Empty);
        assert_eq!(blocked.available_at, Some(DAY));
        let fresh = ledger.meters("m", DAY + 1);
        assert_eq!(fresh.state, MeterState::Ok);
        assert_eq!(fresh.requests.allowance.remaining, Some(5));
        assert!(fresh.note.unwrap().contains("learned"));
    }

    #[test]
    fn an_observed_limit_is_kept_for_one_window_only() {
        let mut ledger = UsageLedger::new();
        ledger.record(&event(100, "m", 1, 1));
        ledger.observe_refusal("m", Resource::Requests, Window::Minute, 110, Some(170));
        let held = ledger.meters("m", 111);
        assert_eq!(held.requests.allowance.basis, Basis::Observed);
        assert_eq!(held.state, MeterState::Empty);

        // A minute later the limit it taught no longer stands, so two calls inside one
        // minute do not read as a model that is out for good.
        ledger.record(&event(200, "m", 1, 1));
        ledger.record(&event(201, "m", 1, 1));
        let later = ledger.meters("m", 202);
        assert_eq!(later.requests.allowance.basis, Basis::Counted);
        assert_eq!(later.state, MeterState::Unknown);

        // The same holds when the ledger is read without any write in between.
        let mut quiet = UsageLedger::new();
        quiet.record(&event(100, "m", 1, 1));
        quiet.observe_refusal("m", Resource::Requests, Window::Day, 110, None);
        assert_eq!(quiet.meters("m", 111).state, MeterState::Empty);
        assert_eq!(quiet.meters("m", 110 + DAY).state, MeterState::Unknown);
    }

    #[test]
    fn attempts_that_never_reached_the_provider_use_no_allowance() {
        let mut ledger = UsageLedger::new();
        let documented = allowance(Window::Day, 20, 20, None, Basis::Documented);
        ledger.apply_snapshot("m", &snapshot(vec![documented], vec![], 0));
        let mut offline = event(10, "m", 0, 0);
        offline.outcome = "failed";
        offline.reason = Some("m could not be reached.".into());
        for _ in 0..30 {
            ledger.record_uncounted(&offline);
        }
        let meter = ledger.meters("m", 11);
        assert_eq!(meter.requests.used, 0);
        assert_eq!(meter.requests.allowance.remaining, Some(20));
        assert_eq!(meter.state, MeterState::Ok);
        assert_eq!(ledger.recent(100).len(), 30, "they still show in the list");

        ledger.record(&event(12, "m", 5, 5));
        assert_eq!(ledger.meters("m", 13).requests.used, 1);
    }

    fn three_models() -> Vec<ModelEntry> {
        vec![
            entry("a", "Groq"),
            entry("b", "Gemini"),
            entry("c", "NVIDIA"),
        ]
    }

    #[test]
    fn headline_when_allowance_is_left() {
        let mut ledger = UsageLedger::new();
        for id in ["a", "b", "c"] {
            let day = allowance(Window::Day, 100, 62, Some(DAY), Basis::Provider);
            ledger.apply_snapshot(id, &snapshot(vec![day], vec![], 10));
        }
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!(
            overall.headline,
            "About 62% of today's free allowance is left across 3 models."
        );
        assert_eq!(overall.state, MeterState::Ok);
        assert_eq!(overall.percent_left, Some(62));
    }

    #[test]
    fn overall_counts_ready_models_and_names_the_first_return() {
        let mut ledger = UsageLedger::new();
        let all = ledger.overall(&three_models(), 20);
        assert_eq!((all.models_ready, all.models_total), (3, 3));
        assert_eq!(all.next_reset_at, None);

        ledger.block_until("a", 9_000, 20);
        ledger.block_until("b", 7_000, 20);
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!((overall.models_ready, overall.models_total), (1, 3));
        assert_eq!(overall.next_reset_at, Some(7_000));

        let body = ledger.usage_json(&three_models(), 20);
        assert_eq!(body["overall"]["models_ready"], 1);
        assert_eq!(body["overall"]["models_total"], 3);
        assert_eq!(body["overall"]["next_reset_at"], 7_000);

        let none = ledger.overall(&[], 20);
        assert_eq!((none.models_ready, none.models_total), (0, 0));
        assert_eq!(none.next_reset_at, None);
    }

    #[test]
    fn headline_when_one_model_is_used_up() {
        let mut ledger = UsageLedger::new();
        ledger.block_until("a", 8_000 + 20, 20);
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!(
            overall.headline,
            "Groq is used up for 2 h 14 min. 2 other models are ready."
        );
        let mut exact = UsageLedger::new();
        exact.block_until("a", 20 + 2 * 3600 + 10 * 60, 20);
        assert_eq!(
            exact.overall(&three_models(), 20).headline,
            "Groq is used up for 2 h 10 min. 2 other models are ready."
        );
    }

    #[test]
    fn headline_when_one_other_model_is_ready() {
        let mut ledger = UsageLedger::new();
        ledger.block_until("a", 20 + 600, 20);
        let two = vec![entry("a", "Groq"), entry("b", "Gemini")];
        assert_eq!(
            ledger.overall(&two, 20).headline,
            "Groq is used up for 10 min. 1 other model is ready."
        );
    }

    #[test]
    fn headline_when_several_models_are_used_up() {
        let mut ledger = UsageLedger::new();
        ledger.block_until("a", 20 + 3600, 20);
        ledger.block_until("b", 20 + 600, 20);
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!(
            overall.headline,
            "Groq and Gemini are used up. The first is back in 10 min. 1 other model is ready."
        );
        let four = vec![
            entry("a", "A"),
            entry("b", "B"),
            entry("c", "C"),
            entry("d", "D"),
        ];
        let mut many = UsageLedger::new();
        for id in ["a", "b", "c"] {
            many.block_until(id, 20 + 90, 20);
        }
        assert_eq!(
            many.overall(&four, 20).headline,
            "3 models are used up. The first is back in 2 min. 1 other model is ready."
        );
    }

    #[test]
    fn headline_when_everything_is_used_up() {
        let mut ledger = UsageLedger::new();
        for id in ["a", "b", "c"] {
            ledger.block_until(id, 20 + 7800, 20);
        }
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!(overall.state, MeterState::Empty);
        assert_eq!(
            overall.headline,
            "Every connected model has used its free allowance. The first is back in 2 h 10 min. Add another free connection in Models, or start a model on this PC."
        );
        assert_eq!(overall.percent_left, Some(0));
    }

    #[test]
    fn headline_when_limits_are_not_published() {
        let mut ledger = UsageLedger::new();
        ledger.record(&event(10, "a", 5, 5));
        ledger.record(&event(11, "b", 5, 5));
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!(overall.state, MeterState::Unknown);
        assert_eq!(overall.percent_left, None);
        assert_eq!(
            overall.headline,
            "The free allowance for your 3 models is not published, so Study Coach only counts what you use: 2 requests today."
        );
    }

    #[test]
    fn a_per_minute_window_never_lowers_todays_allowance() {
        // Groq's own numbers: 999 of 1000 requests left today, 7200 of 8000 tokens left this minute.
        let mut ledger = UsageLedger::new();
        for id in ["a", "b"] {
            let day = allowance(Window::Day, 1000, 999, Some(DAY), Basis::Provider);
            let minute = allowance(Window::Minute, 8000, 7200, Some(80), Basis::Provider);
            ledger.apply_snapshot(id, &snapshot(vec![day], vec![minute], 10));
        }
        let two = vec![entry("a", "Groq 120B"), entry("b", "Groq 20B")];
        let overall = ledger.overall(&two, 20);
        assert_eq!(overall.percent_left, Some(100));
        assert_eq!(overall.state, MeterState::Ok);
        assert_eq!(
            overall.headline,
            "About 100% of today's free allowance is left across 2 models."
        );
    }

    #[test]
    fn a_nearly_empty_per_minute_window_is_said_separately_in_words() {
        let mut ledger = UsageLedger::new();
        let day = allowance(Window::Day, 1000, 990, Some(DAY), Basis::Provider);
        let minute = allowance(Window::Minute, 8000, 400, Some(40), Basis::Provider);
        ledger.apply_snapshot("a", &snapshot(vec![day], vec![minute], 10));
        let one = vec![entry("a", "Groq")];
        let overall = ledger.overall(&one, 20);
        assert_eq!(overall.percent_left, Some(99));
        assert_eq!(overall.state, MeterState::Ok);
        assert_eq!(
            overall.headline,
            "About 99% of today's free allowance is left across 1 model. Groq is near its per-minute limit. It will be ready again in 20 s."
        );
    }

    #[test]
    fn a_model_with_only_a_per_minute_limit_has_no_limit_for_today() {
        let mut ledger = UsageLedger::new();
        let minute = allowance(Window::Minute, 8000, 7200, Some(80), Basis::Provider);
        ledger.apply_snapshot("a", &snapshot(vec![], vec![minute], 10));
        ledger.record(&event(11, "a", 5, 5));
        let overall = ledger.overall(&[entry("a", "Groq")], 20);
        assert_eq!(overall.state, MeterState::Unknown);
        assert_eq!(overall.percent_left, None);
        assert!(
            overall.headline.contains("1 request today"),
            "{}",
            overall.headline
        );
    }

    #[test]
    fn headline_when_running_low_or_almost_out() {
        let low = {
            let mut ledger = UsageLedger::new();
            for id in ["a", "b", "c"] {
                let day = allowance(Window::Day, 100, 15, Some(DAY), Basis::Provider);
                ledger.apply_snapshot(id, &snapshot(vec![day], vec![], 10));
            }
            ledger.overall(&three_models(), 20)
        };
        assert_eq!(low.state, MeterState::Low);
        assert_eq!(
            low.headline,
            "Running low. About 15% of today's free allowance is left across 3 models."
        );
        let critical = {
            let mut ledger = UsageLedger::new();
            for id in ["a", "b", "c"] {
                let day = allowance(Window::Day, 100, 3, Some(DAY), Basis::Provider);
                ledger.apply_snapshot(id, &snapshot(vec![day], vec![], 10));
            }
            ledger.overall(&three_models(), 20)
        };
        assert_eq!(critical.state, MeterState::Critical);
        assert_eq!(
            critical.headline,
            "Almost out. About 3% of today's free allowance is left across 3 models."
        );
    }

    #[test]
    fn headline_mentions_models_without_a_published_limit() {
        let mut ledger = UsageLedger::new();
        for id in ["a", "b"] {
            let day = allowance(Window::Day, 100, 50, Some(DAY), Basis::Provider);
            ledger.apply_snapshot(id, &snapshot(vec![day], vec![], 10));
        }
        let overall = ledger.overall(&three_models(), 20);
        assert_eq!(
            overall.headline,
            "About 50% of today's free allowance is left across 2 models. 1 other model has no published limit."
        );
    }

    #[test]
    fn headline_with_no_usable_model() {
        let ledger = UsageLedger::new();
        let mut off = entry("a", "Groq");
        off.enabled = false;
        let mut keyless = entry("b", "Gemini");
        keyless.has_key = false;
        let overall = ledger.overall(&[off, keyless], 20);
        assert_eq!(overall.state, MeterState::Unknown);
        assert!(overall.headline.starts_with("No models are connected yet."));
        let mut local = entry("c", "Llama");
        local.location = Location::ThisPc;
        local.has_key = false;
        assert!(!ledger
            .overall(&[local], 20)
            .headline
            .starts_with("No models"));
    }

    #[test]
    fn format_wait_uses_durations_not_clock_times() {
        assert_eq!(format_wait(0), "a moment");
        assert_eq!(format_wait(1), "1 min");
        assert_eq!(format_wait(60), "1 min");
        assert_eq!(format_wait(61), "2 min");
        assert_eq!(format_wait(3600), "1 h");
        assert_eq!(format_wait(7800), "2 h 10 min");
        assert_eq!(format_wait(DAY), "1 d");
        assert_eq!(format_wait(DAY + 3 * 3600), "1 d 3 h");
    }

    #[test]
    fn usage_json_has_the_shape_of_the_spec() {
        let mut ledger = UsageLedger::new();
        let day = allowance(Window::Day, 200_000, 181_766, Some(5000), Basis::Provider);
        ledger.apply_snapshot("custom-1", &snapshot(vec![], vec![day], 10));
        let mut first = event(100, "custom-1", 1000, 234);
        first.reason = Some("Groq took over.".to_string());
        first.outcome = "fallback";
        ledger.record(&first);
        let models = vec![entry("custom-1", "Groq 120B"), entry("custom-2", "Other")];
        let body = ledger.usage_json(&models, 120);
        assert_eq!(body["now"], 120);
        for key in ["state", "headline", "percent_left"] {
            assert!(body["overall"].get(key).is_some(), "overall.{key}");
        }
        let first_model = &body["models"][0];
        assert_eq!(first_model["id"], "custom-1");
        for part in ["requests", "tokens"] {
            for key in ["used", "limit", "remaining", "window", "resets_at", "basis"] {
                assert!(first_model[part].get(key).is_some(), "{part}.{key}");
            }
        }
        assert_eq!(first_model["tokens"]["used"], 1234);
        assert_eq!(first_model["tokens"]["limit"], 200_000);
        assert_eq!(first_model["tokens"]["remaining"], 181_766 - 1234);
        assert_eq!(first_model["tokens"]["window"], "day");
        assert_eq!(first_model["tokens"]["resets_at"], 5000);
        assert_eq!(first_model["tokens"]["basis"], "provider");
        assert_eq!(first_model["requests"]["basis"], "counted");
        assert!(first_model["requests"]["limit"].is_null());
        assert!(first_model["requests"]["remaining"].is_null());
        assert_eq!(first_model["requests"]["used"], 1);
        assert_eq!(first_model["state"], "ok");
        assert!(first_model["note"].is_null());
        let second = &body["models"][1];
        assert_eq!(second["state"], "unknown");
        assert!(second["note"]
            .as_str()
            .unwrap()
            .contains("Limit not published"));
        assert_eq!(body["today"]["requests"], 1);
        assert_eq!(body["today"]["input_tokens"], 1000);
        assert_eq!(body["today"]["output_tokens"], 234);
        let recent = &body["recent"][0];
        assert_eq!(recent["at"], 100);
        assert_eq!(recent["task"], "answer");
        assert_eq!(recent["model_id"], "custom-1");
        assert_eq!(recent["input_tokens"], 1000);
        assert_eq!(recent["output_tokens"], 234);
        assert_eq!(recent["ms"], 420);
        assert_eq!(recent["outcome"], "fallback");
        assert_eq!(recent["reason"], "Groq took over.");
        let keys: Vec<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys.len(), 5);
    }

    #[test]
    fn usage_json_lists_newest_calls_first_and_at_most_fifty() {
        let mut ledger = UsageLedger::new();
        for at in 0..80 {
            ledger.record(&event(at, "m", 1, 1));
        }
        let body = ledger.usage_json(&[entry("m", "M")], 100);
        let recent = body["recent"].as_array().unwrap();
        assert_eq!(recent.len(), RECENT_IN_REPLY);
        assert_eq!(recent[0]["at"], 79);
        assert_eq!(recent[49]["at"], 30);
    }

    #[test]
    fn events_are_capped_at_200() {
        let mut ledger = UsageLedger::new();
        for at in 0..250 {
            ledger.record(&event(at, "m", 1, 1));
        }
        assert_eq!(ledger.recent(1000).len(), MAX_EVENTS);
        assert_eq!(ledger.recent(1)[0].at, 249);
        let reloaded = UsageLedger::from_json(&ledger.to_json()).unwrap();
        assert_eq!(reloaded.recent(1000).len(), MAX_EVENTS);
    }

    #[test]
    fn models_are_capped_at_64_and_the_least_recently_used_one_makes_room() {
        let mut ledger = UsageLedger::new();
        for index in 0..70u64 {
            ledger.record(&event(1000 + index, &format!("model-{index}"), 1, 1));
        }
        assert_eq!(ledger.models.len(), MAX_MODELS);
        assert!(!ledger.models.contains_key("model-0"));
        assert!(ledger.models.contains_key("model-69"));
    }

    #[test]
    fn long_ids_and_reasons_are_shortened() {
        let mut ledger = UsageLedger::new();
        let mut long = event(1, &"x".repeat(500), 1, 1);
        long.reason = Some("y".repeat(1000));
        ledger.record(&long);
        let kept = ledger.recent(1)[0];
        assert_eq!(kept.model_id.chars().count(), MAX_ID_CHARS);
        assert_eq!(
            kept.reason.as_ref().unwrap().chars().count(),
            MAX_REASON_CHARS
        );
        assert!(UsageLedger::from_json(&ledger.to_json()).is_ok());
    }

    #[test]
    fn the_largest_ledger_stays_under_the_file_cap() {
        let mut ledger = UsageLedger::new();
        for index in 0..MAX_MODELS as u64 {
            let id = format!("{}-{index}", "m".repeat(100));
            let mut sets = Vec::new();
            for window in [Window::Minute, Window::Day] {
                for basis in [Basis::Provider, Basis::Observed, Basis::Documented] {
                    sets.push(allowance(
                        window,
                        1_000_000_000,
                        999_999_999,
                        Some(2_000_000_000),
                        basis,
                    ));
                }
            }
            ledger.apply_snapshot(&id, &snapshot(sets.clone(), sets, 1_700_000_000));
        }
        for index in 0..300u64 {
            let mut busy = event(
                1_700_000_000 + index,
                &format!("{}-{}", "m".repeat(100), index % 64),
                99_999,
                99_999,
            );
            busy.reason = Some("z".repeat(500));
            ledger.record(&busy);
        }
        let text = ledger.to_json();
        assert!(text.len() < MAX_FILE_BYTES, "{} bytes", text.len());
        assert!(UsageLedger::from_json(&text).is_ok());
    }

    #[test]
    fn persistence_round_trips_counts_limits_and_blocks() {
        let mut ledger = UsageLedger::new();
        ledger.set_day_anchor("a", 3600, 100);
        let documented = allowance(Window::Day, 500, 500, None, Basis::Documented);
        let provider = allowance(Window::Minute, 30, 12, Some(1000), Basis::Provider);
        ledger.apply_snapshot("a", &snapshot(vec![documented, provider], vec![], 100));
        ledger.record(&event(110, "a", 20, 30));
        ledger.observe_refusal("a", Resource::Requests, Window::Day, 120, Some(DAY));
        ledger.block_until("a", 9999, 120);
        ledger.record(&event(130, "b", 1, 2));
        let text = ledger.to_json();
        let reloaded = UsageLedger::from_json(&text).unwrap();
        assert_eq!(reloaded.to_json(), text);
        assert_eq!(
            reloaded.meters("a", 150).day_snapshot(),
            ledger.meters("a", 150).day_snapshot()
        );
        assert_eq!(reloaded.meters("a", 150).state, MeterState::Empty);
        assert_eq!(reloaded.recent(10).len(), 2);
        let models = [entry("a", "A"), entry("b", "B")];
        assert_eq!(
            reloaded.usage_json(&models, 150)["today"],
            ledger.usage_json(&models, 150)["today"]
        );
    }

    impl ModelMeter {
        fn day_snapshot(&self) -> (Option<u64>, Basis, MeterState) {
            (
                self.requests.allowance.limit,
                self.requests.allowance.basis,
                self.state,
            )
        }
    }

    #[test]
    fn an_empty_ledger_round_trips() {
        let text = UsageLedger::new().to_json();
        let ledger = UsageLedger::from_json(&text).unwrap();
        assert!(ledger.recent(1).is_empty());
        assert_eq!(ledger.to_json(), text);
    }

    fn refused(text: &str) -> String {
        UsageLedger::from_json(text)
            .err()
            .unwrap_or_else(|| panic!("accepted: {text}"))
    }

    fn assert_sentence(message: &str) {
        assert!(
            message.starts_with("The saved usage history could not be read"),
            "{message}"
        );
        assert!(message.ends_with('.'), "{message}");
        assert!(message.contains("usage.json"), "{message}");
    }

    #[test]
    fn malformed_data_is_refused_with_a_sentence() {
        let good_event = r#"{"at":1,"task":"answer","model_id":"m","input_tokens":1,"output_tokens":1,"ms":1.5,"outcome":"ok","reason":null}"#;
        let good_model = r#"{"day_anchor":0,"day_resets_at":0,"day_requests":0,"day_input_tokens":0,"day_output_tokens":0,"blocked_until":null,"last_used":0,"limits":[]}"#;
        let good_limit = r#"{"resource":"requests","window":"day","basis":"documented","limit":10,"remaining":10,"resets_at":null,"observed_at":0,"used_at_observation":0}"#;
        let ok =
            format!(r#"{{"version":1,"events":[{good_event}],"models":{{"m":{good_model}}}}}"#);
        assert!(UsageLedger::from_json(&ok).is_ok());

        let model_with = |limit: &str| {
            format!(
                r#"{{"version":1,"events":[],"models":{{"m":{}}}}}"#,
                good_model.replace(r#""limits":[]"#, &format!(r#""limits":[{limit}]"#))
            )
        };
        assert!(UsageLedger::from_json(&model_with(good_limit)).is_ok());

        let bad: Vec<String> = vec![
            String::new(),
            "not json".to_string(),
            "[]".to_string(),
            r#"{"version":2,"events":[],"models":{}}"#.to_string(),
            r#"{"events":[],"models":{}}"#.to_string(),
            r#"{"version":1,"models":{}}"#.to_string(),
            r#"{"version":1,"events":[]}"#.to_string(),
            r#"{"version":1,"events":"x","models":{}}"#.to_string(),
            ok.replace(r#""task":"answer""#, r#""task":"dance""#),
            ok.replace(r#""outcome":"ok""#, r#""outcome":"great""#),
            ok.replace(r#""at":1"#, r#""at":-1"#),
            ok.replace(r#""at":1"#, r#""at":"soon""#),
            ok.replace(r#""ms":1.5"#, r#""ms":-3"#),
            ok.replace(r#""model_id":"m""#, r#""model_id":"""#),
            ok.replace(r#""reason":null"#, r#""reason":7"#),
            ok.replace(r#""day_requests":0"#, r#""day_requests":"many""#),
            ok.replace(r#""limits":[]"#, r#""limits":{}"#),
            ok.replace(r#""limits":[]"#, r#""limits":[3]"#),
            model_with(&good_limit.replace(r#""resource":"requests""#, r#""resource":"bytes""#)),
            model_with(&good_limit.replace(r#""window":"day""#, r#""window":"week""#)),
            model_with(&good_limit.replace(r#""basis":"documented""#, r#""basis":"counted""#)),
            model_with(&good_limit.replace(r#""remaining":10"#, r#""remaining":11"#)),
            model_with(&good_limit.replace(
                r#""limit":10,"remaining":10"#,
                r#""limit":null,"remaining":null"#,
            )),
            model_with(&good_limit.replace(r#""limit":10"#, r#""limit":null"#)),
            model_with(&format!("{good_limit},{good_limit}")),
        ];
        for text in &bad {
            assert_sentence(&refused(text));
        }
    }

    #[test]
    fn caps_are_enforced_when_loading() {
        let one = r#"{"at":1,"task":"answer","model_id":"m","input_tokens":1,"output_tokens":1,"ms":1,"outcome":"ok","reason":null}"#;
        let many = vec![one; MAX_EVENTS + 1].join(",");
        let message = refused(&format!(
            r#"{{"version":1,"events":[{many}],"models":{{}}}}"#
        ));
        assert!(message.contains("200 events"), "{message}");

        let model = r#"{"day_anchor":0,"day_resets_at":0,"day_requests":0,"day_input_tokens":0,"day_output_tokens":0,"blocked_until":null,"last_used":0,"limits":[]}"#;
        let models: Vec<String> = (0..=MAX_MODELS)
            .map(|index| format!(r#""m{index}":{model}"#))
            .collect();
        let message = refused(&format!(
            r#"{{"version":1,"events":[],"models":{{{}}}}}"#,
            models.join(",")
        ));
        assert!(message.contains("64 models"), "{message}");

        let padding = " ".repeat(MAX_FILE_BYTES);
        let message = refused(&format!(
            r#"{{"version":1,"events":[],"models":{{}}}}{padding}"#
        ));
        assert!(message.contains("256 KiB"), "{message}");

        let model_with_limits = |count: usize| {
            let limit = r#"{"resource":"requests","window":"day","basis":"documented","limit":10,"remaining":10,"resets_at":null,"observed_at":0,"used_at_observation":0}"#;
            format!(
                r#"{{"version":1,"events":[],"models":{{"m":{}}}}}"#,
                model.replace(
                    r#""limits":[]"#,
                    &format!(r#""limits":[{}]"#, vec![limit; count].join(","))
                )
            )
        };
        assert!(refused(&model_with_limits(MAX_LIMITS_PER_MODEL + 1)).contains("too many limits"));
    }

    #[test]
    fn the_ledger_works_as_headroom_behind_the_trait() {
        let ledger = with_remaining("m", 100, 4);
        let headroom: &dyn Headroom = &ledger;
        let left = headroom.left("m", 200);
        assert_eq!(left.state, MeterState::Critical);
        assert_eq!(left.fraction, Some(0.04));
        assert_eq!(left.blocked_until, None);
        assert_eq!(headroom.left("nobody", 200).state, MeterState::Unknown);
    }
}

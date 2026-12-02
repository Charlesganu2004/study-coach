//! The quality estimate for each model, the short check-up and the results learned from live calls.
//!
//! A model's score runs from 0 to 1 and always comes with its basis. Until anything is
//! measured it is an estimate read from the model ID. After the check-up it is the
//! check-up result. Once live calls have been seen for a task, the score is blended
//! with the share of those calls that passed the output guard.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Map, Value};

use super::types::{ModelEntry, Quality, QualityBasis, QualityBook, Task};

/// Most models kept in memory and in `router.json`'s quality part.
pub const MAX_MODELS: usize = 64;
/// The saved text must be smaller than this many bytes.
pub const MAX_FILE_BYTES: usize = 256 * 1024;

const MAX_ID_CHARS: usize = 128;
const FORMAT_VERSION: u64 = 1;

/// Score for a model whose ID says nothing about its size.
const UNKNOWN_ESTIMATE: f64 = 0.5;
/// Scores stay inside this range so an estimate is never mistaken for a measurement of 0 or 1.
const ESTIMATE_RANGE: (f64, f64) = (0.05, 0.97);

/// The estimate table. The largest parameter count found in the ID picks the first row
/// whose threshold (billions of parameters) it reaches; the score is that row's value.
///   400b and up 0.92, 200b 0.90, 100b 0.86, 60b 0.80, 30b 0.72, 20b 0.66, 12b 0.58,
///   7b 0.46, 3b 0.38, 1b 0.30, smaller 0.24. No size in the ID gives 0.5.
/// Then one word in the ID may move the score: pro, large or ultra add 0.06; mini, nano,
/// lite, small, instant or flash take away 0.08. The result is kept between 0.05 and 0.97.
const SIZE_STEPS: &[(f64, f64)] = &[
    (400.0, 0.92),
    (200.0, 0.90),
    (100.0, 0.86),
    (60.0, 0.80),
    (30.0, 0.72),
    (20.0, 0.66),
    (12.0, 0.58),
    (7.0, 0.46),
    (3.0, 0.38),
    (1.0, 0.30),
    (0.0, 0.24),
];
const RAISING_WORDS: &[&str] = &["pro", "large", "ultra"];
const LOWERING_WORDS: &[&str] = &["mini", "nano", "lite", "small", "instant", "flash"];
const RAISE: f64 = 0.06;
const LOWER: f64 = 0.08;

/// Live results start to count once this many calls were seen for the task.
const MIN_RESULTS: u32 = 3;
/// The live share gets weight n / (n + HALF_WEIGHT_SAMPLES): half the weight at 8 calls.
const HALF_WEIGHT_SAMPLES: f64 = 8.0;
/// Each new result moves the average by at least this share (and by 1/n while n is small,
/// so the first results are a plain average).
const SMOOTHING_FLOOR: f64 = 0.1;

/// The largest parameter count in billions that a lower-case model ID names with a number
/// followed by "b", such as 120b or 0.5b. A number glued to letters before it (as in
/// "a22b" or "e4b") is not a size.
fn parameter_billions(id: &str) -> Option<f64> {
    let bytes = id.as_bytes();
    let mut best: Option<f64> = None;
    let mut index = 0;
    while index < bytes.len() {
        let glued =
            index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'.');
        if !bytes[index].is_ascii_digit() || glued {
            index += 1;
            continue;
        }
        let mut end = index;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        let is_size = bytes.get(end) == Some(&b'b')
            && bytes
                .get(end + 1)
                .is_none_or(|next| !next.is_ascii_alphabetic());
        if is_size {
            if let Ok(value) = id[index..end].parse::<f64>() {
                best = Some(best.map_or(value, |current| current.max(value)));
            }
        }
        index = end.max(index + 1);
    }
    best
}

/// The quality estimate between 0 and 1 for a model ID alone, from the table above.
pub fn estimate_score(model_id: &str) -> f64 {
    let id = model_id.to_ascii_lowercase();
    let mut score = match parameter_billions(&id) {
        Some(size) => SIZE_STEPS
            .iter()
            .find(|(threshold, _)| size >= *threshold)
            .map_or(UNKNOWN_ESTIMATE, |(_, value)| *value),
        None => UNKNOWN_ESTIMATE,
    };
    let words: Vec<&str> = id
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if words.iter().any(|word| RAISING_WORDS.contains(word)) {
        score += RAISE;
    }
    if words.iter().any(|word| LOWERING_WORDS.contains(word)) {
        score -= LOWER;
    }
    score.clamp(ESTIMATE_RANGE.0, ESTIMATE_RANGE.1)
}

#[derive(Clone, Debug, PartialEq)]
struct TaskResult {
    pass_rate: f64,
    samples: u32,
    latency_ms: Option<f64>,
    latency_samples: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CheckUp {
    score: f64,
    samples: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ModelQuality {
    check_up: Option<CheckUp>,
    tasks: HashMap<Task, TaskResult>,
}

impl ModelQuality {
    /// How much this model has been measured, used to decide which model makes room.
    fn weight(&self) -> u64 {
        let tasks: u64 = self
            .tasks
            .values()
            .map(|result| u64::from(result.samples))
            .sum();
        tasks
            + self
                .check_up
                .map_or(0, |check_up| u64::from(check_up.samples))
    }
}

/// Moves a running average toward a new value: a plain average at first, then an
/// exponentially weighted one.
fn smooth(old: f64, new: f64, samples_after: u32) -> f64 {
    let share = (1.0 / f64::from(samples_after.max(1))).max(SMOOTHING_FLOOR);
    old + share * (new - old)
}

fn clean_id(model_id: &str) -> String {
    model_id.chars().take(MAX_ID_CHARS).collect()
}

/// The learned and measured quality of every model the app has seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QualityStore {
    models: BTreeMap<String, ModelQuality>,
}

impl QualityStore {
    /// An empty store: every model reads as its estimate.
    pub fn new() -> Self {
        QualityStore::default()
    }

    fn model_mut(&mut self, model_id: &str) -> &mut ModelQuality {
        let id = clean_id(model_id);
        if !self.models.contains_key(&id) && self.models.len() >= MAX_MODELS {
            let least = self
                .models
                .iter()
                .min_by_key(|(_, quality)| quality.weight())
                .map(|(key, _)| key.clone());
            if let Some(least) = least {
                self.models.remove(&least);
            }
        }
        self.models.entry(id).or_default()
    }

    /// Learns from one live call: whether its output passed the output guard and, when it
    /// is known, how long the call took in milliseconds.
    pub fn record_result(&mut self, model_id: &str, task: Task, passed: bool, ms: Option<f64>) {
        let ms = ms.filter(|ms| ms.is_finite() && *ms >= 0.0);
        let value = if passed { 1.0 } else { 0.0 };
        let model = self.model_mut(model_id);
        match model.tasks.get_mut(&task) {
            Some(result) => {
                result.samples = result.samples.saturating_add(1);
                result.pass_rate = smooth(result.pass_rate, value, result.samples);
                if let Some(ms) = ms {
                    result.latency_samples = result.latency_samples.saturating_add(1);
                    let old = result.latency_ms.unwrap_or(ms);
                    result.latency_ms = Some(smooth(old, ms, result.latency_samples));
                }
            }
            None => {
                model.tasks.insert(
                    task,
                    TaskResult {
                        pass_rate: value,
                        samples: 1,
                        latency_ms: ms,
                        latency_samples: u32::from(ms.is_some()),
                    },
                );
            }
        }
    }

    /// Keeps the result of the short check-up: `passed` of `asked` questions were answered
    /// correctly. It replaces any earlier check-up. Nothing happens when `asked` is zero.
    pub fn record_checkup(&mut self, model_id: &str, passed: u32, asked: u32) {
        if asked == 0 {
            return;
        }
        let score = f64::from(passed.min(asked)) / f64::from(asked);
        self.model_mut(model_id).check_up = Some(CheckUp {
            score,
            samples: asked,
        });
    }

    /// The check-up score (0 to 1) and how many questions it rested on, if one was run.
    pub fn check_up(&self, model_id: &str) -> Option<(f64, u32)> {
        let model = self.models.get(&clean_id(model_id))?;
        model
            .check_up
            .map(|check_up| (check_up.score, check_up.samples))
    }

    /// The text to save: the check-up and the learned results of every model, at most 64
    /// models and under 256 KiB.
    pub fn to_json(&self) -> String {
        let mut models = Map::new();
        for (id, model) in &self.models {
            let mut tasks = Map::new();
            for task in Task::ALL {
                if let Some(result) = model.tasks.get(task) {
                    tasks.insert(
                        task.as_str().to_string(),
                        json!({
                            "pass_rate": result.pass_rate,
                            "samples": result.samples,
                            "latency_ms": result.latency_ms,
                            "latency_samples": result.latency_samples,
                        }),
                    );
                }
            }
            let check_up = model
                .check_up
                .map(|check_up| json!({ "score": check_up.score, "samples": check_up.samples }));
            models.insert(id.clone(), json!({ "check_up": check_up, "tasks": tasks }));
        }
        json!({ "version": FORMAT_VERSION, "models": models }).to_string()
    }

    /// Reads saved text. Anything malformed or over the caps is refused with a sentence
    /// that says what is wrong and what to do, never repaired quietly.
    pub fn from_json(text: &str) -> Result<QualityStore, String> {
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
        let models = root
            .get("models")
            .and_then(Value::as_object)
            .ok_or_else(|| refuse("the list of models is missing"))?;
        if models.len() > MAX_MODELS {
            return Err(refuse("it holds more than 64 models"));
        }
        let mut store = QualityStore::new();
        for (id, model) in models {
            if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
                return Err(refuse("a model has an empty or overlong id"));
            }
            store.models.insert(id.clone(), parse_model(id, model)?);
        }
        Ok(store)
    }
}

impl QualityBook for QualityStore {
    /// The estimate until something is measured; the check-up once run; blended with the
    /// share of live calls that passed the output guard once at least three were seen for
    /// the task. The live share weighs n / (n + 8) for n calls, so it never replaces the
    /// base outright. `samples` counts the results behind the basis shown.
    fn quality(&self, model: &ModelEntry, task: Task) -> Quality {
        let stored = self.models.get(&clean_id(&model.id));
        let named = if model.model.is_empty() {
            &model.id
        } else {
            &model.model
        };
        let (base, basis, samples) = match stored.and_then(|quality| quality.check_up) {
            Some(check_up) => (check_up.score, QualityBasis::CheckUp, check_up.samples),
            None => (estimate_score(named), QualityBasis::Estimate, 0),
        };
        let live = stored
            .and_then(|quality| quality.tasks.get(&task))
            .filter(|result| result.samples >= MIN_RESULTS);
        match live {
            Some(result) => {
                let weight =
                    f64::from(result.samples) / (f64::from(result.samples) + HALF_WEIGHT_SAMPLES);
                Quality {
                    score: ((1.0 - weight) * base + weight * result.pass_rate).clamp(0.0, 1.0),
                    basis: QualityBasis::Results,
                    samples: result.samples,
                }
            }
            None => Quality {
                score: base,
                basis,
                samples,
            },
        }
    }

    /// The typical time of a successful call for the task, once one was timed.
    fn typical_ms(&self, model_id: &str, task: Task) -> Option<f64> {
        self.models
            .get(&clean_id(model_id))?
            .tasks
            .get(&task)?
            .latency_ms
    }
}

fn refuse(detail: &str) -> String {
    format!(
        "The saved model quality results could not be read because {detail}. Move the file out of the data folder to start without learned results, then open Study Coach again."
    )
}

fn unit_interval(object: &Map<String, Value>, key: &str, what: &str) -> Result<f64, String> {
    object
        .get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && (0.0..=1.0).contains(number))
        .ok_or_else(|| refuse(&format!("{what} has no valid \"{key}\" between 0 and 1")))
}

fn count(object: &Map<String, Value>, key: &str, what: &str) -> Result<u32, String> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| refuse(&format!("{what} has no valid \"{key}\"")))
}

fn parse_model(id: &str, value: &Value) -> Result<ModelQuality, String> {
    let object = value
        .as_object()
        .ok_or_else(|| refuse(&format!("the entry for model {id} is not an object")))?;
    let check_up = match object.get("check_up") {
        None | Some(Value::Null) => None,
        Some(Value::Object(inner)) => {
            let what = format!("the check-up of model {id}");
            let samples = count(inner, "samples", &what)?;
            if samples == 0 {
                return Err(refuse(&format!("{what} rests on no questions")));
            }
            Some(CheckUp {
                score: unit_interval(inner, "score", &what)?,
                samples,
            })
        }
        Some(_) => {
            return Err(refuse(&format!(
                "the check-up of model {id} is not an object"
            )))
        }
    };
    let tasks = object
        .get("tasks")
        .and_then(Value::as_object)
        .ok_or_else(|| refuse(&format!("the entry for model {id} has no list of tasks")))?;
    let mut parsed = HashMap::new();
    for (name, result) in tasks {
        let task = Task::parse(name)
            .ok_or_else(|| refuse(&format!("model {id} has results for an unknown task")))?;
        let what = format!("the {name} results of model {id}");
        let inner = result
            .as_object()
            .ok_or_else(|| refuse(&format!("{what} are not an object")))?;
        let samples = count(inner, "samples", &what)?;
        if samples == 0 {
            return Err(refuse(&format!("{what} rest on no calls")));
        }
        let latency_samples = count(inner, "latency_samples", &what)?;
        let latency_ms = match inner.get("latency_ms") {
            None | Some(Value::Null) => None,
            Some(number) => Some(
                number
                    .as_f64()
                    .filter(|ms| ms.is_finite() && *ms >= 0.0)
                    .ok_or_else(|| refuse(&format!("{what} have an invalid \"latency_ms\"")))?,
            ),
        };
        if latency_ms.is_some() != (latency_samples > 0) {
            return Err(refuse(&format!(
                "{what} disagree about whether a time was measured"
            )));
        }
        parsed.insert(
            task,
            TaskResult {
                pass_rate: unit_interval(inner, "pass_rate", &what)?,
                samples,
                latency_ms,
                latency_samples,
            },
        );
    }
    Ok(ModelQuality {
        check_up,
        tasks: parsed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::types::{Location, Origin, ProviderKind};

    fn entry(id: &str, model: &str) -> ModelEntry {
        ModelEntry {
            id: id.to_string(),
            name: model.to_string(),
            kind: ProviderKind::Groq,
            provider_label: "Groq".to_string(),
            model: model.to_string(),
            endpoint: "https://api.groq.com/openai/v1".to_string(),
            origin: Origin::Saved,
            location: Location::Cloud,
            enabled: true,
            has_key: true,
            context_window: None,
            min_interval_ms: 0,
        }
    }

    #[test]
    fn bigger_models_estimate_higher() {
        let big = estimate_score("openai/gpt-oss-120b");
        let medium = estimate_score("openai/gpt-oss-20b");
        let small = estimate_score("llama-3.1-8b-instant");
        assert!(big > medium, "{big} vs {medium}");
        assert!(medium > small, "{medium} vs {small}");
        assert!(estimate_score("llama-3.3-70b-versatile") > estimate_score("gemma-3-31b-it"));
        assert!(estimate_score("gemma-3-31b-it") > medium);
        assert!(
            estimate_score("qwen3-235b-a22b") > big,
            "a22b is not read as a size"
        );
    }

    #[test]
    fn the_estimate_table_values() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(estimate_score("x-120b"), 0.86));
        assert!(near(estimate_score("x-70b"), 0.80));
        assert!(near(estimate_score("x-31b"), 0.72));
        assert!(near(estimate_score("x-20b"), 0.66));
        assert!(near(estimate_score("x-8b"), 0.46));
        assert!(near(estimate_score("x-0.5b"), 0.24));
        assert!(near(estimate_score("some-model"), 0.5));
        assert!(near(estimate_score(""), 0.5));
    }

    #[test]
    fn size_words_move_the_estimate() {
        assert!(estimate_score("gpt-4o-mini") < estimate_score("gpt-4o"));
        assert!(estimate_score("model-8b-nano") < estimate_score("model-8b"));
        assert!(estimate_score("gemini-flash") < 0.5);
        assert!(estimate_score("gemini-flash-lite") < 0.5);
        assert!(estimate_score("llama-8b-instant") < estimate_score("llama-8b"));
        assert!(estimate_score("small-model") < 0.5);
        assert!(estimate_score("gemini-pro") > 0.5);
        assert!(estimate_score("mistral-large") > 0.5);
        assert!(estimate_score("some-ultra") > 0.5);
        assert!(estimate_score("Gemini-PRO") > 0.5, "case does not matter");
        assert!(
            estimate_score("professional") <= 0.5,
            "only whole words count"
        );
    }

    #[test]
    fn estimates_stay_in_range() {
        for id in [
            "x-9000b-pro-large-ultra",
            "nano-mini-lite-0.1b",
            "",
            "???",
            "7b",
            "1.5b-flash",
        ] {
            let score = estimate_score(id);
            assert!((0.05..=0.97).contains(&score), "{id}: {score}");
        }
    }

    #[test]
    fn a_new_model_reads_as_its_estimate() {
        let store = QualityStore::new();
        let quality = store.quality(&entry("a", "openai/gpt-oss-120b"), Task::Answer);
        assert_eq!(quality.basis, QualityBasis::Estimate);
        assert_eq!(quality.samples, 0);
        assert_eq!(quality.score, estimate_score("openai/gpt-oss-120b"));
        assert_eq!(store.typical_ms("a", Task::Answer), None);
    }

    #[test]
    fn learning_moves_the_score() {
        let model = entry("a", "mystery");
        let mut failing = QualityStore::new();
        let mut passing = QualityStore::new();
        for _ in 0..6 {
            failing.record_result("a", Task::Answer, false, Some(900.0));
            passing.record_result("a", Task::Answer, true, Some(300.0));
        }
        let before = QualityStore::new().quality(&model, Task::Answer);
        let down = failing.quality(&model, Task::Answer);
        let up = passing.quality(&model, Task::Answer);
        assert_eq!(down.basis, QualityBasis::Results);
        assert_eq!(down.samples, 6);
        assert!(
            down.score < before.score,
            "{} vs {}",
            down.score,
            before.score
        );
        assert!(up.score > before.score, "{} vs {}", up.score, before.score);
        assert!(up.score > down.score);
    }

    #[test]
    fn results_count_only_after_three_calls_and_only_for_their_task() {
        let model = entry("a", "mystery");
        let mut store = QualityStore::new();
        store.record_result("a", Task::Answer, false, None);
        store.record_result("a", Task::Answer, false, None);
        assert_eq!(
            store.quality(&model, Task::Answer).basis,
            QualityBasis::Estimate
        );
        store.record_result("a", Task::Answer, false, None);
        assert_eq!(
            store.quality(&model, Task::Answer).basis,
            QualityBasis::Results
        );
        assert_eq!(
            store.quality(&model, Task::QuizGenerate).basis,
            QualityBasis::Estimate
        );
    }

    #[test]
    fn the_pass_rate_is_an_exponentially_weighted_share() {
        let mut store = QualityStore::new();
        for passed in [true, true, false, true] {
            store.record_result("a", Task::Answer, passed, None);
        }
        let rate = store.models["a"].tasks[&Task::Answer].pass_rate;
        // Plain average while few: 1, 1, then 1 + (0 - 1) / 3, then the 1/4 share.
        let third = 1.0 + (0.0 - 1.0) / 3.0;
        let expected = third + 0.25 * (1.0 - third);
        assert!((rate - expected).abs() < 1e-12, "{rate} vs {expected}");
        for _ in 0..200 {
            store.record_result("a", Task::Answer, false, None);
        }
        assert!(
            store.models["a"].tasks[&Task::Answer].pass_rate < 1e-6,
            "old passes fade"
        );
    }

    #[test]
    fn typical_latency_follows_timed_calls_only() {
        let mut store = QualityStore::new();
        store.record_result("a", Task::Answer, true, Some(400.0));
        store.record_result("a", Task::Answer, true, None);
        store.record_result("a", Task::Answer, true, Some(f64::NAN));
        assert_eq!(store.typical_ms("a", Task::Answer), Some(400.0));
        store.record_result("a", Task::Answer, true, Some(600.0));
        assert_eq!(store.typical_ms("a", Task::Answer), Some(500.0));
        assert_eq!(store.typical_ms("a", Task::QuizGrade), None);
        assert_eq!(store.typical_ms("b", Task::Answer), None);
    }

    #[test]
    fn the_check_up_replaces_the_estimate() {
        let model = entry("a", "x-8b");
        let mut store = QualityStore::new();
        store.record_checkup("a", 4, 5);
        let quality = store.quality(&model, Task::Answer);
        assert_eq!(quality.basis, QualityBasis::CheckUp);
        assert_eq!(quality.samples, 5);
        assert!((quality.score - 0.8).abs() < 1e-12);
        assert_eq!(store.check_up("a"), Some((0.8, 5)));
        store.record_checkup("a", 9, 5);
        assert_eq!(
            store.check_up("a"),
            Some((1.0, 5)),
            "passed is capped at asked"
        );
        store.record_checkup("a", 0, 0);
        assert_eq!(
            store.check_up("a"),
            Some((1.0, 5)),
            "no questions asked changes nothing"
        );
    }

    #[test]
    fn blending_follows_the_spec() {
        let model = entry("a", "x-8b");
        let mut store = QualityStore::new();
        store.record_checkup("a", 4, 5);
        for _ in 0..8 {
            store.record_result("a", Task::Answer, false, None);
        }
        // Eight failed calls weigh 8 / 16 against the check-up score of 0.8.
        let quality = store.quality(&model, Task::Answer);
        assert_eq!(quality.basis, QualityBasis::Results);
        assert_eq!(quality.samples, 8);
        assert!((quality.score - 0.4).abs() < 1e-12, "{}", quality.score);
        // A task without live results still shows the check-up.
        let other = store.quality(&model, Task::TutorChat);
        assert_eq!(other.basis, QualityBasis::CheckUp);
        assert!((other.score - 0.8).abs() < 1e-12);

        // Without a check-up the base is the estimate.
        let mut plain = QualityStore::new();
        for _ in 0..8 {
            plain.record_result("a", Task::Answer, true, None);
        }
        let expected = 0.5 * estimate_score("x-8b") + 0.5 * 1.0;
        assert!((plain.quality(&model, Task::Answer).score - expected).abs() < 1e-12);
    }

    #[test]
    fn many_results_dominate_but_never_replace_the_base() {
        let model = entry("a", "x-8b");
        let mut store = QualityStore::new();
        store.record_checkup("a", 5, 5);
        for _ in 0..1000 {
            store.record_result("a", Task::Answer, false, None);
        }
        let score = store.quality(&model, Task::Answer).score;
        assert!(score > 0.0 && score < 0.05, "{score}");
    }

    #[test]
    fn the_model_id_falls_back_to_the_entry_id_when_the_model_name_is_empty() {
        let mut model = entry("custom-120b", "");
        model.model = String::new();
        let quality = QualityStore::new().quality(&model, Task::Answer);
        assert_eq!(quality.score, estimate_score("custom-120b"));
    }

    #[test]
    fn the_store_works_as_a_quality_book_behind_the_trait() {
        let mut store = QualityStore::new();
        store.record_result("a", Task::Answer, true, Some(250.0));
        let book: &dyn QualityBook = &store;
        assert_eq!(book.typical_ms("a", Task::Answer), Some(250.0));
        assert_eq!(
            book.quality(&entry("a", "x"), Task::Answer).basis,
            QualityBasis::Estimate
        );
    }

    #[test]
    fn persistence_round_trips() {
        let mut store = QualityStore::new();
        store.record_checkup("a", 3, 5);
        for index in 0..10 {
            store.record_result(
                "a",
                Task::Answer,
                index % 3 != 0,
                Some(100.0 + f64::from(index)),
            );
            store.record_result("a", Task::QuizGrade, true, None);
        }
        store.record_result("b", Task::Material, false, Some(1234.5));
        let text = store.to_json();
        let reloaded = QualityStore::from_json(&text).unwrap();
        assert_eq!(reloaded, store);
        assert_eq!(reloaded.to_json(), text);
        let model = entry("a", "x-8b");
        for task in Task::ALL {
            assert_eq!(
                reloaded.quality(&model, *task),
                store.quality(&model, *task)
            );
            assert_eq!(
                reloaded.typical_ms("a", *task),
                store.typical_ms("a", *task)
            );
        }
        assert_eq!(
            QualityStore::from_json(&QualityStore::new().to_json()).unwrap(),
            QualityStore::new()
        );
    }

    fn refused(text: &str) -> String {
        QualityStore::from_json(text)
            .err()
            .unwrap_or_else(|| panic!("accepted: {text}"))
    }

    #[test]
    fn malformed_data_is_refused_with_a_sentence() {
        let task = r#"{"pass_rate":0.5,"samples":4,"latency_ms":120.0,"latency_samples":4}"#;
        let good = format!(
            r#"{{"version":1,"models":{{"m":{{"check_up":{{"score":0.6,"samples":5}},"tasks":{{"answer":{task}}}}}}}}}"#
        );
        assert!(QualityStore::from_json(&good).is_ok());
        let bad: Vec<String> = vec![
            String::new(),
            "nonsense".to_string(),
            "[1]".to_string(),
            r#"{"version":9,"models":{}}"#.to_string(),
            r#"{"models":{}}"#.to_string(),
            r#"{"version":1}"#.to_string(),
            r#"{"version":1,"models":[]}"#.to_string(),
            r#"{"version":1,"models":{"m":5}}"#.to_string(),
            r#"{"version":1,"models":{"m":{"check_up":null}}}"#.to_string(),
            good.replace(r#""score":0.6"#, r#""score":1.5"#),
            good.replace(r#""score":0.6"#, r#""score":-0.1"#),
            good.replace(r#""score":0.6"#, r#""score":"high""#),
            good.replace(r#""samples":5"#, r#""samples":0"#),
            good.replace(r#""pass_rate":0.5"#, r#""pass_rate":2"#),
            good.replace(r#""samples":4,"latency_ms""#, r#""samples":0,"latency_ms""#),
            good.replace(r#""latency_ms":120.0"#, r#""latency_ms":-5.0"#),
            good.replace(r#""latency_ms":120.0"#, r#""latency_ms":null"#),
            good.replace(r#""latency_samples":4"#, r#""latency_samples":0"#),
            good.replace(r#""answer""#, r#""cook""#),
            good.replace(r#""check_up":{"score":0.6,"samples":5}"#, r#""check_up":3"#),
            good.replace(r#""samples":4,"#, r#""samples":-4,"#),
        ];
        for text in &bad {
            let message = refused(text);
            assert!(
                message.starts_with("The saved model quality results could not be read"),
                "{message}"
            );
            assert!(message.ends_with('.'), "{message}");
        }
    }

    #[test]
    fn caps_are_enforced() {
        let mut store = QualityStore::new();
        for index in 0..70 {
            store.record_result(&format!("model-{index}"), Task::Answer, true, None);
        }
        assert_eq!(store.models.len(), MAX_MODELS);
        assert!(QualityStore::from_json(&store.to_json()).is_ok());

        let entries: Vec<String> = (0..=MAX_MODELS)
            .map(|index| format!(r#""m{index}":{{"check_up":null,"tasks":{{}}}}"#))
            .collect();
        let message = refused(&format!(
            r#"{{"version":1,"models":{{{}}}}}"#,
            entries.join(",")
        ));
        assert!(message.contains("64 models"), "{message}");

        let padding = " ".repeat(MAX_FILE_BYTES);
        let message = refused(&format!(r#"{{"version":1,"models":{{}}}}{padding}"#));
        assert!(message.contains("256 KiB"), "{message}");
    }

    #[test]
    fn the_fullest_store_stays_under_the_file_cap() {
        let mut store = QualityStore::new();
        for index in 0..MAX_MODELS {
            let id = format!("{}-{index}", "m".repeat(120));
            store.record_checkup(&id, 3, 5);
            for task in Task::ALL {
                store.record_result(&id, *task, true, Some(123_456.789));
            }
        }
        let text = store.to_json();
        assert!(text.len() < MAX_FILE_BYTES, "{} bytes", text.len());
        assert_eq!(QualityStore::from_json(&text).unwrap(), store);
    }

    #[test]
    fn the_least_measured_model_makes_room() {
        let mut store = QualityStore::new();
        for index in 0..MAX_MODELS {
            let id = format!("model-{index}");
            for _ in 0..(index + 2) {
                store.record_result(&id, Task::Answer, true, None);
            }
        }
        store.record_result("newcomer", Task::Answer, true, None);
        assert!(!store.models.contains_key("model-0"));
        assert!(store.models.contains_key("model-1"));
        assert!(store.models.contains_key("newcomer"));
    }
}

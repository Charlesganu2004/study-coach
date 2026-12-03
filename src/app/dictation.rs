//! Dictation: hold a key, speak, and the words appear at the cursor. The page records the
//! clip; this file chooses who listens (a speech server on this PC first, Groq next), spells
//! the result the way the learner asked, and keeps the last twenty transcripts as text.
//!
//! The behaviour is modelled on what the Hex dictation app does for its users. Nothing from
//! that app is installed, called or copied. Audio is never kept: a clip exists on disk only as
//! a temporary upload file that is removed before the request ends.

use super::*;
use crate::conductor::unix_now;
use crate::engine::discovery::{self, FoundSpeech};
use crate::engine::types::{Failure, ProviderKind};
use crate::engine::voice as live;

pub(super) const HISTORY_FILE: &str = "dictation.json";
const MAX_HISTORY: usize = 20;
/// The longest transcript, in bytes: the same bound the voice room puts on one dictated turn.
const MAX_TEXT_BYTES: usize = 2300;
const MAX_FILE_BYTES: u64 = 128 * 1024;
const MAX_REPLACEMENTS: usize = 40;
const MAX_REMOVALS: usize = 40;
const MAX_SAY_CHARS: usize = 60;
const MAX_WRITE_CHARS: usize = 120;
const MAX_REMOVAL_CHARS: usize = 40;
/// The recognition hint is kept far below Groq's 224-token limit on the `prompt` field
/// (console.groq.com/docs/speech-to-text, checked 2026-12-01): at about two characters per
/// token for unusual words, 400 characters stay under it.
pub(super) const MAX_HINT_CHARS: usize = 400;
const MAX_HINT_TITLE_CHARS: usize = 60;
pub(super) const DEFAULT_KEY: &str = "ControlRight";
/// Fillers the learner can add to "never write these words" with one click.
const STARTER_FILLERS: [&str; 6] = ["um", "uh", "uhm", "erm", "hmm", "you know"];
/// Keys that type, move the cursor or close things cannot be the dictation key.
const REFUSED_KEY_PREFIXES: [&str; 12] = [
    "Key",
    "Digit",
    "Arrow",
    "Escape",
    "Tab",
    "Enter",
    "Backspace",
    "Space",
    "Delete",
    "Numpad",
    "Meta",
    "Context",
];
const ENGINES: [&str; 3] = ["this-pc", "groq", "browser"];
const NO_SERVICE: &str = "Dictation needs a speech service. Save a Groq connection in Models, or start a speech server on this PC and press Look again in the Dictation settings.";
const GROQ_LEAVES: &str = "Each recording you make goes to Groq to be turned into text, then it is deleted from this computer.";

fn unusable(reason: &str) -> String {
    format!("{HISTORY_FILE} cannot be used. {reason} Move {HISTORY_FILE} out of the data folder to start fresh, then open Study Coach again.")
}

/// What the learner chose for dictation. Saved with the other workspace settings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DictationSettings {
    /// A `KeyboardEvent.code` such as "ControlRight" or "F9".
    pub(super) key: String,
    /// "hold-lock" (hold to talk, or tap twice to lock) or "hold".
    pub(super) mode: String,
    pub(super) sounds: bool,
    /// A language code of two or three letters, or empty for the browser's language.
    pub(super) language: String,
    /// "When I say this, write that."
    pub(super) replacements: Vec<(String, String)>,
    /// "Never write these words."
    pub(super) removals: Vec<String>,
}

impl Default for DictationSettings {
    fn default() -> Self {
        Self {
            key: DEFAULT_KEY.into(),
            mode: "hold-lock".into(),
            sounds: true,
            language: String::new(),
            replacements: Vec::new(),
            removals: Vec::new(),
        }
    }
}

fn clean_line(value: &Value, most: usize, what: &str) -> Result<String, String> {
    let text = value
        .as_str()
        .ok_or_else(|| format!("{what} must be text."))?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() > most || text.chars().any(char::is_control) {
        return Err(format!("{what} can have at most {most} characters."));
    }
    Ok(text)
}

impl DictationSettings {
    /// Checks a body from the page and returns the settings it describes. Fields the body
    /// leaves out keep their value in `self`.
    pub(super) fn updated(&self, body: &Value) -> Result<Self, String> {
        let mut next = self.clone();
        if let Some(key) = body.get("key") {
            let key = key.as_str().unwrap_or("");
            let valid = (2..=24).contains(&key.len())
                && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
                && key
                    .bytes()
                    .next()
                    .is_some_and(|byte| byte.is_ascii_uppercase())
                && !REFUSED_KEY_PREFIXES
                    .iter()
                    .any(|prefix| key.starts_with(prefix));
            if !valid {
                return Err("That key cannot start dictation, because it is used for typing or moving around. Choose Ctrl, Alt, Shift, Caps Lock or a function key such as F9.".into());
            }
            next.key = key.to_owned();
        }
        if let Some(mode) = body.get("mode") {
            next.mode = match mode.as_str() {
                Some(mode @ ("hold-lock" | "hold")) => mode.to_owned(),
                _ => {
                    return Err(
                        "Choose hold to talk, or hold to talk with a double tap to lock.".into(),
                    )
                }
            };
        }
        if let Some(sounds) = body.get("sounds") {
            next.sounds = sounds
                .as_bool()
                .ok_or("Sounds must be on or off.".to_owned())?;
        }
        if let Some(language) = body.get("language") {
            let tag = language.as_str().unwrap_or("!").trim().to_ascii_lowercase();
            let primary = tag.split(['-', '_']).next().unwrap_or("");
            if !(primary.is_empty()
                || ((2..=3).contains(&primary.len())
                    && primary.bytes().all(|byte| byte.is_ascii_lowercase())))
            {
                return Err("Choose a language by its short code, for example en or es, or leave it empty to use your browser's language.".into());
            }
            next.language = primary.to_owned();
        }
        if let Some(list) = body.get("replacements") {
            let list = list
                .as_array()
                .filter(|list| list.len() <= MAX_REPLACEMENTS)
                .ok_or(format!(
                    "Word fixes hold at most {MAX_REPLACEMENTS} pairs of words."
                ))?;
            let mut pairs: Vec<(String, String)> = Vec::new();
            for pair in list {
                let say = clean_line(&pair["say"], MAX_SAY_CHARS, "The words you say")?;
                let write = clean_line(&pair["write"], MAX_WRITE_CHARS, "The words to write")?;
                if say.is_empty() {
                    return Err("Each word fix needs the words you say.".into());
                }
                if pairs.iter().any(|(old, _)| old.eq_ignore_ascii_case(&say)) {
                    return Err(format!("\"{say}\" appears twice in your word fixes."));
                }
                pairs.push((say, write));
            }
            next.replacements = pairs;
        }
        if let Some(list) = body.get("removals") {
            let list = list
                .as_array()
                .filter(|list| list.len() <= MAX_REMOVALS)
                .ok_or(format!(
                    "The never-write list holds at most {MAX_REMOVALS} words."
                ))?;
            let mut words: Vec<String> = Vec::new();
            for word in list {
                let word = clean_line(word, MAX_REMOVAL_CHARS, "A word to never write")?;
                if word.is_empty() {
                    return Err("A word to never write cannot be empty.".into());
                }
                if !words.iter().any(|old| old.eq_ignore_ascii_case(&word)) {
                    words.push(word);
                }
            }
            next.removals = words;
        }
        Ok(next)
    }

    pub(super) fn to_json(&self) -> Value {
        json!({
            "key": self.key,
            "mode": self.mode,
            "sounds": self.sounds,
            "language": self.language,
            "replacements": self.replacements.iter().map(|(say, write)| json!({"say": say, "write": write})).collect::<Vec<_>>(),
            "removals": self.removals,
        })
    }

    /// The settings saved in settings.json, or the defaults when there are none or they no
    /// longer pass the checks. The file itself is left alone until the learner saves.
    pub(super) fn saved(preferences: &Value) -> Self {
        preferences
            .get("dictation")
            .filter(|saved| saved.is_object())
            .and_then(|saved| Self::default().updated(saved).ok())
            .unwrap_or_default()
    }
}

/// The saved transcripts, newest last, and the speech server found on this PC this session.
#[derive(Clone)]
pub(super) struct Dictation {
    pub(super) settings: DictationSettings,
    entries: Vec<Value>,
    next_id: u64,
    /// Found by a look at the loopback address; never saved.
    pub(super) speech: Option<FoundSpeech>,
}

impl Dictation {
    pub(super) fn new(settings: DictationSettings) -> Self {
        Self {
            settings,
            entries: Vec::new(),
            next_id: 1,
            speech: None,
        }
    }

    /// Reads the history file when it exists. A file that does not pass every check is refused
    /// with a message that says what to do; it is never replaced.
    pub(super) fn load(directory: &Path, settings: DictationSettings) -> Result<Self, String> {
        let mut found = Self::new(settings);
        let path = directory.join(HISTORY_FILE);
        if !path.exists() {
            return Ok(found);
        }
        let text = load_text(&path, MAX_FILE_BYTES).map_err(|error| unusable(&error))?;
        let saved: Value =
            serde_json::from_str(&text).map_err(|_| unusable("It is not valid JSON."))?;
        if saved["version"] != 1 {
            return Err(unusable("It uses a format this version does not know."));
        }
        let next_id = saved["next_id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| unusable("Its numbering is invalid."))?;
        let entries = saved["entries"]
            .as_array()
            .filter(|entries| entries.len() <= MAX_HISTORY)
            .ok_or_else(|| unusable("It holds too many transcripts."))?;
        let mut seen = BTreeSet::new();
        for entry in entries {
            Self::check_entry(entry, next_id)
                .and_then(|id| {
                    seen.insert(id)
                        .then_some(())
                        .ok_or("A transcript appears twice.")
                })
                .map_err(unusable)?;
        }
        found.entries = entries.clone();
        found.next_id = next_id;
        Ok(found)
    }

    fn check_entry(entry: &Value, next_id: u64) -> Result<String, &'static str> {
        let id = entry["id"].as_str().ok_or("A transcript has no name.")?;
        id.strip_prefix('d')
            .and_then(|number| number.parse::<u64>().ok())
            .filter(|number| *number > 0 && *number < next_id && id == format!("d{number}"))
            .ok_or("A transcript has an invalid name.")?;
        if entry["at"].as_u64().is_none() {
            return Err("A transcript is missing its time.");
        }
        if !entry["engine"]
            .as_str()
            .is_some_and(|engine| ENGINES.contains(&engine))
        {
            return Err("A transcript has an unknown source.");
        }
        let text = entry["text"].as_str().unwrap_or("");
        if text.is_empty() || text.len() > MAX_TEXT_BYTES || text.chars().any(char::is_control) {
            return Err("A transcript is empty, too long or holds control characters.");
        }
        Ok(id.to_owned())
    }

    fn to_file(&self) -> String {
        json!({"version": 1, "next_id": self.next_id, "entries": self.entries}).to_string()
    }

    /// The transcripts, newest first, as the page shows them.
    fn listed(&self) -> Value {
        Value::Array(self.entries.iter().rev().cloned().collect())
    }

    /// The text of every saved transcript, for the check that no key was ever saved.
    pub(super) fn data(&self) -> Value {
        Value::Array(self.entries.clone())
    }
}

/// The words as they were heard, with the learner's word fixes applied: each "say" phrase is
/// replaced by what to write, then each never-write word is dropped together with the comma
/// that hung on it. Matching ignores case and only matches whole words.
pub(super) fn apply_fixes(text: &str, settings: &DictationSettings) -> String {
    let started_upper = text.chars().next().is_some_and(char::is_uppercase);
    let mut result = text.to_owned();
    for (say, write) in &settings.replacements {
        result = replace_phrase(&result, say, write);
    }
    for word in &settings.removals {
        result = replace_phrase(&result, word, "");
    }
    if !settings.removals.is_empty() {
        result = tidy_after_removal(&result);
        if started_upper {
            let mut letters = result.chars();
            if let Some(first) = letters.next() {
                result = first.to_uppercase().chain(letters).collect();
            }
        }
    }
    if !settings.removals.is_empty() && !result.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    result.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn lower_chars(text: &str) -> Vec<char> {
    text.chars()
        .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
        .collect()
}

/// Replaces every whole-word, case-insensitive occurrence of `phrase`.
fn replace_phrase(text: &str, phrase: &str, with: &str) -> String {
    let source: Vec<char> = text.chars().collect();
    let haystack = lower_chars(text);
    let needle = lower_chars(phrase);
    if needle.is_empty() || needle.len() > haystack.len() {
        return text.to_owned();
    }
    let word_edge = |ch: char| ch.is_alphanumeric();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < source.len() {
        let fits =
            at + needle.len() <= haystack.len() && haystack[at..at + needle.len()] == needle[..];
        let before_ok = at == 0 || !word_edge(source[at - 1]) || !word_edge(needle[0]);
        let after = at + needle.len();
        let after_ok = after >= source.len()
            || !word_edge(source[after])
            || !word_edge(needle[needle.len() - 1]);
        if fits && before_ok && after_ok {
            out.push_str(with);
            at = after;
        } else {
            out.push(source[at]);
            at += 1;
        }
    }
    out
}

/// Cleans the gaps a dropped word leaves: a comma with nothing before it, two commas in a row
/// and a comma at the start.
fn tidy_after_removal(text: &str) -> String {
    let mut result = text.to_owned();
    for _ in 0..4 {
        let before = result.clone();
        result = result
            .replace(" ,", ",")
            .replace(",,", ",")
            .replace(", ,", ",")
            .replace(" .", ".")
            .replace(" ?", "?")
            .replace(" !", "!")
            .replace(",?", "?")
            .replace(",!", "!")
            .replace(",.", ".");
        if result == before {
            break;
        }
    }
    result
        .trim_start_matches(|ch: char| ch == ',' || ch.is_whitespace())
        .to_owned()
}

/// A short list of words to spell the way the notes do: the titles of the learner's notes and
/// the words they asked to have written. It goes to the speech service as its `prompt`.
pub(super) fn build_hint<'a>(
    titles: impl Iterator<Item = &'a str>,
    settings: &DictationSettings,
) -> String {
    let mut terms: Vec<String> = Vec::new();
    let candidates = titles
        .map(str::to_owned)
        .chain(settings.replacements.iter().map(|(_, write)| write.clone()));
    for candidate in candidates {
        let mut term: String = candidate
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if term.chars().count() > MAX_HINT_TITLE_CHARS {
            term = term.chars().take(MAX_HINT_TITLE_CHARS).collect();
        }
        if term.is_empty() || terms.iter().any(|old| old.eq_ignore_ascii_case(&term)) {
            continue;
        }
        terms.push(term);
    }
    let mut hint = String::new();
    for term in terms {
        let added = if hint.is_empty() {
            term
        } else {
            format!(", {term}")
        };
        if hint.chars().count() + added.chars().count() > MAX_HINT_CHARS {
            break;
        }
        hint.push_str(&added);
    }
    hint
}

/// What one clip came to: the words, and who listened.
pub(super) struct Heard {
    pub(super) text: String,
    pub(super) engine: &'static str,
}

impl App {
    /// The titles of the learner's notes, for the recognition hint.
    fn note_titles(&self) -> Vec<&str> {
        self.sources["sources"]
            .as_array()
            .map(|sources| {
                sources
                    .iter()
                    .filter_map(|source| source["title"].as_str())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Who would listen right now, in the order this PC, Groq, nobody.
    fn listening(&self) -> Value {
        if let Some(found) = &self.dictation.speech {
            return json!({
                "engine": "this-pc",
                "name": found.name,
                "line": format!("{} on this computer is listening. Nothing you say leaves your computer.", found.name),
                "leaves": "Nothing leaves this computer.",
            });
        }
        if self.groq_key().is_some() {
            return json!({
                "engine": "groq",
                "name": "Groq",
                "line": "Groq is listening. Each recording goes to Groq to be turned into text, then it is deleted from this computer.",
                "leaves": GROQ_LEAVES,
            });
        }
        json!({
            "engine": "none",
            "name": null,
            "line": "No speech service is ready yet. Your browser may listen for you, or you can start a speech server on this PC, or save a Groq connection in Models.",
            "leaves": "Nothing leaves this computer until a service is ready. If your browser listens, its maker's speech service may receive your voice.",
        })
    }

    /// GET /api/dictation: the settings, the history, who listens and the limits the page
    /// shows in its forms.
    pub(super) fn dictation_state(&self) -> Value {
        json!({
            "settings": self.dictation.settings.to_json(),
            "history": self.dictation.listed(),
            "listening": self.listening(),
            "starter_fillers": STARTER_FILLERS,
            "limits": {
                "replacements": MAX_REPLACEMENTS,
                "removals": MAX_REMOVALS,
                "say": MAX_SAY_CHARS,
                "write": MAX_WRITE_CHARS,
                "removal": MAX_REMOVAL_CHARS,
                "history": MAX_HISTORY,
            },
        })
    }

    /// POST /api/dictation/look: looks for a speech server on this PC (GET requests to the
    /// loopback address only) and says what is found.
    pub(super) fn dictation_look(&mut self, fetch: &discovery::Fetch<'_>) -> Value {
        self.dictation.speech = discovery::scan_speech(fetch);
        self.dictation_state()
    }

    /// POST /api/dictation/settings: saves the key, the mode, the sounds, the language and the
    /// word fixes in the workspace settings. Nothing is saved unless every part passes.
    pub(super) fn save_dictation_settings(&mut self, body: &Value) -> Result<Value, (u16, String)> {
        let next = self
            .dictation
            .settings
            .updated(body)
            .map_err(|error| (400, error))?;
        if self.contains_secret(&next.to_json().to_string()) {
            return Err((
                400,
                "A configured credential cannot be saved as a word fix.".into(),
            ));
        }
        let previous = std::mem::replace(&mut self.dictation.settings, next);
        if let Err(error) = self.write_preferences(
            &self.selected_profile,
            self.guide_visible,
            self.chat_profiles.as_deref(),
        ) {
            self.dictation.settings = previous;
            return Err(error);
        }
        Ok(self.dictation_state())
    }

    /// Turns one recording into words. A speech server on this PC is used when one was found;
    /// the audio then never leaves the computer, and a server that stops answering is reported
    /// instead of quietly switching to the cloud. Otherwise the saved Groq connection listens.
    /// The recording is written to a temporary file for the upload and removed before this
    /// returns. `groq_url` is where Groq's speech service is reached.
    pub(super) fn transcribe_clip(
        &self,
        body: &Value,
        groq_url: &str,
    ) -> Result<Heard, (u16, String)> {
        let groq_key = self.groq_key();
        let local = self.dictation.speech.as_ref();
        if local.is_none() && groq_key.is_none() {
            return Err((400, NO_SERVICE.to_owned()));
        }
        let (content_type, extension) =
            body["mime"].as_str().and_then(live::audio_format).ok_or((
                400,
                "This recording type is not supported. Try again in another browser.".to_owned(),
            ))?;
        let audio = live::decode_base64(body["audio_base64"].as_str().unwrap_or(""))
            .map_err(|error| (400, error))?;
        live::check_audio_size(audio.len()).map_err(|error| (400, error))?;
        let language = Some(self.dictation.settings.language.as_str())
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                body["language"].as_str().and_then(|tag| {
                    let primary = tag.split(['-', '_']).next().unwrap_or("");
                    ((2..=3).contains(&primary.len())
                        && primary.bytes().all(|byte| byte.is_ascii_alphabetic()))
                    .then(|| primary.to_ascii_lowercase())
                })
            });
        let path = self.directory.join(format!(
            ".voice-{}.tmp",
            random_token().map_err(|error| (500, error))?
        ));
        let _guard = voice::TemporaryAudio(path.clone());
        private_file(&path, true)
            .and_then(|mut file| {
                file.write_all(&audio)
                    .and_then(|()| file.flush())
                    .map_err(|_| "Cannot prepare the recording.".to_owned())
            })
            .map_err(|error| (500, error))?;
        let name = format!("clip.{extension}");
        let hint = build_hint(self.note_titles().into_iter(), &self.dictation.settings);
        let local_url = local.map(FoundSpeech::transcription_url);
        let (listener, engine, service) = match (local, &local_url) {
            (Some(found), Some(url)) => (
                live::Listener {
                    url,
                    key: None,
                    model: &found.model,
                    kind: ProviderKind::Other,
                },
                "this-pc",
                "The speech server on this PC",
            ),
            _ => (
                live::Listener {
                    url: groq_url,
                    key: groq_key.as_deref(),
                    model: live::TRANSCRIBE_MODEL,
                    kind: ProviderKind::Groq,
                },
                "groq",
                "Groq",
            ),
        };
        let heard = live::transcribe(
            &listener,
            &path,
            &name,
            content_type,
            language.as_deref(),
            Some(&hint),
            unix_now(),
        )
        .map_err(|failure: Failure| {
            if engine == "this-pc" {
                (
                    502,
                    format!("{} Start it again, then press Look again in the Dictation settings. Nothing was sent anywhere else.", failure.sentence(service)),
                )
            } else {
                self.voice_failure(&failure, service)
            }
        })?;
        if self.contains_secret(&heard) {
            return Err((
                502,
                "The recording could not be turned into text. Try again.".into(),
            ));
        }
        let mut text = apply_fixes(&heard, &self.dictation.settings);
        let mut end = text.len().min(MAX_TEXT_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        Ok(Heard { text, engine })
    }

    /// Keeps one transcript in the history, newest last, and writes the file. Nothing changes
    /// when the file cannot be written. Returns whether it was kept.
    fn remember(&mut self, text: &str, engine: &str) -> bool {
        let clean: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if clean.is_empty() {
            return false;
        }
        let previous = self.dictation.clone();
        let id = format!("d{}", self.dictation.next_id);
        self.dictation.next_id += 1;
        self.dictation
            .entries
            .push(json!({"id": id, "at": unix_now(), "text": clean, "engine": engine}));
        let surplus = self.dictation.entries.len().saturating_sub(MAX_HISTORY);
        self.dictation.entries.drain(..surplus);
        let written = atomic_write(
            &self.directory,
            HISTORY_FILE,
            self.dictation.to_file().as_bytes(),
        );
        if written.is_err() {
            self.dictation = previous;
        }
        written.is_ok()
    }

    /// POST /api/dictation/transcribe: one clip to words, kept in the history as text.
    pub(super) fn dictation_transcribe(
        &mut self,
        body: &Value,
        groq_url: &str,
    ) -> Result<Value, (u16, String)> {
        let heard = self.transcribe_clip(body, groq_url)?;
        let saved = self.remember(&heard.text, heard.engine);
        Ok(json!({
            "text": heard.text,
            "engine": heard.engine,
            "saved": saved,
            "history": self.dictation.listed(),
        }))
    }

    /// POST /api/dictation/text: words the browser's own speech recognition heard. They get the
    /// same word fixes as any other transcript and the same place in the history.
    pub(super) fn dictation_text(&mut self, body: &Value) -> Result<Value, (u16, String)> {
        let heard = body["text"].as_str().unwrap_or("").trim();
        if heard.is_empty() || heard.len() > MAX_TEXT_BYTES || heard.chars().any(char::is_control) {
            return Err((
                400,
                "Send between 1 and 2,300 characters of text with no control characters.".into(),
            ));
        }
        if self.contains_secret(heard) {
            return Err((400, "A configured credential cannot be dictated.".into()));
        }
        let text = apply_fixes(heard, &self.dictation.settings);
        let saved = self.remember(&text, "browser");
        Ok(json!({
            "text": text,
            "engine": "browser",
            "saved": saved,
            "history": self.dictation.listed(),
        }))
    }

    /// DELETE /api/dictation/history: removes every saved transcript.
    pub(super) fn dictation_clear(&mut self) -> Result<Value, (u16, String)> {
        let previous = self.dictation.entries.clone();
        self.dictation.entries.clear();
        if let Err(error) = atomic_write(
            &self.directory,
            HISTORY_FILE,
            self.dictation.to_file().as_bytes(),
        ) {
            self.dictation.entries = previous;
            return Err((500, error));
        }
        Ok(json!({"history": self.dictation.listed()}))
    }
}

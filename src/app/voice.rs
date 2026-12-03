//! The voice room's routes: which engines are ready, the short-lived Gemini Live session,
//! speech to text for push-to-talk dictation, and the saved transcripts.
//!
//! Audio is never kept. A recording exists on disk only as a temporary upload file that is
//! removed before the request ends, and the transcript holds words, not sound.

use super::*;
use crate::conductor::unix_now;
use crate::engine::types::{Failure, Task, UsageEvent};
use crate::engine::voice as live;

pub(super) const CONVERSATIONS_FILE: &str = "conversations.json";
const MAX_CONVERSATIONS: usize = 50;
const MAX_TURNS: usize = 200;
const MAX_POSTED_TURNS: usize = 24;
const MAX_TURN_BYTES: usize = 4000;
const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOKENS_PER_POST: u64 = 10_000_000;
/// The largest request body of the dictation route: a recording in base64 plus its JSON.
pub(super) const TRANSCRIBE_BODY_LIMIT: usize = 9 * 1024 * 1024;
const ENGINES: [&str; 2] = ["gemini-live", "relay"];
/// The kind and the name letter of the entries this file owns; the other kinds belong to their
/// own writers.
const VOICE_KIND: &str = "voice";
const VOICE_PREFIX: char = 'v';

const GEMINI_LEAVES: &str = "While the room is open, your voice and the tutor's replies travel to Google. Your notes go too, but only the ones you tick.";
const RELAY_LEAVES: &str = "Your browser turns your speech into text. Depending on the browser, that step may use its maker's speech service. The text, and any notes you tick, go to the model that answers.";
const STUDIO_LEAVES: &str = "Each sentence the tutor says goes to Groq to be turned into sound, and the sound is played and then dropped. It is never saved.";
const DICTATION_LEAVES: &str = "Each recording you make goes to Groq to be turned into text, then it is deleted from this computer.";

/// The saved Gemini Live voice, or the default when settings.json names none or names one the
/// table no longer holds. The file itself is left as it is until the learner saves a choice.
pub(super) fn saved_live_voice(preferences: &Value) -> String {
    preferences["live_voice"]
        .as_str()
        .filter(|voice| live::is_live_voice(voice))
        .unwrap_or(live::DEFAULT_LIVE_VOICE)
        .to_owned()
}

fn unusable(reason: &str) -> String {
    format!("{CONVERSATIONS_FILE} cannot be used. {reason} Move {CONVERSATIONS_FILE} out of the data folder to start fresh, then open Study Coach again.")
}

/// The saved voice conversations: a bounded, validated list of transcripts.
#[derive(Clone)]
pub(super) struct Conversations {
    entries: Vec<Value>,
    next_id: u64,
}

impl Default for Conversations {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
        }
    }
}

impl Conversations {
    /// Reads the file when it exists. A file that does not pass every check is refused with a
    /// message that says what to do; it is never replaced.
    pub(super) fn load(directory: &Path) -> Result<Self, String> {
        let path = directory.join(CONVERSATIONS_FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = load_text(&path, MAX_FILE_BYTES as u64).map_err(|error| unusable(&error))?;
        let saved: Value =
            serde_json::from_str(&text).map_err(|_| unusable("It is not valid JSON."))?;
        if saved["version"] != 1 {
            return Err(unusable("It uses a format this version does not know."));
        }
        let next_id = saved["next_id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| unusable("Its numbering is invalid."))?;
        let entries = saved["conversations"]
            .as_array()
            .filter(|entries| entries.len() <= MAX_CONVERSATIONS)
            .ok_or_else(|| unusable("It holds too many conversations."))?;
        let mut seen = BTreeSet::new();
        for entry in entries {
            Self::check_entry(entry, next_id)
                .and_then(|id| {
                    seen.insert(id)
                        .then_some(())
                        .ok_or("A conversation appears twice.")
                })
                .map_err(unusable)?;
        }
        Ok(Self {
            entries: entries.clone(),
            next_id,
        })
    }

    /// The checks on one saved conversation. Every entry, whoever wrote it, has a `kind`, a
    /// name made of one lower case letter and a number below `next_id`, and the times
    /// `started` and `updated`. Voice transcripts own the letter `v` and the kind `voice` and
    /// are checked in full. An entry of any other kind, for example the tutor's, is checked for
    /// the common fields only and is kept exactly as its writer left it.
    fn check_entry(entry: &Value, next_id: u64) -> Result<String, &'static str> {
        let id = entry["id"].as_str().ok_or("A conversation has no name.")?;
        let kind = entry["kind"]
            .as_str()
            .filter(|kind| {
                !kind.is_empty()
                    && kind.len() <= 32
                    && kind
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
            })
            .ok_or("A conversation has no type.")?;
        let mut letters = id.chars();
        let prefix = letters
            .next()
            .filter(char::is_ascii_lowercase)
            .ok_or("A conversation has an invalid name.")?;
        letters
            .as_str()
            .parse::<u64>()
            .ok()
            .filter(|number| *number > 0 && *number < next_id && id == format!("{prefix}{number}"))
            .ok_or("A conversation has an invalid name.")?;
        if (kind == VOICE_KIND) != (prefix == VOICE_PREFIX) {
            return Err("A conversation name does not match its type.");
        }
        if entry["started"].as_u64().is_none() || entry["updated"].as_u64().is_none() {
            return Err("A conversation is missing details.");
        }
        if kind != VOICE_KIND {
            return Ok(id.to_owned());
        }
        if !entry["engine"]
            .as_str()
            .is_some_and(|engine| ENGINES.contains(&engine))
        {
            return Err("A conversation is missing details.");
        }
        let turns = entry["turns"]
            .as_array()
            .filter(|turns| turns.len() <= MAX_TURNS)
            .ok_or("A conversation holds too many turns.")?;
        for turn in turns {
            let text = turn["text"].as_str().unwrap_or("");
            if !["user", "tutor"].contains(&turn["role"].as_str().unwrap_or(""))
                || text.trim().is_empty()
                || text.len() > MAX_TURN_BYTES
                || turn["at"].as_u64().is_none()
            {
                return Err("A conversation holds a turn that is not valid.");
            }
        }
        Ok(id.to_owned())
    }

    /// Every saved conversation, for the check against saved keys.
    pub(super) fn data(&self) -> Value {
        Value::Array(self.entries.clone())
    }

    /// One line per saved conversation, newest first: enough for a list the learner can pick
    /// from, without the words themselves.
    fn summaries(&self) -> Value {
        let mut ordered: Vec<(usize, &Value)> = self.entries.iter().enumerate().collect();
        // Entries saved in the same second keep their order of saving, the later one first.
        ordered.sort_by_key(|(position, entry)| {
            std::cmp::Reverse((entry["updated"].as_u64().unwrap_or(0), *position))
        });
        Value::Array(
            ordered
                .into_iter()
                .map(|(_, entry)| {
                    let turns = entry["turns"].as_array();
                    let first_words = turns
                        .and_then(|turns| turns.iter().find(|turn| turn["role"] == "user"))
                        .and_then(|turn| turn["text"].as_str())
                        .unwrap_or("");
                    json!({
                        "id": entry["id"],
                        "kind": entry["kind"],
                        "engine": entry["engine"],
                        "started": entry["started"],
                        "updated": entry["updated"],
                        "turns": turns.map_or(0, Vec::len),
                        "preview": first_words.chars().take(120).collect::<String>(),
                    })
                })
                .collect(),
        )
    }

    pub(super) fn find(&self, id: &str) -> Option<&Value> {
        self.entries.iter().find(|entry| entry["id"] == id)
    }

    /// The list without one conversation, or nothing when there is no such conversation.
    fn without(&self, id: &str) -> Option<Self> {
        self.find(id)?;
        let mut next = self.clone();
        next.entries.retain(|entry| entry["id"] != id);
        Some(next)
    }

    fn to_json(&self) -> String {
        json!({"version":1,"next_id":self.next_id,"conversations":self.entries}).to_string()
    }

    /// The list after adding turns to a conversation, or starting one. Nothing changes here;
    /// the caller keeps the result only once it is saved. The oldest other conversations are
    /// dropped to stay under the count and size limits.
    fn with_turns(
        &self,
        id: Option<&str>,
        engine: &str,
        turns: Vec<Value>,
        now: u64,
    ) -> Result<(Self, String), (u16, String)> {
        let mut next = self.clone();
        let id = match id {
            Some(id) => {
                let entry = next
                    .entries
                    .iter_mut()
                    .find(|entry| entry["id"] == id && entry["kind"] == VOICE_KIND)
                    .ok_or((
                        400,
                        "That voice conversation was not found. Start a new session.".to_owned(),
                    ))?;
                if entry["engine"] != engine {
                    return Err((
                        400,
                        "That voice conversation belongs to another voice engine.".into(),
                    ));
                }
                let saved = entry["turns"].as_array_mut().expect("validated turns");
                if saved.len() + turns.len() > MAX_TURNS {
                    return Err((
                        400,
                        "This voice conversation is full. Start a new session to keep talking."
                            .into(),
                    ));
                }
                saved.extend(turns);
                entry["updated"] = json!(now);
                id.to_owned()
            }
            None => {
                let id = format!("{VOICE_PREFIX}{}", next.next_id);
                next.next_id = next
                    .next_id
                    .checked_add(1)
                    .ok_or((500, "Voice conversation numbers ran out.".to_owned()))?;
                next.entries.push(json!({"id":id,"kind":VOICE_KIND,"engine":engine,"started":now,"updated":now,"turns":turns}));
                while next.entries.len() > MAX_CONVERSATIONS {
                    next.entries.remove(0);
                }
                id
            }
        };
        while next.to_json().len() > MAX_FILE_BYTES {
            let other = next
                .entries
                .iter()
                .position(|entry| entry["id"] != id.as_str())
                .ok_or((
                    400,
                    "This voice conversation is too long to save. Start a new session.".to_owned(),
                ))?;
            next.entries.remove(other);
        }
        Ok((next, id))
    }
}

fn missing_conversation() -> (u16, String) {
    (
        404,
        "That conversation was not found. It may already have been deleted.".to_owned(),
    )
}

/// A recording on disk for the length of one request. It is removed when this value goes away,
/// whether the request worked or not.
struct TemporaryAudio(PathBuf);

impl Drop for TemporaryAudio {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl App {
    /// The saved Google key a Live session is started with, never shown to the page.
    fn gemini_key(&self) -> Option<String> {
        self.saved_key_for(live::is_gemini_address)
    }

    /// The saved Groq key that turns recordings into text: a saved connection to Groq, or the
    /// Groq key saved for the bundled models.
    fn groq_key(&self) -> Option<String> {
        self.saved_key_for(live::is_groq_address)
            .or_else(|| (!self.keys.groq.is_empty()).then(|| self.keys.groq.clone()))
    }

    fn saved_key_for(&self, wanted: fn(&str) -> bool) -> Option<String> {
        self.connections.profiles().iter().find_map(|profile| {
            let (endpoint, key) = self.connections.credentials(profile["id"].as_str()?)?;
            (wanted(endpoint) && !key.is_empty()).then(|| key.to_owned())
        })
    }

    fn voice_failure(&self, failure: &Failure, service: &str) -> (u16, String) {
        let sentence = failure.sentence(service);
        if self.contains_secret(&sentence) {
            return (
                502,
                format!("{service} could not be reached. Try again in a moment."),
            );
        }
        (502, sentence)
    }

    /// The notes the learner ticked for this room, or none. Notes are sent only when the page
    /// names them.
    fn voice_notes(&self, body: &Value) -> Result<Option<Value>, (u16, String)> {
        if body.get("source_ids").is_none() {
            return Ok(None);
        }
        let selected = self.selected_sources(body)?;
        if self.contains_secret(&selected.to_string()) {
            return Err((
                400,
                "A configured credential cannot be used as study content.".into(),
            ));
        }
        Ok(Some(selected))
    }

    /// GET /api/voice/options: the engines in the order they are tried, and whether each is
    /// ready. The first ready one is the default.
    pub(super) fn voice_options(&self) -> Value {
        let gemini = self.gemini_key().is_some();
        let relay = self.models_body()["models"]
            .as_array()
            .is_some_and(|models| {
                models
                    .iter()
                    .any(|model| model["enabled"] == true && model["state"] == "ready")
            });
        let dictation = self.groq_key().is_some();
        let engines = json!([
            {"id":"gemini-live","label":"Gemini Live","ready":gemini,
             "reason":(!gemini).then_some("Live voice needs a Google Gemini connection. Add one in Models: you paste a key, which is a private code from Google, and it stays on this computer."),
             "summary":"You talk and the tutor answers out loud right away, and you can interrupt.",
             "leaves":GEMINI_LEAVES,
             "voice":self.live_voice,
             "default_voice":live::DEFAULT_LIVE_VOICE,
             "voices":live::live_voices_json()},
            {"id":"relay","label":"Relay","ready":relay,
             "reason":(!relay).then_some("No model is ready yet. Add a free one in Models, then come back."),
             "summary":"Your browser listens, the tutor writes an answer, and your browser reads it aloud.",
             "leaves":RELAY_LEAVES,
             "studio":{"ready":dictation,"voices":live::STUDIO_VOICES,
              "reason":(!dictation).then_some("Studio voices need a Groq connection. Add one in Models: you paste a key, which is a private code from Groq, and it stays on this computer."),
              "leaves":STUDIO_LEAVES}},
        ]);
        let default = ["gemini-live", "relay"]
            .into_iter()
            .zip([gemini, relay])
            .find_map(|(id, ready)| ready.then_some(id));
        json!({
            "engines": engines,
            "default": default,
            "dictation": {
                "ready": dictation,
                "reason": (!dictation).then_some("Push-to-talk dictation needs a saved Groq connection. Add one in Models."),
                "leaves": DICTATION_LEAVES,
            },
            "session_seconds": live::SESSION_SECONDS,
        })
    }

    /// POST /api/voice/settings: saves the Gemini Live voice in the workspace settings. The name
    /// must be one the voice table holds; nothing is written otherwise.
    pub(super) fn save_voice_settings(&mut self, body: &Value) -> Result<Value, (u16, String)> {
        let voice = body["live_voice"]
            .as_str()
            .filter(|voice| live::is_live_voice(voice))
            .ok_or((
                400,
                "That voice is not one the tutor can speak with. Choose one from the list."
                    .to_owned(),
            ))?
            .to_owned();
        let previous = std::mem::replace(&mut self.live_voice, voice);
        if let Err(error) = self.write_preferences(
            &self.selected_profile,
            self.guide_visible,
            self.chat_profiles.as_deref(),
        ) {
            self.live_voice = previous;
            return Err(error);
        }
        Ok(json!({"live_voice": self.live_voice}))
    }

    /// POST /api/voice/session: what the voice page needs to start. For Gemini Live that is a
    /// short-lived token requested with the saved key, the socket address and the setup
    /// message. `token_base` is where the token is requested.
    pub(super) fn voice_session(
        &self,
        body: &Value,
        token_base: &str,
    ) -> Result<Value, (u16, String)> {
        let push_to_talk = match body["mode"].as_str() {
            Some("push-to-talk") => true,
            Some("hands-free") => false,
            _ => return Err((400, "Choose push-to-talk or hands-free.".into())),
        };
        let mode = if push_to_talk {
            "push-to-talk"
        } else {
            "hands-free"
        };
        let notes = self.voice_notes(body)?;
        let result = match body["engine"].as_str() {
            Some("gemini-live") => {
                let key = self.gemini_key().ok_or((
                    400,
                    "Live voice needs a Google Gemini connection. Add one in Models first."
                        .to_owned(),
                ))?;
                if !live::is_live_voice(&self.live_voice) {
                    return Err((
                        400,
                        "The saved tutor voice is not one the tutor can speak with. Choose another voice and start again."
                            .to_owned(),
                    ));
                }
                let (instruction, shared, trimmed) = match &notes {
                    Some(selected) => {
                        let sources = selected["sources"].as_array().cloned().unwrap_or_default();
                        let (limited, shared, trimmed) = live::limit_notes(&sources);
                        (
                            tutor::system_message(live::tutor_instruction(), Some(&limited)),
                            shared,
                            trimmed,
                        )
                    }
                    None => (live::tutor_instruction().to_owned(), 0, false),
                };
                let token = live::mint_token(token_base, &key, unix_now())
                    .map_err(|failure| self.voice_failure(&failure, "Google Gemini Live"))?;
                json!({
                    "engine": "gemini-live",
                    "mode": mode,
                    "model": live::LIVE_MODEL,
                    "voice": self.live_voice,
                    "url": live::LIVE_SOCKET,
                    "token": token.value,
                    "expires_at": token.expires_at,
                    "session_seconds": live::SESSION_SECONDS,
                    "setup": live::setup_message(push_to_talk, &instruction, &self.live_voice),
                    "notes": {"shared": shared, "trimmed": trimmed},
                })
            }
            Some("relay") => {
                let shared = notes
                    .as_ref()
                    .and_then(|selected| selected["sources"].as_array())
                    .map_or(0, Vec::len);
                json!({"engine":"relay","mode":mode,"notes":{"shared":shared,"trimmed":false}})
            }
            _ => return Err((400, "Choose Gemini Live or the relay.".into())),
        };
        if self.contains_secret(&result.to_string()) {
            return Err((
                500,
                "The voice session could not be prepared safely.".into(),
            ));
        }
        Ok(result)
    }

    /// POST /api/voice/transcribe: one recording to words. `url` is the speech to text
    /// service. The recording is written to a temporary file for the upload and removed before
    /// this returns.
    pub(super) fn voice_transcribe(&self, body: &Value, url: &str) -> Result<Value, (u16, String)> {
        let key = self.groq_key().ok_or((
            400,
            "Push-to-talk dictation needs a saved Groq connection. Add one in Models first."
                .to_owned(),
        ))?;
        let (content_type, extension) =
            body["mime"].as_str().and_then(live::audio_format).ok_or((
                400,
                "This recording type is not supported. Try again in another browser.".to_owned(),
            ))?;
        let audio = live::decode_base64(body["audio_base64"].as_str().unwrap_or(""))
            .map_err(|error| (400, error))?;
        live::check_audio_size(audio.len()).map_err(|error| (400, error))?;
        let language = body["language"].as_str().and_then(|tag| {
            let primary = tag.split(['-', '_']).next().unwrap_or("");
            ((2..=3).contains(&primary.len())
                && primary.bytes().all(|byte| byte.is_ascii_alphabetic()))
            .then(|| primary.to_ascii_lowercase())
        });
        let path = self.directory.join(format!(
            ".voice-{}.tmp",
            random_token().map_err(|error| (500, error))?
        ));
        let _guard = TemporaryAudio(path.clone());
        private_file(&path, true)
            .and_then(|mut file| {
                file.write_all(&audio)
                    .and_then(|()| file.flush())
                    .map_err(|_| "Cannot prepare the recording.".to_owned())
            })
            .map_err(|error| (500, error))?;
        let name = format!("clip.{extension}");
        let text = live::transcribe(
            url,
            &key,
            &path,
            &name,
            content_type,
            language.as_deref(),
            unix_now(),
        )
        .map_err(|failure| self.voice_failure(&failure, "Groq"))?;
        if self.contains_secret(&text) {
            return Err((
                502,
                "The recording could not be turned into text. Try again.".into(),
            ));
        }
        let mut end = text.len().min(2300);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Ok(json!({"text": &text[..end]}))
    }

    /// POST /api/voice/speak: one short piece of the tutor's reply spoken with a studio voice.
    /// `url` is the text to speech service. The sound goes back to the page and is never kept.
    pub(super) fn voice_speak(&mut self, body: &Value, url: &str) -> Result<Value, (u16, String)> {
        let text = body["text"].as_str().map_or("", str::trim);
        if text.is_empty() || text.chars().count() > live::MAX_SPEAK_CHARS {
            return Err((
                400,
                format!(
                    "Send between 1 and {} characters to speak at a time.",
                    live::MAX_SPEAK_CHARS
                ),
            ));
        }
        let voice = body["voice"]
            .as_str()
            .filter(|voice| live::STUDIO_VOICES.contains(voice))
            .ok_or((
                400,
                "That is not one of the studio voices. Choose one from the list.".to_owned(),
            ))?
            .to_owned();
        if self.contains_secret(text) {
            return Err((
                400,
                "A configured credential cannot be spoken aloud.".into(),
            ));
        }
        let key = self.groq_key().ok_or((
            400,
            "Studio voices need a saved Groq connection. Add one in Models first.".to_owned(),
        ))?;
        let now = unix_now();
        let started = std::time::Instant::now();
        let sound = live::speak(url, &key, text, &voice, now)
            .map_err(|failure| self.voice_failure(&failure, "Groq"))?;
        self.usage.record(&UsageEvent {
            at: now,
            task: Task::VoiceTurn,
            model_id: live::SPEAK_MODEL.to_owned(),
            input_tokens: crate::engine::types::estimate_tokens(text.len()),
            output_tokens: 0,
            ms: started.elapsed().as_secs_f64() * 1000.0,
            outcome: "ok",
            reason: None,
        });
        self.save_engine().map_err(|error| (500, error))?;
        Ok(json!({
            "audio_base64": live::encode_base64(&sound),
            "mime": "audio/wav",
            "voice": voice,
        }))
    }

    /// GET /api/conversations: the saved conversations, newest first, without their words.
    pub(super) fn conversation_list(&self) -> Value {
        json!({"conversations": self.conversations.summaries()})
    }

    /// GET /api/conversations/{id}: one saved conversation with all its turns.
    pub(super) fn conversation_get(&self, id: &str) -> Result<Value, (u16, String)> {
        self.conversations
            .find(id)
            .map(|entry| json!({"conversation": entry}))
            .ok_or_else(missing_conversation)
    }

    /// DELETE /api/conversations/{id}: removes one conversation from the file for good. The
    /// file is rewritten first; the list in memory changes only once that worked.
    pub(super) fn conversation_delete(&mut self, id: &str) -> Result<Value, (u16, String)> {
        let next = self
            .conversations
            .without(id)
            .ok_or_else(missing_conversation)?;
        atomic_write(
            &self.directory,
            CONVERSATIONS_FILE,
            next.to_json().as_bytes(),
        )
        .map_err(|error| (500, error))?;
        self.conversations = next;
        Ok(self.conversation_list())
    }

    /// POST /api/voice/transcript: saves the turns of a voice room and counts the usage that
    /// came with them. The first post of a session starts a conversation; later posts name it
    /// and add to it.
    pub(super) fn voice_transcript(&mut self, body: &Value) -> Result<Value, (u16, String)> {
        let engine = body["engine"]
            .as_str()
            .filter(|engine| ENGINES.contains(engine))
            .ok_or((
                400,
                "Say which voice engine these turns came from.".to_owned(),
            ))?;
        let posted = body["turns"]
            .as_array()
            .filter(|turns| (1..=MAX_POSTED_TURNS).contains(&turns.len()))
            .ok_or((
                400,
                format!("Send between 1 and {MAX_POSTED_TURNS} turns at a time."),
            ))?;
        let now = unix_now();
        let mut turns = Vec::with_capacity(posted.len());
        for turn in posted {
            let role = turn["role"]
                .as_str()
                .filter(|role| ["user", "tutor"].contains(role))
                .ok_or((
                    400,
                    "Each turn must come from you or from the tutor.".to_owned(),
                ))?;
            let text = turn["text"]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= MAX_TURN_BYTES)
                .ok_or((
                    400,
                    format!("Each turn needs words, at most {MAX_TURN_BYTES} bytes long."),
                ))?;
            if self.contains_secret(text) {
                return Err((
                    400,
                    "A configured credential cannot be saved in a transcript.".into(),
                ));
            }
            turns.push(json!({"role":role,"text":text,"at":now}));
        }
        let count = |field: &str| -> Result<u64, (u16, String)> {
            match body["usage"].get(field) {
                None | Some(Value::Null) => Ok(0),
                Some(value) => value
                    .as_u64()
                    .filter(|count| *count <= MAX_TOKENS_PER_POST)
                    .ok_or((
                        400,
                        "Usage counts must be whole numbers within a sensible range.".to_owned(),
                    )),
            }
        };
        let (input_tokens, output_tokens) = (count("input_tokens")?, count("output_tokens")?);
        let saved = body["conversation_id"].as_str();
        if body
            .get("conversation_id")
            .is_some_and(|id| !id.is_null() && !id.is_string())
        {
            return Err((400, "The conversation name must be text.".into()));
        }
        let (next, id) = self.conversations.with_turns(saved, engine, turns, now)?;
        atomic_write(
            &self.directory,
            CONVERSATIONS_FILE,
            next.to_json().as_bytes(),
        )
        .map_err(|error| (500, error))?;
        let length = next
            .entries
            .iter()
            .find(|entry| entry["id"] == id.as_str())
            .and_then(|entry| entry["turns"].as_array())
            .map_or(0, Vec::len);
        self.conversations = next;
        // Relay replies are counted when the Conductor answers them; only a live session
        // brings usage of its own.
        if engine == "gemini-live" && input_tokens + output_tokens > 0 {
            self.usage.record(&UsageEvent {
                at: now,
                task: Task::VoiceTurn,
                model_id: live::LIVE_MODEL.to_owned(),
                input_tokens,
                output_tokens,
                ms: body["seconds"]
                    .as_f64()
                    .filter(|s| s.is_finite() && *s >= 0.0)
                    .map_or(0.0, |s| s.min(3600.0) * 1000.0),
                outcome: "ok",
                reason: None,
            });
            self.save_engine().map_err(|error| (500, error))?;
        }
        Ok(json!({"conversation_id": id, "saved": posted.len(), "turns": length}))
    }
}

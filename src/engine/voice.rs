//! The voice room: the short-lived Gemini Live session, its setup message, and the Groq
//! speech to text relay.
//!
//! The saved key reaches Google and Groq only through the curl transport. What goes back to
//! the page is a token that expires on its own, never the key.

use super::providers;
use super::transport::{self, Request, Upload};
use super::types::{Failure, ProviderKind};
use serde_json::{json, Value};
use std::path::Path;

/// A live model on Google's free list (research/speech.md, checked 2026-12-01).
pub const LIVE_MODEL: &str = "gemini-3.8-live";
/// The socket for sessions that start with a short-lived token, without the token itself.
pub const LIVE_SOCKET: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContentConstrained";
/// Where the short-lived token is requested.
pub const TOKEN_BASE: &str = "https://generativelanguage.googleapis.com";
/// Groq speech to text, as the research lists it.
pub const TRANSCRIBE_URL: &str = "https://api.groq.com/openai/v1/audio/transcriptions";
pub const TRANSCRIBE_MODEL: &str = "whisper-large-v3-turbo";
/// Groq text to speech (research/speech.md, verified 2026-12-01 against
/// https://console.groq.com/docs/text-to-speech and
/// https://console.groq.com/docs/text-to-speech/orpheus): one request speaks at most 200
/// characters, and `response_format` is always sent because the two Groq pages disagree on the
/// default.
pub const SPEAK_URL: &str = "https://api.groq.com/openai/v1/audio/speech";
pub const SPEAK_MODEL: &str = "canopylabs/orpheus-v1-english";
/// The six English voices of that model.
pub const STUDIO_VOICES: [&str; 6] = ["autumn", "diana", "hannah", "austin", "daniel", "troy"];
/// The most characters one spoken request may carry.
pub const MAX_SPEAK_CHARS: usize = 200;
const MAX_SPEECH_BYTES: usize = 8 * 1024 * 1024;
/// An audio-only session lasts 15 minutes at most (aistudio.google.com/docs/live-api/
/// session-management, checked 2026-12-02).
pub const SESSION_SECONDS: u64 = 900;
/// The token accepts messages for 20 minutes and a new session for one.
const TOKEN_SECONDS: u64 = 1200;
const NEW_SESSION_SECONDS: u64 = 60;
/// The most note text sent to the live model as part of its instruction.
pub const MAX_NOTES_BYTES: usize = 48 * 1024;
/// The most audio one dictation clip may hold, after decoding.
pub const MAX_AUDIO_BYTES: usize = 6 * 1024 * 1024;
const MIN_AUDIO_BYTES: usize = 64;

/// The tutor's standing instruction for a live session, written for anyone who studies.
const TUTOR_INSTRUCTION: &str = "You are a patient voice tutor for anyone who studies, from high school students to adult learners. Speak in plain everyday words and short sentences. Explain one idea at a time, then check understanding with one short question. Encourage the student without flattery. If you are not sure of something, say so. If the student starts talking, stop and listen. Answer in the language the student speaks.";

/// A short-lived token for one Live session and the Unix second it stops working.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub value: String,
    pub expires_at: u64,
}

/// The host of an HTTPS address, in lower case.
fn host_of(endpoint: &str) -> Option<String> {
    let rest = endpoint.strip_prefix("https://")?;
    let authority = rest.split('/').next()?;
    let host = authority.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// True for an address on Google's Gemini service, the one a Live session needs.
pub fn is_gemini_address(endpoint: &str) -> bool {
    host_of(endpoint).as_deref() == Some("generativelanguage.googleapis.com")
}

/// True for an address on Groq, the service that turns recorded speech into text.
pub fn is_groq_address(endpoint: &str) -> bool {
    ProviderKind::from_endpoint(endpoint) == ProviderKind::Groq
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Unix seconds as an RFC 3339 time in UTC, the form the token request takes.
pub fn iso_time(seconds: u64) -> String {
    let (year, month, day) = civil_from_days((seconds / 86_400) as i64);
    let rest = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Asks Google for a token that starts one Live session. `base` is the service address
/// without a path; the saved key travels only in a header that curl reads from its standard
/// input. `now` is Unix seconds.
///
/// The request is the one Google documents for ephemeral tokens (aistudio.google.com/docs/
/// live-api/ephemeral-tokens, checked 2026-12-02): `POST /v1beta/auth_tokens` with the key in
/// `x-goog-api-key` and the body fields `uses`, `expireTime` and `newSessionExpireTime`. The
/// token is the `name` field of the reply (aistudio.google.com/api-reference/live, same date).
pub fn mint_token(base: &str, key: &str, now: u64) -> Result<Token, Failure> {
    let url = format!("{base}/v1beta/auth_tokens");
    let body = json!({
        "uses": 1,
        "expireTime": iso_time(now + TOKEN_SECONDS),
        "newSessionExpireTime": iso_time(now + NEW_SESSION_SECONDS),
    });
    let secret = [("x-goog-api-key", key)];
    let request = Request::post(&url, &body)
        .with_secret_headers(&secret)
        .with_timeout(20);
    let reply = transport::send(&request)?;
    if let Some(failure) =
        providers::classify_failure(ProviderKind::Gemini, &reply.meta, &reply.body, now)
    {
        return Err(failure);
    }
    let value = reply
        .json()
        .and_then(|body| body["name"].as_str().map(str::to_owned))
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 2048
                && name.is_ascii()
                && name != key
                && !name.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        })
        .ok_or(Failure::ProviderError(reply.meta.status))?;
    Ok(Token {
        value,
        expires_at: now + TOKEN_SECONDS,
    })
}

/// The notes a live session may read, as the data block of its instruction: whole notes while
/// they fit in `MAX_NOTES_BYTES`, then the start of the first one that does not. Returns the
/// notes, how many were included and whether anything was cut.
pub fn limit_notes(sources: &[Value]) -> (Value, usize, bool) {
    let mut kept = Vec::new();
    let mut used = 0usize;
    let mut trimmed = false;
    for source in sources {
        let text = source["text"].as_str().unwrap_or("");
        let overhead = source["id"].as_str().unwrap_or("").len()
            + source["title"].as_str().unwrap_or("").len()
            + 48;
        let room = MAX_NOTES_BYTES.saturating_sub(used + overhead);
        if text.len() <= room {
            used += overhead + text.len();
            kept.push(source.clone());
            continue;
        }
        trimmed = true;
        if room >= 200 {
            let mut end = room;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let mut cut = source.clone();
            cut["text"] = json!(&text[..end]);
            kept.push(cut);
        }
        break;
    }
    let count = kept.len();
    (json!({ "sources": kept }), count, trimmed)
}

/// The prebuilt voices of the live model, each with the one-word description Google gives.
/// Source: https://aistudio.google.com/docs/speech-generation#voices (the 30 prebuilt voices),
/// read on 2026-12-02. The Live page https://aistudio.google.com/docs/live-api/capabilities
/// says the live model has "30 preset voices" without naming them, and says the voices of
/// the speech-generation guide differ slightly, so a name the live service refuses shows up
/// as a plain error when the session opens. The field that names the voice in the setup
/// message is `generationConfig.speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName`
/// (https://aistudio.google.com/api-reference/generate-content, read on 2026-12-02).
pub const LIVE_VOICES: [(&str, &str); 30] = [
    ("Zephyr", "Bright"),
    ("Puck", "Upbeat"),
    ("Charon", "Informative"),
    ("Kore", "Firm"),
    ("Fenrir", "Excitable"),
    ("Leda", "Youthful"),
    ("Orus", "Firm"),
    ("Aoede", "Breezy"),
    ("Callirrhoe", "Easy-going"),
    ("Autonoe", "Bright"),
    ("Enceladus", "Breathy"),
    ("Iapetus", "Clear"),
    ("Umbriel", "Easy-going"),
    ("Algieba", "Smooth"),
    ("Despina", "Smooth"),
    ("Erinome", "Clear"),
    ("Algenib", "Gravelly"),
    ("Rasalgethi", "Informative"),
    ("Laomedeia", "Upbeat"),
    ("Achernar", "Soft"),
    ("Alnilam", "Firm"),
    ("Schedar", "Even"),
    ("Gacrux", "Mature"),
    ("Pulcherrima", "Forward"),
    ("Achird", "Friendly"),
    ("Zubenelgenubi", "Casual"),
    ("Vindemiatrix", "Gentle"),
    ("Sadachbia", "Lively"),
    ("Sadaltager", "Knowledgeable"),
    ("Sulafat", "Warm"),
];
/// The voice preselected until the learner picks another: Google's own example voice.
pub const DEFAULT_LIVE_VOICE: &str = "Kore";

/// Whether `voice` is one of the names in `LIVE_VOICES`, spelled exactly.
pub fn is_live_voice(voice: &str) -> bool {
    LIVE_VOICES.iter().any(|(name, _)| *name == voice)
}

/// The voices as the page lists them: `{id, description}` in table order.
pub fn live_voices_json() -> Value {
    Value::Array(
        LIVE_VOICES
            .iter()
            .map(|(id, description)| json!({"id": id, "description": description}))
            .collect(),
    )
}

/// The text of the tutor's instruction before any notes are added.
pub fn tutor_instruction() -> &'static str {
    TUTOR_INSTRUCTION
}

/// The first message of a Live session: the live model, audio replies in the chosen prebuilt
/// voice (a name from `LIVE_VOICES`), a transcript of both sides and the tutor's instruction. For push-to-talk the model does not decide when the
/// learner has finished: the page marks the start and the end of each turn.
pub fn setup_message(push_to_talk: bool, instruction: &str, voice: &str) -> Value {
    let detection = if push_to_talk {
        json!({"disabled": true})
    } else {
        json!({"silenceDurationMs": 700})
    };
    json!({"setup": {
        "model": format!("models/{LIVE_MODEL}"),
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {"voiceConfig": {"prebuiltVoiceConfig": {"voiceName": voice}}},
        },
        "systemInstruction": {"parts": [{"text": instruction}]},
        "realtimeInputConfig": {"automaticActivityDetection": detection},
        "inputAudioTranscription": {},
        "outputAudioTranscription": {},
    }})
}

/// Writes bytes as standard base64 with padding.
pub fn encode_base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let first = u32::from(group[0]);
        let second = group.get(1).copied().map_or(0, u32::from);
        let third = group.get(2).copied().map_or(0, u32::from);
        let joined = (first << 16) | (second << 8) | third;
        text.push(char::from(DIGITS[(joined >> 18) as usize & 63]));
        text.push(char::from(DIGITS[(joined >> 12) as usize & 63]));
        text.push(if group.len() > 1 {
            char::from(DIGITS[(joined >> 6) as usize & 63])
        } else {
            '='
        });
        text.push(if group.len() > 2 {
            char::from(DIGITS[joined as usize & 63])
        } else {
            '='
        });
    }
    text
}

/// Decodes standard base64 with or without padding.
pub fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let invalid = || "The recording could not be read. Record it again.".to_owned();
    let trimmed = text.trim_end_matches('=');
    if text.len() - trimmed.len() > 2 || trimmed.len() % 4 == 1 {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(trimmed.len() / 4 * 3 + 3);
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in trimmed.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(invalid()),
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count & 0xff) as u8);
        }
    }
    Ok(bytes)
}

/// The content type and file extension for a recording the browser made, or `None` when the
/// speech service would not read it.
pub fn audio_format(mime: &str) -> Option<(&'static str, &'static str)> {
    match mime.split(';').next().unwrap_or("").trim() {
        "audio/webm" => Some(("audio/webm", "webm")),
        "audio/ogg" => Some(("audio/ogg", "ogg")),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some(("audio/wav", "wav")),
        "audio/mp4" | "audio/m4a" => Some(("audio/mp4", "m4a")),
        "audio/mpeg" => Some(("audio/mpeg", "mp3")),
        "audio/flac" => Some(("audio/flac", "flac")),
        _ => None,
    }
}

/// Checks the size of a decoded recording.
pub fn check_audio_size(length: usize) -> Result<(), String> {
    if length < MIN_AUDIO_BYTES {
        return Err(
            "The recording was empty. Hold the button while you speak, then let go.".into(),
        );
    }
    if length > MAX_AUDIO_BYTES {
        return Err("The recording is too long. Keep it under a few minutes and try again.".into());
    }
    Ok(())
}

/// The speech to text service one recording goes to: Groq with its saved key, or a server on
/// this PC that needs no key.
#[derive(Clone, Copy, Debug)]
pub struct Listener<'a> {
    pub url: &'a str,
    pub key: Option<&'a str>,
    pub model: &'a str,
    pub kind: ProviderKind,
}

/// Sends one recording to the speech to text service and returns the words. `file` is the
/// temporary copy of the audio; the caller removes it. `prompt` is the recognition hint, a
/// short list of words to spell the way the learner's notes do.
pub fn transcribe(
    listener: &Listener<'_>,
    file: &Path,
    file_name: &str,
    content_type: &str,
    language: Option<&str>,
    prompt: Option<&str>,
    now: u64,
) -> Result<String, Failure> {
    let mut fields = vec![
        ("model", listener.model),
        ("response_format", "json"),
        ("temperature", "0"),
    ];
    if let Some(language) = language {
        fields.push(("language", language));
    }
    if let Some(prompt) = prompt.filter(|prompt| !prompt.is_empty()) {
        fields.push(("prompt", prompt));
    }
    let upload = Upload::new(listener.url, "file", file, file_name)
        .with_key(listener.key)
        .with_content_type(content_type)
        .with_fields(&fields)
        .with_timeout(60);
    let reply = transport::send_upload(&upload)?;
    if let Some(failure) = providers::classify_failure(listener.kind, &reply.meta, &reply.body, now)
    {
        return Err(failure);
    }
    reply
        .json()
        .and_then(|body| body["text"].as_str().map(|text| text.trim().to_owned()))
        .ok_or(Failure::ProviderError(reply.meta.status))
}

/// Speaks one short piece of text with one of the studio voices and returns the sound as a
/// WAV file. The sound stays in memory; nothing is written to disk.
pub fn speak(url: &str, key: &str, text: &str, voice: &str, now: u64) -> Result<Vec<u8>, Failure> {
    let body = json!({
        "model": SPEAK_MODEL,
        "input": text,
        "voice": voice,
        "response_format": "wav",
    });
    let request = Request::post(url, &body)
        .with_key(Some(key))
        .with_timeout(60)
        .with_max_response_bytes(MAX_SPEECH_BYTES);
    let reply = transport::send(&request)?;
    if let Some(failure) =
        providers::classify_failure(ProviderKind::Groq, &reply.meta, &reply.body, now)
    {
        return Err(failure);
    }
    if reply.body.len() < 44 || !reply.body.starts_with(b"RIFF") {
        return Err(Failure::ProviderError(reply.meta.status));
    }
    Ok(reply.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(iso_time(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn only_the_gemini_host_and_groq_count() {
        assert!(is_gemini_address(
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        ));
        assert!(is_gemini_address(
            "https://Generativelanguage.Googleapis.com:443/v1beta/openai/chat/completions"
        ));
        assert!(!is_gemini_address("https://googleapis.com/v1"));
        assert!(!is_gemini_address(
            "https://generativelanguage.googleapis.com.example.org/v1"
        ));
        assert!(!is_gemini_address(
            "http://127.0.0.1:11434/v1/chat/completions"
        ));
        assert!(is_groq_address(
            "https://api.groq.com/openai/v1/chat/completions"
        ));
        assert!(!is_groq_address(
            "https://api.openai.com/v1/chat/completions"
        ));
    }

    #[test]
    fn base64_round_trips_and_refuses_anything_else() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("aGVsbG8").unwrap(), b"hello");
        assert_eq!(decode_base64("").unwrap(), b"");
        assert!(decode_base64("aGVs bG8=").is_err());
        assert!(decode_base64("aGVsbG8===").is_err());
        assert!(decode_base64("a").is_err());
        assert!(decode_base64("aGVs-G8=").is_err());
    }

    #[test]
    fn base64_is_written_with_padding_and_reads_back() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(decode_base64(&encode_base64(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn the_studio_voices_are_the_six_english_ones() {
        assert_eq!(STUDIO_VOICES.len(), 6);
        assert!(STUDIO_VOICES.contains(&"autumn") && STUDIO_VOICES.contains(&"troy"));
        assert_eq!(SPEAK_MODEL, "canopylabs/orpheus-v1-english");
        assert_eq!(MAX_SPEAK_CHARS, 200);
    }

    #[test]
    fn recordings_are_limited_by_type_and_size() {
        assert_eq!(
            audio_format("audio/webm;codecs=opus"),
            Some(("audio/webm", "webm"))
        );
        assert_eq!(audio_format("audio/x-wav"), Some(("audio/wav", "wav")));
        assert_eq!(audio_format("text/html"), None);
        assert!(check_audio_size(10).is_err());
        assert!(check_audio_size(MAX_AUDIO_BYTES + 1).is_err());
        assert!(check_audio_size(4096).is_ok());
    }

    #[test]
    fn the_setup_asks_for_audio_replies_and_both_transcripts() {
        let hands_free = setup_message(false, "Be kind.", "Puck");
        let setup = &hands_free["setup"];
        assert_eq!(setup["model"], format!("models/{LIVE_MODEL}"));
        assert_eq!(setup["generationConfig"]["responseModalities"][0], "AUDIO");
        assert_eq!(setup["systemInstruction"]["parts"][0]["text"], "Be kind.");
        assert_eq!(
            setup["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]
                ["voiceName"],
            "Puck"
        );
        assert!(setup["inputAudioTranscription"].is_object());
        assert!(setup["outputAudioTranscription"].is_object());
        assert_eq!(
            setup["realtimeInputConfig"]["automaticActivityDetection"]["silenceDurationMs"],
            700
        );
        let push = setup_message(true, "x", DEFAULT_LIVE_VOICE);
        assert_eq!(
            push["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
            true
        );
    }

    #[test]
    fn the_voice_table_has_thirty_distinct_names_and_the_default_is_in_it() {
        let mut names: Vec<&str> = LIVE_VOICES.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 30);
        assert!(is_live_voice(DEFAULT_LIVE_VOICE));
        assert!(is_live_voice("Sulafat"));
        assert!(!is_live_voice("kore"));
        assert!(!is_live_voice("Nobody"));
        assert!(!is_live_voice(""));
        assert_eq!(live_voices_json()[3]["id"], "Kore");
        assert_eq!(live_voices_json()[3]["description"], "Firm");
    }

    #[test]
    fn notes_are_cut_at_the_size_limit_and_say_so() {
        let small = vec![json!({"id":"U1","title":"A","text":"short note"})];
        let (notes, count, trimmed) = limit_notes(&small);
        assert_eq!((count, trimmed), (1, false));
        assert_eq!(notes["sources"][0]["text"], "short note");
        let big = vec![
            json!({"id":"U1","title":"A","text":"x".repeat(MAX_NOTES_BYTES - 1000)}),
            json!({"id":"U2","title":"B","text":"é".repeat(5000)}),
            json!({"id":"U3","title":"C","text":"never reached"}),
        ];
        let (notes, count, trimmed) = limit_notes(&big);
        assert!(trimmed);
        assert_eq!(count, 2);
        assert!(notes.to_string().len() <= MAX_NOTES_BYTES + 512);
        assert!(!notes.to_string().contains("never reached"));
    }

    /// One answer of a fake service on loopback; it keeps the raw request it was sent.
    fn serve_once(status: u16, body: &'static str) -> (String, Arc<Mutex<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                received.extend_from_slice(&buffer[..count]);
                let text = String::from_utf8_lossy(&received).into_owned();
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text[..split]
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if received.len() >= split + 4 + length {
                        break;
                    }
                }
                if count == 0 {
                    break;
                }
            }
            *kept.lock().unwrap() = received;
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        (address, seen)
    }

    #[test]
    fn a_token_is_requested_with_the_key_in_a_header_and_passed_through() {
        let (base, seen) = serve_once(200, r#"{"name":"auth_tokens/short-lived-123"}"#);
        let token = mint_token(&base, "test-key-123", 1_700_000_000).unwrap();
        assert_eq!(token.value, "auth_tokens/short-lived-123");
        assert_eq!(token.expires_at, 1_700_000_000 + TOKEN_SECONDS);
        let request = String::from_utf8(seen.lock().unwrap().clone()).unwrap();
        assert!(request.starts_with("POST /v1beta/auth_tokens HTTP/1.1"));
        assert!(request
            .to_ascii_lowercase()
            .contains("x-goog-api-key: test-key-123"));
        // The page documents this exact request: version path, header and the three body fields.
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(head
            .to_ascii_lowercase()
            .contains("content-type: application/json"));
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            body,
            json!({
                "uses": 1,
                "expireTime": "2023-11-14T22:33:20Z",
                "newSessionExpireTime": "2023-11-14T22:14:20Z",
            })
        );
    }

    #[test]
    fn a_refused_key_and_an_unreadable_reply_are_failures() {
        let (base, _) = serve_once(
            403,
            r#"{"error":{"message":"API key not valid","status":"PERMISSION_DENIED"}}"#,
        );
        assert!(mint_token(&base, "test-key-123", 1_700_000_000).is_err());
        let (base, _) = serve_once(200, r#"{"other":1}"#);
        assert!(matches!(
            mint_token(&base, "test-key-123", 1_700_000_000),
            Err(Failure::ProviderError(200))
        ));
    }
}

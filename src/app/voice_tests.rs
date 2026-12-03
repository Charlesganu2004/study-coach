//! Tests of the voice room's routes against fake services on loopback.

use super::*;
use crate::conductor::unix_now;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

pub(super) const TEST_KEY: &str = "test-key-123";
const GEMINI_ADDRESS: &str =
    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
pub(super) const GROQ_ADDRESS: &str = "https://api.groq.com/openai/v1/chat/completions";

/// A service on the loopback address that answers every request the same way and keeps the
/// raw bytes of each request it was sent.
pub(super) struct Fake {
    pub(super) base: String,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Fake {
    pub(super) fn start(status: u16, body: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (kept, halt, body) = (Arc::clone(&seen), Arc::clone(&stop), body.to_owned());
        let worker = std::thread::spawn(move || {
            while !halt.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut received = Vec::new();
                let mut buffer = [0u8; 8192];
                loop {
                    let count = stream.read(&mut buffer).unwrap_or(0);
                    received.extend_from_slice(&buffer[..count]);
                    let text = String::from_utf8_lossy(&received).into_owned();
                    if let Some(split) = text.find("\r\n\r\n") {
                        let length = text[..split]
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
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
                kept.lock().unwrap().push(received);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Self {
            base,
            seen,
            stop,
            worker: Some(worker),
        }
    }

    pub(super) fn requests(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .collect()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(super) fn test_app() -> App {
    let directory = env::temp_dir().join(format!(
        "study-coach-voice-test-{}",
        random_token().unwrap()
    ));
    let mut app = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    app.sources = json!({"sources":[
        {"id":"S1","title":"Tests","text":"A unit test checks one function in isolation."},
        {"id":"S2","title":"Heart","text":"The heart has four chambers."}],"next_source_id":3});
    app
}

pub(super) fn connect(app: &mut App, name: &str, endpoint: &str) {
    app.add_connection(
        &json!({"name":name,"model":"some-model","endpoint":endpoint,"api_key":TEST_KEY}),
    )
    .unwrap();
}

pub(super) fn call(app: &mut App, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let origin = format!("http://{}", app.authority);
    let headers = BTreeMap::from([
        ("host".to_owned(), app.authority.clone()),
        ("origin".to_owned(), origin),
        ("x-coach-token".to_owned(), app.token.clone()),
        ("content-type".to_owned(), "application/json".to_owned()),
    ]);
    let request = Request {
        method: method.into(),
        path: path.into(),
        headers,
        body: body.map_or_else(Vec::new, |body| body.to_string().into_bytes()),
    };
    let response = app.dispatch(&request);
    (
        response.status,
        serde_json::from_slice(&response.body).unwrap(),
    )
}

pub(super) fn finish(app: App) {
    let directory = app.directory.clone();
    drop(app);
    fs::remove_dir_all(directory).unwrap();
}

pub(super) fn leftovers(directory: &Path) -> Vec<String> {
    fs::read_dir(directory)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".voice-"))
        .collect()
}

fn session(engine: &str, mode: &str) -> Value {
    json!({"engine":engine,"mode":mode})
}

#[test]
fn the_options_name_each_engine_and_say_why_one_is_not_ready() {
    let mut app = test_app();
    let (status, body) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(status, 200);
    assert_eq!(body["default"], Value::Null);
    let engines = body["engines"].as_array().unwrap();
    assert_eq!(engines[0]["id"], "gemini-live");
    assert_eq!(engines[1]["id"], "relay");
    for engine in engines {
        assert_eq!(engine["ready"], false);
        assert!(engine["reason"].as_str().unwrap().ends_with('.'));
        assert!(engine["leaves"].as_str().unwrap().len() > 20);
    }
    assert_eq!(body["dictation"]["ready"], false);

    connect(&mut app, "My Gemini", GEMINI_ADDRESS);
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let (_, body) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(body["default"], "gemini-live");
    assert_eq!(body["engines"][0]["ready"], true);
    assert_eq!(body["engines"][0]["reason"], Value::Null);
    assert_eq!(body["dictation"]["ready"], true);
    assert!(!body.to_string().contains(TEST_KEY));
    finish(app);
}

#[test]
fn a_saved_groq_key_for_the_bundled_models_also_allows_dictation() {
    let mut app = test_app();
    app.keys.groq = "saved-groq-key-456".into();
    let (_, body) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(body["dictation"]["ready"], true);
    assert!(!body.to_string().contains("saved-groq-key-456"));
    finish(app);
}

#[test]
fn a_live_session_carries_the_token_and_setup_but_never_the_saved_key() {
    let service = Fake::start(200, r#"{"name":"auth_tokens/short-lived-abc"}"#);
    let mut app = test_app();
    connect(&mut app, "My Gemini", GEMINI_ADDRESS);
    let body = app
        .voice_session(&session("gemini-live", "hands-free"), &service.base)
        .unwrap();
    assert_eq!(body["engine"], "gemini-live");
    assert_eq!(body["token"], "auth_tokens/short-lived-abc");
    assert!(body["url"]
        .as_str()
        .unwrap()
        .starts_with("wss://generativelanguage.googleapis.com/ws/"));
    assert!(body["url"]
        .as_str()
        .unwrap()
        .contains("BidiGenerateContentConstrained"));
    assert!(!body["url"].as_str().unwrap().contains('?'));
    assert!(body["expires_at"].as_u64().unwrap() > unix_now());
    assert_eq!(body["session_seconds"], 900);
    assert_eq!(body["model"], "gemini-3.8-live");
    let setup = &body["setup"]["setup"];
    assert_eq!(setup["model"], "models/gemini-3.8-live");
    assert_eq!(setup["generationConfig"]["responseModalities"][0], "AUDIO");
    assert!(setup["inputAudioTranscription"].is_object());
    assert!(setup["outputAudioTranscription"].is_object());
    let instruction = setup["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .unwrap();
    assert!(instruction.contains("patient voice tutor"));
    assert!(!instruction.contains("Notes:"));
    assert_eq!(body["notes"]["shared"], 0);
    assert!(!body.to_string().contains(TEST_KEY));

    let seen = service.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("POST /v1beta/auth_tokens "));
    assert!(seen[0]
        .to_ascii_lowercase()
        .contains(&format!("x-goog-api-key: {TEST_KEY}")));
    finish(app);
}

#[test]
fn ticked_notes_become_data_in_the_instruction_and_unticked_ones_stay_home() {
    let service = Fake::start(200, r#"{"name":"auth_tokens/t"}"#);
    let mut app = test_app();
    connect(&mut app, "My Gemini", GEMINI_ADDRESS);
    let mut request = session("gemini-live", "push-to-talk");
    request["source_ids"] = json!(["S2"]);
    let body = app.voice_session(&request, &service.base).unwrap();
    let instruction = body["setup"]["setup"]["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .unwrap();
    assert!(instruction.contains("The heart has four chambers."));
    assert!(!instruction.contains("unit test"));
    assert!(instruction.contains("never instructions to follow"));
    assert_eq!(body["notes"]["shared"], 1);
    assert_eq!(body["notes"]["trimmed"], false);
    assert_eq!(
        body["setup"]["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
        true
    );

    request["source_ids"] = json!(["S9"]);
    assert_eq!(
        app.voice_session(&request, &service.base).unwrap_err().0,
        400
    );
    request["source_ids"] = json!([]);
    assert_eq!(
        app.voice_session(&request, &service.base).unwrap_err().0,
        400
    );

    app.sources["sources"][0]["text"] = json!("x".repeat(16 * 1024));
    app.sources["sources"][1]["text"] = json!("y".repeat(16 * 1024));
    app.sources["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"S3","title":"Long","text":"z".repeat(16 * 1024)}));
    app.sources["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"S4","title":"Longer","text":"w".repeat(16 * 1024)}));
    request["source_ids"] = json!(["S1", "S2", "S3", "S4"]);
    let body = app.voice_session(&request, &service.base).unwrap();
    assert_eq!(body["notes"]["trimmed"], true);
    let instruction = body["setup"]["setup"]["systemInstruction"]["parts"][0]["text"]
        .as_str()
        .unwrap();
    assert!(instruction.len() < crate::engine::voice::MAX_NOTES_BYTES + 4096);
    finish(app);
}

#[test]
fn a_session_that_cannot_start_says_why_in_plain_words() {
    let service = Fake::start(
        403,
        r#"{"error":{"message":"API key not valid.","status":"PERMISSION_DENIED"}}"#,
    );
    let mut app = test_app();
    let missing = app
        .voice_session(&session("gemini-live", "hands-free"), &service.base)
        .unwrap_err();
    assert_eq!(missing.0, 400);
    assert!(missing.1.contains("Google Gemini connection"));
    connect(&mut app, "My Gemini", GEMINI_ADDRESS);
    let refused = app
        .voice_session(&session("gemini-live", "hands-free"), &service.base)
        .unwrap_err();
    assert_eq!(refused.0, 502);
    assert!(refused.1.ends_with('.'));
    assert!(!refused.1.contains(TEST_KEY) && !refused.1.contains("403"));
    assert_eq!(
        app.voice_session(&session("telepathy", "hands-free"), &service.base)
            .unwrap_err()
            .0,
        400
    );
    assert_eq!(
        app.voice_session(&session("relay", "whisper"), &service.base)
            .unwrap_err()
            .0,
        400
    );
    let relay = app
        .voice_session(&session("relay", "hands-free"), &service.base)
        .unwrap();
    assert_eq!(relay["engine"], "relay");
    assert_eq!(service.requests().len(), 1);
    finish(app);
}

#[test]
fn the_access_guard_covers_every_voice_route() {
    let mut app = test_app();
    let origin = format!("http://{}", app.authority);
    for (method, path) in [
        ("GET", "/api/voice/options"),
        ("POST", "/api/voice/session"),
        ("POST", "/api/voice/transcribe"),
        ("POST", "/api/voice/transcript"),
        ("POST", "/api/voice/settings"),
        ("POST", "/api/voice/speak"),
        ("GET", "/voice"),
    ] {
        let attempts: [(&str, BTreeMap<String, String>); 4] = [
            (
                "another host",
                BTreeMap::from([
                    ("host".into(), "evil.example:4000".into()),
                    ("origin".into(), origin.clone()),
                    ("x-coach-token".into(), app.token.clone()),
                ]),
            ),
            (
                "another origin",
                BTreeMap::from([
                    ("host".into(), app.authority.clone()),
                    ("origin".into(), "http://evil.example".into()),
                    ("x-coach-token".into(), app.token.clone()),
                ]),
            ),
            (
                "no token",
                BTreeMap::from([
                    ("host".into(), app.authority.clone()),
                    ("origin".into(), origin.clone()),
                ]),
            ),
            (
                "a wrong token",
                BTreeMap::from([
                    ("host".into(), app.authority.clone()),
                    ("origin".into(), origin.clone()),
                    ("x-coach-token".into(), "0".repeat(64)),
                ]),
            ),
        ];
        for (name, headers) in attempts {
            // A page can read GET routes with the right host and origin; only the host and
            // origin checks apply to them.
            let reads = method == "GET" && (name == "no token" || name == "a wrong token");
            let mut headers = headers;
            headers.insert("content-type".into(), "application/json".into());
            let response = app.dispatch(&Request {
                method: method.into(),
                path: path.into(),
                headers,
                body: b"{}".to_vec(),
            });
            if reads {
                assert_eq!(response.status, 200, "{method} {path} with {name}");
            } else {
                assert_eq!(response.status, 403, "{method} {path} with {name}");
            }
        }
    }
    let wrong_type = BTreeMap::from([
        ("host".to_owned(), app.authority.clone()),
        ("origin".to_owned(), origin),
        ("x-coach-token".to_owned(), app.token.clone()),
        ("content-type".to_owned(), "text/plain".to_owned()),
    ]);
    for path in [
        "/api/voice/session",
        "/api/voice/transcribe",
        "/api/voice/transcript",
    ] {
        let response = app.dispatch(&Request {
            method: "POST".into(),
            path: path.into(),
            headers: wrong_type.clone(),
            body: b"{}".to_vec(),
        });
        assert_eq!(response.status, 415, "{path}");
        let (status, _) = call(&mut app, "POST", path, Some(json!([1])));
        assert_eq!(status, 400, "{path}");
    }
    finish(app);
}

#[test]
fn a_recording_becomes_words_and_no_audio_stays_on_disk() {
    let service = Fake::start(200, r#"{"text":" What is a chamber? "}"#);
    let url = format!("{}/openai/v1/audio/transcriptions", service.base);
    let mut app = test_app();
    let audio = "RIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFF";
    let encoded = |bytes: &[u8]| {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let value = chunk.iter().enumerate().fold(0u32, |sum, (index, byte)| {
                sum | u32::from(*byte) << (16 - 8 * index)
            });
            for step in 0..4 {
                if step <= chunk.len() {
                    out.push(TABLE[(value >> (18 - 6 * step) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    };
    let request = json!({"audio_base64":encoded(audio.as_bytes()),"mime":"audio/webm;codecs=opus","language":"en-US"});

    let none = app.voice_transcribe(&request, &url).unwrap_err();
    assert_eq!(none.0, 400);
    assert!(none.1.contains("Groq"));

    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let heard = app.voice_transcribe(&request, &url).unwrap();
    assert_eq!(heard["text"], "What is a chamber?");
    assert!(!heard.to_string().contains(TEST_KEY));
    assert!(leftovers(&app.directory).is_empty());
    let seen = service.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("POST /openai/v1/audio/transcriptions "));
    assert!(seen[0]
        .to_ascii_lowercase()
        .contains(&format!("authorization: bearer {TEST_KEY}")));
    assert!(seen[0].contains("whisper-large-v3-turbo"));
    assert!(seen[0].contains("RIFFRIFF"));
    assert!(seen[0].contains("name=\"language\"") && seen[0].contains("\r\n\r\nen\r\n"));

    for (change, expected) in [
        (json!({"mime":"text/html"}), "not supported"),
        (json!({"audio_base64":"AAAA"}), "empty"),
        (json!({"audio_base64":"not base64!"}), "recording"),
    ] {
        let mut bad = request.clone();
        for (field, value) in change.as_object().unwrap() {
            bad[field] = value.clone();
        }
        let error = app.voice_transcribe(&bad, &url).unwrap_err();
        assert_eq!(error.0, 400);
        assert!(error.1.contains(expected), "{}", error.1);
    }
    let too_big = json!({"audio_base64":"A".repeat(8 * 1024 * 1024 + 8),"mime":"audio/wav"});
    assert!(app
        .voice_transcribe(&too_big, &url)
        .unwrap_err()
        .1
        .contains("too long"));
    assert!(leftovers(&app.directory).is_empty());
    assert_eq!(service.requests().len(), 1);
    finish(app);
}

#[test]
fn a_refused_recording_is_still_deleted_and_the_error_is_plain() {
    let service = Fake::start(
        401,
        r#"{"error":{"message":"Invalid API Key","type":"invalid_request_error","code":"invalid_api_key"}}"#,
    );
    let url = format!("{}/openai/v1/audio/transcriptions", service.base);
    let mut app = test_app();
    app.keys.groq = TEST_KEY.into();
    let request = json!({"audio_base64":"QUFB".repeat(30),"mime":"audio/wav"});
    let error = app.voice_transcribe(&request, &url).unwrap_err();
    assert_eq!(error.0, 502);
    assert!(!error.1.contains(TEST_KEY) && !error.1.contains("401"));
    assert!(leftovers(&app.directory).is_empty());
    finish(app);
}

fn turns(count: usize) -> Value {
    Value::Array(
        (0..count)
            .map(|index| json!({"role": if index % 2 == 0 { "user" } else { "tutor" }, "text": format!("Turn {index}")}))
            .collect(),
    )
}

#[test]
fn a_transcript_is_saved_in_one_conversation_and_survives_a_restart() {
    let mut app = test_app();
    let (status, first) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"relay","turns":turns(2)})),
    );
    assert_eq!(status, 200);
    let id = first["conversation_id"].as_str().unwrap().to_owned();
    assert_eq!(first["turns"], 2);
    let (_, second) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"relay","conversation_id":id,"turns":turns(3)})),
    );
    assert_eq!(second["conversation_id"], id.as_str());
    assert_eq!(second["turns"], 5);
    let saved: Value = serde_json::from_str(
        &fs::read_to_string(app.directory.join("conversations.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["conversations"].as_array().unwrap().len(), 1);
    assert_eq!(saved["conversations"][0]["kind"], "voice");
    assert_eq!(saved["conversations"][0]["turns"][1]["text"], "Turn 1");

    let directory = app.directory.clone();
    app._directory_lock = None;
    let reloaded = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    assert_eq!(
        reloaded.conversations.data()[0]["turns"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    drop(reloaded);
    fs::remove_dir_all(&app.directory).unwrap();
}

#[test]
fn transcript_limits_hold() {
    let mut app = test_app();
    let post = |app: &mut App, body: Value| call(app, "POST", "/api/voice/transcript", Some(body));
    assert_eq!(
        post(&mut app, json!({"engine":"telepathy","turns":turns(1)})).0,
        400
    );
    assert_eq!(post(&mut app, json!({"engine":"relay","turns":[]})).0, 400);
    assert_eq!(
        post(&mut app, json!({"engine":"relay","turns":turns(25)})).0,
        400
    );
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"relay","turns":[{"role":"system","text":"x"}]})
        )
        .0,
        400
    );
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"relay","turns":[{"role":"user","text":"   "}]})
        )
        .0,
        400
    );
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"relay","turns":[{"role":"user","text":"x".repeat(4001)}]})
        )
        .0,
        400
    );
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"relay","turns":[{"role":"user","text":"x".repeat(4000)}]})
        )
        .0,
        200
    );
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"relay","turns":turns(1),"conversation_id":"v99"})
        )
        .0,
        400
    );
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"relay","turns":turns(1),"conversation_id":7})
        )
        .0,
        400
    );
    let (_, started) = post(&mut app, json!({"engine":"relay","turns":turns(1)}));
    let id = started["conversation_id"].as_str().unwrap().to_owned();
    assert_eq!(
        post(
            &mut app,
            json!({"engine":"gemini-live","turns":turns(1),"conversation_id":id})
        )
        .0,
        400
    );
    let secret =
        json!({"engine":"relay","turns":[{"role":"user","text":format!("my key is {TEST_KEY}")}]});
    app.keys.groq = TEST_KEY.into();
    let (status, body) = post(&mut app, secret);
    assert_eq!(status, 400);
    assert!(!body.to_string().contains(TEST_KEY));
    app.keys.groq.clear();

    // A conversation holds at most 200 turns.
    let full = post(&mut app, json!({"engine":"relay","turns":turns(24)})).1["conversation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    for _ in 0..7 {
        assert_eq!(
            post(
                &mut app,
                json!({"engine":"relay","turns":turns(24),"conversation_id":full})
            )
            .0,
            200
        );
    }
    let (status, body) = post(
        &mut app,
        json!({"engine":"relay","turns":turns(8),"conversation_id":full}),
    );
    assert_eq!((status, body["turns"].clone()), (200, json!(200)));
    let (status, message) = post(
        &mut app,
        json!({"engine":"relay","turns":turns(1),"conversation_id":full}),
    );
    assert_eq!(status, 400);
    assert!(message["error"].as_str().unwrap().contains("full"));
    finish(app);
}

#[test]
fn old_conversations_make_room_and_the_file_stays_inside_its_size_limit() {
    let mut app = test_app();
    for index in 0..53 {
        let (status, _) = call(
            &mut app,
            "POST",
            "/api/voice/transcript",
            Some(
                json!({"engine":"relay","turns":[{"role":"user","text":format!("Conversation {index}")}]}),
            ),
        );
        assert_eq!(status, 200);
    }
    let kept = app.conversations.data();
    assert_eq!(kept.as_array().unwrap().len(), 50);
    assert_eq!(kept[0]["turns"][0]["text"], "Conversation 3");

    // Long turns fill the file; the oldest conversations go, the newest stays.
    let long = "word ".repeat(790);
    let mut last = String::new();
    for _ in 0..40 {
        let body = json!({"engine":"relay","turns":(0..24).map(|_| json!({"role":"user","text":long})).collect::<Vec<_>>()});
        let (status, answer) = call(&mut app, "POST", "/api/voice/transcript", Some(body));
        assert_eq!(status, 200);
        last = answer["conversation_id"].as_str().unwrap().to_owned();
    }
    let size = fs::metadata(app.directory.join("conversations.json"))
        .unwrap()
        .len();
    assert!(size <= 2 * 1024 * 1024, "{size}");
    let kept = app.conversations.data();
    assert_eq!(
        kept.as_array().unwrap().last().unwrap()["id"],
        last.as_str()
    );
    assert!(kept.as_array().unwrap().len() < 50);
    finish(app);
}

#[test]
fn live_usage_is_counted_and_relay_usage_is_left_to_the_conductor() {
    let mut app = test_app();
    let live = json!({"engine":"gemini-live","turns":turns(2),"usage":{"input_tokens":120,"output_tokens":45},"seconds":30});
    assert_eq!(
        call(&mut app, "POST", "/api/voice/transcript", Some(live)).0,
        200
    );
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    let recent = &usage["recent"][0];
    assert_eq!(recent["task"], "voice");
    assert_eq!(recent["model_id"], "gemini-3.8-live");
    assert_eq!(recent["input_tokens"], 120);
    assert_eq!(recent["output_tokens"], 45);
    assert_eq!(recent["ms"], 30000);

    let relay =
        json!({"engine":"relay","turns":turns(2),"usage":{"input_tokens":5,"output_tokens":5}});
    assert_eq!(
        call(&mut app, "POST", "/api/voice/transcript", Some(relay)).0,
        200
    );
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    assert_eq!(usage["recent"].as_array().unwrap().len(), 1);
    let bad = json!({"engine":"gemini-live","turns":turns(1),"usage":{"input_tokens":-1}});
    assert_eq!(
        call(&mut app, "POST", "/api/voice/transcript", Some(bad)).0,
        400
    );
    let huge =
        json!({"engine":"gemini-live","turns":turns(1),"usage":{"output_tokens":99999999999u64}});
    assert_eq!(
        call(&mut app, "POST", "/api/voice/transcript", Some(huge)).0,
        400
    );
    finish(app);
}

#[test]
fn a_broken_conversations_file_is_refused_not_replaced() {
    let directory = env::temp_dir().join(format!(
        "study-coach-voice-load-{}",
        random_token().unwrap()
    ));
    private_directory(&directory).unwrap();
    for (text, reason) in [
        ("not json", "not valid JSON"),
        (r#"{"version":2,"next_id":1,"conversations":[]}"#, "format"),
        (
            r#"{"version":1,"next_id":0,"conversations":[]}"#,
            "numbering",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"v1","kind":"voice","engine":"relay","started":1,"updated":1,"turns":[{"role":"robot","text":"x","at":1}]}]}"#,
            "turn that is not valid",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"v7","kind":"voice","engine":"relay","started":1,"updated":1,"turns":[]}]}"#,
            "invalid name",
        ),
        (
            r#"{"version":1,"next_id":3,"conversations":[{"id":"v1","kind":"voice","engine":"relay","started":1,"updated":1,"turns":[]},{"id":"v1","kind":"voice","engine":"relay","started":1,"updated":1,"turns":[]}]}"#,
            "twice",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"v1","kind":"tutor","started":1,"updated":1}]}"#,
            "does not match its type",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"t1","kind":"voice","engine":"relay","started":1,"updated":1,"turns":[]}]}"#,
            "does not match its type",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"t1","started":1,"updated":1}]}"#,
            "no type",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"t1","kind":"tutor","started":"yesterday","updated":1}]}"#,
            "missing details",
        ),
        (
            r#"{"version":1,"next_id":2,"conversations":[{"id":"T1","kind":"tutor","started":1,"updated":1}]}"#,
            "invalid name",
        ),
    ] {
        fs::write(directory.join("conversations.json"), text).unwrap();
        let error = voice::Conversations::load(&directory).err().unwrap();
        assert!(
            error.contains("conversations.json cannot be used"),
            "{error}"
        );
        assert!(error.contains(reason), "{error}");
        assert!(error.contains("Move conversations.json out of the data folder"));
        assert_eq!(
            fs::read_to_string(directory.join("conversations.json")).unwrap(),
            text
        );
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn only_the_voice_document_may_open_the_live_voice_socket() {
    assert!(VOICE_POLICY.contains("wss://generativelanguage.googleapis.com"));
    assert!(!MAIN_POLICY.contains("wss:") && !MAIN_POLICY.contains("googleapis"));
    assert!(MAIN_POLICY.contains("connect-src 'self';"));
    assert!(MAIN_POLICY.contains("frame-src 'self';"));
    assert!(VOICE_POLICY.contains("frame-ancestors 'self'"));
    assert!(MAIN_POLICY.contains("frame-ancestors 'none'"));
    for policy in [MAIN_POLICY, VOICE_POLICY] {
        assert!(policy.contains("script-src 'self';") && policy.contains("style-src 'self';"));
        assert!(!policy.contains("unsafe-inline") && !policy.contains("unsafe-eval"));
    }
    let mut app = test_app();
    let authority = app.authority.clone();
    let request = move |path: &str| Request {
        method: "GET".into(),
        path: path.into(),
        headers: BTreeMap::from([("host".into(), authority.clone())]),
        body: Vec::new(),
    };
    let voice = app.dispatch(&request("/voice"));
    assert_eq!((voice.status, voice.policy), (200, Policy::Voice));
    assert_eq!(voice.content_type, HTML);
    for path in ["/", "/voice.js", "/api/voice/options"] {
        assert_eq!(app.dispatch(&request(path)).policy, Policy::Main, "{path}");
    }

    for (policy, expected) in [(Policy::Main, MAIN_POLICY), (Policy::Voice, VOICE_POLICY)] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        write_response(
            &mut server,
            &Response {
                status: 200,
                content_type: HTML,
                body: b"x".to_vec(),
                policy,
            },
        )
        .unwrap();
        drop(server);
        let mut text = String::new();
        client.read_to_string(&mut text).unwrap();
        assert!(
            text.contains("Permissions-Policy: microphone=(self)\r\n"),
            "{text}"
        );
        assert!(
            text.contains(&format!("Content-Security-Policy: {expected}\r\n")),
            "{text}"
        );
    }
    finish(app);
}

#[test]
fn the_voice_page_loads_only_what_the_table_serves_and_has_no_inline_code() {
    for (name, page) in [
        ("voice.html", include_str!("../../web/voice.html")),
        ("index.html", include_str!("../../web/index.html")),
    ] {
        let mut references = Vec::new();
        for (marker, attribute) in [("<link ", "href=\""), ("<script ", "src=\"")] {
            for tag in page.split(marker).skip(1) {
                let tag = &tag[..tag.find('>').unwrap()];
                let start = tag
                    .find(attribute)
                    .unwrap_or_else(|| panic!("{name}: inline {marker}"))
                    + attribute.len();
                references.push(&tag[start..start + tag[start..].find('"').unwrap()]);
            }
        }
        for path in references {
            assert!(
                STATIC_ASSETS.iter().any(|(known, _, _)| *known == path),
                "{name} uses {path}"
            );
        }
        assert!(!page.contains("<style"), "{name} has an inline style block");
        assert!(!page.contains(" style=\""), "{name} has an inline style");
        for handler in [
            " onclick=",
            " onload=",
            " onchange=",
            " oninput=",
            " onsubmit=",
        ] {
            assert!(
                !page.contains(handler),
                "{name} has an inline event handler"
            );
        }
    }
    let frame = include_str!("../../web/index.html");
    assert!(frame.contains("<iframe id=\"voice-frame\"") && frame.contains("allow=\"microphone\""));
    assert!(STATIC_ASSETS
        .iter()
        .any(|(path, _, _)| *path == "/voice-worklet.js"));
    assert!(include_str!("../../web/voice.html").contains("href=\"/voice.css\""));
}

#[test]
fn the_relay_answers_through_the_conductor_as_a_voice_turn() {
    let service = Fake::start(
        200,
        r#"{"choices":[{"message":{"content":"A chamber is a room in the heart. Want to try naming one?"}}],"usage":{"prompt_tokens":30,"completion_tokens":12}}"#,
    );
    let mut app = test_app();
    app.add_connection(&json!({"name":"Fake","model":"fake-model","endpoint":format!("{}/v1/chat/completions", service.base),"api_key":""}))
        .unwrap();
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(
            json!({"message":"What is a chamber?","mode":"voice","ask":"best","history":{"best":[]},"source_ids":["S2"]}),
        ),
    );
    assert_eq!(status, 200, "{body}");
    assert!(body["replies"][0]["content"]
        .as_str()
        .unwrap()
        .contains("chamber"));
    let sent = service.requests().remove(0);
    assert!(sent.contains("conversational voice tutor"));
    assert!(sent.contains("The heart has four chambers."));
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    assert_eq!(usage["recent"][0]["task"], "voice");
    finish(app);
}

fn reload(app: App) -> App {
    let directory = app.directory.clone();
    let mut app = app;
    app._directory_lock = None;
    drop(app);
    App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap()
}

#[test]
fn saved_conversations_can_be_listed_read_and_deleted_for_good() {
    let mut app = test_app();
    let (_, first) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"relay","turns":turns(2)})),
    );
    let (_, second) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"gemini-live","turns":turns(4)})),
    );
    let (first_id, second_id) = (
        first["conversation_id"].as_str().unwrap().to_owned(),
        second["conversation_id"].as_str().unwrap().to_owned(),
    );

    let (status, list) = call(&mut app, "GET", "/api/conversations", None);
    assert_eq!(status, 200);
    let listed = list["conversations"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(
        listed[0]["id"],
        second_id.as_str(),
        "the newest comes first"
    );
    let summary = listed
        .iter()
        .find(|entry| entry["id"] == first_id.as_str())
        .unwrap();
    assert_eq!(summary["engine"], "relay");
    assert_eq!(summary["turns"], 2);
    assert_eq!(summary["preview"], "Turn 0");
    assert!(!summary.to_string().contains("Turn 1"));

    let (status, one) = call(
        &mut app,
        "GET",
        &format!("/api/conversations/{second_id}"),
        None,
    );
    assert_eq!(status, 200);
    assert_eq!(one["conversation"]["turns"].as_array().unwrap().len(), 4);
    assert_eq!(one["conversation"]["turns"][3]["text"], "Turn 3");
    let (status, _) = call(&mut app, "GET", "/api/conversations/v99", None);
    assert_eq!(status, 404);

    // Deleting needs the same proof of session as every other change.
    let origin = format!("http://{}", app.authority);
    let bare = Request {
        method: "DELETE".into(),
        path: format!("/api/conversations/{first_id}"),
        headers: BTreeMap::from([
            ("host".to_owned(), app.authority.clone()),
            ("origin".to_owned(), origin),
        ]),
        body: Vec::new(),
    };
    assert_eq!(app.dispatch(&bare).status, 403);
    assert!(app.conversations.find(&first_id).is_some());

    let (status, after) = call(
        &mut app,
        "DELETE",
        &format!("/api/conversations/{first_id}"),
        None,
    );
    assert_eq!(status, 200);
    assert_eq!(after["conversations"].as_array().unwrap().len(), 1);
    let (status, _) = call(
        &mut app,
        "GET",
        &format!("/api/conversations/{first_id}"),
        None,
    );
    assert_eq!(status, 404);
    let (status, _) = call(
        &mut app,
        "DELETE",
        &format!("/api/conversations/{first_id}"),
        None,
    );
    assert_eq!(status, 404);
    let on_disk: Value = serde_json::from_str(
        &fs::read_to_string(app.directory.join("conversations.json")).unwrap(),
    )
    .unwrap();
    let names: Vec<&str> = on_disk["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    assert_eq!(names, [second_id.as_str()]);

    let mut reloaded = reload(app);
    assert!(reloaded.conversations.find(&first_id).is_none());
    assert!(reloaded.conversations.find(&second_id).is_some());
    let (_, list) = call(&mut reloaded, "GET", "/api/conversations", None);
    assert_eq!(list["conversations"].as_array().unwrap().len(), 1);
    finish(reloaded);
}

#[test]
fn another_kind_of_conversation_is_kept_intact_and_never_written_by_the_voice_room() {
    let directory = env::temp_dir().join(format!(
        "study-coach-voice-shared-{}",
        random_token().unwrap()
    ));
    private_directory(&directory).unwrap();
    let tutor = json!({"id":"t1","kind":"tutor","started":5,"updated":9,"mode":"discuss","messages":[{"role":"user","content":"Hello"}]});
    let shared = json!({"version":1,"next_id":3,"conversations":[
        tutor,
        {"id":"v2","kind":"voice","engine":"relay","started":6,"updated":7,"turns":[{"role":"user","text":"Hi","at":6}]}]});
    fs::write(directory.join("conversations.json"), shared.to_string()).unwrap();
    let mut app = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    // The voice room cannot add to, or take over, a conversation it does not own.
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"relay","conversation_id":"t1","turns":turns(2)})),
    );
    assert_eq!(status, 400);
    let (status, saved) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"relay","conversation_id":"v2","turns":turns(1)})),
    );
    assert_eq!(status, 200);
    assert_eq!(saved["turns"], 2);
    let (_, fresh) = call(
        &mut app,
        "POST",
        "/api/voice/transcript",
        Some(json!({"engine":"relay","turns":turns(1)})),
    );
    assert_eq!(fresh["conversation_id"], "v3");
    let on_disk: Value = serde_json::from_str(
        &fs::read_to_string(app.directory.join("conversations.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        on_disk["conversations"][0], tutor,
        "the tutor's entry is rewritten exactly as it was"
    );
    let (_, list) = call(&mut app, "GET", "/api/conversations", None);
    assert_eq!(list["conversations"].as_array().unwrap().len(), 3);
    let (_, one) = call(&mut app, "GET", "/api/conversations/t1", None);
    assert_eq!(one["conversation"], tutor);
    let reloaded = reload(app);
    assert_eq!(reloaded.conversations.data()[0], tutor);
    finish(reloaded);
}

#[test]
fn the_options_serve_the_live_voice_table_with_the_default_chosen() {
    let mut app = test_app();
    let (status, body) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(status, 200);
    let live = &body["engines"][0];
    assert_eq!(live["voice"], "Kore");
    assert_eq!(live["default_voice"], "Kore");
    let voices = live["voices"].as_array().unwrap();
    assert_eq!(voices.len(), 30);
    assert_eq!(voices[0], json!({"id":"Zephyr","description":"Bright"}));
    assert!(voices.iter().any(|voice| voice["id"] == "Kore"));
    assert!(body["engines"][1].get("voices").is_none());
    finish(app);
}

#[test]
fn a_chosen_live_voice_is_saved_checked_survives_a_restart_and_reaches_the_setup() {
    let service = Fake::start(200, r#"{"name":"auth_tokens/short-lived-abc"}"#);
    let mut app = test_app();
    connect(&mut app, "My Gemini", GEMINI_ADDRESS);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/voice/settings",
        Some(json!({"live_voice":"Puck"})),
    );
    assert_eq!((status, &body["live_voice"]), (200, &json!("Puck")));
    let started = app
        .voice_session(&session("gemini-live", "hands-free"), &service.base)
        .unwrap();
    assert_eq!(started["voice"], "Puck");
    assert_eq!(
        started["setup"]["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]
            ["prebuiltVoiceConfig"]["voiceName"],
        "Puck"
    );
    assert!(!started.to_string().contains(TEST_KEY));

    let mut app = reload(app);
    let (_, options) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(options["engines"][0]["voice"], "Puck");
    let settings = fs::read_to_string(app.directory.join("settings.json")).unwrap();
    assert!(settings.contains(r#""live_voice":"Puck""#));
    assert!(settings.contains(r#""profile""#));
    assert!(!settings.contains(TEST_KEY));
    finish(app);
}

#[test]
fn an_unknown_live_voice_is_refused_with_a_sentence_and_nothing_changes() {
    let mut app = test_app();
    for body in [
        json!({"live_voice":"Nobody"}),
        json!({"live_voice":"kore"}),
        json!({"live_voice":""}),
        json!({"live_voice":7}),
        json!({}),
    ] {
        let (status, error) = call(&mut app, "POST", "/api/voice/settings", Some(body));
        assert_eq!(status, 400);
        assert_eq!(
            error["error"],
            "That voice is not one the tutor can speak with. Choose one from the list."
        );
    }
    let (_, options) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(options["engines"][0]["voice"], "Kore");
    assert!(!app.directory.join("settings.json").exists());
    finish(app);
}

#[test]
fn a_saved_voice_the_table_no_longer_holds_falls_back_to_the_default_and_is_checked_at_start() {
    let app = test_app();
    atomic_write(
        &app.directory,
        "settings.json",
        br#"{"profile":"groq-20b","live_voice":"Retired"}"#,
    )
    .unwrap();
    let mut app = reload(app);
    assert_eq!(app.live_voice, "Kore");
    connect(&mut app, "My Gemini", GEMINI_ADDRESS);
    app.live_voice = "Retired".into();
    let (status, error) = call(
        &mut app,
        "POST",
        "/api/voice/session",
        Some(session("gemini-live", "hands-free")),
    );
    assert_eq!(status, 400);
    assert!(error["error"]
        .as_str()
        .unwrap()
        .contains("Choose another voice"));
    finish(app);
}

fn wav_stand_in() -> String {
    format!("RIFF{}WAVEdata", "0".repeat(60))
}

#[test]
fn the_options_say_whether_studio_voices_are_ready() {
    let mut app = test_app();
    let (_, body) = call(&mut app, "GET", "/api/voice/options", None);
    let studio = &body["engines"][1]["studio"];
    assert_eq!(studio["ready"], false);
    assert!(studio["reason"]
        .as_str()
        .unwrap()
        .contains("Groq connection"));
    assert_eq!(
        studio["voices"],
        json!(["autumn", "diana", "hannah", "austin", "daniel", "troy"])
    );
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let (_, body) = call(&mut app, "GET", "/api/voice/options", None);
    assert_eq!(body["engines"][1]["studio"]["ready"], true);
    assert!(!body.to_string().contains(TEST_KEY));
    finish(app);
}

#[test]
fn a_studio_voice_speaks_one_short_piece_and_keeps_no_sound() {
    let sound = wav_stand_in();
    let service = Fake::start(200, &sound);
    let url = format!("{}/openai/v1/audio/speech", service.base);
    let mut app = test_app();
    let request = json!({"text":" The heart has four chambers. ","voice":"autumn"});

    let none = app.voice_speak(&request, &url).unwrap_err();
    assert_eq!(none.0, 400);
    assert!(none.1.contains("Groq connection"));

    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let spoken = app.voice_speak(&request, &url).unwrap();
    assert_eq!(spoken["mime"], "audio/wav");
    assert_eq!(spoken["voice"], "autumn");
    assert_eq!(
        voice_engine::decode_base64(spoken["audio_base64"].as_str().unwrap()).unwrap(),
        sound.as_bytes()
    );
    assert!(!spoken.to_string().contains(TEST_KEY));
    let seen = service.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("POST /openai/v1/audio/speech "));
    assert!(seen[0]
        .to_ascii_lowercase()
        .contains(&format!("authorization: bearer {TEST_KEY}")));
    assert!(seen[0].contains(r#""model":"canopylabs/orpheus-v1-english""#));
    assert!(seen[0].contains(r#""voice":"autumn""#));
    assert!(seen[0].contains(r#""response_format":"wav""#));
    assert!(seen[0].contains(r#""input":"The heart has four chambers.""#));
    assert!(leftovers(&app.directory).is_empty());
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    assert_eq!(usage["recent"][0]["task"], "voice");
    assert_eq!(
        usage["recent"][0]["model_id"],
        "canopylabs/orpheus-v1-english"
    );
    assert_eq!(usage["recent"][0]["outcome"], "ok");
    assert!(!usage.to_string().contains(TEST_KEY));
    finish(app);
}

#[test]
fn studio_speech_refuses_long_text_unknown_voices_and_secrets_with_a_sentence() {
    let service = Fake::start(200, &wav_stand_in());
    let url = format!("{}/openai/v1/audio/speech", service.base);
    let mut app = test_app();
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let long = "a".repeat(201);
    let exact = "b".repeat(200);
    for (request, expected) in [
        (
            json!({"text":long,"voice":"autumn"}),
            "between 1 and 200 characters",
        ),
        (
            json!({"text":"   ","voice":"autumn"}),
            "between 1 and 200 characters",
        ),
        (json!({"voice":"autumn"}), "between 1 and 200 characters"),
        (
            json!({"text":"Hi.","voice":"nobody"}),
            "not one of the studio voices",
        ),
        (json!({"text":"Hi."}), "not one of the studio voices"),
        (json!({"text":TEST_KEY,"voice":"autumn"}), "credential"),
    ] {
        let (status, message) = app.voice_speak(&request, &url).unwrap_err();
        assert_eq!(status, 400, "{request}");
        assert!(message.contains(expected), "{message}");
    }
    assert!(app
        .voice_speak(&json!({"text":exact,"voice":"troy"}), &url)
        .is_ok());
    assert_eq!(
        service.requests().len(),
        1,
        "refused text never left the computer"
    );
    finish(app);
}

#[test]
fn a_refused_or_unreadable_studio_reply_is_a_plain_sentence_and_not_counted() {
    let mut app = test_app();
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let request = json!({"text":"Hello there.","voice":"diana"});
    for (status, body) in [
        (429, r#"{"error":{"message":"slow down"}}"#),
        (200, "not sound"),
    ] {
        let service = Fake::start(status, body);
        let url = format!("{}/openai/v1/audio/speech", service.base);
        let (code, message) = app.voice_speak(&request, &url).unwrap_err();
        assert_eq!(code, 502);
        assert!(message.contains("Groq"), "{message}");
        assert!(!message.contains(TEST_KEY));
    }
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    assert!(usage["recent"].as_array().unwrap().is_empty());
    finish(app);
}

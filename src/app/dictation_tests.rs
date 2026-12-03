//! Tests of dictation: who listens, the word fixes and the recognition hint, the saved
//! history and the access guard, against stand-in services on loopback.

use super::dictation::{apply_fixes, build_hint, DictationSettings, MAX_HINT_CHARS};
use super::voice_tests::{
    call, connect, finish, leftovers, test_app, Fake, GROQ_ADDRESS, TEST_KEY,
};
use super::*;
use crate::engine::discovery::FoundSpeech;
use crate::engine::transport::{Reply, Request as EngineRequest};
use crate::engine::types::{Failure, HttpMeta};

const CLIP: &str = "RIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFFRIFF";

fn encoded(bytes: &[u8]) -> String {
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
}

fn clip() -> Value {
    json!({"audio_base64": encoded(CLIP.as_bytes()), "mime": "audio/webm;codecs=opus", "language": "en-US"})
}

fn found(base: &str) -> FoundSpeech {
    FoundSpeech {
        name: "Speaches",
        base: base.to_owned(),
        model: "Systran/faster-whisper-small".into(),
    }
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

fn settings(body: Value) -> DictationSettings {
    DictationSettings::default().updated(&body).unwrap()
}

#[test]
fn word_fixes_replace_whole_words_and_drop_fillers_cleanly() {
    let fixes = settings(json!({
        "replacements": [{"say": "pie thon", "write": "Python"}, {"say": "mito condria", "write": "mitochondria"}],
        "removals": ["um", "you know"]
    }));
    assert_eq!(
        apply_fixes("Um, I use pie thon, you know, daily.", &fixes),
        "I use Python, daily."
    );
    assert_eq!(
        apply_fixes("The mito condria is a umbrella.", &fixes),
        "The mitochondria is a umbrella."
    );
    assert_eq!(
        apply_fixes("Well, um, it works.", &fixes),
        "Well, it works."
    );
    assert_eq!(apply_fixes("PIE THON", &fixes), "Python");
    let none = DictationSettings::default();
    assert_eq!(apply_fixes("Um, plain words.", &none), "Um, plain words.");
}

#[test]
fn settings_are_validated_bounded_saved_and_survive_a_restart() {
    let mut app = test_app();
    let (status, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(status, 200);
    assert_eq!(state["settings"]["key"], "ControlRight");
    assert_eq!(state["settings"]["mode"], "hold-lock");
    assert_eq!(state["settings"]["sounds"], true);
    assert_eq!(state["listening"]["engine"], "none");
    assert_eq!(state["history"], json!([]));
    assert!(state["starter_fillers"].as_array().unwrap().len() >= 4);

    let pairs: Vec<Value> = (0..40)
        .map(|n| json!({"say": format!("term {n}"), "write": format!("Term {n}")}))
        .collect();
    let (status, saved) = call(
        &mut app,
        "POST",
        "/api/dictation/settings",
        Some(
            json!({"key":"F9","mode":"hold","sounds":false,"language":"es-MX","replacements":pairs,"removals":["um","Um","uh"]}),
        ),
    );
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["settings"]["key"], "F9");
    assert_eq!(saved["settings"]["language"], "es");
    assert_eq!(saved["settings"]["removals"], json!(["um", "uh"]));
    let before = fs::read(app.directory.join("settings.json")).unwrap();

    let too_many: Vec<Value> = (0..41)
        .map(|n| json!({"say": format!("w{n}"), "write": "x"}))
        .collect();
    for bad in [
        json!({"key":"KeyA"}),
        json!({"key":"Escape"}),
        json!({"key":"Space"}),
        json!({"key":"ControlRight; drop"}),
        json!({"key":7}),
        json!({"mode":"toggle"}),
        json!({"sounds":"yes"}),
        json!({"language":"english-us"}),
        json!({"replacements": too_many}),
        json!({"replacements":[{"say":"","write":"x"}]}),
        json!({"replacements":[{"say":"a","write":"x"},{"say":"A","write":"y"}]}),
        json!({"replacements":[{"say":"s".repeat(61),"write":"x"}]}),
        json!({"replacements":[{"say":"a","write":"w".repeat(121)}]}),
        json!({"replacements":[{"say":"a\u{7}b","write":"x"}]}),
        json!({"removals":["x".repeat(41)]}),
        json!({"removals":[""]}),
        json!({"removals": (0..41).map(|n| format!("w{n}")).collect::<Vec<_>>()}),
    ] {
        let (status, error) = call(
            &mut app,
            "POST",
            "/api/dictation/settings",
            Some(bad.clone()),
        );
        assert_eq!(status, 400, "{bad}");
        assert!(error["error"].as_str().unwrap().len() > 20);
    }
    assert_eq!(
        fs::read(app.directory.join("settings.json")).unwrap(),
        before
    );

    let (status, error) = call(
        &mut app,
        "POST",
        "/api/dictation/settings",
        Some(json!({"removals":[TEST_KEY]})),
    );
    assert_eq!(status, 200, "{error}");
    app.keys.groq = TEST_KEY.into();
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/dictation/settings",
        Some(json!({"removals":["um", TEST_KEY]})),
    );
    assert_eq!(status, 400);

    let mut app = reload(app);
    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(state["settings"]["key"], "F9");
    assert_eq!(state["settings"]["mode"], "hold");
    assert_eq!(state["settings"]["sounds"], false);
    assert_eq!(
        state["settings"]["replacements"].as_array().unwrap().len(),
        40
    );
    assert!(
        fs::metadata(app.directory.join("settings.json"))
            .unwrap()
            .len()
            < 64 * 1024
    );
    finish(app);
}

#[test]
fn a_saved_dictation_block_that_no_longer_passes_falls_back_to_the_defaults() {
    let mut app = test_app();
    let directory = app.directory.clone();
    app._directory_lock = None;
    drop(app);
    atomic_write(
        &directory,
        "settings.json",
        br#"{"profile":"groq-20b","dictation":{"key":"KeyA","removals":["um"]}}"#,
    )
    .unwrap();
    let mut app = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(state["settings"]["key"], "ControlRight");
    assert_eq!(state["settings"]["removals"], json!([]));
    finish(app);
}

#[test]
fn the_hint_comes_from_note_titles_and_stays_bounded() {
    let plain = DictationSettings::default();
    assert_eq!(
        build_hint(["Heart", "Tests", "heart", ""].into_iter(), &plain),
        "Heart, Tests"
    );
    let fixes = settings(json!({"replacements":[{"say":"pie thon","write":"Python"}]}));
    assert_eq!(build_hint(["Week 3"].into_iter(), &fixes), "Week 3, Python");
    let long: Vec<String> = (0..200)
        .map(|n| format!("Lecture notes on chapter {n}"))
        .collect();
    let hint = build_hint(long.iter().map(String::as_str), &plain);
    assert!(
        hint.chars().count() <= MAX_HINT_CHARS,
        "{}",
        hint.chars().count()
    );
    assert!(hint.starts_with("Lecture notes on chapter 0, "));
    let huge = "x".repeat(500);
    assert!(
        build_hint([huge.as_str()].into_iter(), &plain)
            .chars()
            .count()
            <= 60
    );
    assert_eq!(build_hint(std::iter::empty(), &plain), "");
}

#[test]
fn groq_listens_when_nothing_is_on_this_pc_and_the_words_and_hint_are_applied() {
    let service = Fake::start(200, r#"{"text":" Um, what is pie thon, you know? "}"#);
    let url = format!("{}/openai/v1/audio/transcriptions", service.base);
    let mut app = test_app();

    let none = app.dictation_transcribe(&clip(), &url).unwrap_err();
    assert_eq!(none.0, 400);
    assert!(none.1.contains("Groq") && none.1.contains("speech"));

    connect(&mut app, "My Groq", GROQ_ADDRESS);
    app.save_dictation_settings(&json!({
        "replacements": [{"say":"pie thon","write":"Python"}],
        "removals": ["um","you know"],
        "language": "en"
    }))
    .unwrap();
    let heard = app.dictation_transcribe(&clip(), &url).unwrap();
    assert_eq!(heard["text"], "What is Python?");
    assert_eq!(heard["engine"], "groq");
    assert_eq!(heard["saved"], true);
    assert!(!heard.to_string().contains(TEST_KEY));
    assert!(leftovers(&app.directory).is_empty());

    let seen = service.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0]
        .to_ascii_lowercase()
        .contains(&format!("authorization: bearer {TEST_KEY}")));
    assert!(seen[0].contains("whisper-large-v3-turbo"));
    assert!(seen[0].contains("name=\"prompt\""));
    assert!(seen[0].contains("\r\n\r\nTests, Heart, Python\r\n"));
    assert!(seen[0].contains("name=\"language\"") && seen[0].contains("\r\n\r\nen\r\n"));

    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(state["listening"]["engine"], "groq");
    assert!(state["listening"]["line"]
        .as_str()
        .unwrap()
        .contains("Groq"));
    assert!(!state.to_string().contains(TEST_KEY));
    finish(app);
}

#[test]
fn a_speech_server_found_on_this_pc_is_preferred_and_nothing_goes_to_groq() {
    let local = Fake::start(200, r#"{"text":"what is a chamber"}"#);
    let cloud = Fake::start(200, r#"{"text":"from the cloud"}"#);
    let cloud_url = format!("{}/openai/v1/audio/transcriptions", cloud.base);
    let mut app = test_app();
    connect(&mut app, "My Groq", GROQ_ADDRESS);

    let fetch = |request: &EngineRequest<'_>| -> Result<Reply, Failure> {
        let (status, body) = match request.url {
            "http://127.0.0.1:8000/v1/audio/transcriptions" => (405, "{}"),
            "http://127.0.0.1:8000/v1/models" => {
                (200, r#"{"data":[{"id":"Systran/faster-whisper-small"}]}"#)
            }
            _ => return Err(Failure::Transport("refused".into())),
        };
        Ok(Reply {
            meta: HttpMeta {
                status,
                headers: Vec::new(),
                elapsed_ms: 1.0,
            },
            body: body.as_bytes().to_vec(),
        })
    };
    let state = app.dictation_look(&fetch);
    assert_eq!(state["listening"]["engine"], "this-pc");
    assert_eq!(state["listening"]["name"], "Speaches");
    assert!(state["listening"]["line"]
        .as_str()
        .unwrap()
        .contains("Nothing you say leaves your computer"));
    assert_eq!(
        state["listening"]["leaves"],
        "Nothing leaves this computer."
    );

    // The stand-in listens on a random loopback port, so point the found server at it.
    app.dictation.speech = Some(found(&local.base));
    let heard = app.dictation_transcribe(&clip(), &cloud_url).unwrap();
    assert_eq!(heard["text"], "what is a chamber");
    assert_eq!(heard["engine"], "this-pc");
    assert_eq!(cloud.requests().len(), 0);
    let seen = local.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("POST /v1/audio/transcriptions "));
    assert!(!seen[0].to_ascii_lowercase().contains("authorization"));
    assert!(seen[0].contains("Systran/faster-whisper-small"));
    assert!(!seen[0].contains(TEST_KEY));
    assert!(leftovers(&app.directory).is_empty());

    // The voice room's push-to-talk listens the same way.
    let voice = app.voice_transcribe(&clip(), &cloud_url).unwrap();
    assert_eq!(voice["text"], "what is a chamber");
    assert_eq!(cloud.requests().len(), 0);

    // A look that finds nothing hands listening back to Groq.
    let empty = |_: &EngineRequest<'_>| -> Result<Reply, Failure> {
        Err(Failure::Transport("refused".into()))
    };
    let state = app.dictation_look(&empty);
    assert_eq!(state["listening"]["engine"], "groq");
    finish(app);
}

#[test]
fn a_local_server_that_stops_answering_is_reported_and_the_clip_never_goes_to_groq() {
    let dead = Fake::start(500, r#"{"detail":"boom"}"#);
    let cloud = Fake::start(200, r#"{"text":"from the cloud"}"#);
    let cloud_url = format!("{}/openai/v1/audio/transcriptions", cloud.base);
    let mut app = test_app();
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    app.dictation.speech = Some(found(&dead.base));
    let error = app.dictation_transcribe(&clip(), &cloud_url).unwrap_err();
    assert_eq!(error.0, 502);
    assert!(
        error.1.contains("Nothing was sent anywhere else"),
        "{}",
        error.1
    );
    assert!(!error.1.contains("500"));
    assert_eq!(cloud.requests().len(), 0);
    assert!(leftovers(&app.directory).is_empty());
    assert_eq!(app.dictation_state()["history"], json!([]));
    finish(app);
}

#[test]
fn the_history_keeps_twenty_transcripts_deletes_on_request_and_survives_a_restart() {
    let service = Fake::start(200, r#"{"text":"Words that were said."}"#);
    let url = format!("{}/openai/v1/audio/transcriptions", service.base);
    let mut app = test_app();
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    for _ in 0..23 {
        app.dictation_transcribe(&clip(), &url).unwrap();
    }
    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    let history = state["history"].as_array().unwrap();
    assert_eq!(history.len(), 20);
    assert_eq!(history[0]["id"], "d23");
    assert_eq!(history[19]["id"], "d4");
    assert_eq!(history[0]["text"], "Words that were said.");
    assert_eq!(history[0]["engine"], "groq");
    let text = fs::read_to_string(app.directory.join("dictation.json")).unwrap();
    assert!(!text.contains(TEST_KEY) && !text.contains("RIFF") && !text.contains("audio"));
    assert!(text.len() < 128 * 1024);
    assert!(leftovers(&app.directory).is_empty());
    let names: Vec<String> = fs::read_dir(&app.directory)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(names.is_empty(), "{names:?}");

    let mut app = reload(app);
    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(state["history"].as_array().unwrap().len(), 20);

    let (status, cleared) = call(&mut app, "DELETE", "/api/dictation/history", None);
    assert_eq!(status, 200);
    assert_eq!(cleared["history"], json!([]));
    let mut app = reload(app);
    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(state["history"], json!([]));
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    let next = app.dictation_transcribe(&clip(), &url).unwrap();
    assert_eq!(next["history"][0]["id"], "d24");
    finish(app);
}

#[test]
fn an_empty_result_is_not_saved_and_a_hand_edited_history_is_refused_not_replaced() {
    let service = Fake::start(200, r#"{"text":"Um."}"#);
    let url = format!("{}/openai/v1/audio/transcriptions", service.base);
    let mut app = test_app();
    connect(&mut app, "My Groq", GROQ_ADDRESS);
    app.save_dictation_settings(&json!({"removals":["um"]}))
        .unwrap();
    let heard = app.dictation_transcribe(&clip(), &url).unwrap();
    assert_eq!(heard["text"], "");
    assert_eq!(heard["saved"], false);
    assert!(!app.directory.join("dictation.json").exists());

    let directory = app.directory.clone();
    app._directory_lock = None;
    drop(app);
    let good = |entries: Value| json!({"version":1,"next_id":5,"entries":entries}).to_string();
    let entry =
        |id: &str, text: &str, engine: &str| json!({"id":id,"at":1,"text":text,"engine":engine});
    let twenty_one: Vec<Value> = (1..=21)
        .map(|n| entry(&format!("d{n}"), "x", "groq"))
        .collect();
    for (name, content) in [
        ("not json", "{".to_owned()),
        (
            "a newer format",
            json!({"version":2,"next_id":1,"entries":[]}).to_string(),
        ),
        (
            "a bad number",
            json!({"version":1,"next_id":0,"entries":[]}).to_string(),
        ),
        (
            "a name beyond the counter",
            good(json!([entry("d9", "x", "groq")])),
        ),
        (
            "a repeated name",
            good(json!([entry("d1", "x", "groq"), entry("d1", "y", "groq")])),
        ),
        (
            "an unknown source",
            good(json!([entry("d1", "x", "cloud")])),
        ),
        ("an empty text", good(json!([entry("d1", "", "groq")]))),
        (
            "a control character",
            good(json!([entry("d1", "a\u{7}b", "groq")])),
        ),
        (
            "a long text",
            good(json!([entry("d1", &"x".repeat(2301), "groq")])),
        ),
        (
            "too many entries",
            json!({"version":1,"next_id":99,"entries":twenty_one}).to_string(),
        ),
    ] {
        atomic_write(&directory, "dictation.json", content.as_bytes()).unwrap();
        let error = App::load(
            directory.clone(),
            "127.0.0.1:4000".into(),
            "grounded".into(),
            "full".into(),
        )
        .err()
        .unwrap_or_else(|| panic!("{name} was accepted"));
        assert!(
            error.contains("dictation.json") && error.contains("Move"),
            "{name}: {error}"
        );
        assert_eq!(
            fs::read_to_string(directory.join("dictation.json")).unwrap(),
            content
        );
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn words_from_the_browsers_own_listening_get_the_same_fixes_and_history() {
    let mut app = test_app();
    app.save_dictation_settings(&json!({
        "replacements": [{"say":"pie thon","write":"Python"}],
        "removals": ["um"]
    }))
    .unwrap();
    let (status, heard) = call(
        &mut app,
        "POST",
        "/api/dictation/text",
        Some(json!({"text":"Um, I like pie thon."})),
    );
    assert_eq!(status, 200, "{heard}");
    assert_eq!(heard["text"], "I like Python.");
    assert_eq!(heard["engine"], "browser");
    assert_eq!(heard["history"][0]["engine"], "browser");
    for bad in [
        json!({"text":""}),
        json!({"text":"a\u{7}b"}),
        json!({"text":"x".repeat(2301)}),
        json!({}),
    ] {
        let (status, _) = call(&mut app, "POST", "/api/dictation/text", Some(bad));
        assert_eq!(status, 400);
    }
    app.keys.groq = TEST_KEY.into();
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/dictation/text",
        Some(json!({"text": format!("my key is {TEST_KEY}")})),
    );
    assert_eq!(status, 400);
    let (_, state) = call(&mut app, "GET", "/api/dictation", None);
    assert_eq!(state["history"].as_array().unwrap().len(), 1);
    finish(app);
}

#[test]
fn the_access_guard_covers_every_dictation_route() {
    let mut app = test_app();
    let origin = format!("http://{}", app.authority);
    for (method, path) in [
        ("GET", "/api/dictation"),
        ("POST", "/api/dictation/settings"),
        ("POST", "/api/dictation/transcribe"),
        ("POST", "/api/dictation/look"),
        ("POST", "/api/dictation/text"),
        ("DELETE", "/api/dictation/history"),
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
        for (name, mut headers) in attempts {
            let reads = method == "GET" && (name == "no token" || name == "a wrong token");
            headers.insert("content-type".into(), "application/json".into());
            let response = app.dispatch(&Request {
                method: method.into(),
                path: path.into(),
                headers,
                body: b"{}".to_vec(),
            });
            let expected = if reads { 200 } else { 403 };
            assert_eq!(response.status, expected, "{method} {path} with {name}");
        }
    }
    let wrong_type = BTreeMap::from([
        ("host".to_owned(), app.authority.clone()),
        ("origin".to_owned(), origin),
        ("x-coach-token".to_owned(), app.token.clone()),
        ("content-type".to_owned(), "text/plain".to_owned()),
    ]);
    for path in [
        "/api/dictation/settings",
        "/api/dictation/transcribe",
        "/api/dictation/look",
        "/api/dictation/text",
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
fn a_refused_clip_is_still_deleted_and_no_key_reaches_a_response() {
    let service = Fake::start(
        401,
        r#"{"error":{"message":"Invalid API Key","type":"invalid_request_error","code":"invalid_api_key"}}"#,
    );
    let url = format!("{}/openai/v1/audio/transcriptions", service.base);
    let mut app = test_app();
    app.keys.groq = TEST_KEY.into();
    let error = app.dictation_transcribe(&clip(), &url).unwrap_err();
    assert_eq!(error.0, 502);
    assert!(!error.1.contains(TEST_KEY) && !error.1.contains("401"));
    assert!(leftovers(&app.directory).is_empty());
    for bad in [
        json!({"mime":"text/html"}),
        json!({"audio_base64":"AAAA"}),
        json!({"audio_base64":"not base64!"}),
    ] {
        let mut body = clip();
        for (field, value) in bad.as_object().unwrap() {
            body[field] = value.clone();
        }
        assert_eq!(app.dictation_transcribe(&body, &url).unwrap_err().0, 400);
    }
    assert!(leftovers(&app.directory).is_empty());
    finish(app);
}

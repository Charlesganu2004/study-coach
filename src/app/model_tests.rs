//! Tests of the Conductor wired into the app, against fake providers on loopback.

use super::refresh::best_free_model;
use super::*;
use crate::conductor::{Call, Discovered, KeySource, Pool, RouterState, Via};
use crate::engine::discovery::Fetch;
use crate::engine::providers::{self, ListedModel};
use crate::engine::router;
use crate::engine::transport::{Reply, Request as EngineRequest};
use crate::engine::types::{
    Failure, HttpMeta, Location, ModelEntry, ModelState, Origin, Preference, ProviderKind,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const TEST_KEY: &str = "test-key-123";
const QUOTE: &str = "A unit test checks one function in isolation.";

type Script = Box<dyn Fn(usize, &Value) -> (u16, Vec<(String, String)>, String) + Send + 'static>;

/// A provider on the loopback address that answers from a script and remembers every
/// request it was sent.
struct FakeProvider {
    endpoint: String,
    hits: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl FakeProvider {
    fn start(script: Script) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let hits = Arc::clone(&hits);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let Ok(request) = read_request(&mut stream) else {
                        continue;
                    };
                    let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
                    let index = {
                        let mut hits = hits.lock().unwrap();
                        hits.push(json!({
                            "body": body,
                            "authorization": request.headers.get("authorization"),
                        }));
                        hits.len() - 1
                    };
                    let (status, headers, text) = script(index, &body);
                    let mut head = format!(
                        "HTTP/1.1 {status} Status\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                        text.len()
                    );
                    for (name, value) in headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    let _ = write!(stream, "{head}\r\n{text}");
                }
            })
        };
        Self {
            endpoint,
            hits,
            stop,
            worker: Some(worker),
        }
    }

    fn count(&self) -> usize {
        self.hits.lock().unwrap().len()
    }

    fn hit(&self, index: usize) -> Value {
        self.hits.lock().unwrap()[index].clone()
    }
}

impl Drop for FakeProvider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn reply(content: &str) -> String {
    json!({"choices":[{"message":{"content":content}}],"usage":{"prompt_tokens":20,"completion_tokens":7}})
        .to_string()
}

fn cited_answer() -> String {
    reply(
        &json!({"status":"answer","answer":"A unit test checks one function.","citations":[{"source_id":"S1","quote":QUOTE}]})
            .to_string(),
    )
}

fn always(status: u16, headers: &[(&str, &str)], body: String) -> Script {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    Box::new(move |_, _| (status, headers.clone(), body.clone()))
}

fn limited() -> Script {
    always(
        429,
        &[("retry-after", "120")],
        json!({"error":{"message":"Rate limit reached","type":"requests","code":"rate_limit_exceeded"}})
            .to_string(),
    )
}

fn answering() -> Script {
    always(200, &[], cited_answer())
}

fn test_app() -> App {
    let directory = env::temp_dir().join(format!(
        "study-coach-model-test-{}",
        random_token().unwrap()
    ));
    let mut app = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    app.sources = json!({"sources":[{"id":"S1","title":"Tests","text":QUOTE}],"next_source_id":2});
    app
}

fn connect(app: &mut App, name: &str, model: &str, endpoint: &str) -> String {
    app.add_connection(&json!({"name":name,"model":model,"endpoint":endpoint,"api_key":TEST_KEY}))
        .unwrap();
    app.profiles
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|profile| profile["name"] == name)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn call(app: &mut App, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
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

fn model<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == id)
        .unwrap_or_else(|| panic!("model {id} is not listed"))
}

fn finish(app: App) {
    let directory = app.directory.clone();
    drop(app);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_limit_on_the_best_model_moves_the_request_on_and_the_route_lists_both() {
    let best = FakeProvider::start(limited());
    let second = FakeProvider::start(answering());
    let mut app = test_app();
    let best_id = connect(&mut app, "Big model", "big-120b", &best.endpoint);
    let second_id = connect(&mut app, "Small model", "small-8b", &second.endpoint);

    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["route"]["model_id"], second_id);
    let attempts = body["route"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["model_id"], best_id);
    assert_eq!(attempts[0]["outcome"], "limit");
    assert_eq!(attempts[1]["model_id"], second_id);
    assert_eq!(attempts[1]["outcome"], "ok");
    assert!(body["route"]["why"].as_str().unwrap().contains("took over"));
    assert_eq!(body["output"]["status"], "answer");
    assert_eq!(body["route"]["usage"]["input_tokens"], 20);
    assert_eq!(body["input_tokens"], 20);

    let (_, models) = call(&mut app, "GET", "/api/models", None);
    let resting = model(&models, &best_id);
    assert_eq!(resting["state"], "cooling");
    assert!(resting["cooldown_until"].as_u64().unwrap() > now());
    assert!(resting["state_reason"]
        .as_str()
        .unwrap()
        .contains("taking a break"));
    assert_eq!(model(&models, &second_id)["state"], "ready");

    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    let meter = usage["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|meter| meter["id"] == best_id)
        .unwrap();
    assert!(
        ["empty", "critical"].contains(&meter["state"].as_str().unwrap()),
        "{meter}"
    );
    assert_eq!(usage["recent"][0]["outcome"], "fallback");
    assert!(usage["recent"]
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["model_id"] == best_id && event["outcome"] == "failed"));

    // The resting model is not asked again while it rests.
    let (status, again) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 200);
    assert_eq!(again["route"]["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(best.count(), 1);
    assert_eq!(second.count(), 2);
    let sent = second.hit(0);
    assert_eq!(sent["authorization"], format!("Bearer {TEST_KEY}"));
    assert!(!sent["body"].to_string().contains(TEST_KEY));
    finish(app);
}

fn now() -> u64 {
    crate::conductor::unix_now()
}

#[test]
fn groq_style_headers_become_provider_basis_meters() {
    let fake = FakeProvider::start(always(
        200,
        &[
            ("x-ratelimit-limit-requests", "14400"),
            ("x-ratelimit-remaining-requests", "14399"),
            ("x-ratelimit-reset-requests", "6s"),
            ("x-ratelimit-limit-tokens", "6000"),
            ("x-ratelimit-remaining-tokens", "5990"),
            ("x-ratelimit-reset-tokens", "7.66s"),
        ],
        cited_answer(),
    ));
    let entry = ModelEntry {
        id: "groq-test".into(),
        name: "Groq test".into(),
        kind: ProviderKind::Groq,
        provider_label: "Groq".into(),
        model: "llama-test-70b".into(),
        endpoint: fake.endpoint.clone(),
        origin: Origin::Saved,
        location: Location::Cloud,
        enabled: true,
        has_key: true,
        context_window: None,
        min_interval_ms: 0,
    };
    let pool = Pool {
        models: vec![entry.clone()],
        states: HashMap::new(),
        keys: HashMap::from([(entry.id.clone(), KeySource::Connection("custom-1".into()))]),
    };
    let messages = json!([{"role":"user","content":"Say something."}]);
    let call = Call {
        task: Task::Answer,
        messages: &messages,
        strict_json: true,
        pin: None,
        temperature: 0.2,
        max_tokens: 100,
        timeout_seconds: 10,
        retries: 0,
    };
    let mut router = RouterState::new();
    let mut usage = UsageLedger::new();
    let key_of = |_: &ModelEntry| Some(TEST_KEY.to_owned());
    let (value, report) = conductor::conduct(
        &mut router,
        &mut usage,
        &pool,
        &call,
        &SystemClock,
        &transport::send,
        &key_of,
        &|completion: &Completion| Ok(completion.text.len()),
    );
    assert!(value.is_ok(), "{value:?}");
    assert_eq!(report.unwrap().model_id, "groq-test");

    let body = usage.usage_json(&pool.models, now());
    let meter = &body["models"][0];
    assert_eq!(meter["requests"]["basis"], "provider");
    assert_eq!(meter["requests"]["limit"], 14400);
    assert_eq!(meter["requests"]["window"], "day");
    assert_eq!(meter["tokens"]["basis"], "provider");
    assert_eq!(meter["tokens"]["limit"], 6000);
    assert_eq!(meter["tokens"]["window"], "minute");
    assert!(meter["tokens"]["resets_at"].as_u64().unwrap() >= now());

    // The reply said 5990 tokens are left this minute: a small request goes straight on, a
    // request that needs more waits only until that allowance renews.
    let at = now() * 1000;
    assert_eq!(router.pacer.pause("groq-test", 25_000, 100, at).wait_ms, 0);
    let pause = router.pacer.pause("groq-test", 25_000, 7000, at);
    assert_eq!(pause.kind, router::PauseKind::Limit);
    assert!((1..=9000).contains(&pause.wait_ms), "{}", pause.wait_ms);
}

#[test]
fn an_exhausted_pool_answers_with_a_sentence_and_no_status_text() {
    let first = FakeProvider::start(limited());
    let second = FakeProvider::start(limited());
    let mut app = test_app();
    connect(&mut app, "First", "first-70b", &first.endpoint);
    connect(&mut app, "Second", "second-8b", &second.endpoint);

    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 503);
    assert_eq!(body["reason"], "all-failed");
    let back = body["next_ready_at"].as_u64().unwrap();
    assert!((now() + 100..=now() + 130).contains(&back), "{back}");
    let sentence = body["error"].as_str().unwrap();
    assert!(
        sentence.starts_with("None of the connected models"),
        "{sentence}"
    );
    assert!(
        sentence.contains("add another free connection"),
        "{sentence}"
    );
    for forbidden in ["429", "HTTP", "status"] {
        assert!(!sentence.contains(forbidden), "{sentence}");
    }

    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 503);
    assert_eq!(body["reason"], "all-resting");
    assert!(body["next_ready_at"].as_u64().unwrap() > now());
    let sentence = body["error"].as_str().unwrap();
    assert!(
        sentence.starts_with("Every connected model is taking a break"),
        "{sentence}"
    );
    assert!(sentence.contains("resets in"), "{sentence}");
    // Nothing more was asked of either provider.
    assert_eq!((first.count(), second.count()), (1, 1));
    finish(app);
}

#[test]
fn with_no_connected_model_the_sentence_says_to_connect_one() {
    let mut app = test_app();
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 503);
    assert!(body["error"]
        .as_str()
        .unwrap()
        .starts_with("No models are connected yet"));
    assert_eq!(body["reason"], "needs-setup");
    assert_eq!(body["next_ready_at"], Value::Null);
    finish(app);
}

#[test]
fn switching_every_model_off_answers_with_the_no_models_reason() {
    let fake = FakeProvider::start(answering());
    let mut app = test_app();
    let id = connect(&mut app, "Only model", "only-70b", &fake.endpoint);
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/models/preferences",
        Some(json!({"enabled": {id: false}})),
    );
    assert_eq!(status, 200);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 503);
    assert_eq!(body["reason"], "no-models");
    assert_eq!(body["next_ready_at"], Value::Null);
    assert_eq!(fake.count(), 0);
    finish(app);
}

#[test]
fn the_models_list_carries_the_provider_table_for_adding_a_free_model() {
    let mut app = test_app();
    let (status, body) = call(&mut app, "GET", "/api/models", None);
    assert_eq!(status, 200);
    let table = body["providers"].as_array().unwrap();
    assert_eq!(table.len(), providers::offered_providers().len());
    for entry in table {
        for field in [
            "id",
            "label",
            "endpoint",
            "key_page",
            "free_allowance",
            "data_note",
        ] {
            assert!(
                entry[field].as_str().is_some_and(|text| !text.is_empty()),
                "{field}: {entry}"
            );
        }
        assert!(entry["endpoint"].as_str().unwrap().starts_with("https://"));
        assert!(entry["key_page"].as_str().unwrap().starts_with("https://"));
    }
    let find = |id: &str| table.iter().find(|entry| entry["id"] == id).unwrap();
    assert_eq!(find("groq")["label"], "Groq");
    assert_eq!(find("groq")["needs_card"], false);
    assert_eq!(find("openai")["needs_card"], true);
    assert_eq!(find("openrouter")["needs_card"], Value::Null);
    // The table never carries a key.
    assert!(!body["providers"].to_string().contains(TEST_KEY));
    finish(app);
}

#[test]
fn the_usage_overall_counts_ready_models_and_the_next_reset() {
    let best = FakeProvider::start(limited());
    let second = FakeProvider::start(answering());
    let mut app = test_app();
    connect(&mut app, "Big model", "big-120b", &best.endpoint);
    connect(&mut app, "Small model", "small-8b", &second.endpoint);
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    assert_eq!(usage["overall"]["models_total"], 2);
    assert_eq!(usage["overall"]["models_ready"], 2);
    assert_eq!(usage["overall"]["next_reset_at"], Value::Null);

    let (status, _) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 200);
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    assert_eq!(usage["overall"]["models_total"], 2);
    assert_eq!(usage["overall"]["models_ready"], 1);
    assert!(usage["overall"]["next_reset_at"].as_u64().unwrap() > now());
    finish(app);
}

fn ollama_fetch<'a>(
    asked: &'a Mutex<Vec<String>>,
    replies: &[(&str, u16, String)],
) -> impl Fn(&EngineRequest<'_>) -> Result<Reply, Failure> + Sync + 'a {
    let table: HashMap<String, (u16, String)> = replies
        .iter()
        .map(|(url, status, body)| ((*url).to_owned(), (*status, body.clone())))
        .collect();
    move |request: &EngineRequest<'_>| {
        asked.lock().unwrap().push(request.url.to_owned());
        match table.get(request.url) {
            Some((status, body)) => Ok(Reply {
                meta: HttpMeta {
                    status: *status,
                    headers: Vec::new(),
                    elapsed_ms: 1.0,
                },
                body: body.clone().into_bytes(),
            }),
            None => Err(Failure::Transport("refused".into())),
        }
    }
}

#[test]
fn refresh_finds_a_local_runtime_and_lists_models_under_saved_keys() {
    let mut app = test_app();
    let router_id = connect(
        &mut app,
        "Router",
        "meta/seed:free",
        "https://openrouter.ai/api/v1/chat/completions",
    );
    connect(
        &mut app,
        "Paid",
        "gpt-test",
        "https://api.openai.com/v1/chat/completions",
    );
    let asked = Mutex::new(Vec::new());
    let fetch = ollama_fetch(
        &asked,
        &[
            (
                "http://127.0.0.1:11434/api/tags",
                200,
                json!({"models":[{"name":"llama3.2:3b"},{"name":"qwen3:8b"}]}).to_string(),
            ),
            (
                "https://openrouter.ai/api/v1/models",
                200,
                json!({"data":[{"id":"a/free-model:free","context_length":32768},{"id":"c/paid-model","context_length":8000}]})
                    .to_string(),
            ),
            (
                "https://openrouter.ai/api/v1/key",
                200,
                json!({"data":{"is_free_tier":true,"free_model_daily_requests":{"limit":50,"remaining":40}}})
                    .to_string(),
            ),
        ],
    );
    let fetch: &Fetch<'_> = &fetch;
    let body = app.refresh_models(fetch).unwrap();

    let changes: Vec<&str> = body["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change.as_str().unwrap())
        .collect();
    assert!(
        changes
            .iter()
            .any(|change| change.contains("Ollama") && change.contains("Added 2 models")),
        "{changes:?}"
    );
    assert!(
        changes
            .iter()
            .any(|change| change.contains("free model") && change.contains("OpenRouter")),
        "{changes:?}"
    );
    assert!(
        changes.iter().any(|change| change.contains("40 of 50")),
        "{changes:?}"
    );
    assert!(body["last_refresh"].as_u64().is_some());

    let local = model(&body, "found-ollama-llama3.2:3b");
    assert_eq!(local["origin"], "discovered");
    assert_eq!(local["location"], "this-pc");
    assert_eq!(local["state"], "ready");
    let free = model(&body, "found-openrouter-a/free-model:free");
    assert_eq!(free["location"], "cloud");
    assert_eq!(free["context_window"], 32768);
    assert!(body["models"]
        .as_array()
        .unwrap()
        .iter()
        .all(|model| model["id"] != "found-openrouter-c/paid-model"));
    // Nothing is added from, or even asked of, a service that may bill.
    assert!(asked
        .lock()
        .unwrap()
        .iter()
        .all(|url| !url.contains("openai.com")));

    // A found model uses the key of the saved connection it was found under.
    let pool = app.model_pool();
    assert_eq!(
        pool.keys["found-openrouter-a/free-model:free"],
        KeySource::Connection(router_id.clone())
    );
    assert_eq!(pool.keys["found-ollama-llama3.2:3b"], KeySource::None);

    // The key status shows as a provider-basis meter on the free models.
    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    let meter = usage["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|meter| meter["id"] == "found-openrouter-a/free-model:free")
        .unwrap();
    assert_eq!(meter["requests"]["basis"], "provider");
    assert_eq!(meter["requests"]["remaining"], 40);

    // The list survives a restart.
    let directory = app.directory.clone();
    drop(app);
    let mut restarted = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    let (_, models) = call(&mut restarted, "GET", "/api/models", None);
    assert_eq!(
        model(&models, "found-ollama-qwen3:8b")["origin"],
        "discovered"
    );

    // When the runtime stops answering, its models read offline instead of vanishing.
    let nothing = Mutex::new(Vec::new());
    let silent = ollama_fetch(&nothing, &[]);
    let silent: &Fetch<'_> = &silent;
    let body = restarted.refresh_models(silent).unwrap();
    assert_eq!(model(&body, "found-ollama-llama3.2:3b")["state"], "offline");
    assert!(body["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| change.as_str().unwrap().contains("did not answer")));
    finish(restarted);
}

#[test]
fn a_refresh_adds_at_most_eight_models_for_one_provider() {
    let mut app = test_app();
    let many: Vec<Value> = (0..20)
        .map(|index| json!({"id": format!("model-{index:02}-70b")}))
        .collect();
    let asked = Mutex::new(Vec::new());
    let fetch = ollama_fetch(
        &asked,
        &[(
            "http://127.0.0.1:11434/api/tags",
            200,
            json!({ "models": many }).to_string(),
        )],
    );
    let fetch: &Fetch<'_> = &fetch;
    let body = app.refresh_models(fetch).unwrap();
    let found = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|model| model["origin"] == "discovered")
        .count();
    assert_eq!(found, 8);
    finish(app);
}

#[test]
fn preferences_reorder_the_plan_and_a_chosen_model_goes_first() {
    let best = FakeProvider::start(answering());
    let weaker = FakeProvider::start(answering());
    let mut app = test_app();
    let best_id = connect(&mut app, "Big model", "big-120b", &best.endpoint);
    let weaker_id = connect(&mut app, "Small model", "small-8b", &weaker.endpoint);

    let ask = json!({"question":"What does a unit test check?"});
    let (_, body) = call(&mut app, "POST", "/api/answer", Some(ask.clone()));
    assert_eq!(body["route"]["model_id"], best_id);
    assert!(body["route"]["why"]
        .as_str()
        .unwrap()
        .contains("Best quality"));

    let (status, saved) = call(
        &mut app,
        "POST",
        "/api/models/preferences",
        Some(json!({"pins":{"answer":weaker_id}})),
    );
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["preference"], "quality");
    let (_, body) = call(&mut app, "POST", "/api/answer", Some(ask.clone()));
    assert_eq!(body["route"]["model_id"], weaker_id);
    assert!(body["route"]["why"].as_str().unwrap().contains("You chose"));

    let (_, saved) = call(
        &mut app,
        "POST",
        "/api/models/preferences",
        Some(json!({"pins":{"answer":null},"enabled":{best_id.clone():false}})),
    );
    assert_eq!(model(&saved, &best_id)["enabled"], false);
    assert_eq!(model(&saved, &best_id)["state"], "disabled");
    let (_, body) = call(&mut app, "POST", "/api/answer", Some(ask));
    assert_eq!(body["route"]["model_id"], weaker_id);

    // The preference changes the order the same models are tried in.
    call(
        &mut app,
        "POST",
        "/api/models/preferences",
        Some(json!({"enabled":{best_id.clone():true}})),
    );
    let pool = app.model_pool();
    let messages = json!([{"role":"user","content":"hello"}]);
    fn call_for<'a>(messages: &'a Value, pin: Option<&'a str>) -> Call<'a> {
        Call {
            task: Task::Answer,
            messages,
            strict_json: true,
            pin,
            temperature: 0.2,
            max_tokens: 100,
            timeout_seconds: 10,
            retries: 0,
        }
    }
    let mut router = RouterState::new();
    for (id, ms) in [(&best_id, 9000.0), (&weaker_id, 300.0)] {
        for _ in 0..4 {
            router
                .quality
                .record_result(id, Task::Answer, true, Some(ms));
        }
    }
    let usage = UsageLedger::new();
    let order = |router: &RouterState| -> Vec<String> {
        conductor::prepare(router, &usage, &pool, &call_for(&messages, None), now())
            .plan
            .candidates
            .iter()
            .map(|candidate| candidate.model.id.clone())
            .collect()
    };
    let by_quality = order(&router);
    router.preference = Preference::Fastest;
    let by_speed = order(&router);
    assert_eq!(by_quality, vec![best_id.clone(), weaker_id.clone()]);
    assert_eq!(by_speed, vec![weaker_id, best_id]);

    for bad in [
        json!({"preference":"cheapest"}),
        json!({"enabled":{"nobody":true}}),
        json!({"pins":{"dancing":null}}),
        json!({"pins":{"answer":"nobody"}}),
    ] {
        let (status, body) = call(&mut app, "POST", "/api/models/preferences", Some(bad));
        assert_eq!(status, 400, "{body}");
    }
    finish(app);
}

#[test]
fn the_saved_key_never_appears_in_the_new_routes() {
    let fake = FakeProvider::start(answering());
    let mut app = test_app();
    let id = connect(&mut app, "Leaky", "some-70b", &fake.endpoint);
    let mut bodies = Vec::new();
    let (_, answer) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    bodies.push(answer);
    bodies.push(call(&mut app, "GET", "/api/models", None).1);
    bodies.push(call(&mut app, "GET", "/api/usage", None).1);
    bodies.push(
        call(
            &mut app,
            "POST",
            "/api/models/preferences",
            Some(json!({"preference":"balanced"})),
        )
        .1,
    );
    bodies.push(
        call(
            &mut app,
            "POST",
            "/api/context",
            Some(json!({"task":"answer","model_id":id})),
        )
        .1,
    );
    bodies.push(
        call(
            &mut app,
            "POST",
            "/api/models/checkup",
            Some(json!({"id":id})),
        )
        .1,
    );
    let nothing = Mutex::new(Vec::new());
    let silent = ollama_fetch(&nothing, &[]);
    let silent: &Fetch<'_> = &silent;
    bodies.push(app.refresh_models(silent).unwrap());
    for body in &bodies {
        assert!(!body.to_string().contains(TEST_KEY), "{body}");
    }
    for name in ["usage.json", "router.json"] {
        let text = load_text(&app.directory.join(name), 1024 * 1024).unwrap();
        assert!(!text.contains(TEST_KEY), "{name} holds the key");
    }
    finish(app);
}

#[test]
fn malformed_usage_or_router_files_are_refused_with_a_clear_message() {
    for (name, text, mention) in [
        ("usage.json", "{not json", "usage.json"),
        (
            "usage.json",
            r#"{"version":9,"events":[],"models":{}}"#,
            "usage.json",
        ),
        ("router.json", "[]", "router.json"),
        (
            "router.json",
            r#"{"version":1,"preference":"cheapest","enabled":{},"pins":{},"cooldowns":{},"discovered":[],"context_windows":{},"quality":{"version":1,"models":{}}}"#,
            "router.json",
        ),
    ] {
        let directory = env::temp_dir().join(format!(
            "study-coach-model-test-{}",
            random_token().unwrap()
        ));
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(name), text).unwrap();
        let error = match App::load(
            directory.clone(),
            "127.0.0.1:4000".into(),
            "grounded".into(),
            "full".into(),
        ) {
            Ok(_) => panic!("{name} with {text} was accepted"),
            Err(error) => error,
        };
        assert!(error.contains(mention), "{error}");
        assert!(error.ends_with('.'), "{error}");
        fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn usage_and_the_book_survive_a_restart() {
    let fake = FakeProvider::start(answering());
    let mut app = test_app();
    let id = connect(&mut app, "Steady", "steady-70b", &fake.endpoint);
    for _ in 0..2 {
        let (status, _) = call(
            &mut app,
            "POST",
            "/api/answer",
            Some(json!({"question":"What does a unit test check?"})),
        );
        assert_eq!(status, 200);
    }
    call(
        &mut app,
        "POST",
        "/api/models/preferences",
        Some(json!({"preference":"save"})),
    );
    let confused = FakeProvider::start(always(200, &[], reply("not json")));
    let confused_id = connect(&mut app, "Confused", "confused-8b", &confused.endpoint);
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":confused_id})),
    );
    assert_eq!(status, 200);
    let directory = app.directory.clone();
    drop(app);
    let mut restarted = App::load(
        directory,
        "127.0.0.1:4000".into(),
        "grounded".into(),
        "full".into(),
    )
    .unwrap();
    let (_, models) = call(&mut restarted, "GET", "/api/models", None);
    assert_eq!(models["preference"], "save");
    let (_, usage) = call(&mut restarted, "GET", "/api/usage", None);
    assert_eq!(usage["today"]["requests"], 12);
    assert_eq!(usage["recent"].as_array().unwrap().len(), 12);
    assert_eq!(usage["recent"][0]["task"], "check-up");
    assert_eq!(model(&models, &confused_id)["quality"]["basis"], "check-up");
    let meter = usage["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|meter| meter["id"] == id)
        .unwrap();
    assert_eq!(meter["requests"]["used"], 2);
    finish(restarted);
}

#[test]
fn the_tutor_asks_every_selected_model_and_keeps_each_route() {
    let first = FakeProvider::start(always(200, &[], reply("A unit test checks one function.")));
    let second = FakeProvider::start(limited());
    let mut app = test_app();
    let first_id = connect(&mut app, "First tutor", "first-70b", &first.endpoint);
    let second_id = connect(&mut app, "Second tutor", "second-8b", &second.endpoint);
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/chat-profiles",
        Some(json!({"profiles":[first_id.clone(), second_id.clone()]})),
    );
    assert_eq!(status, 200);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(
            json!({"message":"What is a unit test?","mode":"discuss","profiles":[first_id.clone(), second_id.clone()]}),
        ),
    );
    assert_eq!(status, 200, "{body}");
    let replies = body["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[0]["profile"], first_id);
    assert_eq!(replies[0]["content"], "A unit test checks one function.");
    assert_eq!(replies[0]["route"]["model_id"], first_id);
    // A tutor that fails does not borrow another tutor's answer.
    assert_eq!(replies[1]["profile"], second_id);
    assert!(replies[1].get("content").is_none());
    let sentence = replies[1]["error"].as_str().unwrap();
    assert!(
        sentence.starts_with("None of the connected models"),
        "{sentence}"
    );
    assert_eq!((first.count(), second.count()), (1, 1));
    finish(app);
}

#[test]
fn asking_the_best_model_uses_the_whole_pool_not_the_saved_tutor_group() {
    let fake = FakeProvider::start(always(
        200,
        &[],
        reply("A valve keeps blood moving one way."),
    ));
    let mut app = test_app();
    // The only ready model is not the default tutor; the default one still needs a key.
    let id = connect(&mut app, "Stand-in", "stand-in-70b", &fake.endpoint);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(
            json!({"message":"What does a heart valve do?","mode":"discuss","ask":"best","history":{"best":[]}}),
        ),
    );
    assert_eq!(status, 200, "{body}");
    let replies = body["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 1, "{body}");
    assert_eq!(replies[0]["content"], "A valve keeps blood moving one way.");
    assert_eq!(replies[0]["route"]["model_id"], id);
    assert_eq!(fake.count(), 1);
    finish(app);
}

#[test]
fn a_connection_is_tested_before_it_is_saved_and_a_bad_key_is_said_plainly() {
    let accepting = FakeProvider::start(always(200, &[], reply("ready")));
    let refusing = FakeProvider::start(always(
        401,
        &[],
        json!({"error":{"message":"Invalid API key"}}).to_string(),
    ));
    let mut app = test_app();
    let details = |endpoint: &str| json!({"provider":"custom","model":"test-model","endpoint":endpoint,"api_key":TEST_KEY});
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/connections/test",
        Some(details(&accepting.endpoint)),
    );
    assert_eq!((status, &body["ok"]), (200, &json!(true)), "{body}");
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/connections/test",
        Some(details(&refusing.endpoint)),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], false);
    assert_eq!(body["reason"], "key");
    assert!(
        body["message"].as_str().unwrap().contains("not accepted"),
        "{body}"
    );
    assert!(!body.to_string().contains(TEST_KEY));
    // A test saves nothing.
    assert!(app.connections.credentials("custom-1").is_none());
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/connections/test",
        Some(
            json!({"provider":"custom","model":"","endpoint":accepting.endpoint,"api_key":TEST_KEY}),
        ),
    );
    assert_eq!(status, 400);
    finish(app);
}

#[test]
fn saving_the_same_connection_again_replaces_its_key_and_adds_nothing() {
    let fake = FakeProvider::start(always(200, &[], reply("ready")));
    let mut app = test_app();
    let id = connect(&mut app, "Same", "same-model", &fake.endpoint);
    let before = app.profiles.as_array().unwrap().len();
    app.add_connection(&json!({"name":"Same","model":"same-model","endpoint":fake.endpoint,"api_key":"another-key-456"}))
        .unwrap();
    assert_eq!(app.profiles.as_array().unwrap().len(), before);
    assert_eq!(
        app.connections.credentials(&id).map(|(_, key)| key),
        Some("another-key-456")
    );
    finish(app);
}

#[test]
fn a_tutor_with_chosen_notes_teaches_from_them_and_says_so() {
    let fake = FakeProvider::start(always(
        200,
        &[],
        reply("Notes say a unit test checks one function."),
    ));
    let mut app = test_app();
    app.sources = json!({"sources":[
        {"id":"S1","title":"Tests","text":QUOTE},
        {"id":"S2","title":"Other","text":"Mutation testing changes code to see if tests notice."}
    ],"next_source_id":3});
    let id = connect(&mut app, "Tutor", "tutor-70b", &fake.endpoint);
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/chat-profiles",
        Some(json!({"profiles":[id.clone()]})),
    );
    assert_eq!(status, 200);

    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(
            json!({"message":"What is a unit test?","mode":"discuss","source_ids":["S1"],"profiles":[id.clone()]}),
        ),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["replies"][0]["grounded"], true);
    assert_eq!(
        body["replies"][0]["content"],
        "Notes say a unit test checks one function."
    );
    let system = fake.hit(0)["body"]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(system.contains("conversational study tutor"), "{system}");
    assert!(system.contains("Teach from them"), "{system}");
    assert!(system.contains("the notes do not cover it"), "{system}");
    assert!(system.contains(QUOTE), "{system}");
    assert!(!system.contains("Mutation testing"), "{system}");
    assert!(!system.contains(TEST_KEY));

    // Without chosen notes the tutor is what it was, and says it is not grounded.
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(json!({"message":"What is a unit test?","mode":"discuss","profiles":[id.clone()]})),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["replies"][0]["grounded"], false);
    let plain = fake.hit(1)["body"]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !plain.contains("Notes:") && !plain.contains(QUOTE),
        "{plain}"
    );

    // The same selection rules as the other routes.
    for source_ids in [json!(["S9"]), json!([]), json!(["S1", "S1"]), json!("S1")] {
        let (status, body) = call(
            &mut app,
            "POST",
            "/api/chat",
            Some(
                json!({"message":"What is a unit test?","mode":"discuss","source_ids":source_ids,"profiles":[id.clone()]}),
            ),
        );
        assert_eq!(status, 400, "{body}");
    }
    assert_eq!(fake.count(), 2);

    // Notes that hold a saved key never reach a model.
    app.sources["sources"][0]["text"] = json!(format!("The key is {TEST_KEY}."));
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(
            json!({"message":"What is a unit test?","mode":"discuss","source_ids":["S1"],"profiles":[id]}),
        ),
    );
    assert_eq!(status, 400, "{body}");
    assert_eq!(
        body["error"],
        "A configured credential cannot be used as study content."
    );
    assert_eq!(fake.count(), 2);
    finish(app);
}

#[test]
fn a_tutor_that_fails_still_says_whether_it_was_grounded() {
    let fake = FakeProvider::start(limited());
    let mut app = test_app();
    let id = connect(&mut app, "Tutor", "tutor-70b", &fake.endpoint);
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/chat-profiles",
        Some(json!({"profiles":[id.clone()]})),
    );
    assert_eq!(status, 200);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(
            json!({"message":"What is a unit test?","mode":"quiz","source_ids":["S1"],"profiles":[id]}),
        ),
    );
    assert_eq!(status, 200, "{body}");
    assert!(body["replies"][0]["error"].is_string());
    assert_eq!(body["replies"][0]["grounded"], true);
    finish(app);
}

#[test]
fn one_model_grades_the_whole_quiz_where_it_can() {
    let better = FakeProvider::start(answering());
    let scripted: Script = Box::new(|index, _| {
        let content = match index {
            0 => {
                json!({"questions":[{"question":"What does a unit test check?","solution":"A unit test checks one function in isolation.","accepted_answers":["one function"],"type":"open-response"}]})
            }
            _ => json!({"verdict":"correct","feedback":"You described a single function."}),
        };
        let output = json!({"status":"answer","answer":content.to_string(),"citations":[{"source_id":"S1","quote":QUOTE}]});
        (200, Vec::new(), reply(&output.to_string()))
    });
    let writer = FakeProvider::start(scripted);
    let mut app = test_app();
    connect(&mut app, "Better", "better-120b", &better.endpoint);
    let writer_id = connect(&mut app, "Writer", "writer-8b", &writer.endpoint);

    let (status, quiz) = call(
        &mut app,
        "POST",
        "/api/quiz",
        Some(json!({"topic":"Unit tests","count":1,"profile":writer_id})),
    );
    assert_eq!(status, 200, "{quiz}");
    assert_eq!(quiz["route"]["model_id"], writer_id);
    assert_eq!(quiz["profile"], writer_id);
    let (status, graded) = call(
        &mut app,
        "POST",
        "/api/quiz/grade",
        Some(
            json!({"quiz_id":quiz["id"],"question_id":"q1","answer":"Something about testing a small unit"}),
        ),
    );
    assert_eq!(status, 200, "{graded}");
    assert_eq!(graded["status"], "correct");
    assert_eq!(graded["route"]["model_id"], writer_id);
    assert_eq!(better.count(), 0);
    assert_eq!(writer.count(), 2);
    finish(app);
}

#[test]
fn a_quiz_batch_that_fails_the_check_is_retried_then_replaced() {
    let confused = FakeProvider::start(always(200, &[], reply("this is not json")));
    let scripted: Script = Box::new(|_, _| {
        let content = json!({"questions":[{"question":"What does a unit test check?","solution":"A unit test checks one function in isolation.","accepted_answers":["one function"],"type":"open-response"}]});
        let output = json!({"status":"answer","answer":content.to_string(),"citations":[{"source_id":"S1","quote":QUOTE}]});
        (200, Vec::new(), reply(&output.to_string()))
    });
    let steady = FakeProvider::start(scripted);
    let mut app = test_app();
    let confused_id = connect(&mut app, "Confused", "confused-120b", &confused.endpoint);
    let steady_id = connect(&mut app, "Steady", "steady-8b", &steady.endpoint);
    let (status, quiz) = call(
        &mut app,
        "POST",
        "/api/quiz",
        Some(json!({"topic":"Unit tests","count":1})),
    );
    assert_eq!(status, 200, "{quiz}");
    let attempts = quiz["route"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[0]["model_id"], confused_id);
    assert_eq!(attempts[0]["outcome"], "failed-check");
    assert_eq!(attempts[1]["outcome"], "failed-check");
    assert_eq!(attempts[2]["model_id"], steady_id);
    assert_eq!(confused.count(), 2);
    // A failed check does not rest the model; it is still listed as ready.
    let (_, models) = call(&mut app, "GET", "/api/models", None);
    assert_eq!(model(&models, &confused_id)["state"], "ready");
    finish(app);
}

#[test]
fn material_requests_carry_a_route() {
    let scripted: Script = Box::new(|_, _| {
        let content = json!({"title":"Unit tests","sections":[{"heading":"Definition","text":"A unit test checks one function."},{"heading":"Recall","text":"Test one thing at a time."}],"diagram":null});
        let output = json!({"status":"answer","answer":content.to_string(),"citations":[{"source_id":"S1","quote":QUOTE}]});
        (200, Vec::new(), reply(&output.to_string()))
    });
    let fake = FakeProvider::start(scripted);
    let mut app = test_app();
    let id = connect(&mut app, "Writer", "writer-70b", &fake.endpoint);
    let (status, material) = call(
        &mut app,
        "POST",
        "/api/materials",
        Some(json!({"topic":"Unit tests"})),
    );
    assert_eq!(status, 200, "{material}");
    assert_eq!(material["route"]["model_id"], id);
    let (_, library) = call(&mut app, "GET", "/api/materials", None);
    assert!(library["entries"][0].get("route").is_none());
    finish(app);
}

#[test]
fn the_checkup_asks_five_questions_and_keeps_the_score() {
    let fake = FakeProvider::start(Box::new(|_, body| {
        (200, Vec::new(), known_reply(case_of(body)))
    }));
    let mut app = test_app();
    let model_id = connect(&mut app, "Checked", "checked-20b", &fake.endpoint);

    let (status, checked) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":model_id})),
    );
    assert_eq!(status, 200, "{checked}");
    assert_eq!(
        checked["checkup"],
        json!({"asked":5,"passed":5,"requests":5})
    );
    assert_eq!(checked["quality"]["basis"], "check-up");
    assert_eq!(checked["quality"]["score"], 1.0);
    assert_eq!(checked["quality"]["samples"], 5);
    assert_eq!(fake.count(), 5);
    let first_sent = fake.hit(0)["body"].to_string();
    assert!(first_sent.contains("what is a variable"));

    let (status, body) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":"nobody"})),
    );
    assert_eq!(status, 400, "{body}");
    finish(app);
}

#[test]
fn a_model_that_fails_every_check_scores_zero_and_a_refusal_stops_the_checkup() {
    let confused = FakeProvider::start(always(200, &[], reply("not json at all")));
    let mut app = test_app();
    let confused_id = connect(&mut app, "Confused", "confused-20b", &confused.endpoint);
    let (status, checked) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":confused_id})),
    );
    assert_eq!(status, 200, "{checked}");
    assert_eq!(
        checked["checkup"],
        json!({"asked":5,"passed":0,"requests":10})
    );
    assert_eq!(checked["quality"]["score"], 0.0);
    assert_eq!(checked["state"], "ready");

    let limited_provider = FakeProvider::start(limited());
    let limited_id = connect(
        &mut app,
        "Limited",
        "limited-20b",
        &limited_provider.endpoint,
    );
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":limited_id})),
    );
    assert_eq!(status, 503, "{body}");
    assert_eq!(limited_provider.count(), 1);
    let (_, models) = call(&mut app, "GET", "/api/models", None);
    assert_eq!(model(&models, &limited_id)["quality"]["basis"], "estimate");
    finish(app);
}

#[test]
fn the_context_estimate_reports_a_window_when_one_is_known() {
    let mut app = test_app();
    let id = connect(
        &mut app,
        "Windowed",
        "windowed-70b",
        "http://127.0.0.1:9/v1/chat/completions",
    );
    let (status, unknown) = call(
        &mut app,
        "POST",
        "/api/context",
        Some(json!({"task":"answer","text":"x".repeat(400),"model_id":id})),
    );
    assert_eq!(status, 200, "{unknown}");
    assert!(unknown["estimated_tokens"].as_u64().unwrap() >= 100);
    assert_eq!(unknown["window"], Value::Null);
    assert_eq!(unknown["percent"], Value::Null);
    assert_eq!(unknown["fits"], true);
    assert_eq!(unknown["model_id"], id);

    app.router.context_windows.insert(id.clone(), 4096);
    let (_, known) = call(
        &mut app,
        "POST",
        "/api/context",
        Some(json!({"task":"answer","text":"x".repeat(400),"model_id":id})),
    );
    assert_eq!(known["window"], 4096);
    assert!(known["percent"].as_u64().unwrap() > 40);
    assert_eq!(known["fits"], true);

    app.router.context_windows.insert(id.clone(), 1000);
    let (_, tight) = call(
        &mut app,
        "POST",
        "/api/context",
        Some(json!({"task":"answer","text":"x".repeat(400),"model_id":id})),
    );
    assert_eq!(tight["fits"], false);

    for bad in [
        json!({"task":"dancing"}),
        json!({"task":"answer","model_id":"nobody"}),
    ] {
        let (status, _) = call(&mut app, "POST", "/api/context", Some(bad));
        assert_eq!(status, 400);
    }
    finish(app);
}

#[test]
fn model_states_follow_keys_switches_and_the_bundled_endpoints_stay_as_they_were() {
    let mut app = test_app();
    let (_, models) = call(&mut app, "GET", "/api/models", None);
    let bundled = model(&models, "groq-120b");
    assert_eq!(bundled["state"], "needs-key");
    assert_eq!(bundled["name"], "Groq 120B");
    assert_eq!(bundled["origin"], "bundled");
    assert_eq!(bundled["provider"], "groq");
    assert_eq!(
        model(&models, "nvidia-lightning")["name"],
        "NVIDIA Lightning"
    );
    assert_eq!(models["preference"], "quality");
    assert_eq!(models["last_refresh"], Value::Null);

    app.keys.groq = "dummy-groq-key-not-a-secret".into();
    let pool = app.model_pool();
    assert_eq!(pool.states["groq-120b"], ModelState::Ready);
    assert_eq!(pool.states["nvidia-lightning"], ModelState::NeedsKey);
    let groq = pool
        .models
        .iter()
        .find(|model| model.id == "groq-120b")
        .unwrap();
    assert_eq!(
        groq.endpoint,
        "https://api.groq.com/openai/v1/chat/completions"
    );
    assert_eq!(groq.min_interval_ms, 25000);
    let nvidia = pool
        .models
        .iter()
        .find(|model| model.id == "nvidia-lightning")
        .unwrap();
    assert_eq!(
        nvidia.endpoint,
        "https://integrate.api.nvidia.com/v1/chat/completions"
    );
    // The key is looked up at call time and is not part of the pool.
    assert!(!format!("{pool:?}").contains("dummy-groq-key-not-a-secret"));
    finish(app);
}

#[test]
fn provider_payloads_match_the_historical_core_payloads() {
    let settings = Settings {
        provider: String::new(),
        model: String::new(),
        approach: "grounded".into(),
        temperature: 0.2,
        max_tokens: 2048,
        timeout_seconds: 90,
        retries: 0,
    };
    let notes = json!({"sources":[{"id":"S1","title":"Tests","text":QUOTE}]});
    for (provider, kind, model) in [
        ("groq", ProviderKind::Groq, "openai/gpt-oss-120b"),
        ("groq", ProviderKind::Groq, "llama-3.3-70b"),
        (
            "nvidia",
            ProviderKind::Nvidia,
            "nvidia/nemotron-3.5-lightning-30b-a3b",
        ),
        ("openai-compatible", ProviderKind::Other, "custom-model"),
    ] {
        let settings = Settings {
            provider: provider.into(),
            model: model.into(),
            ..settings.clone()
        };
        let historical = core::build_payload("What is a test?", &notes, &settings).unwrap();
        let rebuilt = providers::chat_payload(
            kind,
            model,
            &historical["messages"],
            settings.temperature,
            settings.max_tokens,
        );
        assert_eq!(rebuilt, historical, "{provider} {model}");
    }
}

#[test]
fn a_refresh_ends_finished_rests_and_says_so() {
    let mut app = test_app();
    let fake = FakeProvider::start(answering());
    let id = connect(&mut app, "Rested", "rested-70b", &fake.endpoint);
    let past = now().saturating_sub(5);
    app.router.cooldowns.apply(&router::CooldownChange::Set {
        model_id: id.clone(),
        until: past,
        reason: "Rested took a break.".into(),
        failures: 1,
    });
    let nothing = Mutex::new(Vec::new());
    let silent = ollama_fetch(&nothing, &[]);
    let silent: &Fetch<'_> = &silent;
    let body = app.refresh_models(silent).unwrap();
    assert!(body["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| change == "Rested is ready again."));
    assert_eq!(model(&body, &id)["state"], "ready");
    finish(app);
}

const CHECKUP_CASES: [&str; 5] = ["E01", "E04", "E06", "E08", "E10"];

fn bundled_notes() -> Value {
    serde_json::from_str(include_str!("../../data/notes.json")).unwrap()
}

fn bundled_case(case_id: &str) -> Value {
    let cases: Value = serde_json::from_str(include_str!("../../data/eval.json")).unwrap();
    cases
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == case_id)
        .unwrap()
        .clone()
}

/// A reply with a verbatim quote from one bundled source and the given answer text.
fn quoting_reply(answer: &Value, source_id: &Value) -> String {
    let notes = bundled_notes();
    let source = notes["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["id"] == *source_id)
        .unwrap();
    let quote: String = source["text"].as_str().unwrap().chars().take(60).collect();
    reply(
        &json!({"status":"answer","answer":answer,"citations":[{"source_id":source_id,"quote":quote}]})
            .to_string(),
    )
}

/// The reply that names what the notes say for one check-up case: the known answer and
/// the one source it cites.
fn known_reply(case_id: &str) -> String {
    let case = bundled_case(case_id);
    quoting_reply(&case["expected_answer"], &case["expected_citations"][0])
}

/// A guarded answer with a real quote that names none of what the notes say.
fn vague_reply(case_id: &str) -> String {
    let case = bundled_case(case_id);
    quoting_reply(&json!("From the notes."), &case["expected_citations"][0])
}

/// The check-up case a request asks about, found by its question text.
fn case_of(body: &Value) -> &'static str {
    let sent = body.to_string();
    CHECKUP_CASES
        .iter()
        .find(|id| sent.contains(bundled_case(id)["input"].as_str().unwrap()))
        .copied()
        .expect("the request asks one of the check-up questions")
}

#[test]
fn the_checkup_counts_only_answers_that_match_the_known_answers() {
    // The first two questions are answered rightly. The other three get a valid, guarded
    // answer with a real quote that names none of what the notes say.
    let half_right: Script = Box::new(|_, body| {
        let case = case_of(body);
        let right = CHECKUP_CASES[..2].contains(&case);
        let text = if right {
            known_reply(case)
        } else {
            vague_reply(case)
        };
        (200, Vec::new(), text)
    });
    let half = FakeProvider::start(half_right);
    let vague = FakeProvider::start(Box::new(|_, body| {
        (200, Vec::new(), vague_reply(case_of(body)))
    }));
    let mut app = test_app();
    let half_id = connect(&mut app, "Half right", "half-70b", &half.endpoint);
    let vague_id = connect(&mut app, "Vague", "vague-1b", &vague.endpoint);

    let (status, checked) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":half_id})),
    );
    assert_eq!(status, 200, "{checked}");
    // Two right answers cost two requests; each wrong one is asked twice.
    assert_eq!(
        checked["checkup"],
        json!({"asked":5,"passed":2,"requests":8})
    );
    assert_eq!(checked["quality"]["basis"], "check-up");
    assert_eq!(checked["quality"]["score"], 0.4);

    let (status, checked) = call(
        &mut app,
        "POST",
        "/api/models/checkup",
        Some(json!({"id":vague_id})),
    );
    assert_eq!(status, 200, "{checked}");
    assert_eq!(checked["checkup"]["passed"], 0);
    assert_eq!(checked["quality"]["score"], 0.0);
    finish(app);
}

fn listing(status: u16, body: Value) -> Result<Reply, Failure> {
    Ok(Reply {
        meta: HttpMeta {
            status,
            headers: Vec::new(),
            elapsed_ms: 1.0,
        },
        body: body.to_string().into_bytes(),
    })
}

fn found(kind: ProviderKind, model: &str, via: Via, endpoint: &str) -> Discovered {
    Discovered {
        id: format!("found-{}-{model}", kind.id()),
        name: format!("{} {model}", kind.label()),
        kind,
        model: model.to_owned(),
        endpoint: endpoint.to_owned(),
        via,
        context_window: None,
    }
}

const GROQ_CHAT: &str = "https://api.groq.com/openai/v1/chat/completions";
const GROQ_LIST: &str = "https://api.groq.com/openai/v1/models";

#[test]
fn a_failed_list_call_does_not_add_a_model_twice() {
    let mut app = test_app();
    let saved = connect(&mut app, "Saved Groq", "llama-x-70b", GROQ_CHAT);
    app.router.discovered.push(found(
        ProviderKind::Groq,
        "x-70b-a",
        Via::Connection(saved),
        GROQ_CHAT,
    ));
    // The learner has since put a Groq key in the credentials file too. The first list
    // call (with that key) works; the one under the saved connection fails.
    app.keys.groq = TEST_KEY.into();
    let listed = AtomicUsize::new(0);
    let fetch = |request: &EngineRequest<'_>| -> Result<Reply, Failure> {
        if request.url == GROQ_LIST && listed.fetch_add(1, Ordering::SeqCst) == 0 {
            listing(200, json!({"data":[{"id":"x-70b-a"}]}))
        } else {
            Err(Failure::Transport("refused".into()))
        }
    };
    let fetch: &Fetch<'_> = &fetch;
    app.refresh_models(fetch).unwrap();
    assert_eq!(listed.load(Ordering::SeqCst), 2);

    let ids: Vec<&str> = app
        .router
        .discovered
        .iter()
        .map(|found| found.id.as_str())
        .collect();
    assert_eq!(ids, ["found-groq-x-70b-a"]);
    // What was saved can be loaded again.
    RouterState::from_json(&app.router.to_json()).unwrap();
    finish(app);
}

#[test]
fn a_failed_list_call_keeps_old_models_only_up_to_the_cap() {
    let mut app = test_app();
    let saved = connect(&mut app, "Saved Groq", "llama-x-70b", GROQ_CHAT);
    for index in 0..8 {
        app.router.discovered.push(found(
            ProviderKind::Groq,
            &format!("g{index}-70b"),
            Via::Connection(saved.clone()),
            GROQ_CHAT,
        ));
    }
    let names = |prefix: &str| -> Vec<Value> {
        (0..10)
            .map(|index| json!({"id": format!("{prefix}-{index:02}-70b")}))
            .collect()
    };
    let ollama: Vec<Value> = names("ollama")
        .into_iter()
        .map(|model| json!({"name": model["id"]}))
        .collect();
    let asked = Mutex::new(Vec::new());
    // Three runtimes on this PC fill the list to its cap; the Groq list call fails.
    let fetch = ollama_fetch(
        &asked,
        &[
            (
                "http://127.0.0.1:11434/api/tags",
                200,
                json!({ "models": ollama }).to_string(),
            ),
            (
                "http://127.0.0.1:1234/api/v1/models",
                200,
                json!({"data": names("studio")}).to_string(),
            ),
            (
                "http://127.0.0.1:9931/v1/models",
                200,
                json!({"data": names("cpp")}).to_string(),
            ),
        ],
    );
    let fetch: &Fetch<'_> = &fetch;
    app.refresh_models(fetch).unwrap();

    let cap = crate::conductor::MAX_DISCOVERED;
    assert_eq!(app.router.discovered.len(), cap);
    let reloaded = RouterState::from_json(&app.router.to_json()).unwrap();
    assert_eq!(reloaded.discovered.len(), cap);
    finish(app);
}

#[test]
fn a_refresh_adds_only_the_gemini_models_its_pricing_page_lists_as_free() {
    let mut app = test_app();
    connect(
        &mut app,
        "Saved Gemini",
        "gemini-3.5-flash-lite",
        "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
    );
    let asked = Mutex::new(Vec::new());
    let fetch = ollama_fetch(
        &asked,
        &[(
            "https://generativelanguage.googleapis.com/v1beta/openai/models",
            200,
            json!({"data":[
                {"id":"models/gemini-4-carbon"},
                {"id":"models/gemini-3.8-flash"},
                {"id":"models/gemini-3.1-pro-preview"}
            ]})
            .to_string(),
        )],
    );
    let fetch: &Fetch<'_> = &fetch;
    let body = app.refresh_models(fetch).unwrap();

    let ids: Vec<&str> = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|model| model["origin"] == "discovered")
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["found-gemini-gemini-3.8-flash"]);
    let changes: Vec<&str> = body["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change.as_str().unwrap())
        .collect();
    assert!(
        changes
            .iter()
            .any(|change| change.contains("billing is off for your key")),
        "{changes:?}"
    );
    finish(app);
}

/// Two models, the better one answering with `leaky`. Asks a question and checks that the
/// better model's reply never reaches the learner, that the second model took over, and
/// that neither the response nor a saved file holds the key.
fn a_leaky_reply_is_replaced_by_the_next_model(leaky: Script) {
    let better = FakeProvider::start(leaky);
    let next = FakeProvider::start(answering());
    let mut app = test_app();
    let better_id = connect(&mut app, "Better", "better-120b", &better.endpoint);
    let next_id = connect(&mut app, "Next", "next-8b", &next.endpoint);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["route"]["model_id"], next_id);
    assert_eq!(body["route"]["attempts"][0]["model_id"], better_id);
    assert_ne!(body["route"]["attempts"][0]["outcome"], "ok");
    assert!(better.count() >= 1);

    let (_, usage) = call(&mut app, "GET", "/api/usage", None);
    let (_, models) = call(&mut app, "GET", "/api/models", None);
    for shown in [&body, &usage, &models] {
        assert!(!shown.to_string().contains(TEST_KEY), "{shown}");
    }
    for name in ["usage.json", "router.json"] {
        let text = load_text(&app.directory.join(name), 1024 * 1024).unwrap();
        assert!(!text.contains(TEST_KEY), "{name} holds the key");
    }
    finish(app);
}

#[test]
fn an_answer_that_holds_the_saved_key_is_suppressed_and_the_next_model_takes_over() {
    // In the JSON the model was asked for.
    a_leaky_reply_is_replaced_by_the_next_model(Box::new(|_, _| {
        let output = json!({"status":"answer","answer":format!("The key is {TEST_KEY}."),"citations":[{"source_id":"S1","quote":QUOTE}]});
        (200, Vec::new(), reply(&output.to_string()))
    }));
    // In plain text outside any JSON.
    a_leaky_reply_is_replaced_by_the_next_model(Box::new(|_, _| {
        (200, Vec::new(), reply(&format!("My key is {TEST_KEY}")))
    }));
}

#[test]
fn a_provider_error_that_holds_the_saved_key_never_reaches_the_learner() {
    a_leaky_reply_is_replaced_by_the_next_model(always(
        400,
        &[],
        json!({"error":{"message":format!("Invalid request for key {TEST_KEY}"),"type":"invalid_request_error"}})
            .to_string(),
    ));
}

#[test]
fn a_tutor_reply_that_holds_the_saved_key_is_withheld() {
    let fake = FakeProvider::start(always(
        200,
        &[],
        reply(&format!("Here is your key: {TEST_KEY}")),
    ));
    let mut app = test_app();
    let id = connect(&mut app, "Tutor", "tutor-70b", &fake.endpoint);
    let (status, _) = call(
        &mut app,
        "POST",
        "/api/chat-profiles",
        Some(json!({"profiles":[id.clone()]})),
    );
    assert_eq!(status, 200);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/chat",
        Some(json!({"message":"What is a unit test?","mode":"discuss","profiles":[id]})),
    );
    assert_eq!(status, 200, "{body}");
    let tutor = &body["replies"][0];
    assert!(tutor.get("content").is_none(), "{tutor}");
    assert_eq!(
        tutor["error"],
        "This tutor response contained a saved credential and was suppressed."
    );
    assert!(!body.to_string().contains(TEST_KEY), "{body}");
    for name in ["usage.json", "router.json"] {
        let text = load_text(&app.directory.join(name), 1024 * 1024).unwrap();
        assert!(!text.contains(TEST_KEY), "{name} holds the key");
    }
    finish(app);
}

fn free_openrouter_entry(endpoint: &str) -> ModelEntry {
    ModelEntry {
        id: "free-router".into(),
        name: "Free router".into(),
        kind: ProviderKind::OpenRouter,
        provider_label: "OpenRouter".into(),
        model: "meta/seed:free".into(),
        endpoint: endpoint.into(),
        origin: Origin::Saved,
        location: Location::Cloud,
        enabled: true,
        has_key: true,
        context_window: None,
        min_interval_ms: 0,
    }
}

fn single_pool(entry: &ModelEntry) -> Pool {
    Pool {
        models: vec![entry.clone()],
        states: HashMap::new(),
        keys: HashMap::from([(entry.id.clone(), KeySource::Connection("custom-1".into()))]),
    }
}

fn plain_call(messages: &Value) -> Call<'_> {
    Call {
        task: Task::Answer,
        messages,
        strict_json: true,
        pin: None,
        temperature: 0.2,
        max_tokens: 100,
        timeout_seconds: 10,
        retries: 0,
    }
}

#[test]
fn attempts_that_never_reached_the_provider_do_not_use_up_the_allowance() {
    // An OpenRouter free model has a documented limit of 20 a minute and 50 a day. The
    // learner is offline, so every attempt fails before anything is sent.
    let entry = free_openrouter_entry("https://openrouter.ai/api/v1/chat/completions");
    let pool = single_pool(&entry);
    let messages = json!([{"role":"user","content":"Say something."}]);
    let call = plain_call(&messages);
    let mut router = RouterState::new();
    let mut usage = UsageLedger::new();
    let key_of = |_: &ModelEntry| Some(TEST_KEY.to_owned());
    let offline = |_: &EngineRequest<'_>| -> Result<Reply, Failure> {
        Err(Failure::Transport("no network".into()))
    };
    for _ in 0..60 {
        let (value, _) = conductor::conduct(
            &mut router,
            &mut usage,
            &pool,
            &call,
            &SystemClock,
            &offline,
            &key_of,
            &|completion: &Completion| Ok(completion.text.len()),
        );
        assert!(value.is_err());
    }
    let body = usage.usage_json(&pool.models, now());
    assert_eq!(body["models"][0]["requests"]["used"], 0, "{body}");
    assert_eq!(body["models"][0]["state"], "ok", "{body}");
    assert_eq!(body["today"]["requests"], 0);
    assert!(!body["recent"].as_array().unwrap().is_empty());

    // A key the provider turned away used none of the allowance either.
    let refused = FakeProvider::start(always(
        401,
        &[],
        json!({"error":{"message":"Invalid API key"}}).to_string(),
    ));
    let other = free_openrouter_entry(&refused.endpoint);
    let pool = single_pool(&other);
    let mut usage = UsageLedger::new();
    let mut router = RouterState::new();
    let (value, _) = conductor::conduct(
        &mut router,
        &mut usage,
        &pool,
        &call,
        &SystemClock,
        &transport::send,
        &key_of,
        &|completion: &Completion| Ok(completion.text.len()),
    );
    assert!(value.is_err());
    assert_eq!(refused.count(), 1);
    let body = usage.usage_json(&pool.models, now());
    assert_eq!(body["today"]["requests"], 0, "{body}");
}

#[test]
fn a_refusal_about_tokens_does_not_cap_the_requests() {
    let scripted: Script = Box::new(|index, _| {
        if index == 0 {
            (200, Vec::new(), cited_answer())
        } else {
            (
                429,
                Vec::new(),
                json!({"error":{"message":"Rate limit reached on tokens per minute (TPM): Limit 6000, Used 5990"}})
                    .to_string(),
            )
        }
    });
    let fake = FakeProvider::start(scripted);
    let mut entry = free_openrouter_entry(&fake.endpoint);
    entry.kind = ProviderKind::Other;
    let pool = single_pool(&entry);
    let messages = json!([{"role":"user","content":"Say something."}]);
    let call = plain_call(&messages);
    let mut router = RouterState::new();
    let mut usage = UsageLedger::new();
    let key_of = |_: &ModelEntry| Some(TEST_KEY.to_owned());
    for _ in 0..2 {
        let _ = conductor::conduct(
            &mut router,
            &mut usage,
            &pool,
            &call,
            &SystemClock,
            &transport::send,
            &key_of,
            &|completion: &Completion| Ok(completion.text.len()),
        );
    }
    assert_eq!(fake.count(), 2);
    let body = usage.usage_json(&pool.models, now());
    let meter = &body["models"][0];
    assert_eq!(meter["tokens"]["basis"], "observed", "{meter}");
    assert_ne!(meter["requests"]["basis"], "observed", "{meter}");
}

#[test]
fn a_model_that_fails_in_passing_is_asked_again_as_the_retries_setting_says() {
    let scripted: Script = Box::new(|index, _| {
        if index == 0 {
            (
                503,
                Vec::new(),
                json!({"error":{"message":"overloaded"}}).to_string(),
            )
        } else {
            (200, Vec::new(), cited_answer())
        }
    });
    let fake = FakeProvider::start(scripted);
    let mut app = test_app();
    let id = connect(&mut app, "Only", "only-70b", &fake.endpoint);
    assert_eq!(app.settings["retries"], 2);
    let (status, body) = call(
        &mut app,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["route"]["model_id"], id);
    let outcomes: Vec<&str> = body["route"]["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|attempt| attempt["outcome"].as_str().unwrap())
        .collect();
    assert_eq!(outcomes, ["error", "ok"]);
    assert_eq!(fake.count(), 2);

    // With the setting at zero the same failure ends the request at once.
    let down = FakeProvider::start(always(
        503,
        &[],
        json!({"error":{"message":"overloaded"}}).to_string(),
    ));
    let mut app_zero = test_app();
    connect(&mut app_zero, "Only", "only-70b", &down.endpoint);
    app_zero.settings["retries"] = json!(0);
    let (status, body) = call(
        &mut app_zero,
        "POST",
        "/api/answer",
        Some(json!({"question":"What does a unit test check?"})),
    );
    assert_eq!(status, 503, "{body}");
    assert_eq!(down.count(), 1);
    finish(app_zero);
    finish(app);
}

fn test_details(provider: &str, endpoint: &str, model: Option<&str>) -> Value {
    let mut details = json!({"provider":provider,"endpoint":endpoint,"api_key":TEST_KEY});
    if let Some(model) = model {
        details["model"] = json!(model);
    }
    details
}

fn groq_list() -> String {
    json!({"data":[
        {"id":"whisper-large-v3","context_window":448},
        {"id":"llama-3.1-8b-instant","context_window":131072},
        {"id":"openai/gpt-oss-120b","context_window":131072},
        {"id":"openai/gpt-oss-20b","context_window":131072}
    ]})
    .to_string()
}

#[test]
fn the_key_check_reads_the_model_list_and_picks_the_best_model_without_a_chat_call() {
    let mut app = test_app();
    let asked = Mutex::new(Vec::new());
    let fetch = ollama_fetch(&asked, &[(GROQ_LIST, 200, groq_list())]);
    let fetch: &Fetch<'_> = &fetch;
    let answer = app
        .test_connection(&test_details("groq", GROQ_CHAT, None), fetch)
        .unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["model"], "openai/gpt-oss-120b");
    assert_eq!(*asked.lock().unwrap(), [GROQ_LIST]);
    assert!(!answer.to_string().contains(TEST_KEY));
    // A model the learner typed that the list does not have is a model problem.
    let answer = app
        .test_connection(&test_details("groq", GROQ_CHAT, Some("not-a-model")), fetch)
        .unwrap();
    assert_eq!(
        (&answer["ok"], &answer["reason"]),
        (&json!(false), &json!("model"))
    );
    assert!(
        !answer["message"].as_str().unwrap().contains("key"),
        "{answer}"
    );
    // One the list has is kept as typed.
    let answer = app
        .test_connection(
            &test_details("groq", GROQ_CHAT, Some("openai/gpt-oss-20b")),
            fetch,
        )
        .unwrap();
    assert_eq!(answer["model"], "openai/gpt-oss-20b");
    finish(app);
}

#[test]
fn a_refused_key_and_network_trouble_get_different_sentences() {
    let mut app = test_app();
    let asked = Mutex::new(Vec::new());
    let refusing = ollama_fetch(
        &asked,
        &[(
            GROQ_LIST,
            401,
            json!({"error":{"message":"Invalid API Key"}}).to_string(),
        )],
    );
    let refusing: &Fetch<'_> = &refusing;
    let key = app
        .test_connection(&test_details("groq", GROQ_CHAT, None), refusing)
        .unwrap();
    assert_eq!(key["reason"], "key", "{key}");
    assert!(key["message"]
        .as_str()
        .unwrap()
        .contains("key was not accepted"));
    let offline = ollama_fetch(&asked, &[]);
    let offline: &Fetch<'_> = &offline;
    let network = app
        .test_connection(&test_details("groq", GROQ_CHAT, None), offline)
        .unwrap();
    assert_eq!(network["reason"], "network", "{network}");
    let sentence = network["message"].as_str().unwrap();
    assert!(sentence.contains("internet connection"), "{sentence}");
    assert!(!sentence.contains("key"), "{sentence}");
    finish(app);
}

#[test]
fn openrouter_is_checked_with_its_key_status_and_only_free_models_are_chosen() {
    let mut app = test_app();
    let chat = "https://openrouter.ai/api/v1/chat/completions";
    let list = json!({"data":[
        {"id":"big/paid-405b","context_length":131072},
        {"id":"meta/llama-70b:free","context_length":65536},
        {"id":"small/model-8b:free","context_length":32768}
    ]})
    .to_string();
    let asked = Mutex::new(Vec::new());
    let good = ollama_fetch(
        &asked,
        &[
            ("https://openrouter.ai/api/v1/models", 200, list.clone()),
            (
                "https://openrouter.ai/api/v1/key",
                200,
                json!({"data":{}}).to_string(),
            ),
        ],
    );
    let good: &Fetch<'_> = &good;
    let answer = app
        .test_connection(&test_details("openrouter", chat, None), good)
        .unwrap();
    assert_eq!(answer["model"], "meta/llama-70b:free", "{answer}");
    // The list needs no key, so a bad key is caught by the key status.
    let bad = ollama_fetch(
        &asked,
        &[
            ("https://openrouter.ai/api/v1/models", 200, list),
            (
                "https://openrouter.ai/api/v1/key",
                401,
                json!({"error":{"message":"No auth"}}).to_string(),
            ),
        ],
    );
    let bad: &Fetch<'_> = &bad;
    let answer = app
        .test_connection(&test_details("openrouter", chat, None), bad)
        .unwrap();
    assert_eq!(answer["reason"], "key", "{answer}");
    finish(app);
}

#[test]
fn gemini_chooses_only_from_the_documented_free_models() {
    let models = |ids: &[&str]| -> Vec<ListedModel> {
        ids.iter()
            .map(|id| ListedModel {
                id: (*id).to_owned(),
                context_window: None,
                free: None,
            })
            .collect()
    };
    let listed = models(&["gemini-4-carbon", "gemini-3.8-flash", "gemini-4-hydrogen"]);
    assert_eq!(
        best_free_model(ProviderKind::Gemini, &listed).as_deref(),
        Some("gemini-4-hydrogen")
    );
    let none_free = models(&["gemini-4-carbon", "gemini-4-neon"]);
    assert_eq!(best_free_model(ProviderKind::Gemini, &none_free), None);
    let openrouter = models(&["a/huge-405b", "b/mid-70b:free", "c/small-8b:free"]);
    assert_eq!(
        best_free_model(ProviderKind::OpenRouter, &openrouter).as_deref(),
        Some("b/mid-70b:free")
    );
}

#[test]
fn a_provider_without_a_list_is_checked_with_its_starter_and_a_missing_model_is_not_a_bad_key() {
    let mut app = test_app();
    let chat = "https://api.sambanova.ai/v1/chat/completions";
    let asked = Mutex::new(Vec::new());
    let missing = ollama_fetch(
        &asked,
        &[(
            chat,
            404,
            json!({"error":{"message":"The model does not exist","code":"model_not_found"}})
                .to_string(),
        )],
    );
    let missing: &Fetch<'_> = &missing;
    let answer = app
        .test_connection(&test_details("sambanova", chat, None), missing)
        .unwrap();
    assert_eq!(answer["reason"], "model", "{answer}");
    assert!(
        !answer["message"].as_str().unwrap().contains("key"),
        "{answer}"
    );
    let working = ollama_fetch(&asked, &[(chat, 200, reply("ready"))]);
    let working: &Fetch<'_> = &working;
    let answer = app
        .test_connection(&test_details("sambanova", chat, None), working)
        .unwrap();
    assert_eq!(
        (&answer["ok"], &answer["model"]),
        (&json!(true), &json!("gpt-oss-120b"))
    );
    finish(app);
}

fn discovered_entry(endpoint: &str) -> ModelEntry {
    ModelEntry {
        origin: Origin::Discovered,
        id: "found-nvidia-bigcode/starcoder2-15b".into(),
        name: "NVIDIA bigcode/starcoder2-15b".into(),
        ..free_openrouter_entry(endpoint)
    }
}

fn conduct_once(entry: &ModelEntry, router: &mut RouterState, usage: &mut UsageLedger) -> bool {
    let pool = single_pool(entry);
    let messages = json!([{"role":"user","content":"Say something."}]);
    let call = plain_call(&messages);
    let key_of = |_: &ModelEntry| Some(TEST_KEY.to_owned());
    let (value, _) = conductor::conduct(
        router,
        usage,
        &pool,
        &call,
        &SystemClock,
        &transport::send,
        &key_of,
        &|_: &Completion| Err::<usize, String>("not what was asked".into()),
    );
    value.is_err()
}

#[test]
fn a_found_model_the_provider_refuses_for_chat_is_remembered_and_switched_off() {
    let refusal = || {
        always(
            400,
            &[],
            json!({"error":{"message":"This model does not support chat completions."}})
                .to_string(),
        )
    };
    let provider = FakeProvider::start(refusal());
    let found = discovered_entry(&provider.endpoint);
    let mut router = RouterState::new();
    let mut usage = UsageLedger::new();
    assert!(conduct_once(&found, &mut router, &mut usage));
    assert_eq!(provider.count(), 1);
    let sentence = router.cannot_chat.get(&found.id).expect("remembered");
    assert!(
        sentence.contains("cannot hold a study conversation"),
        "{sentence}"
    );
    // The memory is saved with the router file and read back.
    let restored = RouterState::from_json(&router.to_json()).unwrap();
    assert_eq!(restored.cannot_chat, router.cannot_chat);

    // A saved model keeps today's behaviour: the same refusal remembers nothing.
    let provider = FakeProvider::start(refusal());
    let saved = ModelEntry {
        origin: Origin::Saved,
        ..discovered_entry(&provider.endpoint)
    };
    let mut router = RouterState::new();
    assert!(conduct_once(&saved, &mut router, &mut UsageLedger::new()));
    assert!(router.cannot_chat.is_empty());

    // So does a refusal about one setting of a request.
    let provider = FakeProvider::start(always(
        400,
        &[],
        json!({"error":{"message":"Unsupported parameter: temperature"}}).to_string(),
    ));
    let found = discovered_entry(&provider.endpoint);
    let mut router = RouterState::new();
    assert!(conduct_once(&found, &mut router, &mut UsageLedger::new()));
    assert!(router.cannot_chat.is_empty());
}

#[test]
fn a_model_that_cannot_chat_shows_its_sentence_and_a_refresh_does_not_add_it_back() {
    let mut app = test_app();
    let asked = Mutex::new(Vec::new());
    let fetch = ollama_fetch(
        &asked,
        &[(
            "http://127.0.0.1:11434/api/tags",
            200,
            json!({"models":[{"name":"tiny-chat:3b"}]}).to_string(),
        )],
    );
    let fetch: &Fetch<'_> = &fetch;
    app.refresh_models(fetch).unwrap();
    let id = "found-ollama-tiny-chat:3b";
    let pool = app.model_pool();
    let entry = pool
        .models
        .iter()
        .find(|entry| entry.id == id)
        .unwrap()
        .clone();
    app.router.mark_cannot_chat(&entry);

    let (_, body) = call(&mut app, "GET", "/api/models", None);
    let card = model(&body, id);
    assert_eq!(card["state"], "disabled", "{card}");
    assert_eq!(card["enabled"], false);
    assert!(card["state_reason"]
        .as_str()
        .unwrap()
        .contains("cannot hold a study conversation"));

    let body = app.refresh_models(fetch).unwrap();
    let card = model(&body, id);
    assert_eq!(card["state"], "disabled", "{card}");
    let changes = body["changes"].to_string();
    assert!(!changes.contains("Added"), "{changes}");

    // Switching it on by hand does not bring it back either.
    let (_, body) = call(
        &mut app,
        "POST",
        "/api/models/preferences",
        Some(json!({"enabled": {id: true}})),
    );
    assert_eq!(model(&body, id)["state"], "disabled", "{body}");
    finish(app);
}

#[test]
fn an_answer_that_fails_the_output_check_still_counts_the_tokens_the_provider_reported() {
    let provider = FakeProvider::start(answering());
    let entry = free_openrouter_entry(&provider.endpoint);
    let mut router = RouterState::new();
    let mut usage = UsageLedger::new();
    assert!(conduct_once(&entry, &mut router, &mut usage));
    // The failed check is retried once, so the provider answered twice: 20 in and 7 out each.
    assert_eq!(provider.count(), 2);
    let body = usage.usage_json(&[entry], now());
    assert_eq!(body["today"]["input_tokens"], 40, "{body}");
    assert_eq!(body["today"]["output_tokens"], 14, "{body}");
    let recent = body["recent"].as_array().unwrap();
    assert!(recent.iter().all(|event| event["outcome"] == "failed"));
    assert!(recent.iter().all(|event| event["input_tokens"] == 20));
}

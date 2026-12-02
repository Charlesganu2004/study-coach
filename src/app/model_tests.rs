//! Tests of the Conductor wired into the app, against fake providers on loopback.

use super::*;
use crate::conductor::{Call, KeySource, Pool, RouterState};
use crate::engine::discovery::Fetch;
use crate::engine::providers;
use crate::engine::router;
use crate::engine::transport::{Reply, Request as EngineRequest};
use crate::engine::types::{
    Failure, HttpMeta, Location, ModelEntry, ModelState, Origin, Preference, ProviderKind,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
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
    let notes: Value = serde_json::from_str(include_str!("../../data/notes.json")).unwrap();
    let first = &notes["sources"][0];
    let quote: String = first["text"].as_str().unwrap().chars().take(40).collect();
    let id = first["id"].as_str().unwrap().to_owned();
    let output = json!({"status":"answer","answer":"From the notes.","citations":[{"source_id":id,"quote":quote}]});
    let fake = FakeProvider::start(always(200, &[], reply(&output.to_string())));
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

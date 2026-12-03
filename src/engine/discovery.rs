//! Finding models that need no setup: local runtimes on this PC and model lists under
//! keys the user already saved. Nothing here creates an account or guesses a key. The
//! network is a parameter so tests can fake it, and a local scan only ever asks loopback.

use super::providers::{classify_failure, models_url, parse_model_list, ListedModel};
use super::transport::{Reply, Request};
use super::types::{Failure, ProviderKind};
use crate::core::validate_endpoint;
use serde_json::Value;
use std::thread;

/// How a request is sent: the real one is `transport::send`, tests pass a fake.
pub type Fetch<'a> = dyn Fn(&Request<'_>) -> Result<Reply, Failure> + Sync + 'a;

/// A local probe waits about one second.
const PROBE_TIMEOUT_SECONDS: u64 = 1;
const LIST_TIMEOUT_SECONDS: u64 = 20;

/// Each runtime with its default port and the path in front of `/chat/completions`.
const RUNTIMES: [(ProviderKind, u16, &str); 6] = [
    (ProviderKind::Ollama, 11434, "/v1"),
    (ProviderKind::LmStudio, 1234, "/v1"),
    (ProviderKind::LlamaCpp, 9931, "/v1"),
    (ProviderKind::Jan, 1337, "/v1"),
    (ProviderKind::Gpt4All, 4891, "/v1"),
    (ProviderKind::DockerModelRunner, 12434, "/engines/v1"),
];

/// A model runtime found on this PC.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundRuntime {
    pub kind: ProviderKind,
    /// The chat endpoint, always an `http://127.0.0.1:<port>` URL.
    pub chat_endpoint: String,
    /// The models it lists with their context length where it reports one. Empty when it
    /// is running with no model downloaded, or when it asked for a key.
    pub models: Vec<ListedModel>,
    /// True when the runtime answered but wants a key before it lists anything.
    pub needs_key: bool,
}

/// Looks for the six known runtimes on the loopback address, in parallel, and returns the
/// ones that answered, in the order Ollama, LM Studio, llama.cpp, Jan, GPT4All, Docker
/// Model Runner. A runtime that is not running, or that is something else on that port,
/// is left out. Only `http://127.0.0.1` URLs are requested.
pub fn scan_local(fetch: &Fetch<'_>) -> Vec<FoundRuntime> {
    thread::scope(|scope| {
        let probes: Vec<_> = RUNTIMES
            .iter()
            .map(|&(kind, port, prefix)| scope.spawn(move || probe(fetch, kind, port, prefix)))
            .collect();
        probes
            .into_iter()
            .filter_map(|probe| probe.join().ok().flatten())
            .collect()
    })
}

/// Lists the models behind a saved connection through the provider's models URL. `key`
/// is the saved key, if any. A refused reply becomes the matching `Failure`, so a wrong
/// key reads as `Unauthorized`. `now` is Unix seconds, used to date a reset.
pub fn list_models(
    fetch: &Fetch<'_>,
    chat_endpoint: &str,
    key: Option<&str>,
    now: u64,
) -> Result<Vec<ListedModel>, Failure> {
    let kind = ProviderKind::from_endpoint(chat_endpoint);
    let url = models_url(chat_endpoint).ok_or_else(|| {
        Failure::RequestRejected("This connection does not publish a list of its models.".into())
    })?;
    let request = Request::get(&url)
        .with_key(key)
        .with_timeout(LIST_TIMEOUT_SECONDS);
    let reply = fetch(&request)?;
    if let Some(failure) = classify_failure(kind, &reply.meta, &reply.body, now) {
        return Err(failure);
    }
    reply
        .json()
        .and_then(|body| parse_model_list(kind, &body))
        .ok_or(Failure::ProviderError(reply.meta.status))
}

/// A GET to a loopback URL only: anything else is refused before the network is touched.
fn local_get(fetch: &Fetch<'_>, url: &str) -> Result<Reply, Failure> {
    match validate_endpoint(url) {
        Ok(true) => fetch(&Request::get(url).with_timeout(PROBE_TIMEOUT_SECONDS)),
        _ => Err(Failure::Transport(
            "A local scan only talks to this PC.".into(),
        )),
    }
}

fn probe(fetch: &Fetch<'_>, kind: ProviderKind, port: u16, prefix: &str) -> Option<FoundRuntime> {
    let base = format!("http://127.0.0.1:{port}");
    let mut found = FoundRuntime {
        kind,
        chat_endpoint: format!("{base}{prefix}/chat/completions"),
        models: Vec::new(),
        needs_key: false,
    };
    // LM Studio 0.4 lists context lengths at /api/v1/models; older builds use
    // /api/v0/models, and every build answers the OpenAI route.
    let paths: Vec<String> = match kind {
        ProviderKind::Ollama => vec!["/api/tags".into()],
        ProviderKind::LmStudio => vec![
            "/api/v1/models".into(),
            "/api/v0/models".into(),
            "/v1/models".into(),
        ],
        _ => vec![format!("{prefix}/models")],
    };
    for path in paths {
        // Nothing listening: no other path will do better.
        let Ok(reply) = local_get(fetch, &format!("{base}{path}")) else {
            return None;
        };
        match reply.meta.status {
            401 | 403 => {
                found.needs_key = true;
                return Some(found);
            }
            200..=299 => {
                let Some(models) = reply.json().and_then(|body| parse_model_list(kind, &body))
                else {
                    continue;
                };
                found.models = models;
                if kind == ProviderKind::LlamaCpp {
                    apply_running_window(fetch, &base, &mut found.models);
                }
                return Some(found);
            }
            _ => {}
        }
    }
    None
}

/// Servers that turn speech into text over an OpenAI-style route, with the port each one uses
/// by default: Speaches serves `/v1/audio/transcriptions` on port 8000 (speaches.ai usage
/// page, checked 2026-12-02), and LocalAI on port 8080 (its README, checked 2026-12-02).
/// whisper.cpp also defaults to port 8080 but has its own `/inference` route, so it never
/// passes the route check below.
const SPEECH_SERVERS: [(&str, u16); 2] = [("Speaches", 8000), ("LocalAI", 8080)];
/// The model a server is asked for when its list names none that listens.
const DEFAULT_SPEECH_MODEL: &str = "whisper-1";
/// Words in a model id that mark one that turns speech into text.
const SPEECH_MODEL_WORDS: [&str; 4] = ["whisper", "parakeet", "moonshine", "transcri"];

/// A speech to text server found on this PC.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundSpeech {
    pub name: &'static str,
    /// Always an `http://127.0.0.1:<port>` address, without a trailing slash.
    pub base: String,
    /// The model to ask for.
    pub model: String,
}

impl FoundSpeech {
    /// The address recordings are sent to.
    pub fn transcription_url(&self) -> String {
        format!("{}/v1/audio/transcriptions", self.base)
    }
}

/// Looks for a speech to text server on the loopback address, in parallel, with GET requests
/// only. A server counts when its transcription route answers a GET with "wrong method" or
/// "missing form", which says the route exists without sending it any audio. The first one in
/// the table wins. Only `http://127.0.0.1` URLs are requested.
pub fn scan_speech(fetch: &Fetch<'_>) -> Option<FoundSpeech> {
    thread::scope(|scope| {
        let probes: Vec<_> = SPEECH_SERVERS
            .iter()
            .map(|&(name, port)| scope.spawn(move || probe_speech(fetch, name, port)))
            .collect();
        probes
            .into_iter()
            .filter_map(|probe| probe.join().ok().flatten())
            .next()
    })
}

fn probe_speech(fetch: &Fetch<'_>, name: &'static str, port: u16) -> Option<FoundSpeech> {
    let base = format!("http://127.0.0.1:{port}");
    let route = local_get(fetch, &format!("{base}/v1/audio/transcriptions")).ok()?;
    if !matches!(route.meta.status, 400 | 405 | 415 | 422) {
        return None;
    }
    let ids: Vec<String> = local_get(fetch, &format!("{base}/v1/models"))
        .ok()
        .filter(|reply| (200..300).contains(&reply.meta.status))
        .and_then(|reply| reply.json())
        .and_then(|body| body.get("data").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.get("id")?.as_str())
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        .take(500)
        .map(str::to_owned)
        .collect();
    let model = ids
        .iter()
        .find(|id| {
            let lower = id.to_ascii_lowercase();
            SPEECH_MODEL_WORDS.iter().any(|word| lower.contains(word))
        })
        .cloned()
        .unwrap_or_else(|| DEFAULT_SPEECH_MODEL.to_owned());
    Some(FoundSpeech { name, base, model })
}

/// llama.cpp reports the window it actually runs with at `/props`; the model list only
/// has the training maximum.
fn apply_running_window(fetch: &Fetch<'_>, base: &str, models: &mut [ListedModel]) {
    let window = local_get(fetch, &format!("{base}/props"))
        .ok()
        .filter(|reply| (200..300).contains(&reply.meta.status))
        .and_then(|reply| reply.json())
        .and_then(|props: Value| {
            props
                .get("default_generation_settings")?
                .get("n_ctx")?
                .as_u64()
        })
        .filter(|tokens| *tokens > 0);
    if let Some(window) = window {
        for model in models {
            model.context_window = Some(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::transport;
    use crate::engine::types::HttpMeta;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// A fake network: URL to (status, body). Anything not listed is "connection refused".
    struct Fake {
        replies: HashMap<String, (u16, String)>,
        asked: Mutex<Vec<String>>,
        keys: Mutex<Vec<Option<String>>>,
    }

    impl Fake {
        fn new(replies: &[(&str, u16, &str)]) -> Fake {
            Fake {
                replies: replies
                    .iter()
                    .map(|(url, status, body)| ((*url).to_owned(), (*status, (*body).to_owned())))
                    .collect(),
                asked: Mutex::new(Vec::new()),
                keys: Mutex::new(Vec::new()),
            }
        }

        fn fetch(&self, request: &Request<'_>) -> Result<Reply, Failure> {
            self.asked.lock().unwrap().push(request.url.to_owned());
            self.keys
                .lock()
                .unwrap()
                .push(request.key.map(str::to_owned));
            assert!(request.body.is_none(), "discovery only sends GET requests");
            match self.replies.get(request.url) {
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

    fn scan(fake: &Fake) -> Vec<FoundRuntime> {
        scan_local(&|request: &Request<'_>| fake.fetch(request))
    }

    #[test]
    fn a_scan_finds_each_running_runtime_with_its_models_and_context() {
        let fake = Fake::new(&[
            (
                "http://127.0.0.1:11434/api/tags",
                200,
                r#"{"models":[{"name":"llama3.2:3b","model":"llama3.2:3b"}]}"#,
            ),
            (
                "http://127.0.0.1:1234/api/v1/models",
                200,
                r#"{"models":[{"key":"qwen/qwen3-8b","type":"llm","max_context_length":40960,"loaded_instances":[{"config":{"context_length":8192}}]}]}"#,
            ),
            (
                "http://127.0.0.1:9931/v1/models",
                200,
                r#"{"object":"list","data":[{"id":"qwen.gguf","meta":{"n_ctx_train":32768}}]}"#,
            ),
            (
                "http://127.0.0.1:9931/props",
                200,
                r#"{"default_generation_settings":{"n_ctx":4096}}"#,
            ),
            (
                "http://127.0.0.1:1337/v1/models",
                200,
                r#"{"data":[{"id":"jan-v1"}]}"#,
            ),
            (
                "http://127.0.0.1:12434/engines/v1/models",
                200,
                r#"{"data":[{"id":"ai/smollm2"}]}"#,
            ),
        ]);
        let found = scan(&fake);
        let summary: Vec<_> = found
            .iter()
            .map(|runtime| {
                (
                    runtime.kind,
                    runtime.chat_endpoint.as_str(),
                    runtime
                        .models
                        .iter()
                        .map(|m| (m.id.as_str(), m.context_window))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    ProviderKind::Ollama,
                    "http://127.0.0.1:11434/v1/chat/completions",
                    vec![("llama3.2:3b", None)]
                ),
                (
                    ProviderKind::LmStudio,
                    "http://127.0.0.1:1234/v1/chat/completions",
                    vec![("qwen/qwen3-8b", Some(8192))]
                ),
                (
                    ProviderKind::LlamaCpp,
                    "http://127.0.0.1:9931/v1/chat/completions",
                    vec![("qwen.gguf", Some(4096))]
                ),
                (
                    ProviderKind::Jan,
                    "http://127.0.0.1:1337/v1/chat/completions",
                    vec![("jan-v1", None)]
                ),
                (
                    ProviderKind::DockerModelRunner,
                    "http://127.0.0.1:12434/engines/v1/chat/completions",
                    vec![("ai/smollm2", None)]
                ),
            ]
        );
        assert!(found.iter().all(|runtime| !runtime.needs_key));
        for runtime in &found {
            assert_eq!(
                ProviderKind::from_endpoint(&runtime.chat_endpoint),
                runtime.kind
            );
        }
    }

    #[test]
    fn a_scan_only_asks_loopback_with_get_requests_and_no_key() {
        let fake = Fake::new(&[]);
        assert!(scan(&fake).is_empty());
        let asked = fake.asked.lock().unwrap().clone();
        assert!(asked.len() >= 6);
        for url in &asked {
            assert_eq!(validate_endpoint(url), Ok(true), "{url}");
            assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        }
        assert!(fake.keys.lock().unwrap().iter().all(Option::is_none));
        for port in ["11434", "1234", "9931", "1337", "4891", "12434"] {
            assert!(
                asked.iter().any(|url| url.contains(&format!(":{port}/"))),
                "{port}"
            );
        }
    }

    #[test]
    fn a_speech_server_is_found_by_its_transcription_route_and_listed_model() {
        let fake = Fake::new(&[
            (
                "http://127.0.0.1:8000/v1/audio/transcriptions",
                405,
                r#"{"detail":"Method Not Allowed"}"#,
            ),
            (
                "http://127.0.0.1:8000/v1/models",
                200,
                r#"{"data":[{"id":"speaches-ai/Kokoro-82M-v1.0-ONNX"},{"id":"Systran/faster-whisper-small"}]}"#,
            ),
        ]);
        let found = scan_speech(&|request: &Request<'_>| fake.fetch(request)).unwrap();
        assert_eq!(found.name, "Speaches");
        assert_eq!(found.model, "Systran/faster-whisper-small");
        assert_eq!(
            found.transcription_url(),
            "http://127.0.0.1:8000/v1/audio/transcriptions"
        );
        assert!(fake.keys.lock().unwrap().iter().all(Option::is_none));
    }

    #[test]
    fn a_server_without_the_route_or_with_another_one_is_not_a_speech_server() {
        let fake = Fake::new(&[
            (
                "http://127.0.0.1:8080/v1/audio/transcriptions",
                404,
                r#"{"error":"not found"}"#,
            ),
            ("http://127.0.0.1:8000/v1/audio/transcriptions", 401, "{}"),
        ]);
        assert!(scan_speech(&|request: &Request<'_>| fake.fetch(request)).is_none());
        let nothing = Fake::new(&[]);
        assert!(scan_speech(&|request: &Request<'_>| nothing.fetch(request)).is_none());
        let asked = nothing.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 2);
        for url in &asked {
            assert_eq!(validate_endpoint(url), Ok(true), "{url}");
            assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        }
    }

    #[test]
    fn a_speech_server_with_no_model_list_gets_the_default_model_name() {
        let fake = Fake::new(&[("http://127.0.0.1:8080/v1/audio/transcriptions", 422, "{}")]);
        let found = scan_speech(&|request: &Request<'_>| fake.fetch(request)).unwrap();
        assert_eq!((found.name, found.model.as_str()), ("LocalAI", "whisper-1"));
    }

    #[test]
    fn the_loopback_guard_refuses_other_hosts_before_the_network() {
        let fake = Fake::new(&[]);
        for url in [
            "http://192.168.1.5:11434/api/tags",
            "https://api.groq.com/openai/v1/models",
            "http://example.com/v1/models",
        ] {
            assert!(matches!(
                local_get(&|request: &Request<'_>| fake.fetch(request), url),
                Err(Failure::Transport(_))
            ));
        }
        assert!(fake.asked.lock().unwrap().is_empty());
    }

    #[test]
    fn a_runtime_without_models_or_asking_for_a_key_is_still_reported() {
        let fake = Fake::new(&[
            ("http://127.0.0.1:11434/api/tags", 200, r#"{"models":[]}"#),
            (
                "http://127.0.0.1:9931/v1/models",
                401,
                r#"{"error":{"message":"Invalid API Key"}}"#,
            ),
            ("http://127.0.0.1:1234/api/v1/models", 401, "{}"),
        ]);
        let found = scan(&fake);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].kind, ProviderKind::Ollama);
        assert!(found[0].models.is_empty() && !found[0].needs_key);
        assert_eq!(found[1].kind, ProviderKind::LmStudio);
        assert!(found[1].needs_key);
        assert_eq!(found[2].kind, ProviderKind::LlamaCpp);
        assert!(found[2].needs_key && found[2].models.is_empty());
    }

    #[test]
    fn something_else_on_a_known_port_is_not_a_runtime() {
        let fake = Fake::new(&[
            ("http://127.0.0.1:11434/api/tags", 200, "<html>hello</html>"),
            ("http://127.0.0.1:1337/v1/models", 404, "not found"),
            ("http://127.0.0.1:4891/v1/models", 200, r#"{"status":"ok"}"#),
            (
                "http://127.0.0.1:9931/v1/models",
                503,
                r#"{"error":{"message":"Loading model"}}"#,
            ),
        ]);
        assert!(scan(&fake).is_empty());
    }

    #[test]
    fn lm_studio_falls_back_to_the_older_and_the_openai_routes() {
        let older = Fake::new(&[
            ("http://127.0.0.1:1234/api/v1/models", 404, "{}"),
            (
                "http://127.0.0.1:1234/api/v0/models",
                200,
                r#"{"object":"list","data":[{"id":"gemma","type":"llm","max_context_length":8192,"state":"not-loaded"}]}"#,
            ),
        ]);
        let found = scan(&older);
        assert_eq!(found[0].models[0].context_window, Some(8192));
        let openai_only = Fake::new(&[
            ("http://127.0.0.1:1234/api/v1/models", 404, "{}"),
            ("http://127.0.0.1:1234/api/v0/models", 404, "{}"),
            (
                "http://127.0.0.1:1234/v1/models",
                200,
                r#"{"data":[{"id":"gemma"}]}"#,
            ),
        ]);
        let found = scan(&openai_only);
        assert_eq!(found[0].models[0].id, "gemma");
        assert_eq!(found[0].models[0].context_window, None);
    }

    #[test]
    fn llama_cpp_keeps_its_training_context_when_props_is_missing() {
        let fake = Fake::new(&[(
            "http://127.0.0.1:9931/v1/models",
            200,
            r#"{"data":[{"id":"qwen.gguf","meta":{"n_ctx_train":32768}}]}"#,
        )]);
        assert_eq!(scan(&fake)[0].models[0].context_window, Some(32_768));
    }

    #[test]
    fn saved_connections_list_their_models_with_the_saved_key() {
        let fake = Fake::new(&[(
            "https://api.groq.com/openai/v1/models",
            200,
            r#"{"data":[{"id":"openai/gpt-oss-120b","context_window":131072},{"id":"whisper-large-v3"}]}"#,
        )]);
        let models = list_models(
            &|request: &Request<'_>| fake.fetch(request),
            "https://api.groq.com/openai/v1/chat/completions",
            Some("test-key-123"),
            10,
        )
        .unwrap();
        assert_eq!(
            models,
            vec![ListedModel {
                id: "openai/gpt-oss-120b".into(),
                context_window: Some(131_072),
                free: None
            }]
        );
        assert_eq!(
            fake.keys.lock().unwrap().clone(),
            vec![Some("test-key-123".to_owned())]
        );
    }

    #[test]
    fn listing_models_reports_why_it_failed() {
        let run = |chat: &str, status: u16, body: &str| {
            let url = models_url(chat).unwrap_or_default();
            let fake = Fake::new(&[(url.as_str(), status, body)]);
            list_models(
                &|request: &Request<'_>| fake.fetch(request),
                chat,
                Some("test-key-123"),
                1_000_000,
            )
        };
        let groq = "https://api.groq.com/openai/v1/chat/completions";
        assert_eq!(
            run(groq, 401, r#"{"error":{"message":"Invalid API Key"}}"#),
            Err(Failure::Unauthorized)
        );
        assert_eq!(
            run(groq, 429, ""),
            Err(Failure::RateLimited {
                retry_after_seconds: None
            })
        );
        assert_eq!(run(groq, 200, "<html>"), Err(Failure::ProviderError(200)));
        assert_eq!(
            run(groq, 200, r#"{"status":"ok"}"#),
            Err(Failure::ProviderError(200))
        );
        assert_eq!(run(groq, 500, ""), Err(Failure::ProviderError(500)));
        let cohere = "https://api.cohere.ai/compatibility/v1/chat/completions";
        assert!(matches!(
            run(cohere, 200, "{}"),
            Err(Failure::RequestRejected(_))
        ));
        let offline = Fake::new(&[]);
        assert!(matches!(
            list_models(
                &|request: &Request<'_>| offline.fetch(request),
                groq,
                None,
                1
            ),
            Err(Failure::Transport(_))
        ));
    }

    #[test]
    fn openrouter_lists_flag_the_free_models_and_need_no_key() {
        let fake = Fake::new(&[(
            "https://openrouter.ai/api/v1/models",
            200,
            r#"{"data":[{"id":"google/gemma-4-31b-it:free","context_length":262144},{"id":"vendor/paid-70b","context_length":8000}]}"#,
        )]);
        let models = list_models(
            &|request: &Request<'_>| fake.fetch(request),
            "https://openrouter.ai/api/v1/chat/completions",
            None,
            1,
        )
        .unwrap();
        assert_eq!(models[0].free, Some(true));
        assert_eq!(models[1].free, Some(false));
        assert_eq!(fake.keys.lock().unwrap().clone(), vec![None]);
    }

    /// Serves a fixed reply on a loopback port for as long as the test needs it.
    fn serve_forever(path_replies: Vec<(&'static str, String)>) -> (u16, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        listener.set_nonblocking(true).unwrap();
        thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut buffer = [0u8; 4096];
                let count = stream.read(&mut buffer).unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..count]).into_owned();
                let line = head.lines().next().unwrap_or("");
                let body = path_replies
                    .iter()
                    .find(|(path, _)| line.starts_with(&format!("GET {path} ")))
                    .map(|(_, body)| body.clone());
                let response = match body {
                    Some(body) => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    ),
                    None => {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_owned()
                    }
                };
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (port, stop)
    }

    #[test]
    fn the_real_transport_lists_models_from_a_loopback_server() {
        let (port, stop) = serve_forever(vec![(
            "/v1/models",
            r#"{"object":"list","data":[{"id":"local-model","meta":{"n_ctx_train":2048}}]}"#
                .to_owned(),
        )]);
        let chat = format!("http://127.0.0.1:{port}/v1/chat/completions");
        let models = list_models(&transport::send, &chat, Some(""), 1).unwrap();
        stop.store(true, Ordering::Relaxed);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "local-model");
        assert_eq!(models[0].context_window, Some(2048));
    }
}

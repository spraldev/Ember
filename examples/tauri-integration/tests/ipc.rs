//! drives the commands through tauri's own ipc layer on its mock runtime
//! no window is opened

use lco_engine::Engine;
use lco_engine::api::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::ipc::{CallbackFn, Channel, InvokeBody, InvokeResponseBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

struct Host {
    app: tauri::App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
}
impl Host {
    fn new() -> Self {
        let app =
            lco_tauri_example::install(mock_builder(), Engine::new(EngineConfig::default())).build(mock_context(noop_assets())).unwrap();
        let window = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        Self { app, window }
    }
    fn invoke(&self, cmd: &str, body: Value) -> Result<InvokeResponseBody, Value> {
        let url = if cfg!(any(windows, target_os = "android")) { "http://tauri.localhost" } else { "tauri://localhost" };
        let r = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: url.parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        };
        get_ipc_response(&self.window, r)
    }
    fn call(&self, name: &str, request: Value) -> Result<Value, Value> {
        self.invoke("lco_call", json!({"name": name, "request": request})).map(|b| b.deserialize().unwrap())
    }
    fn start(&self, paused: bool) -> Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/no-ride.toml");
        let sc = self.call("load_dataset", json!({"kind": "file", "path": path})).unwrap();
        self.call("start_run", json!({"scenario": sc["handle"], "seed": 7, "paused": paused})).unwrap()
    }
    fn wait(&self, run: &Value, state: &str) -> Value {
        let t = Instant::now();
        loop {
            let i = self.call("run_info", json!({"run": run})).unwrap();
            if i["state"] == state {
                return i;
            }
            assert!(t.elapsed() < Duration::from_secs(30), "still {}", i["state"]);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_run_from_start_to_result_over_ipc() {
    let h = Host::new();
    let run = h.start(true)["run"].clone();

    // a channel that records instead of evaluating script in a page
    let got = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = got.clone();
    let channel = Channel::new(move |b: InvokeResponseBody| {
        sink.lock().unwrap().push(b.deserialize().unwrap());
        Ok(())
    });
    let id: RunId = serde_json::from_value(run.clone()).unwrap();
    tauri::async_runtime::block_on(lco_tauri_example::commands::lco_subscribe(h.app.state::<Engine>(), id, channel)).unwrap();

    h.call("resume_run", json!({"run": run})).unwrap();
    h.wait(&run, "finished");
    let t = Instant::now();
    while !got.lock().unwrap().iter().any(|e| e["kind"] == "finished") {
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", got.lock().unwrap().last());
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = h.call("run_summary", json!({"run": run})).unwrap();
    assert_eq!(result["persons"]["total"], 24);

    let info = h.call("replay_info", json!({"run": run})).unwrap();
    let InvokeResponseBody::Raw(bytes) = h.invoke("lco_replay_batch", json!({"request": {"run": run, "from": 0, "count": 50}})).unwrap()
    else {
        panic!("replay frames must arrive as bytes")
    };
    let frames = lco_engine::replay::decode_batch(&bytes).unwrap();
    assert_eq!(frames.len() as u64, info["frames"].as_u64().unwrap().min(50));
}

#[test]
fn cancellation_and_errors_over_ipc() {
    let h = Host::new();
    let run = h.start(true)["run"].clone();
    h.call("cancel_run", json!({"run": run})).unwrap();
    h.wait(&run, "cancelled");
    h.call("release_run", json!({"run": run})).unwrap();
    assert_eq!(h.call("run_info", json!({"run": run})).unwrap_err()["code"], "stale_handle");
    assert_eq!(h.call("no_such_operation", json!({})).unwrap_err()["code"], "not_found");
    assert_eq!(h.call("run_info", json!({"rnu": "x"})).unwrap_err()["code"], "invalid_input");
}

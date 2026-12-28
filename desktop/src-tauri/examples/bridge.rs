//! the app's commands over standard input and output with one json object per line and no window
//! the interface tests in desktop/ui-tests run the real pages against it
//!
//! in:  {"id":1,"command":"lco_call","args":{"name":"engine_info","request":null}}
//! out: {"id":1,"ok":...} or {"id":1,"error":{...}}
//! and {"id":1,"event":{...}} while a run is followed

use ember::{engine, place, studio};
use lco_engine::api::{FrameRange, RunId};
use lco_engine::{Engine, EngineError, EngineResult, ErrorCode};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn say(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}").and_then(|()| out.flush());
}
fn read<T: serde::de::DeserializeOwned>(v: &Value) -> EngineResult<T> {
    serde_json::from_value(v.clone()).map_err(|e| EngineError::new(ErrorCode::InvalidInput, e.to_string()))
}
fn answer(engine: &Engine, id: &Value, command: &str, a: &Value) -> EngineResult<Value> {
    let name = a["name"].as_str().unwrap_or_default();
    match command {
        "lco_call" => engine.call(name, a["request"].clone()),
        "studio_call" => studio::call(engine, name, a["request"].clone()),
        "lco_subscribe" => {
            for e in engine.subscribe(&read::<RunId>(&a["run"])?)? {
                say(&json!({ "id": id, "event": e }));
            }
            Ok(Value::Null)
        }
        "lco_replay_batch" => Ok(json!(engine.replay_batch(&read::<FrameRange>(&a["range"])?)?)),
        _ => Err(EngineError::new(ErrorCode::NotFound, format!("no command {command:?}"))),
    }
}

fn main() {
    if let Some(dir) = std::env::args().nth(1) {
        place::keep_in(dir.into());
    }
    let engine = engine();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = serde_json::from_str::<Value>(&line) else { continue };
        let engine = engine.clone();
        std::thread::spawn(move || {
            let r = answer(&engine, &q["id"], q["command"].as_str().unwrap_or_default(), &q["args"]);
            say(&match r {
                Ok(v) => json!({ "id": q["id"], "ok": v }),
                Err(e) => json!({ "id": q["id"], "error": e }),
            });
        });
    }
}

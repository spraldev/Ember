//! tauri commands that hand requests to the engine

use lco_engine::api::{FrameRange, RunEvent, RunId};
use lco_engine::{Engine, EngineError, ErrorCode, ProgressStream};
use serde_json::Value;
use std::time::Duration;
use tauri::ipc::{Channel, Response};
use tauri::{State, async_runtime};

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, EngineError> + Send + 'static) -> Result<T, EngineError> {
    async_runtime::spawn_blocking(f).await.unwrap_or_else(|e| Err(EngineError::new(ErrorCode::InvariantViolation, e.to_string())))
}

#[tauri::command]
pub async fn lco_call(engine: State<'_, Engine>, name: String, request: Value) -> Result<Value, EngineError> {
    let e = engine.inner().clone();
    blocking(move || e.call(&name, request)).await
}

/// resolves at once while events arrive on the channel until the run ends or the window is gone
#[tauri::command]
pub async fn lco_subscribe(engine: State<'_, Engine>, run: RunId, channel: Channel<RunEvent>) -> Result<(), EngineError> {
    let stream = engine.subscribe(&run)?;
    std::thread::spawn(move || forward(&stream, |e| channel.send(e).is_ok()));
    Ok(())
}

/// pump a progress stream until it closes or the receiver refuses
pub fn forward(stream: &ProgressStream, mut send: impl FnMut(RunEvent) -> bool) {
    while !stream.is_done() {
        if let Some(e) = stream.recv_timeout(Duration::from_millis(250))
            && !send(e)
        {
            return;
        }
    }
}

#[tauri::command]
pub async fn lco_replay_batch(engine: State<'_, Engine>, request: FrameRange) -> Result<Response, EngineError> {
    let e = engine.inner().clone();
    blocking(move || e.replay_batch(&request)).await.map(Response::new)
}

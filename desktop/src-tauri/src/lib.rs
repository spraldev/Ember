//! desktop host with a window and the engine behind it
//! plus the few jobs a web view cannot do itself
//!
//! the page reaches the engine through two generic commands
//! lco_call runs the engine's own operations and studio_call the ones in [studio]
//! failures are [EngineError] objects

pub mod awake;
pub mod exercise;
pub mod fetch;
pub mod guidance;
pub mod place;
pub mod studio;
pub mod town;

use awake::Awake;
use lco_engine::api::{EngineConfig, ExportResult, ExportRun, FrameRange, JobInfo, RunEvent, RunId};
use lco_engine::{Engine, EngineError, EngineResult, ErrorCode};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

pub fn engine() -> Engine {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get() as u32);
    Engine::new(EngineConfig { worker_threads: cores.saturating_sub(2).max(1), ..Default::default() })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> EngineResult<T> + Send + 'static) -> EngineResult<T> {
    let done = tauri::async_runtime::spawn_blocking(f).await;
    done.unwrap_or_else(|e| Err(EngineError::new(ErrorCode::InvariantViolation, format!("the operation stopped unexpectedly: {e}"))))
}

#[tauri::command]
async fn lco_call(engine: State<'_, Engine>, name: String, request: Value) -> EngineResult<Value> {
    let engine = engine.inner().clone();
    blocking(move || {
        let out = engine.call(&name, request)?;
        if name == "start_job"
            && let Ok(j) = serde_json::from_value::<JobInfo>(out.clone())
        {
            awake::while_job(&engine, j.job);
        }
        Ok(out)
    })
    .await
}

#[tauri::command]
async fn studio_call(engine: State<'_, Engine>, name: String, request: Value) -> EngineResult<Value> {
    let engine = engine.inner().clone();
    blocking(move || {
        let _awake = Awake::new();
        studio::call(&engine, &name, request)
    })
    .await
}

/// progress of a run until its final event
/// returns once that was delivered
#[tauri::command]
async fn lco_subscribe(engine: State<'_, Engine>, run: RunId, events: Channel<RunEvent>) -> EngineResult<()> {
    let engine = engine.inner().clone();
    let stream = engine.subscribe(&run)?;
    blocking(move || {
        let _awake = Awake::new();
        loop {
            // a paused run is silent for as long as it likes
            // a released one ends the wait
            if let Some(e) = stream.recv_timeout(Duration::from_secs(1)) {
                let last = e.is_terminal();
                if events.send(e).is_err() || last {
                    return Ok(());
                }
            } else if stream.is_done() || engine.run_info(&run).is_err() {
                return Ok(());
            }
        }
    })
    .await
}

/// replay frames as bytes
/// the page receives an ArrayBuffer
#[tauri::command]
async fn lco_replay_batch(engine: State<'_, Engine>, range: FrameRange) -> EngineResult<Response> {
    let engine = engine.inner().clone();
    blocking(move || engine.replay_batch(&range).map(Response::new)).await
}

/// where to put a file or None if the person cancelled
/// macos asks before replacing
fn ask_path(app: &AppHandle, name: &str) -> EngineResult<Option<PathBuf>> {
    let picked = app.dialog().file().set_file_name(name).blocking_save_file();
    picked.map(|p| p.into_path().map_err(|e| EngineError::new(ErrorCode::Io, e.to_string()))).transpose()
}

#[tauri::command]
async fn save_text(app: AppHandle, name: String, text: String) -> EngineResult<Option<PathBuf>> {
    blocking(move || {
        let Some(path) = ask_path(&app, &name)? else { return Ok(None) };
        std::fs::write(&path, text)?;
        Ok(Some(path))
    })
    .await
}

#[tauri::command]
async fn export_run(app: AppHandle, engine: State<'_, Engine>, run: RunId, name: String) -> EngineResult<Option<ExportResult>> {
    let engine = engine.inner().clone();
    blocking(move || {
        let Some(path) = ask_path(&app, &name)? else { return Ok(None) };
        let directory = path.to_string_lossy().into_owned();
        engine.export_run(&ExportRun { run, directory }).map(Some)
    })
    .await
}

#[tauri::command]
fn print_page(window: WebviewWindow) -> EngineResult<()> {
    window.print().map_err(|e| EngineError::new(ErrorCode::Io, e.to_string()))
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            place::keep_in(app.path().app_data_dir()?.join("places"));
            Ok(())
        })
        .manage(engine())
        .invoke_handler(tauri::generate_handler![lco_call, studio_call, lco_subscribe, lco_replay_batch, save_text, export_run, print_page])
        .run(tauri::generate_context!())
        .expect("the window could not be opened");
}

//! host side of the engine in a tauri v2 application: three commands and one managed state
//!
//! * lco_call runs any operation of FRONTEND_CONTRACT.md except the two below
//! * lco_subscribe streams each RunEvent of one run over a tauri channel
//! * lco_replay_batch returns replay frames as raw bytes without a detour through json
//!
//! engine calls run on tauri's blocking pool and each subscription pumps on its own thread
//! so the window's thread is never held up
//!
//! paths in requests reach the file system
//! give only trusted windows access to these commands

pub mod commands;

use lco_engine::Engine;
use tauri::{Builder, Runtime};

pub fn install<R: Runtime>(builder: Builder<R>, engine: Engine) -> Builder<R> {
    builder.manage(engine).invoke_handler(tauri::generate_handler![commands::lco_call, commands::lco_subscribe, commands::lco_replay_batch])
}

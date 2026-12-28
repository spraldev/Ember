//! entry point that opens the example app with a default engine

use lco_engine::{Engine, api::EngineConfig};

fn main() {
    lco_tauri_example::install(tauri::Builder::default(), Engine::new(EngineConfig::default()))
        .run(tauri::generate_context!())
        .expect("the application could not start");
}

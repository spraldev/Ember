//! frozen frontend contract made of generated typescript and sample payloads and the reference document
//! LCO_UPDATE=1 rewrites them and otherwise any difference fails

use lco_engine::api::*;
use lco_engine::bindings::{config, typescript};
use lco_engine::ops::OPERATIONS;
use lco_engine::{Engine, ErrorCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn updating() -> bool {
    std::env::var_os("LCO_UPDATE").is_some()
}
fn same(rel: &str, want: &[u8]) {
    let p = root().join(rel);
    if updating() {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, want).unwrap();
        return;
    }
    let have = std::fs::read(&p).unwrap_or_default();
    assert!(
        have == want,
        "{rel} no longer matches the Rust types. If the change is intended, bump API_VERSION when \
         it is incompatible and run: LCO_UPDATE=1 cargo test -p lco-engine --test contract"
    );
}

fn freeze(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match k.as_str() {
                    "simulated_seconds_per_second" => *x = json!(0.0),
                    "elapsed_ms" | "dropped_updates" => *x = json!(0),
                    _ => freeze(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(freeze),
        _ => {}
    }
}

struct Samples {
    ops: BTreeMap<&'static str, (Value, Value)>,
    events: Value,
    replay: (Vec<u8>, Value),
}

fn samples() -> &'static Samples {
    static S: OnceLock<Samples> = OnceLock::new();
    S.get_or_init(|| {
        let e = Engine::new(EngineConfig { instance: "mock".into(), worker_threads: 1, ..Default::default() });
        let mut ops = BTreeMap::new();
        let mut call = |name: &'static str, q: Value| {
            let mut r = e.call(name, q.clone()).unwrap_or_else(|x| panic!("{name}: {x}"));
            let raw = r.clone();
            freeze(&mut r);
            ops.insert(name, (q, r));
            raw
        };
        call("engine_info", Value::Null);
        call("list_mock_datasets", Value::Null);
        call("validate_scenario", json!({"kind": "toml", "text": "schema_version = 1\n[run]\nid = \"x\"\nepoch = \"yesterday\"\ntick_ms = 0\nhorizon_s = 10\nseed = 1\ncrs = \"local\"\nmode = \"synthetic\"\n"}));
        let small = call("load_dataset", json!({"kind": "mock", "name": "no-ride"}))["handle"].clone();
        call("scenario_definition", json!({"scenario": small}));
        let s = call("load_dataset", json!({"kind": "mock", "name": "mock-town"}))["handle"].clone();
        call("scenario_info", json!({"scenario": s}));
        call("get_geometry", json!({"scenario": s, "coordinates": "lon_lat"}));
        call("fire_progression", json!({"scenario": s, "coordinates": "lon_lat"}));
        let d = call("create_scenario", json!({"base": s, "id": "mock-town-second-van", "interventions": ["second-van"], "patch": [{"op": "compliance", "value": 0.8}]}));
        call("list_scenarios", Value::Null);
        call("release_scenario", json!({"scenario": d["handle"]}));

        let r = call("start_run", json!({"scenario": s, "seed": 11, "paused": true, "frame_interval_s": 30, "trace": "events"}))["run"].clone();
        let run = json!({"run": r});
        call("run_info", run.clone());
        let step = call("step_run", json!({"run": r, "ticks": 1500, "include_frame": true}));
        call("get_progress", run.clone());
        call("updates_since", json!({"run": r, "since_seq": 0, "limit": 20}));
        call("step_run", json!({"run": r, "ticks": 300, "include_frame": true}));
        let id: RunId = serde_json::from_value(r.clone()).unwrap();
        e.step_run(&StepRun { run: id.clone(), ticks: 100_000, include_frame: false }).unwrap();
        call("run_summary", run.clone());
        call("person_outcomes", json!({"run": r, "offset": 0, "limit": 12}));
        call("household_trajectories", json!({"run": r, "households": ["household-001", "household-003", "care-residents"], "limit": 3}));
        call("road_congestion", json!({"run": r}));
        call("replay_info", run.clone());
        call("replay_seek", json!({"run": r, "t_s": 2000.0}));
        call("replay_frame", json!({"run": r, "index": 66}));
        let bytes = e.replay_batch(&FrameRange { run: id.clone(), from: 40, count: 80 }).unwrap();
        let frames = serde_json::to_value(lco_engine::replay::decode_batch(&bytes).unwrap()).unwrap();

        // a run too long to end by itself so the answers do not depend on timing
        let long = e.create_scenario(&serde_json::from_value(json!({"base": s, "horizon_s": 8_000_000})).unwrap()).unwrap().handle;
        let l = e.start_run(&serde_json::from_value(json!({"scenario": long, "paused": true, "frame_interval_s": 100_000})).unwrap()).unwrap().run;
        call("resume_run", json!({"run": l}));
        call("pause_run", json!({"run": l}));
        e.cancel_run(&l).unwrap();
        assert!(e.subscribe(&l).unwrap().last().unwrap().is_terminal());
        call("cancel_run", json!({"run": l}));
        call("branch_run", json!({"run": r, "at_s": 1200, "patch": [{"op": "release_offset", "zone": "east", "offset_s": 900}], "paused": true}));
        call("list_runs", Value::Null);

        let vans = e.load_dataset(&DatasetSource::Mock { name: "shared-vans".into() }).unwrap().handle;
        let j = call("start_job", json!({"kind": "compare", "scenario": vans, "plans": ["base", "repair"], "seeds": {"start": 0, "end": 10}}))["job"].clone();
        while e.job_info(&serde_json::from_value(j.clone()).unwrap()).unwrap().state == JobState::Running {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        for op in ["job_info", "job_result", "cancel_job", "release_job"] {
            call(op, json!({"job": j}));
        }

        // not recorded as it is because the directory exists only here
        let dir = tempfile::tempdir().unwrap();
        let x = e.call("export_run", json!({"run": r, "directory": dir.path().join("out")})).unwrap();
        let mut files = x["files"].clone();
        for f in files.as_array_mut().unwrap().iter_mut().filter(|f| f["path"] == "manifest.json") {
            f["sha256"] = json!("0".repeat(64));
        }
        call("release_run", run);

        let mut progress = step["progress"].clone();
        freeze(&mut progress);
        progress["state"] = json!("running");
        let summary = ops["run_summary"].1.clone();
        let failed = EngineError { code: ErrorCode::InvariantViolation, message: "internal error: example".into(), subject: Some(id.0.clone()) };
        let events = json!([
            {"kind": "state_changed", "run": r, "state": "running"},
            {"kind": "progress", "progress": progress},
            {"kind": "finished", "run": r, "summary": summary},
            {"kind": "cancelled", "run": r},
            {"kind": "failed", "run": r, "error": failed},
        ]);
        ops.insert("export_run", (json!({"run": r, "directory": "exports/mock-town-11"}), json!({"directory": "exports/mock-town-11", "files": files})));
        Samples { ops, events, replay: (bytes, frames) }
    })
}

fn pretty(v: &Value) -> Vec<u8> {
    let mut s = serde_json::to_vec_pretty(v).unwrap();
    s.push(b'\n');
    s
}

#[test]
fn typescript_matches_the_rust_types() {
    let ts = typescript();
    assert!(!ts.contains("bigint"), "JSON.parse never yields bigint");
    for o in OPERATIONS {
        assert!(ts.contains(&format!("\n  {}: {{ request: ", o.name)));
    }
    same("bindings/lco-engine.ts", ts.as_bytes());
}

#[test]
fn every_operation_has_a_reproducible_sample() {
    let s = samples();
    let names: Vec<_> = OPERATIONS.iter().map(|o| o.name).collect();
    for n in &names {
        assert!(s.ops.contains_key(n), "no sample for {n}");
    }
    for (n, (q, r)) in &s.ops {
        same(&format!("mocks/{n}.json"), &pretty(&json!({"request": q, "response": r})));
    }
    same("mocks/run_events.json", &pretty(&s.events));
    same("mocks/replay.bin", &s.replay.0);
    same("mocks/replay.json", &pretty(&s.replay.1));
    let error = Engine::new(EngineConfig { instance: "mock".into(), ..Default::default() })
        .call("get_progress", json!({"run": "run-mock-999"}))
        .unwrap_err();
    same("mocks/error.json", &pretty(&serde_json::to_value(error).unwrap()));

    let mut t = String::from(
        "// Generated from mocks/. Type-checked by scripts/check-bindings.sh.\nimport type { LcoOperations, RunEvent } from \"./lco-engine.ts\";\n\n",
    );
    for (n, (q, r)) in &s.ops {
        if serde_json::to_string(r).unwrap().len() < 60_000 {
            let _ = writeln!(t, "export const {n}: LcoOperations[\"{n}\"] = {{ request: {q}, response: {r} }};");
        }
    }
    let _ = writeln!(t, "export const events: RunEvent[] = {};", s.events);
    same("bindings/samples.check.ts", t.as_bytes());
}

#[test]
fn every_type_survives_json() {
    let s = samples();
    macro_rules! round {
        ($($op:literal: $t:ty),*) => {$({
            let v = &s.ops[$op].1;
            let t: $t = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{}: {e}", $op));
            assert_eq!(&serde_json::to_value(&t).unwrap(), v, "{}", $op);
        })*};
    }
    round!(
        "engine_info": EngineInfo, "list_mock_datasets": Vec<MockDataset>, "load_dataset": ScenarioInfo,
        "validate_scenario": ValidationReport, "scenario_definition": lco_engine::Scenario, "get_geometry": Geometry,
        "fire_progression": FireProgression, "start_run": RunInfo, "step_run": StepResult, "get_progress": Progress,
        "updates_since": IncrementalUpdate, "run_summary": lco_engine::RunSummary, "person_outcomes": PersonPage,
        "household_trajectories": TrajectoryPage, "road_congestion": CongestionReport, "replay_info": ReplayInfo,
        "replay_frame": Frame, "export_run": ExportResult, "job_info": JobInfo, "job_result": JobResult
    );
    let ev: Vec<RunEvent> = serde_json::from_value(s.events.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ev).unwrap(), s.events);
    for c in [EngineConfig::default(), serde_json::from_str("{\"max_handles\": 3}").unwrap()] {
        assert_eq!(serde_json::from_value::<EngineConfig>(serde_json::to_value(&c).unwrap()).unwrap(), c);
    }
}

#[test]
fn malformed_requests_get_structured_errors() {
    let e = Engine::new(EngineConfig::default());
    for (op, q) in [
        ("start_run", json!({"scenario": "x", "sede": 1})),
        ("start_run", json!({})),
        ("start_run", json!(null)),
        ("step_run", json!({"run": "x", "ticks": -1})),
        ("load_dataset", json!({"kind": "url", "path": "x"})),
        ("start_job", json!({"kind": "magic"})),
        ("engine_info", json!({"extra": 1})),
    ] {
        let err = e.call(op, q.clone()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "{op} {q}: {err}");
    }
    assert_eq!(e.call("format_disk", Value::Null).unwrap_err().code, ErrorCode::NotFound);
}

fn code_name(c: ErrorCode) -> String {
    serde_json::to_value(c).unwrap().as_str().unwrap().to_owned()
}

const BEGIN: &str = "<!-- generated: operations -->\n";
const END: &str = "<!-- end generated -->";

#[test]
fn reference_document_covers_every_operation() {
    let mut g = String::new();
    for o in OPERATIONS {
        let (q, _) = &samples().ops[o.name];
        let _ = write!(
            g,
            "### `{}`\n\n{}{}\n\n",
            o.name,
            o.doc,
            if o.slow { " May take longer than a frame; run it off the UI thread." } else { "" }
        );
        let decl = (o.request_decl)(&config());
        if decl.is_empty() {
            g.push_str("Request: `null`\n\n");
        } else {
            let _ = write!(g, "```ts\n{decl}\n```\n\n");
        }
        let q = serde_json::to_string(q).unwrap();
        let q = if q.len() > 400 { "see the sample file".to_owned() } else { format!("`{q}`") };
        let errors: Vec<_> = o.errors.iter().map(|c| format!("`{}`", code_name(*c))).collect();
        let _ = write!(
            g,
            "- Returns `{}`\n- Errors: {}\n- Example request: {q}\n- Full exchange: [mocks/{}.json](mocks/{}.json)\n\n",
            (o.response)(&config()),
            if errors.is_empty() { "none".into() } else { errors.join(", ") },
            o.name,
            o.name
        );
    }

    let path = root().join("FRONTEND_CONTRACT.md");
    let doc = std::fs::read_to_string(&path).unwrap();
    let (a, b) = (doc.find(BEGIN).unwrap() + BEGIN.len(), doc.find(END).unwrap());
    same("FRONTEND_CONTRACT.md", format!("{}\n{g}{}", &doc[..a], &doc[b..]).as_bytes());
    assert!(doc.contains(&format!("API version {API_VERSION}")));
    let codes = [
        ErrorCode::InvalidInput,
        ErrorCode::UnsupportedSchema,
        ErrorCode::NotFound,
        ErrorCode::AlreadyExists,
        ErrorCode::StaleLock,
        ErrorCode::CorruptData,
        ErrorCode::Overflow,
        ErrorCode::BudgetExceeded,
        ErrorCode::Cancelled,
        ErrorCode::InvalidState,
        ErrorCode::StaleHandle,
        ErrorCode::MissingData,
        ErrorCode::InvariantViolation,
        ErrorCode::Io,
    ];
    for c in codes {
        assert!(doc.contains(&format!("| `{}` |", code_name(c))), "{c:?} is undocumented");
    }
}

//! damaged and extreme inputs
//! whatever comes in the engine answers with a result or a typed error
//! and never with a panic or an endless loop or an unbounded allocation

use lco_engine::api::*;
use lco_engine::{Engine, ErrorCode, ops, replay};
use proptest::prelude::*;

const EXTREMES: [&str; 14] = [
    "0",
    "-1",
    "1",
    "0.0",
    "1e-300",
    "1e300",
    "-1e300",
    "nan",
    "inf",
    "9223372036854775807",
    "-9223372036854775808",
    "4294967296",
    "\"x\"",
    "[]",
];

#[derive(Debug, Clone)]
enum Edit {
    Drop(usize),
    Twice(usize),
    Swap(usize, usize),
    Value(usize, usize),
    Cut(usize),
    Byte(usize, u8),
}
fn edit() -> impl Strategy<Value = Edit> {
    let i = 0..100_000usize;
    prop_oneof![
        2 => i.clone().prop_map(Edit::Drop),
        1 => i.clone().prop_map(Edit::Twice),
        1 => (i.clone(), i.clone()).prop_map(|(a, b)| Edit::Swap(a, b)),
        6 => (i.clone(), 0..EXTREMES.len()).prop_map(|(a, b)| Edit::Value(a, b)),
        1 => i.clone().prop_map(Edit::Cut),
        1 => (i, any::<u8>()).prop_map(|(a, b)| Edit::Byte(a, b)),
    ]
}
fn apply(text: &str, edits: &[Edit]) -> String {
    let mut l: Vec<String> = text.lines().map(str::to_owned).collect();
    for e in edits {
        let n = l.len().max(1);
        if l.is_empty() {
            break;
        }
        match *e {
            Edit::Drop(i) => drop(l.remove(i % n)),
            Edit::Twice(i) => l.insert(i % n, l[i % n].clone()),
            Edit::Swap(i, j) => l.swap(i % n, j % n),
            Edit::Value(i, v) => {
                if let Some(k) = (0..n).map(|k| (i + k) % n).find(|k| l[*k].contains(" = ")) {
                    let key = l[k].split(" = ").next().unwrap().to_owned();
                    l[k] = format!("{key} = {}", EXTREMES[v]);
                }
            }
            Edit::Cut(i) => l.truncate(i % n),
            Edit::Byte(i, b) => {
                let mut x = l[i % n].clone().into_bytes();
                if let Some(c) = x.get_mut(i / n % 64) {
                    *c = b;
                }
                l[i % n] = String::from_utf8_lossy(&x).into_owned();
            }
        }
    }
    l.join("\n")
}

/// the nightly run asks for more with LCO_FUZZ_CASES=20000
fn cases() -> u32 {
    std::env::var("LCO_FUZZ_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(400)
}
fn names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios"))
        .unwrap()
        .filter_map(|f| f.unwrap().file_name().to_str()?.strip_suffix(".toml").filter(|n| *n != "branch").map(str::to_owned))
        .collect();
    v.sort();
    v
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(), max_shrink_iters: 200, ..Default::default() })]

    #[test]
    fn mangled_scenarios_are_refused_or_run(name in prop::sample::select(names()), edits in prop::collection::vec(edit(), 1..4)) {
        let path = format!("{}/../../scenarios/{name}.toml", env!("CARGO_MANIFEST_DIR"));
        let text = apply(&std::fs::read_to_string(path).unwrap(), &edits);
        let e = Engine::new(EngineConfig { worker_threads: 1, ..Default::default() });
        let v = e.validate(&DatasetSource::Toml { text: text.clone() }).unwrap();
        match e.load_dataset(&DatasetSource::Toml { text }) {
            Err(x) => {
                prop_assert!(!v.valid && x.code != ErrorCode::InvariantViolation, "{x}");
            }
            Ok(sc) => {
                prop_assert!(v.valid, "{:?}", v.issues);
                let r = e.start_run(&StartRun { scenario: sc.handle, seed: Some(1), paused: true, frame_interval_s: None, trace: Default::default(), checkpoint_every_s: None });
                match r {
                    Err(x) => prop_assert!(x.code != ErrorCode::InvariantViolation, "{x}"),
                    Ok(r) => {
                        if let Err(x) = e.step_run(&StepRun { run: r.run, ticks: 200, include_frame: true }) {
                            prop_assert!(x.code != ErrorCode::InvariantViolation, "{x}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn random_bytes_never_break_the_replay_reader(mut b in prop::collection::vec(any::<u8>(), 0..400), head in any::<bool>()) {
        if head {
            let good = include_bytes!("../../../mocks/replay.bin");
            let n = b.len().min(40);
            let mut x = good[..n.max(12)].to_vec();
            x.extend(b);
            b = x;
        }
        let _ = replay::decode_batch(&b);
    }

    #[test]
    fn one_flipped_byte_in_a_replay_is_noticed_or_harmless(at in 0..1_000_000usize, bit in 0..8u8) {
        let mut b = include_bytes!("../../../mocks/replay.bin").to_vec();
        let i = at % b.len();
        b[i] ^= 1 << bit;
        let _ = replay::decode_batch(&b);
    }

    #[test]
    fn random_requests_get_typed_errors(op in 0..64usize, body in "[\\[\\]{}\":,a-z0-9 ._-]{0,60}") {
        let e = Engine::new(EngineConfig { worker_threads: 1, ..Default::default() });
        let op = ops::OPERATIONS[op % ops::OPERATIONS.len()].name;
        let request = serde_json::from_str(&body).unwrap_or(serde_json::Value::String(body));
        if let Err(x) = e.call(op, request) {
            prop_assert!(!x.message.is_empty() && x.code != ErrorCode::InvariantViolation, "{op}: {x}");
        }
    }
}

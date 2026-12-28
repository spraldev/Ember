//! freeze and predict and score on a small synthetic town
//! none of the numbers here says anything about a real place

use lco_core::ErrorCode;
use lco_core::hash::sha256_file;
use lco_core::io::{OutputDir, read_json, verify_dir};
use lco_core::scenario::RunMode;
use lco_engine::historical::{Verdict, freeze, open_lock, predict, score};
use lco_engine::{Control, mock};
use lco_export::{Designation, Lock, Predictions, Window};
use lco_ingest::checkpoint::{Approach, Piece};
use lco_ingest::palisades::{CheckpointWindows, CompileReport};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const EXPERIMENT: &str = r#"
schema_version = 1
name = "town"
dataset = "compiled"
revision = 1
primary_window = "following"
primary_extent_m = 250
[seeds]
primary = [0, 4]
extended = [0, 8]
max_error_mph = 1000.0
sensitivity = [0, 2]
[[arm]]
id = "A"
title = "ordinary only"
cues = []
disruptions = true
[[arm]]
id = "B"
title = "orders"
cues = ["order"]
disruptions = true
[[arm]]
id = "C"
title = "all"
cues = ["warning", "order", "door_knock", "observed_sign", "social_contact"]
disruptions = true
[[case]]
id = "low"
title = "ordinary traffic halved"
arm = "C"
background_scale = 0.5
capacity_scale = 0.9
reach_scale = 0.5
delay_scale = 2.0
even_signals = true
all_exits = true
"#;
const OBSERVED: &str =
    "id,local_time,road,cross_street,direction,tmc_hint,observed_mph,slide\nT1,2025-01-07T09:30:00-08:00,Main St,First Ave,EB,none,20,1\n";

struct Lab {
    dir: tempfile::TempDir,
}
impl Lab {
    fn new(experiment: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut s = mock::scenario("mock-town").unwrap();
        s.run.mode = RunMode::PartialHindcast;
        s.run.evidence_manifest = Some("synthetic town, no evidence".into());
        let e = s.edge.iter().max_by(|a, b| a.length_m.total_cmp(&b.length_m)).unwrap().clone();
        let at = |m: f64| Approach {
            designation: Designation::Proxy,
            pieces: vec![Piece { edge: e.id.0.to_string(), from_m: (e.length_m - m).max(0.0), to_m: e.length_m }],
            length_m: m.min(e.length_m),
            reason: "synthetic".into(),
        };
        let c = CheckpointWindows {
            id: "T1".into(),
            local_time: "2025-01-07T09:30:00-08:00".into(),
            t_s: 1800,
            road: "Main St".into(),
            cross_street: "First Ave".into(),
            direction: "EB".into(),
            confidence: "high".into(),
            reason: "synthetic town".into(),
            windows: [(150, at(150.0)), (250, at(250.0))].into(),
            cross_check: at(250.0),
            cross_check_agrees: true,
        };

        let o = OutputDir::create(&dir.path().join("compiled")).unwrap();
        o.write("scenario.toml", s.to_toml().unwrap().as_bytes()).unwrap();
        o.write("tables/.keep", b"").unwrap();
        o.write_json("checkpoints.json", &[c]).unwrap();
        let census = lco_people::synth::census(&s.person).unwrap();
        let report = CompileReport { households: s.household.len(), census, ..Default::default() };
        o.write_json("compile_report.json", &report).unwrap();
        o.commit().unwrap();
        std::fs::write(dir.path().join("x.toml"), experiment).unwrap();
        std::fs::write(dir.path().join("observed.csv"), OBSERVED).unwrap();
        Self { dir }
    }
    fn p(&self, n: &str) -> PathBuf {
        self.dir.path().join(n)
    }
    fn freeze(&self, out: &str) -> Lock {
        freeze(&self.p("x.toml"), &self.p(out)).unwrap()
    }
}
fn code<T: std::fmt::Debug>(r: Result<T, impl Into<lco_engine::EngineError>>) -> ErrorCode {
    r.unwrap_err().into().code
}
fn edit(p: &Path, from: &str, to: &str) {
    let t = std::fs::read_to_string(p).unwrap();
    assert!(t.contains(from), "{from:?} not in {}", p.display());
    std::fs::write(p, t.replacen(from, to, 1)).unwrap();
}

#[test]
fn t13_19_edited_targets_leave_the_forecast_unchanged() {
    let l = Lab::new(EXPERIMENT);
    l.freeze("lock");
    predict(&l.p("lock"), &l.p("one"), false, Control::none()).unwrap();
    edit(&l.p("observed.csv"), ",20,", ",61,");
    predict(&l.p("lock"), &l.p("two"), false, Control::none()).unwrap();
    for f in ["predictions.json", "summary.json", "detector_series.csv", "runs.csv", "report.md", "SHA256SUMS"] {
        assert_eq!(sha256_file(&l.p("one").join(f)).unwrap(), sha256_file(&l.p("two").join(f)).unwrap(), "{f}");
    }
    let p: Predictions = read_json(&l.p("one/predictions.json")).unwrap();
    // three arms at 3 windows and 2 extents plus one case at the primary setting only
    assert_eq!(p.samples.len(), 3 * 3 * 2 + 1);
    assert!(p.samples.iter().filter(|s| s.arm == "C" && s.window == Window::Following).all(|s| s.mph.len() == 4));
    assert!(p.samples.iter().any(|s| s.mph.iter().flatten().any(|v| *v > 1.0)), "the detector saw traffic");

    let r = score(&l.p("one"), &l.p("observed.csv"), &l.p("score")).unwrap();
    assert_eq!(r.primary.iter().map(|a| a.arm.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
    assert!(r.sensitivity.iter().any(|a| a.arm == "C:low"));
    // one point can never satisfy a five-point target
    assert_eq!(r.verdict, Verdict::Incomplete);
    assert_eq!(r.primary[0].points[0].observed_mph, Some(61.0));
    verify_dir(&l.p("score")).unwrap();
}

#[test]
fn t13_20_a_lock_from_other_source_code_is_refused() {
    let l = Lab::new(EXPERIMENT);
    let mut lock = l.freeze("lock");
    assert_eq!(lock.source_tree_sha256, lco_engine::historical::SOURCE_SHA256);
    lock.source_tree_sha256 = "0".repeat(64);
    std::fs::write(l.p("lock/lock.json"), serde_json::to_vec(&lock).unwrap()).unwrap();
    std::fs::write(l.p("lock/lock.sha256"), lock.digest()).unwrap();
    let e = predict(&l.p("lock"), &l.p("out"), false, Control::none()).unwrap_err();
    assert_eq!(e.code, ErrorCode::StaleLock);
    assert!(e.message.contains("source"), "{e}");
    assert!(!l.p("out").exists());
}

#[test]
fn t13_21_any_drift_invalidates_the_lock() {
    let l = Lab::new(EXPERIMENT);
    for (k, (file, from, to)) in [
        ("lock.json", "\"max_error_mph\": 1000.0", "\"max_error_mph\": 0.1"),
        ("experiment.toml", "capacity_scale = 0.9", "capacity_scale = 0.8"),
        ("inputs/scenario.toml", "background_scale = 1", "background_scale = 2"),
        ("inputs/checkpoints.json", "1800", "2700"),
    ]
    .into_iter()
    .enumerate()
    {
        let d = format!("lock{k}");
        l.freeze(&d);
        assert!(open_lock(&l.p(&d)).is_ok());
        edit(&l.p(&d).join(file), from, to);
        assert_eq!(code(open_lock(&l.p(&d))), ErrorCode::StaleLock, "{file}");
    }
    // editing the original files later changes nothing since the lock holds its own copies
    l.freeze("kept");
    edit(&l.p("x.toml"), "revision = 1", "revision = 2");
    edit(&l.p("compiled/checkpoints.json"), "1800", "2700");
    assert!(open_lock(&l.p("kept")).is_ok());
    assert_eq!(code(freeze(&l.p("x.toml"), &l.p("next"))), ErrorCode::CorruptData);
}

#[test]
fn later_revisions_are_exploratory_and_bad_designs_are_refused() {
    let l = Lab::new(&EXPERIMENT.replace("revision = 1", "revision = 2"));
    assert_eq!(l.freeze("lock").status, "exploratory: revision 2");
    for (from, to) in [
        ("cues = [\"order\"]\ndisruptions = true", "cues = [\"order\"]\ndisruptions = false"),
        ("extended = [0, 8]", "extended = [1, 8]"),
        ("arm = \"C\"", "arm = \"D\""),
        ("id = \"low\"", "id = \"lo:w\""),
        ("primary_extent_m = 250", "primary_extent_m = 999"),
        ("background_scale = 0.5", "background_scale = -0.5"),
        ("title = \"all\"", "title = \"all\"\nspeed_limit = 3"),
    ] {
        let l = Lab::new(&EXPERIMENT.replacen(from, to, 1));
        assert_eq!(code(freeze(&l.p("x.toml"), &l.p("lock"))), ErrorCode::InvalidInput, "{to}");
        assert!(!l.p("lock").exists());
    }
}

#[test]
fn noisy_means_extend_every_arm_with_the_same_seeds() {
    let l = Lab::new(&EXPERIMENT.replace("max_error_mph = 1000.0", "max_error_mph = 1e-9"));
    l.freeze("lock");
    let s = predict(&l.p("lock"), &l.p("out"), false, Control::none()).unwrap();
    assert!(s.extended && s.seeds_used == [0, 8]);
    assert!(s.arms.iter().all(|a| a.mph["T1"].runs == 8) && s.cases.iter().all(|a| a.mph["T1"].runs == 2));
    let p: Predictions = read_json(&l.p("out/predictions.json")).unwrap();
    assert_eq!(p.seeds, (0..8).collect::<Vec<_>>());
}

#[test]
fn cancelled_predictions_resume_to_the_same_bytes() {
    let l = Lab::new(EXPERIMENT);
    l.freeze("lock");
    predict(&l.p("lock"), &l.p("whole"), false, Control::none()).unwrap();
    let (cancel, seen) = (AtomicBool::new(false), AtomicU32::new(0));
    let progress = |done: u32, total: u32| {
        assert!(done <= total && total == 14);
        seen.fetch_max(done, Ordering::Relaxed);
        if done >= 5 {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let ctl = Control { cancel: &cancel, progress: &progress };
    assert_eq!(code(predict(&l.p("lock"), &l.p("cut"), false, ctl)), ErrorCode::Cancelled);
    assert!(!l.p("cut").exists() && l.p("cut.work").exists());
    let first: Vec<_> = std::fs::read_dir(l.p("cut.work")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(!first.is_empty(), "arm A was finished");
    predict(&l.p("lock"), &l.p("cut"), true, Control::none()).unwrap();
    assert!(!l.p("cut.work").exists());
    assert_eq!(std::fs::read(l.p("whole/SHA256SUMS")).unwrap(), std::fs::read(l.p("cut/SHA256SUMS")).unwrap());
}

#[test]
fn altered_predictions_are_corrupt_and_synthetic_ones_are_never_scored() {
    let l = Lab::new(EXPERIMENT);
    l.freeze("lock");
    predict(&l.p("lock"), &l.p("run"), false, Control::none()).unwrap();
    let f = l.p("run/predictions.json");
    let t = std::fs::read_to_string(&f).unwrap();
    std::fs::write(&f, t.replace("\"dataset\":\"town\"", "\"dataset\":\"city\"")).unwrap();
    assert_eq!(code(score(&l.p("run"), &l.p("observed.csv"), &l.p("s"))), ErrorCode::CorruptData);
    std::fs::write(&f, &t).unwrap();
    edit(&l.p("run/runs.csv"), "A", "B");
    assert_eq!(code(score(&l.p("run"), &l.p("observed.csv"), &l.p("s"))), ErrorCode::CorruptData);
    assert_eq!(code(score(&l.p("run"), &l.p("nowhere.csv"), &l.p("s"))), ErrorCode::NotFound);
}

/// only the evaluator and the facade's score and the command line may touch observed speeds
#[test]
fn simulation_code_never_names_the_targets() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut seen = 0;
    for c in ["core", "traffic", "people", "hazard", "fleet", "bounds", "sim", "ingest"] {
        for f in std::fs::read_dir(crates.join(c).join("src")).unwrap() {
            let t = std::fs::read_to_string(f.unwrap().path()).unwrap();
            seen += 1;
            for word in ["observed_mph", "evaluation/", "lco_evaluator"] {
                assert!(!t.contains(word), "{c} mentions {word}");
            }
        }
        let manifest = std::fs::read_to_string(crates.join(c).join("Cargo.toml")).unwrap();
        assert!(!manifest.contains("lco-evaluator") && !manifest.contains("lco-engine"));
    }
    assert!(seen > 20);
}

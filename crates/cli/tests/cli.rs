//! the commands promised to users and run as a user would run them

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
struct Ran {
    code: i32,
    out: String,
    err: String,
}
fn lco<S: AsRef<str>>(args: &[S]) -> Ran {
    let o = Command::new(env!("CARGO_BIN_EXE_lco")).args(args.iter().map(AsRef::as_ref)).current_dir(root()).output().unwrap();
    Ran { code: o.status.code().unwrap(), out: String::from_utf8(o.stdout).unwrap(), err: String::from_utf8(o.stderr).unwrap() }
}
fn split(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}
fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

/// every command that needs no historical data with the numbers it must produce
#[test]
fn the_offline_demo_gives_the_known_answers() {
    let d = tempfile::tempdir().unwrap();
    let ok = |line: &str| {
        let line = line.replace("$D", d.path().to_str().unwrap());
        let r = lco(&split(&line));
        assert_eq!(r.code, 0, "{line}\n{}{}", r.out, r.err);
        assert!(r.out.contains("Unsuitable for live evacuation decisions") || line.starts_with("validate"), "{line}");
        r.out
    };
    ok("validate scenarios/shared-vans.toml");
    let s = ok("simulate scenarios/no-ride.toml --seed 7 --out $D/no-ride");
    assert!(s.contains("20 of 24 people at risk") && s.contains("10 of 10 household cars"));
    for f in split(
        "summary.json manifest.json events.jsonl.zst detectors.csv queue_profiles.csv persons.csv trips.json unresolved.csv metrics.csv report.md SHA256SUMS",
    ) {
        assert!(d.path().join("no-ride").join(f).exists(), "{f}");
    }
    let s = ok("branch $D/no-ride --at-s 60 --patch scenarios/branch.toml --out $D/branch");
    assert!(s.contains("24 of 24 people at risk"));
    ok("branch $D/no-ride --at-s 60 --out $D/noop");
    for f in split("summary.json persons.csv detectors.csv queue_profiles.csv trips.json") {
        assert_eq!(read(d.path().join("no-ride").join(f)), read(d.path().join("noop").join(f)), "{f}");
    }

    let s = ok("conflicts scenarios/shared-vans.toml --exact --out $D/conflict");
    assert!(s.contains("at most 8 of 12 people") && s.contains("| add 4 qualified drivers, no vehicles | 4 | 8 | no, proven |  |"));
    assert!(s.contains("| add 2 staffed vehicles like van-1 | 2 | 12 | yes | yes, proven |"));
    let s = ok("bound scenarios/cut.toml --verify --out $D/cut");
    assert!(s.contains("at least 4 of 12 vehicles") && s.contains("Checked by an independent verifier: true"));
    assert_eq!(read(d.path().join("cut/cut_witness.csv")).lines().count(), 5);
    let s = ok("stress scenarios/compound.toml --max-order 3 --out $D/stress");
    assert!(s.contains("minimum cardinality 2") && s.contains("| lose-north, lose-south | 1 | 3 | true |"));
    let s = ok("compare scenarios/shared-vans.toml --plans base,repair --seeds 0..5 --out $D/pair");
    assert!(s.contains("Better, equal and worse on 5, 0 and 0 seeds"));
    let s = ok("optimize scenarios/shared-vans.toml --budget 2 --search-seeds 1000..1003 --evaluation-seeds 2000..2003 --out $D/plan");
    assert!(s.contains("| chosen: staffed-van-5, staffed-van-6 | 12 | 0 | 720 | 2 |"), "{s}");
}

/// without a scored prediction the report must say so instead of claiming validation
#[test]
fn evidence_without_history_claims_none() {
    let d = tempfile::tempdir().unwrap();
    let r = lco(&["evidence", "--out", d.path().join("e").to_str().unwrap()]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains("claims no empirical traffic validation"));
    assert!(
        r.out.contains("| site-A + site-B + site-C | 12 | 8 |")
            && r.out.contains("| People accepted at a receiving site | 20 of 24 | 24 of 24 |")
    );
    let after = r.out.split("One van:").nth(1).unwrap();
    assert!(after.contains("accepted"), "{after}");
}

#[test]
fn every_failure_has_its_own_code() {
    let d = tempfile::tempdir().unwrap();
    let edited = |to: &str, from: &str, with: &str| {
        let t = read(root().join("scenarios/cut.toml"));
        assert!(t.contains(from));
        std::fs::write(d.path().join(to), t.replace(from, with)).unwrap();
    };
    edited("bad.toml", "tick_ms = 1000", "tick_ms = -5");
    edited("new.toml", "schema_version = 1", "schema_version = 99");
    let code = |line: &str, code: i32| {
        let r = lco(&split(&line.replace("$D", d.path().to_str().unwrap())));
        assert_eq!(r.code, code, "{line}: {}{}", r.out, r.err);
        assert!(code == 0 || code == 14 || line.starts_with("validate") || !r.err.is_empty(), "{line}");
    };
    code("simulate", 2);
    code("compare scenarios/shared-vans.toml --plans base --seeds 5..5 --out $D/x", 2);
    code("validate $D/bad.toml", 3);
    code("simulate $D/new.toml --out $D/x", 4);
    code("simulate scenarios/none.toml --out $D/x", 5);
    code("compare scenarios/shared-vans.toml --plans base,nothing --seeds 0..2 --out $D/x", 5);
    code("bound scenarios/no-ride.toml --out $D/x", 9);
    assert!(!d.path().join("x").exists());
    code("conflicts scenarios/shared-vans.toml --exact --node-limit 10 --out $D/few", 14);
    code("bound scenarios/cut.toml --out $D/cut", 0);
    code("bound scenarios/cut.toml --out $D/cut", 6);
    // resuming accepts the finished output
    // but not one for another scenario or a damaged one
    code("bound scenarios/cut.toml --out $D/cut --resume", 0);
    code("bound scenarios/compound.toml --out $D/cut --resume", 6);
    std::fs::write(d.path().join("cut/result.json"), "{}").unwrap();
    code("bound scenarios/cut.toml --out $D/cut --resume", 8);
}

#[test]
fn json_output_does_not_depend_on_the_thread_count() {
    let d = tempfile::tempdir().unwrap();
    let go = |threads: &str| {
        let r = lco(&split(&format!(
            "compare scenarios/shared-vans.toml --plans base,repair --seeds 0..6 --threads {threads} --offline --json --out {}/{threads}",
            d.path().display()
        )));
        assert_eq!(r.code, 0, "{}", r.err);
        r.out
    };
    let (one, many) = (go("1"), go("8"));
    assert_eq!(one, many);
    assert!(one.trim_start().starts_with('{') && one.trim_end().ends_with('}'));
}

/// the command line may not compute
/// it depends on the library and on nothing below it
#[test]
fn the_command_line_is_thin() {
    let t = read(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    let deps = t.split("[dependencies]").nth(1).unwrap().split("\n[").next().unwrap();
    let ours: Vec<&str> = deps.lines().filter(|l| l.starts_with("lco-")).collect();
    assert_eq!(ours, ["lco-engine.workspace = true"]);
}

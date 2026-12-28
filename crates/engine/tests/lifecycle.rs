//! runs and jobs through the public api only

use lco_core::event::{PersonState, SubjectKind};
use lco_core::scenario::PatchOp;
use lco_engine::api::*;
use lco_engine::replay::decode_batch;
use lco_engine::{Engine, ErrorCode, SeedRange, Trace, artifacts};
use std::time::{Duration, Instant};

fn engine() -> Engine {
    Engine::new(EngineConfig::default())
}
fn load(e: &Engine, name: &str) -> ScenarioHandle {
    e.load_dataset(&DatasetSource::Mock { name: name.into() }).unwrap().handle
}
/// the town with ten days instead of 90 minutes so there is time to interfere
fn load_long(e: &Engine) -> ScenarioHandle {
    let base = load(e, "mock-town");
    let r = serde_json::from_value(serde_json::json!({ "base": base, "horizon_s": 864_000 })).unwrap();
    e.create_scenario(&r).unwrap().handle
}
fn start(s: &ScenarioHandle) -> StartRun {
    StartRun { scenario: s.clone(), seed: None, paused: false, frame_interval_s: None, trace: Trace::Events, checkpoint_every_s: None }
}
fn finish(e: &Engine, r: &RunId) -> RunEvent {
    let last = e.subscribe(r).unwrap().last().expect("terminal event");
    assert!(last.is_terminal());
    last
}
fn code<T: std::fmt::Debug>(r: Result<T, EngineError>) -> ErrorCode {
    r.unwrap_err().code
}
fn hashless(e: &Engine, r: &RunId) -> (lco_engine::RunSummary, PersonPage) {
    (e.run_summary(r).unwrap(), e.person_outcomes(&PersonQuery { run: r.clone(), offset: 0, limit: 10_000 }).unwrap())
}
fn branch_patch() -> Vec<PatchOp> {
    #[derive(serde::Deserialize)]
    struct P {
        patch: Vec<PatchOp>,
    }
    toml::from_str::<P>(include_str!("../../../scenarios/branch.toml")).unwrap().patch
}

#[test]
fn concurrent_runs_match_sequential_ones() {
    let e = engine();
    let s = load(&e, "mock-town");
    let go = |seed| e.start_run(&StartRun { seed: Some(seed), ..start(&s) }).unwrap().run;
    let alone: Vec<_> = (0..4)
        .map(|k| {
            let r = go(k);
            finish(&e, &r);
            hashless(&e, &r)
        })
        .collect();
    let runs: Vec<_> = (0..12).map(|k| go(k % 4)).collect();
    let ids: std::collections::BTreeSet<_> = runs.iter().collect();
    assert_eq!(ids.len(), 12, "run IDs are unique");
    for (k, r) in runs.iter().enumerate() {
        assert!(matches!(finish(&e, r), RunEvent::Finished { .. }));
        assert_eq!(hashless(&e, r), alone[k % 4]);
    }
    assert_ne!(alone[0], alone[1], "seeds matter");
}

#[test]
fn pause_stops_the_clock_and_resume_changes_nothing() {
    let e = engine();
    let s = load(&e, "mock-town");
    let r = e.start_run(&start(&s)).unwrap().run;
    e.pause_run(&r).unwrap();
    e.pause_run(&r).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    let a = e.progress(&r).unwrap();
    std::thread::sleep(Duration::from_millis(60));
    let b = e.progress(&r).unwrap();
    assert_eq!((a.tick, a.state), (b.tick, RunState::Paused));
    assert!(a.tick < a.ticks);
    e.resume_run(&r).unwrap();
    finish(&e, &r);
    assert_eq!(code(e.pause_run(&r)), ErrorCode::InvalidState);
    let q = e.start_run(&start(&s)).unwrap().run;
    finish(&e, &q);
    assert_eq!(hashless(&e, &r), hashless(&e, &q));
}

#[test]
fn stepping_is_exact_and_only_while_paused() {
    let e = engine();
    let s = load(&e, "no-ride");
    let r = e.start_run(&StartRun { paused: true, ..start(&s) }).unwrap().run;
    let step = |n| e.step_run(&StepRun { run: r.clone(), ticks: n, include_frame: true });
    let one = step(1).unwrap();
    assert_eq!((one.progress.tick, one.frame.unwrap().t_s), (1, 1.0));
    assert_eq!(step(299).unwrap().progress.t_s, 300.0);
    assert_eq!(code(step(0)), ErrorCode::InvalidInput);
    e.resume_run(&r).unwrap();
    assert_eq!(code(step(1)), ErrorCode::InvalidState);
    finish(&e, &r);
    let q = e.start_run(&start(&s)).unwrap().run;
    finish(&e, &q);
    assert_eq!(hashless(&e, &r), hashless(&e, &q));

    let p = e.start_run(&StartRun { paused: true, ..start(&s) }).unwrap().run;
    let end = e.step_run(&StepRun { run: p.clone(), ticks: 100_000, include_frame: false }).unwrap();
    assert_eq!(end.progress.state, RunState::Finished);
    assert_eq!(hashless(&e, &p), hashless(&e, &q));
}

#[test]
fn cancellation_is_prompt_final_and_keeps_the_record() {
    let e = engine();
    let s = load_long(&e);
    let r = e.start_run(&start(&s)).unwrap().run;
    let events = e.subscribe(&r).unwrap();
    while e.progress(&r).unwrap().frames < 3 {
        std::thread::yield_now();
    }
    let t = Instant::now();
    e.cancel_run(&r).unwrap();
    let last = events.last().unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(last, RunEvent::Cancelled { run: r.clone() });
    assert_eq!(e.run_info(&r).unwrap().state, RunState::Cancelled);
    assert!(e.replay_frame(&r, 2).is_ok());
    assert!(!e.run_summary(&r).unwrap().finished);
    assert_eq!(code(e.resume_run(&r)), ErrorCode::InvalidState);
    e.cancel_run(&r).unwrap();
    assert_eq!(finish(&e, &r), RunEvent::Cancelled { run: r.clone() }, "late subscribers learn the outcome");
    let p = e.start_run(&StartRun { paused: true, ..start(&s) }).unwrap().run;
    e.cancel_run(&p).unwrap();
    assert!(matches!(finish(&e, &p), RunEvent::Cancelled { .. }));
}

#[test]
fn stale_foreign_and_unknown_handles_are_told_apart() {
    let (a, b) = (engine(), engine());
    let s = load(&a, "no-ride");
    let r = a.start_run(&start(&s)).unwrap().run;
    assert_eq!(code(b.progress(&r)), ErrorCode::StaleHandle);
    a.release_scenario(&s).unwrap();
    assert_eq!(code(a.start_run(&start(&s))), ErrorCode::StaleHandle);
    assert!(matches!(finish(&a, &r), RunEvent::Finished { .. }));
    a.release_run(&r).unwrap();
    for x in [code(a.progress(&r)), code(a.release_run(&r)), code(a.subscribe(&r).map(|_| ())), code(a.cancel_run(&r))] {
        assert_eq!(x, ErrorCode::StaleHandle);
    }
    let err = a.progress(&RunId("nonsense".into())).unwrap_err();
    assert_eq!((err.code, err.subject.as_deref()), (ErrorCode::NotFound, Some("nonsense")));
    let future = RunId(r.0.rsplit_once('-').unwrap().0.to_string() + "-9999");
    assert_eq!(code(a.progress(&future)), ErrorCode::StaleHandle);
}

#[test]
fn invalid_requests_are_refused_without_side_effects() {
    let e = Engine::new(EngineConfig { max_handles: 2, ..Default::default() });
    let s = load(&e, "no-ride");
    let bad = |r: StartRun| code(e.start_run(&r));
    assert_eq!(bad(StartRun { seed: Some(1 << 53), ..start(&s) }), ErrorCode::InvalidInput);
    assert_eq!(bad(StartRun { frame_interval_s: Some(0), ..start(&s) }), ErrorCode::InvalidInput);
    assert!(e.list_runs().is_empty());
    let r = e.start_run(&start(&s)).unwrap().run;
    let _second = e.start_run(&start(&s)).unwrap();
    assert_eq!(bad(start(&s)), ErrorCode::BudgetExceeded);
    finish(&e, &r);
    assert_eq!(code(e.replay_frame(&r, 1_000_000)), ErrorCode::NotFound);
    assert_eq!(code(e.replay_batch(&FrameRange { run: r.clone(), from: 0, count: 0 })), ErrorCode::InvalidInput);
    assert_eq!(code(e.replay_seek(&r, f64::NAN)), ErrorCode::NotFound);
    let q = |f: &dyn Fn(&mut CongestionQuery)| {
        let mut q = CongestionQuery { run: r.clone(), roads: vec![], from_s: None, to_s: None };
        f(&mut q);
        code(e.road_congestion(&q))
    };
    assert_eq!(q(&|q| q.roads = vec![999]), ErrorCode::NotFound);
    assert_eq!(q(&|q| q.to_s = Some(-5.0)), ErrorCode::InvalidInput);
    let t = TrajectoryQuery { run: r.clone(), households: vec!["ghost".into()], offset: 0, limit: 5 };
    assert_eq!(code(e.household_trajectories(&t)), ErrorCode::NotFound);
    assert_eq!(code(e.create_scenario(&serde_json::from_str("{}").unwrap())), ErrorCode::InvalidInput);
    assert_eq!(code(e.load_dataset(&DatasetSource::Toml { text: "schema_version = 99".into() })), ErrorCode::UnsupportedSchema);
    assert_eq!(code(e.load_dataset(&DatasetSource::File { path: "/nope/x.toml".into() })), ErrorCode::NotFound);
    let v = e.validate(&DatasetSource::Toml { text: "schema_version = 1".into() }).unwrap();
    assert!(!v.valid && !v.issues.is_empty());
    assert!(e.validate(&DatasetSource::Mock { name: "mock-town".into() }).unwrap().valid);
}

#[test]
fn replay_seeks_anywhere_and_batches_agree_with_frames() {
    let e = Engine::new(EngineConfig { keyframe_every: 7, ..Default::default() });
    let s = load(&e, "mock-town");
    let r = e.start_run(&StartRun { frame_interval_s: Some(20), ..start(&s) }).unwrap().run;
    finish(&e, &r);
    let i = e.replay_info(&r).unwrap();
    assert_eq!((i.frames, i.frame_interval_s, i.first_s, i.truncated), (271, 20.0, 0.0, false));
    assert_eq!(i.geometry_id, e.geometry(&s, Coordinates::Metres).unwrap().geometry_id);
    let all: Vec<Frame> = (0..i.frames).map(|k| e.replay_frame(&r, k).unwrap()).collect();
    for (k, f) in all.iter().enumerate() {
        assert_eq!((f.index, f.t_s), (k as u32, 20.0 * k as f64));
    }
    let total: u32 = all[0].people.values().sum();
    assert!(all.iter().all(|f| f.people.values().sum::<u32>() == total), "nobody appears or vanishes");
    let busiest = all.iter().map(|f| f.vehicles.len()).max().unwrap();
    assert!(busiest > 10, "{busiest}");
    for (from, count) in [(0, 271), (0, 1), (5, 30), (6, 2), (7, 1), (263, 8), (270, 1)] {
        let b = e.replay_batch(&FrameRange { run: r.clone(), from, count }).unwrap();
        assert_eq!(decode_batch(&b).unwrap(), all[from as usize..(from + count) as usize], "{from}+{count}");
    }
    assert_eq!(e.replay_seek(&r, 0.0).unwrap(), 0);
    assert_eq!(e.replay_seek(&r, 59.9).unwrap(), 2);
    assert_eq!(e.replay_seek(&r, 60.0).unwrap(), 3);
    assert_eq!(e.replay_seek(&r, 1e9).unwrap(), 270);
    let json = serde_json::to_vec(&all).unwrap().len();
    let bin = e.replay_batch(&FrameRange { run: r.clone(), from: 0, count: 271 }).unwrap().len();
    assert!(bin * 10 < json, "{bin} vs {json}");
}

#[test]
fn updates_carry_every_event_once() {
    let e = engine();
    let s = load(&e, "no-ride");
    let r = e.start_run(&start(&s)).unwrap().run;
    let (mut seq, mut events) = (0, vec![]);
    loop {
        let u = e.updates_since(&UpdatesSince { run: r.clone(), since_seq: seq, limit: Some(7) }).unwrap();
        assert!(!u.gap);
        seq = u.next_seq;
        events.extend(u.events);
        if !u.more && u.state.is_terminal() {
            break;
        }
    }
    for w in events.windows(2) {
        assert_eq!(w[1].seq, w[0].seq + 1);
    }
    let last = lco_sim::replay_events(&events).unwrap();
    for p in hashless(&e, &r).1.items {
        assert_eq!(last[&p.person], p.state);
    }

    // a small buffer reports the gap instead of hiding it
    let e = Engine::new(EngineConfig { max_events: 5, ..Default::default() });
    let s = load(&e, "no-ride");
    let r = e.start_run(&start(&s)).unwrap().run;
    finish(&e, &r);
    let u = e.updates_since(&UpdatesSince { run: r, since_seq: 0, limit: None }).unwrap();
    assert!(u.gap && u.events.len() == 5);
}

#[test]
fn progress_channel_is_bounded_and_always_ends() {
    let e = Engine::new(EngineConfig { channel_capacity: 2, ..Default::default() });
    let s = load(&e, "mock-town");
    let r = e.start_run(&StartRun { paused: true, ..start(&s) }).unwrap().run;
    let lazy = e.subscribe(&r).unwrap();
    for _ in 0..20 {
        e.resume_run(&r).unwrap();
        e.pause_run(&r).unwrap();
        assert!(lazy.buffered() <= 2);
    }
    drop(e.subscribe(&r).unwrap());
    e.resume_run(&r).unwrap();
    finish(&e, &r);
    assert!(lazy.buffered() <= 2);
    assert!(matches!(lazy.last(), Some(RunEvent::Finished { .. })));
}

#[test]
fn branches_leave_the_parent_alone() {
    let e = engine();
    let s = load(&e, "no-ride");
    let r = e.start_run(&start(&s)).unwrap().run;
    finish(&e, &r);
    let before = hashless(&e, &r);
    let go = |at_s, patch| {
        let b = e.branch_run(&BranchRun { run: r.clone(), at_s, patch, paused: false }).unwrap();
        assert_eq!((b.start_s, b.parent.as_ref()), (f64::from(at_s), Some(&r)));
        assert!(matches!(finish(&e, &b.run), RunEvent::Finished { .. }));
        b.run
    };
    // an empty patch reproduces the suffix and its frames
    let same = go(330, vec![]);
    assert_eq!(hashless(&e, &same), before);
    let tail = |r: &RunId, t: f64| {
        let k = e.replay_seek(r, t).unwrap();
        let mut f = e.replay_frame(r, k).unwrap();
        f.index = 0;
        f
    };
    assert_eq!(tail(&same, 400.0), tail(&r, 400.0));
    assert_eq!(code(e.replay_seek(&same, 100.0)), ErrorCode::NotFound);
    let rescued = go(60, branch_patch());
    let s2 = e.run_summary(&rescued).unwrap();
    assert_eq!((before.0.persons.accepted, s2.persons.accepted, s2.persons.total), (20, 24, 24));
    assert_eq!(hashless(&e, &r), before);
    let refuse = |at_s, patch| code(e.branch_run(&BranchRun { run: r.clone(), at_s, patch, paused: false }));
    assert_eq!(refuse(99_999, vec![]), ErrorCode::InvalidInput);
    assert_eq!(refuse(60, vec![PatchOp::RemoveVehicle { id: "ghost".into() }]), ErrorCode::NotFound);
}

#[test]
fn trajectories_and_congestion_describe_the_same_traffic() {
    let e = engine();
    let s = load(&e, "mock-town");
    let g = e.geometry(&s, Coordinates::Metres).unwrap();
    let r = e.start_run(&start(&s)).unwrap().run;
    finish(&e, &r);
    let page = |offset, limit| e.household_trajectories(&TrajectoryQuery { run: r.clone(), households: vec![], offset, limit }).unwrap();
    let all = page(0, 1000);
    assert_eq!(all.total as usize, all.items.len());
    assert_eq!(page(10, 3).items, all.items[10..13]);
    let mut used = std::collections::BTreeSet::new();
    let exits: Vec<u32> = g.portals.iter().map(|p| p.road).collect();
    for h in &all.items {
        for v in h.vehicles.iter().filter(|v| !v.path.is_empty()) {
            assert!(v.path.windows(2).all(|w| w[0].enter_s < w[1].enter_s));
            for w in v.path.windows(2) {
                let end = |k: usize, r: u32| g.roads[r as usize].line[k * (g.roads[r as usize].line.len() - 1)];
                assert_eq!(end(1, w[0].road), end(0, w[1].road), "roads connect");
            }
            used.extend(v.path.iter().map(|p| p.road));
            let crossed = h.persons.iter().any(|p| v.riders.contains(&p.person) && p.crossed_s.is_some());
            assert_eq!(crossed, exits.contains(&v.path.last().unwrap().road) && crossed);
        }
    }
    assert!(used.len() > 20);

    let c = e.road_congestion(&CongestionQuery { run: r.clone(), roads: vec![], from_s: None, to_s: None }).unwrap();
    let busy: std::collections::BTreeSet<u32> = c.roads.iter().map(|x| x.road).collect();
    assert!(used.is_subset(&busy));
    for x in &c.roads {
        assert_eq!((x.speed_mps.len(), x.mean_vehicles.len()), (c.bin_start_s.len(), c.bin_start_s.len()));
        for (v, n) in x.relative_speed.iter().zip(&x.mean_vehicles) {
            assert_eq!(v.is_none(), *n == 0.0);
            // cars enter roads on whole ticks so one 18.2 s crossing may be a tick short
            assert!(v.is_none_or(|v| (0.0..=18.2 / 17.2).contains(&v)), "{v:?}");
        }
    }
    let some =
        e.road_congestion(&CongestionQuery { run: r, roads: vec![c.roads[0].road], from_s: Some(900.0), to_s: Some(1800.0) }).unwrap();
    assert_eq!(some.bin_start_s, [900.0]);
}

#[test]
fn geometry_is_static_and_available_in_degrees() {
    let e = engine();
    let s = load(&e, "mock-town");
    let (m, d) = (e.geometry(&s, Coordinates::Metres).unwrap(), e.geometry(&s, Coordinates::LonLat).unwrap());
    assert_eq!(m.geometry_id, d.geometry_id);
    let [w, so, ea, no] = d.bounds.unwrap();
    assert!((-120.0..-119.0).contains(&w) && ea - w < 0.03 && (32.5..33.5).contains(&so) && no > so);
    let f = e.fire_progression(&s, Coordinates::Metres).unwrap();
    assert!(f.closes_roads && f.observations.len() == 4);
    assert!(f.observations.windows(2).all(|w| w[0].observed_s <= w[1].observed_s));
    assert!(!f.roads.is_empty() && f.roads.iter().all(|x| (x.road as usize) < m.roads.len()));
    // a schematic network has no place on earth
    let local = load(&e, "no-ride");
    assert_eq!(code(e.geometry(&local, Coordinates::LonLat)), ErrorCode::InvalidInput);
    // changing demand keeps the map and frames never contain geometry
    let derived = e
        .create_scenario(&CreateScenario {
            base: Some(s.clone()),
            definition: None,
            id: None,
            title: None,
            interventions: vec!["second-van".into()],
            patch: vec![PatchOp::Compliance { value: 1.0 }],
            horizon_s: None,
            deadline_s: None,
        })
        .unwrap();
    assert_eq!(derived.vehicles, 2);
    assert_eq!(e.geometry(&derived.handle, Coordinates::Metres).unwrap().geometry_id, m.geometry_id);
}

#[test]
fn jobs_run_in_the_background_and_can_be_cancelled() {
    let e = engine();
    let s = load(&e, "shared-vans");
    let wait = |r: &JobRequest| {
        let j = e.start_job(r).unwrap().job;
        while e.job_info(&j).unwrap().state == JobState::Running {
            std::thread::sleep(Duration::from_millis(2));
        }
        (e.job_info(&j).unwrap(), e.job_result(&j))
    };
    let seeds = SeedRange::new(0, 10).unwrap();
    let (i, r) = wait(&JobRequest::Compare(CompareRequest { scenario: s.clone(), plans: vec!["base".into(), "repair".into()], seeds }));
    assert_eq!((i.state, i.done, i.total), (JobState::Finished, 20, 20));
    let JobResult::Compare(c) = r.unwrap() else { panic!() };
    assert_eq!(
        c,
        e.compare_scenarios(
            &CompareRequest { scenario: s.clone(), plans: vec!["base".into(), "repair".into()], seeds },
            lco_engine::Control::none()
        )
        .unwrap()
    );
    let (_, r) = wait(&JobRequest::Conflicts(ConflictRequest { scenario: s.clone(), node_limit: None, total_limit: None, replay: true }));
    assert!(matches!(r.unwrap(), JobResult::Conflicts(_)));
    // the wrong scenario fails the job but not the engine
    let (i, r) = wait(&JobRequest::Certificate(CertificateRequest { scenario: s.clone(), problem: CertificateProblem::Cut }));
    assert_eq!((i.state, code(r)), (JobState::Failed, ErrorCode::MissingData));

    let town = load(&e, "mock-town");
    let big = JobRequest::Ensemble(EnsembleRequest { scenario: town, seeds: SeedRange::new(0, 5000).unwrap() });
    let j = e.start_job(&big).unwrap().job;
    assert_eq!(code(e.job_result(&j)), ErrorCode::InvalidState);
    e.cancel_job(&j).unwrap();
    let t = Instant::now();
    while e.job_info(&j).unwrap().state == JobState::Running {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(e.job_info(&j).unwrap().state, JobState::Cancelled);
    e.release_job(&j).unwrap();
    assert_eq!(code(e.job_info(&j)), ErrorCode::StaleHandle);
}

#[test]
fn certificate_of_the_road_fixture() {
    let e = engine();
    let s = load(&e, "cut");
    let c = e.feasibility_certificate(&CertificateRequest { scenario: s, problem: CertificateProblem::Cut }).unwrap();
    assert!(c.independently_verified);
    assert_eq!((c.certificate.demand, c.certificate.max_flow, c.certificate.demand - c.certificate.max_flow), (12, 8, 4));
}

#[test]
fn exports_are_complete_checked_and_never_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("out").display().to_string();
    let e = engine();
    let s = load(&e, "no-ride");
    let r = e.start_run(&StartRun { trace: Trace::Full, ..start(&s) }).unwrap().run;
    let ask = ExportRun { run: r.clone(), directory: dir.clone() };
    let early = e.export_run(&ask);
    if let Err(x) = &early {
        assert_eq!(x.code, ErrorCode::InvalidState);
        finish(&e, &r);
        e.export_run(&ask).unwrap();
    }
    assert_eq!(code(e.export_run(&ask)), ErrorCode::AlreadyExists);

    let out = std::path::Path::new(&dir);
    lco_core::io::verify_dir(out).unwrap();
    for f in [
        "summary.json",
        "manifest.json",
        "events.jsonl.zst",
        "detectors.csv",
        "queue_profiles.csv",
        "persons.csv",
        "trips.json",
        "unresolved.csv",
        "metrics.csv",
        "report.md",
        "scenario.toml",
    ] {
        assert!(out.join(f).is_file(), "{f}");
    }
    let ev = artifacts::read_events(&out.join("events.jsonl.zst")).unwrap();
    assert!(ev.iter().any(|x| x.kind == SubjectKind::Vehicle));
    let last = lco_sim::replay_events(&ev).unwrap();
    assert_eq!(last.values().filter(|s| **s == PersonState::Accepted).count(), 20);
    assert!(std::fs::read_to_string(out.join("report.md")).unwrap().contains(lco_engine::DISCLAIMER));
    let again = e.load_dataset(&DatasetSource::File { path: dir }).unwrap();
    assert_eq!(again.content_sha256, e.scenario_info(&s).unwrap().content_sha256);
}

#[test]
fn released_runs_free_their_memory_and_threads() {
    let e = Engine::new(EngineConfig { max_handles: 4, ..Default::default() });
    let s = load(&e, "mock-town");
    for k in 0..40 {
        let r = e.start_run(&StartRun { seed: Some(k), paused: k % 3 == 0, ..start(&s) }).unwrap().run;
        let sub = e.subscribe(&r).unwrap();
        if k % 3 == 1 {
            std::thread::sleep(Duration::from_millis(3));
        }
        e.release_run(&r).unwrap();
        assert!(sub.last().is_some_and(|x| x.is_terminal()));
    }
    assert!(e.list_runs().is_empty());
    // dropping the engine stops its runs and returns only when the workers are gone
    let r = e.start_run(&start(&s)).unwrap().run;
    let sub = e.subscribe(&r).unwrap();
    drop(e);
    assert!(sub.last().is_some_and(|x| x.is_terminal()));
}

#[test]
fn readers_do_not_starve_while_a_run_computes() {
    let e = engine();
    let s = load(&e, "mock-town");
    let r = e.start_run(&start(&s)).unwrap().run;
    let mut worst = Duration::ZERO;
    while !e.run_info(&r).unwrap().state.is_terminal() {
        let t = Instant::now();
        e.progress(&r).unwrap();
        hashless(&e, &r);
        worst = worst.max(t.elapsed());
    }
    assert!(worst < Duration::from_millis(1500), "{worst:?}");
}

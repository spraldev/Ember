//! the studio's operations against the real engine without a window

use ember::place;
use ember::studio;
use ember::town::{self, Facility, Settings};
use lco_engine::api::*;
use lco_engine::{DISCLAIMER, Engine, ErrorCode, RunSummary};
use serde_json::{Value, json};
use std::time::Duration;

fn engine() -> Engine {
    Engine::new(EngineConfig { worker_threads: 4, ..Default::default() })
}

/// the map that ships with the app so no test needs the network
fn altadena() -> Settings {
    Settings::of(&place::open(place::HOME).unwrap())
}
fn small() -> Settings {
    Settings { people: 6000, need: 300, ..altadena() }
}

fn wait(engine: &Engine, run: &RunId) -> RunSummary {
    let stream = engine.subscribe(run).unwrap();
    loop {
        match stream.recv_timeout(Duration::from_secs(120)).expect("the run ends") {
            RunEvent::Finished { summary, .. } => return summary,
            RunEvent::Failed { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
}

fn start(engine: &Engine, s: &Settings) -> (RunId, RunSummary) {
    let info = studio::load(engine, s).unwrap().info;
    let r = json!({ "scenario": info.handle, "frame_interval_s": 10, "trace": "events" });
    let run: RunInfo = serde_json::from_value(engine.call("start_run", r).unwrap()).unwrap();
    let summary = wait(engine, &run.run);
    (run.run, summary)
}

#[test]
fn every_start_time_builds_a_valid_labelled_synthetic_town() {
    let engine = engine();
    for time in 0..3 {
        let l = studio::load(&engine, &Settings { time, ..altadena() }).unwrap();
        assert_eq!(l.info.persons_at_risk, l.counts.in_area);
        assert_eq!(l.info.disclaimer, DISCLAIMER);
        assert!(l.info.label.to_lowercase().contains("synthetic"), "{}", l.info.label);
        assert_eq!(l.info.plans.len(), 8, "base, six projects and the selection: {:?}", l.info.plans);
        assert_eq!(l.counts.at_school > 0, time == 1);
    }
}

#[test]
fn same_settings_give_the_same_run_and_everyone_is_accounted_for() {
    let engine = engine();
    let ((_, a), (_, b)) = (start(&engine, &small()), start(&engine, &small()));
    assert_eq!(a, b);
    let everyone: u32 = a.states.values().sum();
    assert_eq!(everyone, a.persons.total);
    assert!(a.persons.accepted_by_deadline > a.persons.total / 2, "{a:?}");
}

#[test]
fn settings_out_of_range_are_refused_in_words() {
    for (s, word) in [
        (Settings { people: 5, ..small() }, "Residents"),
        (Settings { date: "2025-02-30".into(), ..small() }, "date"),
        (Settings { wind: f64::NAN, ..small() }, "Wind"),
        (Settings { points: vec![], ..small() }, "Fires"),
        (Settings { points: vec![[-10.0, 50.0]], ..small() }, "inside the area"),
        (Settings { place: "../../etc/passwd".into(), ..small() }, "not on this Mac"),
        (
            Settings {
                imports: vec![Facility {
                    name: "X".into(),
                    residents: 90,
                    trips: 40,
                    provider: String::new(),
                    arrival: String::new(),
                    pickup: String::new(),
                    destination: String::new(),
                    boarding: 9,
                    staff: 2,
                }],
                ..small()
            },
            "trips",
        ),
    ] {
        let e = studio::preview(&s).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidInput);
        assert!(e.message.contains(word), "{}", e.message);
    }
    let e = studio::call(&engine(), "preview", json!({ "wnid": 3 })).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidInput);
}

#[test]
fn fire_only_grows_and_responds_to_the_controls() {
    let far = |s: &Settings| {
        let at = s.points[0];
        town::fire(s)
            .unwrap()
            .iter()
            .map(|f| f.rings.iter().flatten().map(|p| (p[0] - at[0]).hypot(p[1] - at[1])).fold(0.0, f64::max))
            .collect::<Vec<_>>()
    };
    let calm = far(&Settings { wind: 5.0, ..small() });
    let windy = far(&Settings { wind: 70.0, ..small() });
    let wet = far(&Settings { wind: 70.0, fuel: 25.0, ..small() });
    assert!(windy.is_sorted());
    assert!(windy.last() > calm.last() && windy.last() > wet.last());
}

#[test]
fn wind_carries_the_fire_away_from_where_it_blows() {
    let drift = |s: &Settings| {
        let ring = town::fire(s).unwrap().pop().unwrap().rings.concat();
        let n = ring.len() as f64;
        ring.iter().fold([0.0, 0.0], |a, p| [a[0] + (p[0] - 4000.0) / n, a[1] + (p[1] - 2500.0) / n])
    };
    let s = |dir| Settings { points: vec![[4000.0, 2500.0]], dir, wind: 25.0, fuel: 6.0, ..small() };
    assert!(drift(&s(0))[1] > 50.0, "a north wind drives it south");
    assert!(drift(&s(2))[0] < -50.0, "an east wind drives it west");
    let turned = Settings { shift: 5, shift_angle: 270.0, ..s(2) };
    assert!(drift(&turned)[0] > drift(&s(2))[0] + 50.0, "the shift turns it back east");
}

#[test]
fn a_wind_shift_is_the_direction_it_names() {
    let base = Settings { points: vec![[4000.0, 2500.0]], dir: 2, wind: 25.0, fuel: 6.0, ..small() };
    let notes = |s: &Settings| studio::preview(s).unwrap().notes;
    let calm = town::fire(&base).unwrap();
    let to = |shift_angle: f64| Settings { shift: 40, shift_angle, ..base.clone() };
    // 90 to 90 and every full turn of it give the same fire and a note that says so
    for same in [90.0, 450.0, -270.0, 90.4] {
        assert_eq!(notes(&to(same)).len(), 1, "{same}");
        assert_eq!(town::fire(&to(same)).unwrap(), calm, "{same}");
    }
    assert_eq!(town::fire(&to(270.0)).unwrap(), town::fire(&to(-90.0)).unwrap(), "both are a west wind");
    // across north 350 and 10 are 20 degrees apart while 359.7 and 0 are the same
    let north = |shift_angle| Settings { dir: 0, ..to(shift_angle) };
    assert_eq!((notes(&north(359.7)).len(), notes(&north(350.0)).len(), notes(&north(360.0)).len()), (1, 0, 1));
    let turned = town::fire(&to(270.0)).unwrap();
    assert!(notes(&to(270.0)).is_empty());
    for (a, b) in calm.iter().zip(&turned) {
        if a.t_s <= 40 * 60 {
            assert_eq!(a, b, "T+{}", a.t_s / 60);
        }
    }
    assert_ne!(calm.last(), turned.last());
    // too late to matter at the end of the simulated period
    // no wind means it does not matter either
    let late = Settings { shift: 120, ..to(270.0) };
    assert_eq!((town::fire(&late).unwrap(), notes(&late).len()), (calm.clone(), 1));
    assert_eq!(notes(&Settings { wind: 0.0, ..to(270.0) }).len(), 1);
}

#[test]
fn a_second_wind_shift_keeps_the_first() {
    let one = Settings { points: vec![[4000.0, 2500.0]], dir: 2, wind: 25.0, shift: 40, shift_angle: 270.0, ..small() };
    let two = Settings { later_shifts: vec![town::WindShift { min: 70, angle: 0.0 }], ..one.clone() };
    let (a, b) = (town::fire(&one).unwrap(), town::fire(&two).unwrap());
    for (x, y) in a.iter().zip(&b).filter(|(x, _)| x.t_s <= 70 * 60) {
        assert_eq!(x, y, "T+{}", x.t_s / 60);
    }
    assert_ne!(a.last(), b.last());
    // compared with the wind of that moment and not with the wind at the start
    let back = Settings { later_shifts: vec![town::WindShift { min: 70, angle: 270.0 }], ..one };
    assert_eq!(studio::preview(&back).unwrap().notes.len(), 1);
}

#[test]
fn every_place_starts_with_a_shift_that_would_matter() {
    let s = Settings { shift: 40, ..altadena() };
    assert!(studio::preview(&s).unwrap().notes.is_empty(), "wind from {}, then {}", s.dir * 45, s.shift_angle);
}

#[test]
fn later_ignitions_embers_and_drawings_shape_the_fire() {
    let rings = |s: &Settings| town::fire(s).unwrap().iter().map(|f| f.rings.len()).collect::<Vec<_>>();
    let two = Settings { points: vec![small().points[0], [1500.0, 700.0]], ..small() };
    assert_eq!(rings(&two)[0], 2);
    let one = town::fire(&small()).unwrap();
    let embers = town::fire(&Settings { spot: true, ..small() }).unwrap();
    assert_ne!(one, embers);
    assert_eq!(embers, town::fire(&Settings { spot: true, ..small() }).unwrap(), "same seed, same embers");
    let square = Settings { poly: vec![[5000.0, 500.0], [6000.0, 500.0], [6000.0, 1500.0], [5000.0, 1500.0]], ..small() };
    let first = town::fire(&square).unwrap()[0].rings.concat();
    let span = |i: usize| (first.iter().map(|p| p[i]).fold(f64::MAX, f64::min), first.iter().map(|p| p[i]).fold(f64::MIN, f64::max));
    for (got, want) in [(span(0).0, 5000.0), (span(0).1, 6000.0), (span(1).0, 500.0), (span(1).1, 1500.0)] {
        assert!((got - want).abs() < 55.0, "{got} instead of {want}");
    }
}

#[test]
fn a_self_crossing_drawing_still_loads() {
    let bow = vec![[5000.0, 500.0], [6000.0, 1500.0], [6000.0, 500.0], [5000.0, 1500.0]];
    studio::load(&engine(), &Settings { poly: bow, ..small() }).unwrap();
}

#[test]
fn every_disruption_changes_what_follows_and_nothing_before() {
    let engine = engine();
    let (base, before) = start(&engine, &small());
    let at_s = 600;
    let frame = |run: &RunId, t_s: f64| {
        let index = engine.replay_seek(run, t_s).unwrap();
        engine.replay_frame(run, index).unwrap()
    };
    for (trouble, name) in [
        (json!({ "kind": "van_out", "nth": 2 }), "Van 3 unavailable"),
        (json!({ "kind": "bus_late", "nth": 0 }), "Bus 12 late"),
        (json!({ "kind": "exit_closed", "exit": 4 }), "Lincoln Avenue exit closed"),
        (json!({ "kind": "notice_late", "nth": 1 }), "Notice 10 min late"),
    ] {
        let r = studio::call(&engine, "disrupt", json!({ "run": base, "place": place::HOME, "atS": at_s, "troubles": [trouble] })).unwrap();
        assert_eq!(r["names"], json!([name]));
        let run: RunInfo = serde_json::from_value(r["run"].clone()).unwrap();
        assert_eq!((run.start_s, run.parent.as_ref()), (600.0, Some(&base)));
        let after = wait(&engine, &run.run);
        assert_ne!(after, before, "{name} changed nothing");
        // the branch starts from exactly the people its parent had
        assert_eq!(frame(&run.run, 600.0).people, frame(&base, 600.0).people, "{name}");
        if name.starts_with("Lincoln") {
            assert!(after.persons_crossed <= before.persons_crossed);
        }
    }
    let gone = json!({ "run": base, "place": place::HOME, "atS": at_s, "troubles": [{ "kind": "van_out", "nth": 90 }] });
    assert_eq!(studio::call(&engine, "disrupt", gone).unwrap_err().message, "No van left to take away");
}

#[test]
fn a_second_disruption_does_not_rewrite_the_past() {
    let engine = engine();
    let loaded = studio::load(&engine, &small()).unwrap();
    let ask = json!({ "scenario": loaded.info.handle, "frame_interval_s": 10, "checkpoint_every_s": 60 });
    let base: RunInfo = serde_json::from_value(engine.call("start_run", ask).unwrap()).unwrap();
    wait(&engine, &base.run);
    let people = |run: &RunId, t_s: f64| engine.replay_frame(run, engine.replay_seek(run, t_s).unwrap()).unwrap().people;
    let hit = |run: &RunId, at_s: u32, troubles: Value| {
        let r = studio::call(&engine, "disrupt", json!({ "run": run, "place": place::HOME, "atS": at_s, "troubles": troubles }))?;
        let run: RunInfo = serde_json::from_value(r["run"].clone()).unwrap();
        wait(&engine, &run.run);
        Ok::<RunInfo, lco_engine::EngineError>(run)
    };
    let (late, van) = (json!({ "kind": "notice_late", "nth": 1 }), json!({ "kind": "van_out", "nth": 0 }));
    let first = hit(&base.run, 1200, json!([late, van])).unwrap();
    assert_eq!(people(&first.run, 1200.0), people(&base.run, 1200.0));
    let second = hit(&first.run, 1500, json!([{ "kind": "exit_closed", "exit": 4 }])).unwrap();
    assert_eq!(people(&second.run, 1500.0), people(&first.run, 1500.0));
    assert_ne!(people(&second.run, 1500.0), people(&base.run, 1500.0));
    // the library cannot do this one so it is refused rather than answered wrongly
    assert!(hit(&first.run, 1200, json!([van])).unwrap_err().message.contains("same minute"));
}

#[test]
fn a_blocked_road_closes_both_directions() {
    let engine = engine();
    let (base, _) = start(&engine, &small());
    let sc = engine.scenario_definition(&engine.run_info(&base).unwrap().scenario).unwrap();
    let road =
        sc.edge.iter().position(|e| e.name == "North Lake Avenue" && sc.edge.iter().any(|x| x.from == e.to && x.to == e.from)).unwrap();
    let r = studio::call(
        &engine,
        "disrupt",
        json!({ "run": base, "place": place::HOME, "atS": 60, "troubles": [{ "kind": "road_blocked", "road": road }, { "kind": "road_blocked", "road": road }] }),
    );
    let run: RunInfo = serde_json::from_value(r.unwrap()["run"].clone()).unwrap();
    wait(&engine, &run.run);
    let frame = engine.replay_frame(&run.run, engine.replay_seek(&run.run, 120.0).unwrap()).unwrap();
    let e = &sc.edge[road];
    let back = sc.edge.iter().position(|x| x.from == e.to && x.to == e.from).unwrap();
    assert!(frame.closed_roads.contains(&(road as u32)) && frame.closed_roads.contains(&(back as u32)));
}

#[test]
fn zones_and_vehicles_agree_with_the_run() {
    let engine = engine();
    let (run, summary) = start(&engine, &small());
    let zones = studio::zones(&engine, &run).unwrap();
    assert_eq!(zones.iter().map(|z| z.people).sum::<u32>(), summary.persons.total);
    assert_eq!(zones.iter().map(|z| z.on_time).sum::<u32>(), summary.persons.accepted_by_deadline);
    let q = TrajectoryQuery { run: run.clone(), households: town::FOLLOWED.map(String::from).to_vec(), offset: 0, limit: 3 };
    let page = engine.household_trajectories(&q).unwrap();
    assert_eq!(page.items.len(), 3);
    let car = page.items.iter().flat_map(|h| h.vehicles.iter().map(move |v| (h, v.vehicle))).next().expect("one of them drives");
    assert_eq!(studio::vehicle_household(&engine, &run, car.1).unwrap().unwrap().household, car.0.household);
    assert!(studio::vehicle_household(&engine, &run, u32::MAX).unwrap().is_none());
}

#[test]
fn every_household_is_in_exactly_one_group() {
    let engine = engine();
    let s = Settings { chosen: 0b111, ..small() };
    let base = studio::load(&engine, &s).unwrap().info;
    let ids: Vec<_> = (1..=3).map(|i| format!("project-{i}")).collect();
    let plan = engine.call("create_scenario", json!({ "base": base.handle, "interventions": ids })).unwrap();
    let run = |scenario: &Value| {
        let r: RunInfo = serde_json::from_value(
            engine.call("start_run", json!({ "scenario": scenario, "frame_interval_s": 600, "trace": "none" })).unwrap(),
        )
        .unwrap();
        let summary = wait(&engine, &r.run);
        (r.run, summary)
    };
    let ((a, sa), (b, sb)) = (run(&json!(base.handle)), run(&plan["handle"]));
    let g = studio::households(&engine, &a, &b).unwrap();
    assert_eq!(g.iter().map(|x| x.people).sum::<u32>(), sa.persons.total);
    assert_ne!(sa.persons.accepted, sb.persons.accepted, "the projects change something here");
    assert!(g[0].households > 0);
    // household 1842 gets no special treatment
    // its group follows from its own two outcomes
    let of = |run: &RunId, h: &str| {
        engine
            .household_trajectories(&TrajectoryQuery { run: run.clone(), households: vec![h.into()], offset: 0, limit: 1 })
            .unwrap()
            .items
            .remove(0)
            .persons
    };
    for x in &g {
        for h in x.ids.iter().take(25) {
            let (p, q) = (of(&a, h), of(&b, h));
            let on = |p: &[lco_sim::PersonOutcome]| p.iter().filter(|p| p.accepted_s.is_some() && !p.missed_deadline).count();
            let out = |p: &[lco_sim::PersonOutcome]| p.iter().filter(|p| p.accepted_s.is_some()).count();
            match x.change {
                studio::Change::Improved => assert!((on(&q), out(&q)) >= (on(&p), out(&p)), "{h}"),
                studio::Change::Worsened => assert!((on(&q), out(&q)) <= (on(&p), out(&p)), "{h}"),
                studio::Change::StillUnserved => assert!(out(&p) == out(&q) && out(&p) < p.len(), "{h}"),
                studio::Change::Unchanged => assert!(out(&p) == p.len() && out(&q) == q.len(), "{h}"),
            }
        }
    }
    let same = studio::households(&engine, &a, &a).unwrap();
    assert_eq!((same[0].households, same[1].households), (0, 0), "a run compared with itself");
    let other: RunInfo = serde_json::from_value(
        engine.call("start_run", json!({ "scenario": base.handle, "seed": s.seed + 1, "frame_interval_s": 600, "trace": "none" })).unwrap(),
    )
    .unwrap();
    wait(&engine, &other.run);
    assert!(studio::households(&engine, &a, &other.run).is_err(), "different seeds are not a pair");
}

#[test]
fn capacity_never_rises_with_a_later_order() {
    let engine = engine();
    let c = studio::capacity_curve(&engine, &Settings { people: 100_000, ..altadena() }).unwrap();
    assert_eq!(c.last().unwrap().delay_min, studio::CURVE_MAX_MIN);
    assert!(c.iter().all(|p| p.verified && p.most <= p.demand && p.demand == c[0].demand));
    assert!(c.windows(2).all(|w| w[0].most >= w[1].most));
    assert!(c.last().unwrap().most < c[0].demand, "{c:?}");
    assert!(engine.list_scenarios().is_empty(), "helper scenarios are released");
}

/// cars whose bound is limited by when they are ready or by the exits or not at all
#[test]
fn the_bound_says_what_it_consists_of() {
    let engine = engine();
    let at = |s: &Settings, delay: u32| studio::curve_point(&engine, s, delay).unwrap();
    // as shipped with 0 and 40 and 60 minutes of delay
    // then so late and quick that everyone sets off in the last minutes
    // then the same with more people than live there
    let hasty = Settings { prep: 2, ..altadena() };
    let crowd = Settings { people: 100_000, ..hasty.clone() };
    let points: Vec<_> = std::thread::scope(|s| {
        let h: Vec<_> = [(altadena(), 0), (altadena(), 40), (altadena(), 60), (hasty, 75), (crowd, 75)]
            .map(|(x, d)| {
                let at = &at;
                s.spawn(move || at(&x, d))
            })
            .into_iter()
            .collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for p in &points {
        assert!(p.verified);
        assert_eq!(p.parts.iter().map(|x| x.cars).sum::<u64>(), p.most, "the parts of a cut add up to the bound: {p:?}");
        assert_eq!(p.claim == studio::Claim::Shortfall, p.most < p.demand);
        assert!(p.ready_too_late <= p.demand - p.most, "a car that is not ready in time cannot be in the bound");
        // names and exits on the map belong to the cut or are absent
        assert_eq!(p.exits.is_empty(), p.parts.iter().all(|x| x.kind != "exit"), "{p:?}");
        assert_eq!(p.cut.is_empty(), p.parts.iter().all(|x| x.kind != "exit" && x.kind != "street"), "{p:?}");
    }

    let kinds = |i: usize| points[i].parts.iter().map(|x| x.kind).collect::<Vec<_>>();
    // everyone fits so the cut is the cars themselves and nothing is short
    for i in [0, 1] {
        assert_eq!((points[i].claim, kinds(i)), (studio::Claim::Open, vec!["ready"]));
    }
    // the order comes so late that some are not even ready
    // no street or exit is to blame
    let p = &points[2];
    assert_eq!((p.claim, kinds(2), p.demand - p.most), (studio::Claim::Shortfall, vec!["ready"], p.ready_too_late));
    assert!(p.ready_too_late > 0 && p.cut.is_empty());
    // everybody is ready but the exits cannot pass them in the minutes that are left
    assert_eq!((points[3].claim, kinds(3), points[3].ready_too_late), (studio::Claim::Shortfall, vec!["ready", "exit"], 0));
    assert_eq!((points[4].claim, kinds(4), points[4].ready_too_late), (studio::Claim::Shortfall, vec!["exit"], 0));
    assert!(studio::curve_point(&engine, &altadena(), 500).is_err());
}

fn exercise(engine: &Engine, ask: Value) -> Value {
    studio::call(engine, "exercise", ask).unwrap()
}
fn run_of(engine: &Engine, name: &str, request: Value, from_studio: bool) -> (RunId, RunSummary) {
    let v = if from_studio { studio::call(engine, name, request) } else { engine.call(name, request) };
    let info: RunInfo = serde_json::from_value(v.unwrap()).unwrap();
    let summary = wait(engine, &info.run);
    (info.run, summary)
}

/// the same scenario and seed and patch and second as the command line uses
#[test]
fn a_van_changes_who_arrives_and_not_how_many_cars_leave() {
    let engine = engine();
    let x = exercise(&engine, json!({ "id": "no-ride" }));
    let (base, a) = run_of(&engine, "start_run", json!({ "scenario": x["info"]["handle"], "checkpoint_every_s": 60 }), false);
    let (plan, b) = run_of(&engine, "rescue", json!({ "run": base, "atS": 300 }), true);
    assert_eq!(a.seed, 7);
    for s in [&a, &b] {
        assert_eq!((s.civilian_cars_crossed, s.civilian_cars, s.persons.total), (10, 10, 24));
    }
    assert_eq!((a.persons.accepted, b.persons.accepted), (20, 24));
    let people = |run: &RunId| engine.person_outcomes(&PersonQuery { run: run.clone(), offset: 0, limit: 100 }).unwrap().items;
    let (before, after) = (people(&base), people(&plan));
    let mut changed = 0;
    for (p, q) in before.iter().zip(&after) {
        assert_eq!((&p.person, p.ready_s), (&q.person, q.ready_s));
        if p.request.is_some() {
            changed += 1;
            assert!(p.departed_s.is_none() && p.accepted_s.is_none());
            assert!(q.departed_s.unwrap() >= 300.0 && q.accepted_s > q.departed_s);
        } else {
            assert_eq!(p, q, "somebody with a car is not affected");
        }
    }
    assert_eq!(changed, 4);
}

#[test]
fn the_shared_fleet_is_solved_again_for_every_change() {
    let engine = engine();
    let served = |ask: Value| {
        let x = exercise(&engine, ask);
        let r = json!({ "scenario": x["info"]["handle"], "node_limit": 1_000_000, "replay": true });
        let r: ConflictRequest = serde_json::from_value(r).unwrap();
        let c = engine.detect_conflicts(&r, lco_engine::Control::none()).unwrap();
        // the simulated dispatcher never beats what was proven possible
        assert!(c.replays[0].in_time <= c.joint_schedule.persons_served);
        assert_ne!(c.joint_proof, lco_engine::fleet::Proof::Open);
        c.joint_schedule.persons_served
    };
    let base = json!({ "id": "shared-vans" });
    assert_eq!(served(base.clone()), 8);
    let with = |k: &str, v: u32| {
        let mut x = base.clone();
        x[k] = v.into();
        x
    };
    assert_eq!(served(with("drivers", 8)), 8, "drivers without vans");
    assert_eq!(served(with("vans", 6)), 8, "vans without drivers");
    assert_eq!(served(json!({ "id": "shared-vans", "vans": 5, "drivers": 5 })), 10);
    assert_eq!(served(json!({ "id": "shared-vans", "vans": 6, "drivers": 6 })), 12);
    assert_eq!(served(with("deadlineMin", 23)), 8);
    assert_eq!(served(with("deadlineMin", 24)), 12);
    assert_eq!(served(with("vans", 0)), 0);
}

#[test]
fn unusable_exercise_requests_are_refused() {
    let engine = engine();
    for ask in [
        json!({ "id": "cut" }),
        json!({ "id": "no-ride", "vans": 2 }),
        json!({ "id": "shared-vans", "vans": 200 }),
        json!({ "id": "shared-vans", "deadlineMin": 0 }),
        json!({ "id": "shared-vans", "colour": 1 }),
    ] {
        assert!(studio::call(&engine, "exercise", ask.clone()).is_err(), "{ask}");
    }
    assert!(engine.list_scenarios().is_empty());
}

#[test]
fn variants_differ_and_all_load() {
    let engine = engine();
    let v = studio::variants(&engine, &small()).unwrap();
    let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
    assert_eq!([names[0], names[1], names[3], names[4]], ["None", "10% more people", "Two buses lost", "Combined"]);
    assert!(names[2].ends_with(" exit closed"), "{names:?}");
    let n = |i: usize| engine.scenario_info(&v[i].scenario).unwrap();
    assert!(n(1).persons_at_risk > n(0).persons_at_risk);
    assert_eq!(n(3).vehicles + 2, n(0).vehicles);
}

#[test]
fn unknown_operations_are_named() {
    let e = studio::call(&engine(), "nope", Value::Null).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert!(e.message.contains("nope"));
}

#[test]
fn the_place_describes_real_streets_in_the_scenarios_coordinates() {
    let engine = engine();
    let p = studio::call(&engine, "place", json!({ "id": place::HOME })).unwrap();
    assert_eq!((p["name"].as_str(), p["crs"].as_str(), p["left"].as_bool()), (Some("Altadena"), Some("EPSG:32611"), Some(false)));
    let exits: Vec<&str> = p["exits"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    for road in ["Foothill Freeway west", "North Lake Avenue", "North Fair Oaks Avenue", "Lincoln Avenue"] {
        assert!(exits.contains(&road), "{exits:?}");
    }
    let info = studio::load(&engine, &small()).unwrap().info;
    let g = engine.call("get_geometry", json!({ "scenario": info.handle })).unwrap();
    let ll = engine.call("get_geometry", json!({ "scenario": info.handle, "coordinates": "lon_lat" })).unwrap();
    let corner = [p["corner"][0].as_f64().unwrap(), p["corner"][1].as_f64().unwrap()];
    let at = |g: &Value, i: usize| [g["roads"][1000]["line"][0][i].as_f64().unwrap()][0];
    let map = [at(&g, 0) - corner[0], corner[1] - at(&g, 1)];
    let q = studio::call(&engine, "lon_lat", json!({ "id": place::HOME, "points": [map] })).unwrap();
    for i in 0..2 {
        assert!((q[0][i].as_f64().unwrap() - at(&ll, i)).abs() < 1e-7);
    }
    // lake avenue runs along 118.132 degrees west
    let lake = ll["roads"].as_array().unwrap().iter().find(|r| r["name"] == "North Lake Avenue").unwrap();
    assert!((lake["line"][0][0].as_f64().unwrap() + 118.132).abs() < 0.002, "{lake}");
}

#[test]
fn buses_and_vans_get_through_the_real_streets() {
    let (_, s) = start(&engine(), &altadena());
    assert!(s.requests_done * 2 > s.requests_total, "{} of {}", s.requests_done, s.requests_total);
    let ride = &s.by_assistance[&lco_engine::scenario::Assistance::Ride];
    assert!(ride.accepted > 300, "{ride:?}");
}

#[test]
fn every_strategy_and_project_loads() {
    let engine = engine();
    assert!(studio::load(&engine, &Settings { strategy: 10, ..small() }).is_err());
    for strategy in 0..10 {
        let l = studio::load(&engine, &Settings { strategy, ..small() }).unwrap();
        engine.release_scenario(&l.info.handle).unwrap();
    }
    let l = studio::load(&engine, &Settings { chosen: 63, ..small() }).unwrap();
    let all: Vec<String> = (1..=6).map(|i| format!("project-{i}")).collect();
    engine.call("create_scenario", json!({ "base": l.info.handle, "interventions": all })).unwrap();
}

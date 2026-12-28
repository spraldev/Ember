//! the app keeps the system from slowing it down only while it computes
//! one test because the whole process shares the count

use ember::awake::{self, Awake};
use ember::{place, studio, town};
use lco_engine::api::*;
use std::time::{Duration, Instant};

fn until(what: &str, ok: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_is_held_while_a_job_runs_and_released_however_it_ends() {
    let engine = ember::engine();
    let s = town::Settings { people: 6000, need: 300, ..town::Settings::of(&place::open(place::HOME).unwrap()) };
    let info = studio::load(&engine, &s).unwrap().info;
    let start = |scenario: &str, seeds: u64| {
        let r =
            serde_json::json!({ "kind": "compare", "scenario": scenario, "plans": ["base"], "seeds": { "start": 1, "end": 1 + seeds } });
        engine.call("start_job", r).map(|j| serde_json::from_value::<JobInfo>(j).unwrap().job)
    };
    assert_eq!(Awake::held(), 0);

    awake::while_job(&engine, start(&info.handle.0, 1).unwrap());
    until("held", || Awake::held() == 1);
    until("released after the end", || Awake::held() == 0);
    let job = start(&info.handle.0, 200).unwrap();
    awake::while_job(&engine, job.clone());
    until("held", || Awake::held() == 1);
    engine.cancel_job(&job).unwrap();
    until("released after a cancellation", || Awake::held() == 0);
    // gone altogether and then dropped by a panic
    awake::while_job(&engine, serde_json::from_str("\"no-such-job\"").unwrap());
    until("released without a job", || Awake::held() == 0);
    let _ = std::panic::catch_unwind(|| {
        let _a = Awake::new();
        panic!("on purpose")
    });
    assert_eq!(Awake::held(), 0);
}

//! how far the heuristics fall short of the proven optimum and how often the exact search gives up
//! runs the same 1000 random cases every time with up to 3 vans and 6 requests
//! prints json

use lco_core::rng::{Process, draw_below};
use lco_core::scenario::SeatLayout;
use lco_fleet::exact::{Answer, solve_exact};
use lco_fleet::*;

const MIN: i64 = 60;

fn case(k: u64) -> FleetProblem {
    let mut i = 0;
    let mut n = |m: u64| {
        i += 1;
        draw_below(k, Process::Generator, 9, i, m) as i64
    };
    let at: Vec<(i64, i64)> = (0..6).map(|_| (n(10), n(10))).collect();
    let travel = at.iter().map(|a| at.iter().map(|b| Some(((a.0 - b.0).abs() + (a.1 - b.1).abs()) * MIN)).collect()).collect();
    let vans = 1 + n(3) as usize;
    FleetProblem {
        sites: (0..6).map(|s| format!("s{s}")).collect(),
        travel,
        other_travel: vec![],
        vehicles: (0..vans)
            .map(|v| FVehicle {
                id: format!("V{v}"),
                provider: "P".into(),
                start: 0,
                depot: 0,
                free_at: 0,
                shift_end: 86_400,
                layouts: vec![SeatLayout { seats: 1 + n(3) as u32, wheelchairs: n(2) as u32 }],
                qualification: String::new(),
                roads: 0,
            })
            .collect(),
        crews: (0..vans).map(|d| FCrew { id: format!("D{d}"), qualifications: vec![], start: 0, end: 86_400 }).collect(),
        requests: (0..3 + n(4))
            .map(|r| FRequest {
                id: format!("R{r}"),
                need: if n(4) == 0 { [0, 0, 1] } else { [1 + n(2) as u32, 0, 0] },
                pickup: 1 + n(4) as usize,
                dests: vec![0],
                earliest: n(10) * MIN,
                latest_board: 86_400,
                latest_arrival: (20 + n(45)) * MIN,
                board: 2 * MIN,
                unload: 2 * MIN,
                providers: None,
            })
            .collect(),
        dests: vec![FDest { id: "H".into(), site: 5, capacity: [None; 3], open: vec![], bays: None }],
        single_pickup: n(2) == 0,
        return_to_depot: false,
    }
}

fn main() {
    const CASES: u64 = 1000;
    let limits = [1_000u64, 100_000, 5_000_000];
    let unknown = |a: &Answer| matches!(a, Answer::Unknown { .. });
    let mut gave_up = [0u32; 3];
    let mut lost = [const { Vec::<u32>::new() }; 3];
    let mut total = 0;
    for k in 0..CASES {
        let p = case(k);
        let runs = limits.map(|l| solve_exact(&p, l));
        for (g, r) in gave_up.iter_mut().zip(&runs) {
            *g += u32::from(unknown(&r.answer));
        }
        let best = &runs[2];
        if unknown(&best.answer) {
            continue;
        }
        total += best.schedule.persons_served;
        for (l, s) in lost.iter_mut().zip([earliest_deadline(&p), regret_insertion(&p), improve(&p, 200, 1)]) {
            verify_schedule(&p, &s).expect("heuristic schedules are valid");
            l.push(best.schedule.persons_served.checked_sub(s.persons_served).expect("no heuristic beats the optimum"));
        }
    }

    println!("{{\n \"cases\": {CASES},\n \"persons_served_by_optimum\": {total},\n \"heuristics\": [");
    for (i, (n, l)) in ["earliest deadline first", "regret insertion", "local search"].iter().zip(&lost).enumerate() {
        println!(
            "  {{\"name\": \"{n}\", \"compared\": {}, \"optimal\": {}, \"persons_lost\": {}, \"worst_case_lost\": {}}}{}",
            l.len(),
            l.iter().filter(|x| **x == 0).count(),
            l.iter().sum::<u32>(),
            l.iter().max().unwrap_or(&0),
            if i < 2 { "," } else { "" }
        );
    }
    println!(" ],\n \"exact_search_gave_up\": [");
    for (i, (l, g)) in limits.iter().zip(gave_up).enumerate() {
        println!("  {{\"node_limit\": {l}, \"unknown\": {g}}}{}", if i < 2 { "," } else { "" });
    }
    println!(" ]\n}}");
}

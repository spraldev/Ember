//! files for the result of an analysis with the full result and tables and a plain summary

use crate::api::{ExportResult, JobResult, ScenarioHandle};
use crate::artifacts::{Manifest, listing, word};
use crate::engine::{Engine, label};
use crate::error::EngineResult;
use lco_bounds::Status;
use lco_core::io::OutputDir;
use lco_core::scenario::write_table;
use lco_core::{DISCLAIMER, LcoError};
use lco_export::sha256_hex;
use lco_fleet::conflict::TestedRepair;
use lco_fleet::{Answer, Schedule};
use lco_sim::experiments::{EnsembleStats, Frequency, PairedDelta, Spread};
use serde::Serialize;
use std::fmt::Write as _;
use std::path::Path;

fn n(v: Option<f64>) -> String {
    v.map_or_else(|| "none".into(), |v| if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.2}") })
}
fn spread(s: &Spread) -> String {
    let lost = if s.undefined > 0 { format!(", undefined in {} of {} runs", s.undefined, s.runs) } else { String::new() };
    format!("mean {}, median {}, 5th to 95th percentile {} to {}{lost}", n(s.mean), n(s.p50), n(s.p05), n(s.p95))
}
fn share(f: &Frequency) -> String {
    let i = f.wilson95.as_ref().map_or_else(String::new, |i| format!(", 95% Wilson interval {:.3} to {:.3} over seeds", i.low, i.high));
    format!("{} of {} runs{i}", f.events, f.runs)
}
fn list<S: AsRef<str>>(v: &[S]) -> String {
    if v.is_empty() { "none".into() } else { v.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(", ") }
}

fn stats(m: &mut String, s: &EnsembleStats) {
    let _ = writeln!(m, "- Seeds {}..{} (end excluded), {} people at risk", s.seeds.start, s.seeds.end, s.persons_total);
    let _ = writeln!(m, "- People accepted by the deadline: {}", spread(&s.accepted_by_deadline));
    let _ = writeln!(m, "- People accepted by the horizon: {}", spread(&s.accepted));
    let _ = writeln!(m, "- People needing help and not accepted by the deadline: {}", spread(&s.assistance_unresolved));
    let _ = writeln!(m, "- Resident cars across an exit: {} of {}", spread(&s.civilian_cars_crossed), n(s.civilian_cars.mean));
    let _ = writeln!(m, "- Second at which the last resident car crossed: {}", spread(&s.civilian_clearance_s));
    let _ = writeln!(m, "- Second at which 95% of everyone at risk was accepted: {}", spread(&s.p95_accept_s));
    let _ = writeln!(m, "- Somebody was left at the deadline in {}", share(&s.shortfall));
    let _ = writeln!(m, "- Traffic locked up in {}\n", share(&s.gridlock));
}
fn delta(m: &mut String, d: &PairedDelta) {
    let _ = writeln!(m, "- People accepted by the deadline: {}", spread(&d.accepted_by_deadline));
    let _ = writeln!(m, "- People needing help left over: {}", spread(&d.assistance_unresolved));
    let _ = writeln!(m, "- Seconds until 95% are accepted, where both plans get there: {}", spread(&d.p95_accept_s));
    let _ = writeln!(m, "- Better, equal and worse on {}, {} and {} seeds", d.wins, d.ties, d.losses);
    let worse: Vec<String> = d.groups_worse_off.iter().map(word).collect();
    let _ = writeln!(m, "- Assistance groups worse off on average: {}\n", list(&worse));
}
fn repairs(m: &mut String, tested: &[TestedRepair]) {
    let _ = writeln!(m, "| Repair, solved again | Added | People served | Resolves | Smallest of its kind |\n|---|---|---|---|---|");
    for r in tested {
        let resolves = match (r.resolves, r.proven) {
            (true, _) => "yes",
            (_, true) => "no, proven",
            _ => "undecided",
        };
        let least = if !r.resolves || r.added == 0 {
            ""
        } else if r.least {
            "yes, proven"
        } else {
            "not shown"
        };
        let _ = writeln!(m, "| {} | {} | {} | {resolves} | {least} |", r.description, r.added, r.persons_served);
    }
}
fn answer(a: &Answer) -> String {
    match a {
        Answer::Feasible => "everyone can be served".into(),
        Answer::Infeasible { best, at_most, required, scope } if best == at_most => {
            format!("proven: at most {best} of {required} people ({scope})")
        }
        Answer::Infeasible { best, at_most, required, scope } => {
            format!("proven: at most {at_most} of {required} people; best schedule found serves {best} ({scope})")
        }
        Answer::Unknown { reason, best_found } => format!("unknown ({reason}); best schedule found serves {best_found}"),
    }
}

pub fn body(r: &JobResult) -> String {
    let mut m = String::new();
    match r {
        JobResult::Ensemble(e) => stats(&mut m, &e.stats),
        JobResult::Compare(c) => {
            for p in &c.plans {
                let _ = writeln!(m, "## Plan {} (cost {})\n", p.plan, p.cost);
                stats(&mut m, &p.stats);
            }
            for d in &c.deltas {
                let _ = writeln!(m, "## {} minus {}, same seeds\n", d.plan, d.versus);
                delta(&mut m, d);
            }
        }
        JobResult::Optimize(s) => {
            let _ = writeln!(
                m,
                "**{}**\n\nBudget {}. {} bundles simulated, {} admissible; search on seeds {}..{}.\n",
                s.claim,
                s.config.budget,
                s.evaluated,
                s.admissible.map_or_else(|| "too many to count".into(), |a| a.to_string()),
                s.config.search_seeds.start,
                s.config.search_seeds.end
            );
            let _ = writeln!(m, "| Bundle | Accepted by deadline | Help unresolved | 95% accepted, s | Cost |\n|---|---|---|---|---|");
            let row = |m: &mut String, name: &str, c: &lco_sim::experiments::Candidate| {
                let ids: Vec<&str> = c.interventions.iter().map(|i| i.as_str()).collect();
                let o = &c.objective;
                let _ = writeln!(
                    m,
                    "| {name}{} | {} | {} | {} | {} |",
                    list(&ids),
                    n(Some(o.accepted_by_deadline)),
                    n(Some(o.assistance_unresolved)),
                    n(Some(o.p95_accept_s)),
                    o.cost
                );
            };
            row(&mut m, "baseline: ", &s.baseline);
            row(&mut m, "chosen: ", &s.best);
            s.pareto.iter().for_each(|c| row(&mut m, "undominated: ", c));
            let e = &s.config.evaluation_seeds;
            let _ = writeln!(m, "\n## Chosen minus baseline on unused seeds {}..{}\n", e.start, e.end);
            delta(&mut m, &s.evaluation);
        }
        JobResult::Conflicts(c) => {
            let _ = writeln!(m, "| Facilities together | Asked for | Best schedule serves | Answer |\n|---|---|---|---|");
            for s in &c.subsets {
                let _ = writeln!(m, "| {} | {} | {} | {} |", list(&s.facilities), s.persons_requested, s.persons_served, answer(&s.answer));
            }
            let _ = writeln!(m, "\nAll plans together: {}. {} search states.\n", answer(&c.joint_answer), c.nodes);
            if !c.infeasible_alone.is_empty() {
                let _ = writeln!(m, "Failing on their own, so not counted as conflicts: {}.\n", list(&c.infeasible_alone));
            }
            if !c.unknown_alone.is_empty() {
                let _ = writeln!(m, "Left undecided on their own, so no conflict is claimed: {}.\n", list(&c.unknown_alone));
            }
            if !c.same_travel {
                let _ = writeln!(m, "Single plans were timed without the other plans' traffic, joint plans with it.\n");
            }
            if c.exhausted {
                let _ = writeln!(m, "The allowance for the whole analysis ran out; later questions got only a quick answer.\n");
            }
            for r in &c.replays {
                let plan = r.repair.map_or("the plan as it stands", |i| c.repairs[i as usize].description.as_str());
                let _ = writeln!(
                    m,
                    "Simulated separately with seed {}, {plan}: {} of {} people and {} of {} requests delivered in time.\n",
                    r.seed, r.in_time, r.requested, r.requests_in_time, r.requests
                );
            }
            match &c.conflict {
                None if c.joint_answer == Answer::Feasible => {
                    let _ = writeln!(m, "No conflict: one schedule serves every plan.");
                }
                None => {
                    let _ = writeln!(m, "No conflict between plans that work alone was shown.\n");
                    repairs(&mut m, &c.repairs);
                }
                Some(x) => {
                    let _ = writeln!(
                        m,
                        "## Conflict\n\n- Facilities: {}\n- Shared providers: {}\n- Between second {} and {}\n- Asked for {} places, at most {} available in time\n- Left over in the best schedule: {}",
                        list(&x.facilities),
                        list(&x.shared_providers),
                        x.interval_s[0],
                        x.interval_s[1],
                        x.requested,
                        x.at_most,
                        list(&x.unresolved_ids)
                    );
                    let _ = writeln!(m, "- Cause: {}", x.primary_cause.as_ref().map_or_else(|| "not isolated".into(), word));
                    if !x.undecided_causes.is_empty() {
                        let undecided: Vec<String> = x.undecided_causes.iter().map(word).collect();
                        let _ = writeln!(m, "- Neither confirmed nor ruled out: {}", list(&undecided));
                    }
                    let _ = writeln!(
                        m,
                        "- Dropping any one facility resolves it: {}\n- Smallest possible conflict: {}\n",
                        if x.minimality_unknown.is_empty() { x.deletion_minimal.to_string() } else { "undecided".into() },
                        x.globally_smallest
                    );
                    repairs(&mut m, &x.repairs);
                }
            }
        }
        JobResult::Certificate(r) => {
            let c = &r.certificate;
            let claim = match &c.status {
                Status::CertifiedShortfall { deficit } => {
                    format!("Proven: at least {deficit} of {} vehicles cannot arrive by the deadline.", c.demand)
                }
                Status::RelaxedPassInconclusive => {
                    "The relaxation lets everyone through. That proves nothing about the physical model.".into()
                }
                Status::Unverified { reason } => format!("No claim: {reason}."),
            };
            let _ = writeln!(
                m,
                "**{claim}**\n\n- Most vehicles any plan can deliver: {} of {}\n- Value of the minimum cut: {}\n- Checked by an independent verifier: {}\n- Limited by: {}\n- Scope: {}\n- Counts vehicles, not people",
                c.max_flow,
                c.demand,
                c.cut_value,
                r.independently_verified,
                word(&c.limiting),
                r.scope
            );
            let steps = |x: Option<u32>| x.map_or_else(|| "none in range".into(), |x| format!("{x} steps"));
            let _ = writeln!(
                m,
                "- Latest common release that the relaxation still passes: {}\n- First release with a proven shortfall: {}\n",
                steps(r.latest_relaxed_pass),
                steps(r.first_certified_failure)
            );
            let _ = writeln!(m, "| Cut element | ID | Tick | Capacity |\n|---|---|---|---|");
            for e in &c.cut {
                let _ = writeln!(
                    m,
                    "| {} | {} | {} | {} |",
                    word(&e.kind),
                    e.id,
                    e.tick.map_or_else(|| "-".into(), |t| t.to_string()),
                    e.capacity
                );
            }
        }
        JobResult::Stress(s) => {
            let _ = writeln!(
                m,
                "**{}**\n\n{} combinations of up to {} failures tested. Complete: {}.\n",
                s.claim,
                s.cases.len(),
                s.max_order,
                s.complete
            );
            for f in &s.minimal_failures {
                let _ = writeln!(m, "- Fails, though no tested part of it does: {}", list(f));
            }
            let _ = writeln!(m, "\n| Failures | Served | Demand | Fails |\n|---|---|---|---|");
            for c in &s.cases {
                let _ = writeln!(m, "| {} | {} | {} | {} |", list(&c.failures), c.served, c.demand, c.fails);
            }
        }
        JobResult::Sweep(s) => {
            let t = |x: Option<i64>| x.map_or_else(|| "none".into(), |x| format!("{x} s"));
            let _ = writeln!(
                m,
                "- Longest delay at which every seed succeeded: {}\n- Shortest delay with a failure: {}\n- Response is not monotone: {}\n\n| Delay s | People accepted by the deadline | Every seed succeeded |\n|---|---|---|",
                t(s.latest_observed_pass_s),
                t(s.first_observed_failure_s),
                s.non_monotone
            );
            for p in &s.points {
                let _ = writeln!(m, "| {} | {} | {} |", p.delay_s, spread(&p.accepted_by_deadline), p.all_pass);
            }
        }
    }
    m
}

#[derive(Serialize)]
struct StopRow<'a> {
    trip: usize,
    vehicle: &'a str,
    crew: &'a str,
    trip_departs_s: i64,
    stop: usize,
    kind: String,
    site: &'a str,
    destination: &'a str,
    requests: String,
    arrive_s: i64,
    start_s: i64,
    end_s: i64,
}
fn schedule_rows(s: &Schedule) -> Vec<StopRow<'_>> {
    s.trips
        .iter()
        .enumerate()
        .flat_map(|(i, t)| {
            t.stops.iter().enumerate().map(move |(k, x)| StopRow {
                trip: i + 1,
                vehicle: &t.vehicle,
                crew: &t.crew,
                trip_departs_s: t.depart_s,
                stop: k + 1,
                kind: word(&x.kind),
                site: &x.site,
                destination: x.destination.as_deref().unwrap_or_default(),
                requests: x.requests.join(" "),
                arrive_s: x.arrive_s,
                start_s: x.start_s,
                end_s: x.end_s,
            })
        })
        .collect()
}

fn operation(r: &JobResult) -> &'static str {
    match r {
        JobResult::Ensemble(_) => "ensemble",
        JobResult::Compare(_) => "compare",
        JobResult::Optimize(_) => "optimize",
        JobResult::Conflicts(_) => "conflicts",
        JobResult::Certificate(_) => "bound",
        JobResult::Stress(_) => "stress",
        JobResult::Sweep(_) => "sweep",
    }
}

impl Engine {
    pub fn save_result(&self, scenario: &ScenarioHandle, r: &JobResult, dir: &Path) -> EngineResult<ExportResult> {
        let info = self.scenario_info(scenario)?;
        let o = OutputDir::create(dir)?;
        let bytes = serde_json::to_vec_pretty(r).map_err(|e| LcoError::invariant(e.to_string()))?;
        o.write("result.json", &bytes)?;
        o.write_json("manifest.json", &Manifest::new(operation(r), &info.content_sha256, None, sha256_hex(&bytes)))?;
        match r {
            JobResult::Conflicts(c) => {
                o.write("schedule.csv", &write_table(schedule_rows(&c.joint_schedule))?)?;
                #[derive(Serialize)]
                struct Row<'a> {
                    cause: String,
                    description: &'a str,
                    added: u32,
                    like: Option<&'a str>,
                    persons_served: u32,
                    at_most: u32,
                    resolves: bool,
                    proven: bool,
                    least: bool,
                }
                // repairs of the conflict if one was shown or else of all plans together
                let tested = c.conflict.as_ref().map_or(&c.repairs, |x| &x.repairs);
                if !tested.is_empty() {
                    let rows = tested.iter().map(|r| Row {
                        cause: word(&r.cause),
                        description: &r.description,
                        added: r.added,
                        like: r.like.as_deref(),
                        persons_served: r.persons_served,
                        at_most: r.at_most,
                        resolves: r.resolves,
                        proven: r.proven,
                        least: r.least,
                    });
                    o.write("repairs.csv", &write_table(rows)?)?;
                }
            }
            JobResult::Certificate(c) => {
                o.write("cut_witness.csv", &write_table(&c.certificate.cut)?)?;
                o.write("flow_witness.csv", &write_table(&c.certificate.flow)?)?;
            }
            JobResult::Compare(c) => {
                #[derive(Serialize)]
                struct Row<'a> {
                    plan: &'a str,
                    seed: u64,
                    persons_total: u32,
                    accepted_by_deadline: u32,
                    accepted: u32,
                    persons_crossed: u32,
                    civilian_cars: u32,
                    civilian_cars_crossed: u32,
                    p95_accept_s: Option<f64>,
                }
                let rows = c.plans.iter().flat_map(|p| {
                    p.runs.iter().map(|s| Row {
                        plan: &p.plan,
                        seed: s.seed,
                        persons_total: s.persons.total,
                        accepted_by_deadline: s.persons.accepted_by_deadline,
                        accepted: s.persons.accepted,
                        persons_crossed: s.persons_crossed,
                        civilian_cars: s.civilian_cars,
                        civilian_cars_crossed: s.civilian_cars_crossed,
                        p95_accept_s: s.p95_accept_s,
                    })
                });
                o.write("runs.csv", &write_table(rows)?)?;
            }
            _ => {}
        }

        let title = if info.title.is_empty() { &info.id } else { &info.title };
        let report = format!("# {title}: {}\n\n{DISCLAIMER}\n\n{}. Scenario `{}`.\n\n{}", operation(r), label(info.mode), info.id, body(r));
        o.write("report.md", report.as_bytes())?;
        listing(&o.commit()?)
    }
}

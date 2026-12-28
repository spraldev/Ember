//! one text report with three separate claims
//! - a comparison with public measurements
//! - a proof on a small synthetic fleet
//! - an account of what happens to one synthetic person

use crate::api::*;
use crate::engine::Engine;
use crate::error::{EngineError, EngineResult};
use crate::historical::{Report, Verdict};
use crate::{ErrorCode, RunSummary};
use lco_core::io::{OutputDir, read_json, verify_dir};
use lco_core::scenario::{Assistance, PatchOp};
use lco_core::{DISCLAIMER, event::Event};
use lco_export::Lock;
use std::fmt::Write as _;
use std::path::Path;

const BRANCH: &str = include_str!("../../../scenarios/branch.toml");

/// where finished historical results are if there are any
#[derive(Debug, Clone, Copy)]
pub struct Historical<'a> {
    pub run_dir: &'a Path,
    pub score_dir: &'a Path,
}

impl Engine {
    pub fn evidence_report(&self, historical: Option<Historical<'_>>, out: &Path) -> EngineResult<String> {
        let o = OutputDir::create(out)?;
        let mut m = format!("# Evidence\n\n{DISCLAIMER}\n");
        match historical {
            Some(h) => measured(&mut m, h)?,
            None => m.push_str(
                "\n## 1. Historical test\n\nNo locked prediction was supplied, so this report claims no empirical traffic validation.\n",
            ),
        }
        self.proof(&mut m)?;
        self.person(&mut m)?;
        o.write("evidence.md", m.as_bytes())?;
        o.commit()?;
        Ok(m)
    }

    fn proof(&self, m: &mut String) -> EngineResult<()> {
        let sc = self.load_dataset(&DatasetSource::Mock { name: "shared-vans".into() })?;
        let r = self.detect_conflicts(
            &ConflictRequest { scenario: sc.handle.clone(), node_limit: None, total_limit: None, replay: false },
            lco_sim::experiments::Control::none(),
        )?;
        self.release_scenario(&sc.handle)?;
        let _ = writeln!(
            m,
            "\n## 2. Controlled proof\n\n[ANALYTICAL, SYNTHETIC] Three fictional care facilities, each with a plan that works. Four shared vans, two places each, time for one trip before the deadline: 4 x 2 x 1 = 8 places for 12 riders. This shows what the solver proves under stated constraints. It says nothing about real providers.\n"
        );
        let _ = writeln!(m, "| Facilities together | Riders | Served at most |\n|---|---:|---:|");
        for s in &r.subsets {
            let _ = writeln!(m, "| {} | {} | {} |", s.facilities.join(" + "), s.persons_requested, s.persons_served);
        }
        let Some(c) = &r.conflict else { return Err(EngineError::new(ErrorCode::InvariantViolation, "the fixture has a conflict")) };
        let _ = writeln!(m, "\nLeft behind in the best joint schedule: {}\n\nBest joint schedule:\n", c.unresolved_ids.join(", "));
        for t in &r.joint_schedule.trips {
            let riders: Vec<&str> =
                t.stops.iter().filter(|s| s.destination.is_none()).flat_map(|s| s.requests.iter().map(String::as_str)).collect();
            let _ = writeln!(
                m,
                "- {} with {}: starts at {} s, collects {}, done at {} s",
                t.vehicle,
                t.crew,
                t.depart_s,
                riders.join(" and "),
                t.stops.last().map_or(0, |s| s.end_s)
            );
        }
        let _ = writeln!(m, "\nRepairs, each solved again:\n");
        for r in &c.repairs {
            let _ = writeln!(
                m,
                "- {}: {} of {} served{}",
                r.description,
                r.persons_served,
                c.requested,
                if r.resolves { ", resolved" } else { "" }
            );
        }
        Ok(())
    }

    fn finish(&self, run: &RunId) -> EngineResult<(RunSummary, Vec<Event>)> {
        for e in self.subscribe(run)? {
            if let RunEvent::Failed { error, .. } = e {
                return Err(error);
            }
        }
        let mut events = vec![];
        let mut since_seq = 0;
        loop {
            let page = self.updates_since(&UpdatesSince { run: run.clone(), since_seq, limit: Some(10_000) })?;
            let Some(last) = page.events.last() else { break };
            since_seq = last.seq + 1;
            events.extend(page.events);
        }
        Ok((self.run_summary(run)?, events))
    }

    fn person(&self, m: &mut String) -> EngineResult<()> {
        let sc = self.load_dataset(&DatasetSource::Mock { name: "no-ride".into() })?;
        let who = self.scenario_definition(&sc.handle)?.person.into_iter().find(|p| p.assistance != Assistance::None);
        let who = who.ok_or_else(|| EngineError::new(ErrorCode::InvariantViolation, "the fixture has a rider"))?.id;
        let start = StartRun {
            scenario: sc.handle.clone(),
            seed: Some(7),
            paused: false,
            frame_interval_s: None,
            trace: crate::Trace::Events,
            checkpoint_every_s: None,
        };
        let base = self.start_run(&start)?.run;
        let (before, first) = self.finish(&base)?;
        #[derive(serde::Deserialize)]
        struct File {
            patch: Vec<PatchOp>,
        }
        let patch = toml::from_str::<File>(BRANCH).map_err(|e| EngineError::new(ErrorCode::InvariantViolation, e.to_string()))?.patch;
        let other = self.branch_run(&BranchRun { run: base.clone(), at_s: 60, patch, paused: false })?.run;
        let (after, second) = self.finish(&other)?;
        self.release_run(&other)?;
        self.release_run(&base)?;
        self.release_scenario(&sc.handle)?;

        let _ = writeln!(
            m,
            "\n## 3. Human accounting\n\n[COUNTERFACTUAL, SYNTHETIC] The same fictional town and seed twice. At second 60 the second run gains one staffed four-seat van.\n"
        );
        let _ = writeln!(m, "| | No van | One van |\n|---|---:|---:|");
        let mut row = |name: &str, f: &dyn Fn(&RunSummary) -> String| {
            let _ = writeln!(m, "| {name} | {} | {} |", f(&before), f(&after));
        };
        row("Resident cars across the boundary", &|s| format!("{} of {}", s.civilian_cars_crossed, s.civilian_cars));
        row("People accepted at a receiving site", &|s| format!("{} of {}", s.persons.accepted, s.persons.total));
        let t = |x: Option<f64>| x.map_or_else(|| "never".into(), |x| format!("{x:.0} s"));
        row("Last resident car across", &|s| t(s.civilian_clearance_s));
        row("Last person accepted", &|s| t(s.full_acceptance_s));
        let tick_s = f64::from(sc.tick_ms) / 1000.0;
        for (name, events) in [("No van", &first), ("One van", &second)] {
            let _ = writeln!(m, "\n{who}, {name}:\n");
            // a branch only records its own suffix and both runs are the same before it
            let shared = if name == "One van" { first.iter().filter(|e| f64::from(e.tick) * tick_s < 60.0).collect() } else { vec![] };
            for e in shared.into_iter().chain(events.iter()).filter(|e| e.subject == who.as_str()) {
                let _ = writeln!(
                    m,
                    "- {:.0} s: {} ({})",
                    f64::from(e.tick) * tick_s,
                    e.to.replace('_', " "),
                    crate::artifacts::word(&e.reason).replace('_', " ")
                );
            }
        }
        let _ = writeln!(m, "\nThe car count is complete in both runs. Only the count of people shows who was left.");
        Ok(())
    }
}

fn measured(m: &mut String, h: Historical<'_>) -> EngineResult<()> {
    verify_dir(h.run_dir)?;
    verify_dir(h.score_dir)?;
    let lock: Lock = read_json(&h.run_dir.join("lock.json"))?;
    let r: Report = read_json(&h.score_dir.join("score.json"))?;
    if r.lock_sha256 != lock.digest() {
        return Err(EngineError::new(ErrorCode::StaleLock, "the score belongs to another prediction"));
    }
    let _ = writeln!(
        m,
        "\n## 1. Historical test\n\n[HISTORICAL COMPARISON, {}] Predictions {}\nwere fixed under lock {} ({})\nbefore they were compared with five public speed callouts of 7 January 2025.\n",
        r.mode, r.predictions_sha256, r.lock_sha256, lock.status
    );
    let _ = writeln!(
        m,
        "Evidence class: {}.\nWindow [t, t + 900 s), last {} m of each approach. Speeds in mph, median over seeds with the 5th to 95th percentile. The spread is model randomness, not a confidence interval.\n",
        r.evidence_class,
        r.primary.first().map_or(0, |a| a.extent_m)
    );

    let f = |x: Option<f64>| x.map_or_else(|| "none".into(), |x| format!("{x:.1}"));
    let arm = |n: &str| r.primary.iter().find(|a| a.arm == n);
    let _ = writeln!(
        m,
        "| Point | Observed | Ordinary traffic (A) | Orders only (B) | All cues (C) | C minus observed |\n|---|---:|---:|---:|---:|---:|"
    );
    if let Some(c) = arm("C") {
        for (i, p) in c.points.iter().enumerate() {
            let cell = |n: &str| {
                arm(n)
                    .and_then(|a| a.points.get(i))
                    .map_or_else(|| "not run".into(), |p| format!("{} ({} to {})", f(p.median_mph), f(p.p05_mph), f(p.p95_mph)))
            };
            let time = p.local_time.get(11..16).unwrap_or_default();
            let miss = p.error_mph.map_or_else(|| p.excluded.clone().unwrap_or_default(), |e| format!("{e:+.1}"));
            let _ = writeln!(
                m,
                "| {} {time} {} | {} | {} | {} | {} | {miss} |",
                p.id,
                p.location,
                f(p.observed_mph),
                cell("A"),
                cell("B"),
                cell("C")
            );
        }
    }
    let _ = writeln!(m, "\n| | Points | Mean absolute error | Worst error |\n|---|---:|---:|---:|");
    for a in r.primary.iter().chain([&r.constant_10_mph]) {
        let _ = writeln!(
            m,
            "| {} | {} of {} | {} | {} ({}) |",
            a.arm,
            a.scored,
            a.required,
            f(a.mae_mph),
            f(a.worst_mph),
            a.worst_point.as_deref().unwrap_or("-")
        );
    }

    let verdict = match r.verdict {
        Verdict::Met => "The project's own targets were met.",
        Verdict::Missed => "The project's own targets were missed.",
        Verdict::Incomplete => "There were not enough valid points to judge.",
    };
    let _ = writeln!(m, "\n**{verdict}**");
    for w in &r.reasons {
        let _ = writeln!(m, "- {w}");
    }
    if let Some((c, w)) = arm("C").and_then(|c| Some((c, c.worst_point.as_ref()?))) {
        let _ = writeln!(
            m,
            "\nLargest miss: {w}, {} mph. Inputs that could explain misses and are missing or assumed: people at home and visitors, ordinary traffic by hour, signal timing, reach of smoke and word of mouth, extent of closures, and the true length of the measured segments.",
            f(c.worst_mph)
        );
    }
    let _ = writeln!(
        m,
        "\nWarnings and orders differ here: P1 (11:45) and P2 (12:00) precede the first Los Angeles City order alert at 12:07, so arm B cannot explain them through evacuation."
    );
    Ok(())
}

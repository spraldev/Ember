//! do individually workable plans fail together and which shared resource is to blame
//!
//! every question has three possible answers
//! a schedule that serves everyone settles it one way
//! an upper bound below the demand settles it the other way
//! running out of time settles nothing and that carries through to every claim built on it

use crate::exact::{Answer, Budget, CountingBound, ExactResult, Proof, counting_bound, settle};
use crate::model::*;
use lco_core::scenario::SeatLayout;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Destination,
    LoadingBay,
    /// the plan breaks on joint travel times on the shared road and not on the fleet
    Route,
    Driver,
    Fleet,
}

/// a relaxation that was actually solved and not just a suggestion
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct TestedRepair {
    pub cause: Cause,
    pub description: String,
    /// vehicles or drivers added and 0 for removed limits
    pub added: u32,
    pub like: Option<String>,
    pub persons_served: u32,
    pub at_most: u32,
    pub resolves: bool,
    /// whether resolves is settled
    /// false when the search ran out first so the repair may well work
    pub proven: bool,
    /// one unit fewer was shown to be too little
    /// false if that was left undecided
    pub least: bool,
    /// checked schedule that serves everyone if there is one
    pub schedule: Option<Schedule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SubsetResult {
    pub facilities: Vec<String>,
    pub persons_requested: u32,
    pub persons_served: u32,
    pub requests: u32,
    pub requests_served: u32,
    pub answer: Answer,
    pub proof: Proof,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Conflict {
    pub facilities: Vec<String>,
    pub request_ids: Vec<String>,
    pub unresolved_ids: Vec<String>,
    pub shared_providers: Vec<String>,
    pub interval_s: [i64; 2],
    pub requested: u32,
    pub available: u32,
    /// most people any joint schedule can serve
    /// more than available if the search left a gap
    pub at_most: u32,
    /// first cause in the order of Cause whose removal alone resolves the conflict
    /// empty if none does or if an earlier one was left undecided
    pub primary_cause: Option<Cause>,
    pub undecided_causes: Vec<Cause>,
    pub repairs: Vec<TestedRepair>,
    /// removing any one facility makes the rest feasible and each case was solved again
    pub deletion_minimal: bool,
    pub minimality_unknown: Vec<String>,
    /// true only if every smaller combination was also solved and feasible
    pub globally_smallest: bool,
    pub counting: Option<CountingBound>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ConflictReport {
    pub subsets: Vec<SubsetResult>,
    pub conflict: Option<Conflict>,
    pub joint_schedule: Schedule,
    pub joint_answer: Answer,
    pub joint_proof: Proof,
    /// facilities whose own plan provably fails and which are not conflicts
    pub infeasible_alone: Vec<String>,
    /// facilities whose own plan was left undecided
    /// a conflict claims that each plan works alone so none is claimed while this has entries
    pub unknown_alone: Vec<String>,
    /// changes tested on all plans together whenever these were not shown to fit
    pub repairs: Vec<TestedRepair>,
    /// index in repairs of the smallest tested addition that serves everyone
    /// a staffed vehicle counts as two units and a driver as one
    pub smallest_repair: Option<u32>,
    pub same_travel: bool,
    pub nodes: u64,
    /// the allowance for the whole analysis ran out so later questions got only a quick answer
    pub exhausted: bool,
    pub replays: Vec<Replay>,
}

/// one simulated run of the plan or of the plan with a repair
/// the dispatcher decides as it goes on simulated roads
/// so it can fall short of a schedule that exists
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Replay {
    /// index in repairs or empty for the plan as it stands
    pub repair: Option<u32>,
    pub seed: u64,
    pub requested: u32,
    pub in_time: u32,
    pub requests: u32,
    pub requests_in_time: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Roads {
    pub travel: Vec<Vec<Option<i64>>>,
    pub other_travel: Vec<Vec<Vec<Option<i64>>>>,
}
impl Roads {
    fn apply(&self, p: &mut FleetProblem) {
        p.travel.clone_from(&self.travel);
        p.other_travel.clone_from(&self.other_travel);
    }
}

#[derive(Clone, Copy)]
pub struct Effort<'a> {
    pub each: u64,
    pub total: u64,
    pub cancel: &'a AtomicBool,
    /// called with questions answered then questions known of
    pub progress: &'a dyn Fn(u32, u32),
}

/// the instance with k more drivers
/// plus k copies of the example vehicle when there is one
fn add_staffed(p: &FleetProblem, like: Option<&FVehicle>, k: u32) -> FleetProblem {
    let mut q = p.clone();
    if let Some(v) = like {
        q.vehicles.extend((1..=k).map(|i| FVehicle { id: format!("{}+{i}", v.id), ..v.clone() }));
    }
    let first = p.crews.first().map_or("driver", |c| c.id.as_str());
    let mut qualifications: Vec<String> = p.vehicles.iter().map(|v| v.qualification.clone()).collect();
    qualifications.sort();
    qualifications.dedup();
    q.crews.extend((1..=k).map(|i| FCrew {
        id: format!("{first}+{i}"),
        qualifications: qualifications.clone(),
        start: p.vehicles.iter().map(|v| v.free_at).min().unwrap_or(0),
        end: p.vehicles.iter().map(|v| v.shift_end).max().unwrap_or(i64::MAX / 4),
    }));
    q
}

/// analyse_with without cancellation
/// node_limit is states per question and the whole analysis gets twenty times that
///
/// alone_travel holds travel times without the other plans' traffic and every class shares it
pub fn analyse(p: &FleetProblem, alone_travel: Option<&Vec<Vec<Option<i64>>>>, node_limit: u64) -> ConflictReport {
    let alone = alone_travel.map(|t| Roads { travel: t.clone(), other_travel: vec![t.clone(); p.other_travel.len()] });
    let cancel = AtomicBool::new(false);
    analyse_with(
        p,
        alone.as_ref(),
        Effort { each: node_limit, total: node_limit.saturating_mul(20), cancel: &cancel, progress: &|_, _| {} },
    )
}

/// questions asked so far and the work they took
struct Asker<'a> {
    effort: Effort<'a>,
    budget: Budget<'a>,
    asked: u32,
    planned: u32,
}
impl Asker<'_> {
    fn ask(&mut self, q: &FleetProblem, known: &[&Schedule], states: u64) -> ExactResult {
        let r = settle(q, known, states, &mut self.budget);
        self.asked += 1;
        self.planned = self.planned.max(self.asked);
        (self.effort.progress)(self.asked, self.planned);
        r
    }
}

fn is_infeasible(a: &Answer) -> bool {
    matches!(a, Answer::Infeasible { .. })
}

/// solve each facility alone then every pair then all together
/// after that shrink the conflict and test repairs
/// alone is the roads without the other plans' traffic when they differ from those in p
///
/// stopping early leaves questions undecided but never wrongly decided
pub fn analyse_with(p: &FleetProblem, alone: Option<&Roads>, effort: Effort<'_>) -> ConflictReport {
    let mut sites: Vec<usize> = p.requests.iter().map(|r| r.pickup).collect();
    sites.sort_unstable();
    sites.dedup();
    let n = sites.len();
    let alone = alone.filter(|r| r.travel != p.travel || r.other_travel != p.other_travel);
    let subset = |keep: &[usize]| {
        let mut q = p.restrict(|r| keep.contains(&r.pickup));
        if let (1, Some(r)) = (keep.len(), alone) {
            r.apply(&mut q);
        }
        q
    };
    let names = |k: &[usize]| k.iter().map(|s| p.sites[*s].clone()).collect::<Vec<_>>();

    let mut groups: Vec<Vec<usize>> = sites.iter().map(|s| vec![*s]).collect();
    if n > 2 && n <= 8 {
        groups.extend((0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).map(|(i, j)| vec![sites[i], sites[j]]));
    }
    if n > 1 {
        groups.push(sites.clone());
    }
    let mut a = Asker {
        effort,
        budget: Budget { left: effort.total, used: 0, cancel: effort.cancel },
        asked: 0,
        planned: u32::try_from(groups.len()).unwrap_or(u32::MAX),
    };
    let mut results: Vec<(Vec<usize>, ExactResult)> = vec![];
    for g in groups {
        let q = subset(&g);
        let r = a.ask(&q, &[], effort.each);
        results.push((g, r));
    }
    let subsets = results
        .iter()
        .map(|(g, r)| {
            let q = subset(g);
            SubsetResult {
                facilities: names(g),
                persons_requested: q.people(),
                persons_served: r.schedule.persons_served,
                requests: q.requests.len() as u32,
                requests_served: (q.requests.len() - r.schedule.unserved.len()) as u32,
                answer: r.answer.clone(),
                proof: r.proof,
            }
        })
        .collect();
    let single = |f: &dyn Fn(&Answer) -> bool| -> Vec<String> {
        results.iter().filter(|(g, r)| g.len() == 1 && f(&r.answer)).flat_map(|(g, _)| names(g)).collect()
    };
    let infeasible_alone = single(&is_infeasible);
    let unknown_alone = single(&|a| matches!(a, Answer::Unknown { .. }));
    let joint = match results.last() {
        Some((_, r)) => r.clone(),
        None => a.ask(p, &[], effort.each),
    };

    let mut conflict = None;
    let mut repairs = vec![];
    if joint.answer != Answer::Feasible {
        repairs = test_repairs(p, alone, &joint, &mut a);
    }
    if n > 1 && is_infeasible(&joint.answer) && infeasible_alone.is_empty() && unknown_alone.is_empty() {
        let mut answer = |g: &[usize], a: &mut Asker<'_>| -> ExactResult {
            if let Some((_, r)) = results.iter().find(|(k, _)| k == g) {
                return r.clone();
            }
            let r = a.ask(&subset(g), &[], effort.each);
            results.push((g.to_vec(), r.clone()));
            r
        };
        // deletion filter: drop facilities while the rest still provably conflict
        let mut core = sites.clone();
        let mut i = 0;
        while i < core.len() && core.len() > 2 {
            let mut fewer = core.clone();
            fewer.remove(i);
            if is_infeasible(&answer(&fewer, &mut a).answer) {
                core = fewer;
            } else {
                i += 1;
            }
        }
        let without: Vec<Answer> = (0..core.len())
            .map(|i| {
                let mut fewer = core.clone();
                fewer.remove(i);
                answer(&fewer, &mut a).answer
            })
            .collect();
        let r = answer(&core, &mut a);
        let q = subset(&core);
        let pairs: Vec<&Answer> = results.iter().filter(|(g, _)| g.len() == 2).map(|(_, r)| &r.answer).collect();
        let smallest = core.len() == 2 || (core.len() == 3 && n <= 8 && pairs.iter().all(|a| **a == Answer::Feasible));
        let tested = if core == sites { repairs.clone() } else { test_repairs(&q, alone, &r, &mut a) };
        let mut shared: Vec<String> = q.vehicles.iter().map(|v| v.provider.clone()).collect();
        shared.sort();
        shared.dedup();
        shared.retain(|x| q.requests.iter().all(|r| r.providers.as_ref().is_none_or(|p| p.contains(x))));
        let undecided = undecided(&tested);
        let cause = tested.iter().filter(|x| x.resolves).map(|x| x.cause).min();
        conflict = Some(Conflict {
            facilities: names(&core),
            request_ids: q.requests.iter().map(|r| r.id.clone()).collect(),
            unresolved_ids: r.schedule.unserved.clone(),
            shared_providers: shared,
            interval_s: [
                q.requests.iter().map(|r| r.earliest).min().unwrap_or(0),
                q.requests.iter().map(|r| r.latest_arrival).max().unwrap_or(0),
            ],
            requested: q.people(),
            available: r.schedule.persons_served,
            at_most: r.upper_bound,
            primary_cause: cause.filter(|c| undecided.iter().all(|u| u > c)),
            undecided_causes: undecided,
            repairs: tested,
            deletion_minimal: without.iter().all(|a| *a == Answer::Feasible),
            minimality_unknown: core
                .iter()
                .zip(&without)
                .filter(|(_, a)| matches!(a, Answer::Unknown { .. }))
                .map(|(s, _)| p.sites[*s].clone())
                .collect(),
            globally_smallest: smallest,
            counting: counting_bound(&q),
        });
    }

    let units = |r: &TestedRepair| if r.cause == Cause::Fleet { 2 * r.added } else { r.added };
    let smallest_repair = repairs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.resolves && matches!(r.cause, Cause::Driver | Cause::Fleet))
        .min_by_key(|(_, r)| units(r))
        .map(|(i, _)| i as u32);
    ConflictReport {
        subsets,
        conflict,
        joint_schedule: joint.schedule,
        joint_answer: joint.answer,
        joint_proof: joint.proof,
        infeasible_alone,
        unknown_alone,
        repairs,
        smallest_repair,
        same_travel: alone.is_none(),
        nodes: a.budget.used,
        exhausted: a.budget.left == 0,
        replays: vec![],
    }
}

fn undecided(tested: &[TestedRepair]) -> Vec<Cause> {
    let mut all: Vec<Cause> = tested.iter().map(|r| r.cause).collect();
    all.sort_unstable();
    all.dedup();
    all.retain(|c| {
        let mut of = tested.iter().filter(|r| r.cause == *c);
        of.clone().any(|r| !r.proven) && !of.any(|r| r.resolves)
    });
    all
}

const MOST: u32 = 24;
/// states for a first look at each size of a repair
/// enough for the bound and small searches
const GLANCE: u64 = 20_000;
/// how many different kinds of vehicle are tried as additions
const KINDS: usize = 4;

fn test_repairs(q: &FleetProblem, alone: Option<&Roads>, base: &ExactResult, a: &mut Asker<'_>) -> Vec<TestedRepair> {
    let mut out = vec![];
    let each = a.effort.each;
    let row = |cause, description: String, added, like: Option<String>, x: ExactResult, least| TestedRepair {
        cause,
        description,
        added,
        like,
        persons_served: x.schedule.persons_served,
        at_most: x.upper_bound,
        resolves: x.answer == Answer::Feasible,
        proven: !matches!(x.answer, Answer::Unknown { .. }),
        least,
        schedule: (x.answer == Answer::Feasible).then_some(x.schedule),
    };
    let mut lift = |cause, description: &str, change: &dyn Fn(&mut FleetProblem), a: &mut Asker<'_>| {
        let mut r = q.clone();
        change(&mut r);
        if r != *q {
            let x = a.ask(&r, &[&base.schedule], each);
            out.push(row(cause, description.into(), 0, None, x, true));
        }
    };
    lift(Cause::Destination, "remove destination place limits", &|r| r.dests.iter_mut().for_each(|d| d.capacity = [None; 3]), a);
    lift(Cause::LoadingBay, "remove loading-bay limits", &|r| r.dests.iter_mut().for_each(|d| d.bays = None), a);
    if let Some(t) = alone {
        lift(Cause::Route, "travel as if each plan had the road to itself", &|r| t.apply(r), a);
    }

    let most = (q.vehicles.len() as u32).min(MOST);
    let drivers = |k: u32| add_staffed(q, None, k);
    if let Some((k, x, least)) = fewest(&drivers, most, base, a) {
        out.push(row(
            Cause::Driver,
            format!("add {k} qualified {}, no vehicles", if k == 1 { "driver" } else { "drivers" }),
            k,
            None,
            x,
            least,
        ));
    }
    let mut kinds: Vec<&FVehicle> = vec![];
    for v in &q.vehicles {
        if !kinds.iter().any(|u| FVehicle { id: v.id.clone(), ..(*u).clone() } == *v) {
            kinds.push(v);
        }
    }
    for v in kinds.into_iter().take(KINDS) {
        if let Some((k, x, least)) = fewest(&|k| add_staffed(q, Some(v), k), MOST, base, a) {
            out.push(row(
                Cause::Fleet,
                format!("add {k} staffed {} like {}", if k == 1 { "vehicle" } else { "vehicles" }, v.id),
                k,
                Some(v.id.clone()),
                x,
                least,
            ));
        }
    }
    out
}

/// smallest addition up to most that lets everybody be served
/// and whether one fewer is known to be too little
/// if none was found this is the largest addition tried
///
/// adding never hurts a schedule so whatever fails for k fails for less
/// and a schedule for k serves for more
fn fewest(with: &dyn Fn(u32) -> FleetProblem, most: u32, base: &ExactResult, a: &mut Asker<'_>) -> Option<(u32, ExactResult, bool)> {
    if most == 0 {
        return None;
    }
    let each = a.effort.each;
    // glance at every size first
    // the bound rules out small ones and the constructions settle large ones
    let mut enough: Option<(u32, ExactResult)> = None;
    let mut too_few = 0;
    let mut last = base.clone();
    for k in 1..=most {
        let x = a.ask(&with(k), &[&last.schedule], each.min(GLANCE));
        last = x.clone();
        match x.answer {
            Answer::Feasible => {
                enough = Some((k, x));
                break;
            }
            Answer::Infeasible { .. } => too_few = k,
            Answer::Unknown { .. } => {}
        }
    }
    if enough.is_none() {
        if too_few == most {
            return Some((most, last, false));
        }
        let x = a.ask(&with(most), &[&last.schedule], each);
        if x.answer != Answer::Feasible {
            return Some((most, x, false));
        }
        enough = Some((most, x));
    }

    let (mut k, mut best) = enough?;
    while k - 1 > too_few {
        let x = a.ask(&with(k - 1), &[&base.schedule], each);
        match x.answer {
            Answer::Feasible => (k, best) = (k - 1, x),
            Answer::Infeasible { .. } => too_few = k - 1,
            Answer::Unknown { .. } => break,
        }
    }
    // nothing added is too little only if that was shown for the plan as it stands
    let shown = too_few > 0 || is_infeasible(&base.answer);
    Some((k, best, shown && k - 1 == too_few))
}

pub fn wheelchair_van(places: u32) -> Vec<SeatLayout> {
    vec![SeatLayout { seats: 0, wheelchairs: places }]
}

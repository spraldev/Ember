//! independent schedule checker that shares only data types with the solvers

use crate::model::{FleetProblem, Schedule, StopKind, fits};
use lco_core::{LcoError, Result};
use std::collections::{BTreeMap, BTreeSet};

pub fn verify_schedule(p: &FleetProblem, s: &Schedule) -> Result<()> {
    let bad = |m: String| Err(LcoError::invariant(format!("schedule rejected: {m}")));
    let vix: BTreeMap<&str, usize> = p.vehicles.iter().enumerate().map(|(i, v)| (v.id.as_str(), i)).collect();
    let cix: BTreeMap<&str, usize> = p.crews.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let rix: BTreeMap<&str, usize> = p.requests.iter().enumerate().map(|(i, r)| (r.id.as_str(), i)).collect();
    let dix: BTreeMap<&str, usize> = p.dests.iter().enumerate().map(|(i, d)| (d.id.as_str(), i)).collect();
    let six: BTreeMap<&str, usize> = p.sites.iter().enumerate().map(|(i, name)| (name.as_str(), i)).collect();

    let mut picked = BTreeSet::new();
    let mut served = BTreeSet::new();
    let mut crew_busy: BTreeMap<usize, Vec<(i64, i64)>> = BTreeMap::new();
    let mut bay_use: BTreeMap<usize, Vec<(i64, i64)>> = BTreeMap::new();
    let mut accepted: BTreeMap<usize, [u32; 3]> = BTreeMap::new();
    let mut by_vehicle: BTreeMap<usize, Vec<&crate::model::Trip>> = BTreeMap::new();
    for t in &s.trips {
        let Some(&v) = vix.get(t.vehicle.as_str()) else { return bad(format!("unknown vehicle {}", t.vehicle)) };
        by_vehicle.entry(v).or_default().push(t);
    }

    for (v, trips) in by_vehicle {
        let vr = &p.vehicles[v];
        let (mut site, mut now) = (vr.start, vr.free_at);
        for t in trips {
            let Some(&c) = cix.get(t.crew.as_str()) else { return bad(format!("{} has no driver", t.vehicle)) };
            let cr = &p.crews[c];
            if !vr.qualification.is_empty() && !cr.qualifications.contains(&vr.qualification) {
                return bad(format!("{} is not qualified for {}", t.crew, t.vehicle));
            }
            let Some(layout) = vr.layouts.get(t.layout as usize) else { return bad("unknown seat layout".into()) };
            if t.depart_s < now || t.depart_s < cr.start {
                return bad(format!("{} departs at {} before it is available", t.vehicle, t.depart_s));
            }
            now = t.depart_s;
            let mut aboard: BTreeSet<usize> = BTreeSet::new();
            let mut pickups = 0;
            for st in &t.stops {
                let Some(&to) = six.get(st.site.as_str()) else { return bad(format!("unknown site {}", st.site)) };
                let Some(tt) = p.drive(v, site, to) else { return bad(format!("no route to {}", st.site)) };
                if st.arrive_s < now + tt {
                    return bad(format!("{} reaches {} faster than the road allows", t.vehicle, st.site));
                }
                if st.start_s < st.arrive_s || st.requests.is_empty() {
                    return bad("stop starts before arrival or serves nobody".into());
                }
                let mut need = 0;
                for r in &st.requests {
                    let Some(&r) = rix.get(r.as_str()) else { return bad(format!("unknown request {r}")) };
                    let q = &p.requests[r];
                    match st.kind {
                        StopKind::Pickup => {
                            if q.pickup != to || !picked.insert(r) || !aboard.insert(r) {
                                return bad(format!("{} picked up twice or at the wrong site", q.id));
                            }
                            if st.start_s < q.earliest || st.start_s > q.latest_board {
                                return bad(format!("{} boards outside its window", q.id));
                            }
                            if q.providers.as_ref().is_some_and(|x| !x.contains(&vr.provider)) {
                                return bad(format!("{} is not contracted to {}", q.id, vr.provider));
                            }
                            need = need.max(q.board);
                        }
                        StopKind::Dropoff => {
                            let d = st.destination.as_deref().and_then(|d| dix.get(d).copied());
                            let Some(d) = d.filter(|d| q.dests.contains(d) && p.dests[*d].site == to) else {
                                return bad(format!("{} delivered to an ineligible destination", q.id));
                            };
                            if !aboard.remove(&r) || !served.insert(r) {
                                return bad(format!("{} delivered without being aboard", q.id));
                            }
                            if st.end_s > q.latest_arrival {
                                return bad(format!("{} arrives late", q.id));
                            }
                            for k in 0..3 {
                                accepted.entry(d).or_default()[k] += q.need[k];
                            }
                            need = need.max(q.unload);
                        }
                    }
                }
                if st.end_s < st.start_s + need {
                    return bad("service time is too short".into());
                }
                match st.kind {
                    StopKind::Pickup => {
                        pickups += 1;
                        if pickups > 1 && p.single_pickup {
                            return bad("intermediate pickup is not permitted".into());
                        }
                        let load = aboard.iter().fold((0, 0), |a, r| {
                            let x = p.requests[*r].places();
                            (a.0 + x.0, a.1 + x.1)
                        });
                        if !fits(layout, load) {
                            return bad(format!("{} is over capacity: {load:?}", t.vehicle));
                        }
                    }
                    StopKind::Dropoff => {
                        let d = dix[st.destination.as_deref().expect("checked")];
                        let open = &p.dests[d].open;
                        if !open.is_empty() && !open.iter().any(|o| o[0] <= st.start_s && st.end_s <= o[1]) {
                            return bad(format!("{} is closed", p.dests[d].id));
                        }
                        bay_use.entry(d).or_default().push((st.start_s, st.end_s));
                    }
                }
                site = to;
                now = st.end_s;
            }
            if !aboard.is_empty() {
                return bad("riders left aboard".into());
            }

            let home = if p.return_to_depot {
                match p.drive(v, site, vr.depot) {
                    Some(x) => now + x,
                    None => return bad("no route back to the depot".into()),
                }
            } else {
                now
            };
            if home > vr.shift_end || home > cr.end {
                return bad(format!("{} or {} is off shift at {home}", t.vehicle, t.crew));
            }
            crew_busy.entry(c).or_default().push((t.depart_s, now));
        }
    }

    for (c, mut v) in crew_busy {
        v.sort_unstable();
        if v.windows(2).any(|w| w[1].0 < w[0].1) {
            return bad(format!("{} drives two vehicles at once", p.crews[c].id));
        }
    }
    for (d, v) in bay_use {
        let Some(bays) = p.dests[d].bays else { continue };
        let peak = v.iter().map(|x| v.iter().filter(|y| y.0 <= x.0 && x.0 < y.1).count()).max().unwrap_or(0);
        if peak > bays as usize {
            return bad(format!("{} needs {peak} loading bays and has {bays}", p.dests[d].id));
        }
    }
    for (d, n) in accepted {
        for k in 0..3 {
            if p.dests[d].capacity[k].is_some_and(|c| n[k] > c) {
                return bad(format!("{} accepts more people than it has places", p.dests[d].id));
            }
        }
    }

    let claimed: BTreeSet<&str> = s.served.iter().map(String::as_str).collect();
    let real: BTreeSet<&str> = served.iter().map(|r| p.requests[*r].id.as_str()).collect();
    let people: u32 = served.iter().map(|r| p.requests[*r].people()).sum();
    if claimed != real || people != s.persons_served || s.persons_total != p.people() {
        return bad("claimed totals differ from the trips".into());
    }
    if s.unserved.len() + served.len() != p.requests.len() {
        return bad("some requests are unaccounted for".into());
    }
    Ok(())
}

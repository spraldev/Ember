//! files written for one run
//! every number carries its unit and every share also its denominator

use crate::api::{ExportResult, ExportedFile};
use crate::error::EngineResult;
use lco_core::event::Event;
use lco_core::io::OutputDir;
use lco_core::rng::RNG_SCHEME;
use lco_core::scenario::write_table;
use lco_core::{DISCLAIMER, LcoError, OUTPUT_SCHEMA_VERSION, Result};
use lco_sim::outcome::RunSummary;
use lco_sim::{PersonOutcome, Sim};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

/// identity of an output where everything but metadata is deterministic
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub disclaimer: String,
    pub operation: String,
    pub engine_version: String,
    pub rng_scheme: String,
    pub scenario_sha256: String,
    pub seed: Option<u64>,
    pub result_sha256: String,
    pub metadata: BTreeMap<String, String>,
}

impl Manifest {
    pub fn new(operation: &str, scenario_sha256: &str, seed: Option<u64>, result_sha256: String) -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Self {
            schema_version: OUTPUT_SCHEMA_VERSION,
            disclaimer: DISCLAIMER.into(),
            operation: operation.into(),
            engine_version: env!("CARGO_PKG_VERSION").into(),
            rng_scheme: RNG_SCHEME.into(),
            scenario_sha256: scenario_sha256.into(),
            seed,
            result_sha256,
            metadata: [("created_unix_s".to_string(), now.to_string())].into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Metric {
    pub metric: &'static str,
    pub value: Option<f64>,
    pub unit: &'static str,
    pub denominator: Option<f64>,
    pub denominator_is: &'static str,
}

pub fn metrics(s: &RunSummary) -> Vec<Metric> {
    let people = Some(f64::from(s.persons.total));
    let m =
        |metric, value: f64, unit, denominator, denominator_is| Metric { metric, value: Some(value), unit, denominator, denominator_is };
    let t = |metric, value: Option<f64>| Metric { metric, value, unit: "s after epoch", denominator: None, denominator_is: "" };
    let at_risk = "people present at the start, background traffic excluded";
    vec![
        m("persons_accepted", f64::from(s.persons.accepted), "people", people, at_risk),
        m("persons_accepted_by_deadline", f64::from(s.persons.accepted_by_deadline), "people", people, at_risk),
        m("persons_crossed_boundary", f64::from(s.persons_crossed), "people", people, at_risk),
        m("persons_accepted_late", f64::from(s.persons_late), "people", people, at_risk),
        m("persons_possibly_exposed", f64::from(s.persons_possibly_exposed), "people", people, at_risk),
        m(
            "civilian_cars_crossed",
            f64::from(s.civilian_cars_crossed),
            "cars",
            Some(f64::from(s.civilian_cars)),
            "household cars taking part",
        ),
        m(
            "background_vehicles_crossed",
            f64::from(s.background_vehicles_crossed),
            "vehicles",
            Some(f64::from(s.background_vehicles)),
            "background vehicles that entered",
        ),
        m("requests_done", f64::from(s.requests_done), "requests", Some(f64::from(s.requests_total)), "assisted-transport requests"),
        t("civilian_clearance", s.civilian_clearance_s),
        t("full_acceptance", s.full_acceptance_s),
        t("p50_acceptance_over_everyone", s.p50_accept_s),
        t("p95_acceptance_over_everyone", s.p95_accept_s),
        t("gridlock_since", s.gridlock_s),
        m("fleet_trips", f64::from(s.trips), "trips", None, ""),
        m("reroutes", s.reroutes as f64, "decisions", None, ""),
        m("vehicle_moves", s.vehicle_moves as f64, "cell transfers", None, ""),
    ]
}

pub(crate) fn word<T: Serialize>(x: &T) -> String {
    serde_json::to_value(x).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn time(x: Option<f64>) -> String {
    x.map_or_else(|| "not reached".into(), |t| format!("{t:.0} s ({:.1} min)", t / 60.0))
}

pub fn run_report(title: &str, label: &str, s: &RunSummary) -> String {
    let mut r = format!(
        "# {title}\n\n{DISCLAIMER}\n\n{label}. Scenario `{}`, seed {}, observed until second {}{}.\n\n",
        s.scenario_id,
        s.seed,
        s.t_s,
        if s.finished { "" } else { " (unfinished)" }
    );
    let p = &s.persons;
    let _ = write!(
        r,
        "## People\n\n{} of {} people at risk were accepted at a receiving site, {} of them by the deadline.\n\n| Need | Accepted | By deadline | At risk |\n|---|---:|---:|---:|\n",
        p.accepted, p.total, p.accepted_by_deadline
    );
    for (k, g) in &s.by_assistance {
        let _ = writeln!(r, "| {} | {} | {} | {} |", word(k), g.accepted, g.accepted_by_deadline, g.total);
    }
    if !s.unresolved.is_empty() {
        r.push_str("\nNot resolved:\n\n| Reason | People |\n|---|---:|\n");
        for (k, n) in &s.unresolved {
            let _ = writeln!(r, "| {} | {n} |", word(k));
        }
    }
    let _ = write!(
        r,
        "\n## Vehicles\n\n{} of {} household cars crossed the boundary. {} of {} background vehicles did; they are not evacuees.\n{} of {} transport requests were completed in {} trips.\n",
        s.civilian_cars_crossed,
        s.civilian_cars,
        s.background_vehicles_crossed,
        s.background_vehicles,
        s.requests_done,
        s.requests_total,
        s.trips
    );
    let _ = write!(
        r,
        "\n## Times\n\n- Last household car out: {}\n- Everyone accepted: {}\n- Half of everyone accepted: {}\n- 95% of everyone accepted: {}\n\nPercentiles count people who never arrived. \"Not reached\" means that share never did.\n",
        time(s.civilian_clearance_s),
        time(s.full_acceptance_s),
        time(s.p50_accept_s),
        time(s.p95_accept_s)
    );
    if let Some(g) = s.gridlock_s {
        let _ = write!(r, "\nTraffic stood still network-wide from second {g:.0}.\n");
    }
    r
}

#[derive(Serialize)]
struct EdieRow<'a> {
    kind: &'a str,
    id: &'a str,
    bin_start_s: f64,
    bin_length_s: f64,
    distance_vehicle_m: f64,
    time_vehicle_s: f64,
    visits: u32,
    /// empty when nobody was there
    space_mean_speed_mps: Option<f64>,
}
#[derive(Serialize)]
struct QueueCsv<'a> {
    t_s: i64,
    road: &'a str,
    vehicles: u32,
    fill_share_of_storage: f64,
}
#[derive(Serialize)]
struct PersonCsv<'a> {
    person: &'a str,
    household: &'a str,
    assistance: String,
    state: String,
    last_state: String,
    reason: String,
    informed_s: Option<f64>,
    ready_s: Option<f64>,
    departed_s: Option<f64>,
    crossed_s: Option<f64>,
    accepted_s: Option<f64>,
    destination: Option<&'a str>,
    missed_deadline: bool,
    possible_exposure: bool,
    request: Option<&'a str>,
    at_deadline: Option<String>,
    at_horizon: Option<String>,
}
impl<'a> From<&'a PersonOutcome> for PersonCsv<'a> {
    fn from(p: &'a PersonOutcome) -> Self {
        Self {
            person: &p.person,
            household: &p.household,
            assistance: word(&p.assistance),
            state: word(&p.state),
            last_state: word(&p.last_state),
            reason: word(&p.reason),
            informed_s: p.informed_s,
            ready_s: p.ready_s,
            departed_s: p.departed_s,
            crossed_s: p.crossed_s,
            accepted_s: p.accepted_s,
            destination: p.destination.as_deref(),
            missed_deadline: p.missed_deadline,
            possible_exposure: p.possible_exposure,
            request: p.request.as_deref(),
            at_deadline: p.at_deadline.as_ref().map(word),
            at_horizon: p.at_horizon.as_ref().map(word),
        }
    }
}
/// one row per standing with separate counts at the deadline and at the end of the run
#[derive(Serialize)]
struct StandingCsv {
    standing: String,
    people_at_deadline: u32,
    people_at_horizon: u32,
    people_at_risk: u32,
}
#[derive(Serialize)]
struct ReasonCsv {
    reason: String,
    people: u32,
    people_at_risk: u32,
}

pub fn events_to_bytes(events: &[Event]) -> Result<Vec<u8>> {
    let mut z = zstd::stream::write::Encoder::new(vec![], 3)?;
    for e in events {
        serde_json::to_writer(&mut z, e).map_err(|e| LcoError::invariant(e.to_string()))?;
        std::io::Write::write_all(&mut z, b"\n")?;
    }
    Ok(z.finish()?)
}

pub fn read_events(path: &Path) -> Result<Vec<Event>> {
    let f = std::fs::File::open(path)?;
    let d = zstd::stream::read::Decoder::new(f)?;
    let bad = |e: String| LcoError::corrupt(format!("{}: {e}", path.display()));
    std::io::BufRead::lines(std::io::BufReader::new(d))
        .map(|l| serde_json::from_str(&l.map_err(|e| bad(e.to_string()))?).map_err(|e| bad(e.to_string())))
        .collect()
}

pub fn write_run(s: &Sim, events: &[Event], dir: &Path, operation: &str) -> EngineResult<ExportResult> {
    let o = OutputDir::create(dir)?;
    let (m, sum) = (&s.model, s.summary());
    o.write_json("summary.json", &sum)?;
    let mut manifest = Manifest::new(operation, &m.hash, Some(s.st.seed), s.result_hash()?);
    manifest.metadata.insert("trace".into(), word(&s.trace));
    if let Some(e) = events.first().filter(|e| e.seq > 0) {
        manifest.metadata.insert("first_event_seq".into(), e.seq.to_string());
    }
    o.write_json("manifest.json", &manifest)?;
    o.write("scenario.toml", m.sc.to_toml()?.as_bytes())?;
    o.write("events.jsonl.zst", &events_to_bytes(events)?)?;

    let (cells, detectors) = s.traffic.measurements();
    let per = cells.len() / m.net.edges.len().max(1);
    let mut rows = vec![];
    let mut add = |kind, id, k: usize, bin_ms: i64, x: &lco_traffic::detector::Edie| {
        if x.time_ms > 0 {
            rows.push(EdieRow {
                kind,
                id,
                bin_start_s: k as f64 * bin_ms as f64 / 1000.0,
                bin_length_s: bin_ms as f64 / 1000.0,
                distance_vehicle_m: x.distance_mm as f64 / 1000.0,
                time_vehicle_s: x.time_ms as f64 / 1000.0,
                visits: x.visits,
                space_mean_speed_mps: x.speed_mps(),
            });
        }
    };
    for (i, x) in cells.iter().enumerate() {
        add("road", m.sc.edge[i / per].id.as_str(), i % per, s.traffic.bin_ms, x);
    }
    for (d, spec) in detectors.iter().zip(&m.detectors) {
        for (k, x) in d.bins.iter().enumerate() {
            add("detector", &spec.id, k, s.traffic.detector_bin_ms, x);
        }
    }
    o.write("detectors.csv", &write_table(rows)?)?;
    let queue = s.st.queues.iter().map(|q| QueueCsv {
        t_s: q.t_s,
        road: m.sc.edge[q.edge as usize].id.as_str(),
        vehicles: q.vehicles,
        fill_share_of_storage: f64::from(q.fill_permille) / 1000.0,
    });
    o.write("queue_profiles.csv", &write_table(queue)?)?;
    let persons = s.person_table();
    o.write("persons.csv", &write_table(persons.iter().map(PersonCsv::from))?)?;
    o.write("requests.csv", &write_table(s.request_table())?)?;
    o.write_json("trips.json", &s.st.trips)?;

    let (d, h) = (&sum.standing.at_deadline, &sum.standing.at_horizon);
    let standings = d.keys().chain(h.keys()).collect::<std::collections::BTreeSet<_>>().into_iter().map(|k| StandingCsv {
        standing: word(k),
        people_at_deadline: d.get(k).copied().unwrap_or(0),
        people_at_horizon: h.get(k).copied().unwrap_or(0),
        people_at_risk: sum.persons.total,
    });
    o.write("reconciliation.csv", &write_table(standings)?)?;
    let why = sum.unresolved.iter().map(|(r, n)| ReasonCsv { reason: word(r), people: *n, people_at_risk: sum.persons.total });
    o.write("unresolved.csv", &write_table(why)?)?;
    o.write("metrics.csv", &write_table(metrics(&sum))?)?;
    o.write("report.md", run_report(&m.sc.run.title, crate::engine::label(m.sc.run.mode), &sum).as_bytes())?;
    listing(&o.commit()?)
}

pub fn verified_manifest(dir: &Path) -> EngineResult<Manifest> {
    lco_core::io::verify_dir(dir)?;
    Ok(lco_core::io::read_json(&dir.join("manifest.json"))?)
}
/// analysis written by [crate::Engine::save_result]
pub fn read_result(dir: &Path) -> EngineResult<crate::api::JobResult> {
    Ok(lco_core::io::read_json(&dir.join("result.json"))?)
}
/// [[patch]] list from a toml file
pub fn read_patch(path: &Path) -> EngineResult<Vec<lco_core::scenario::PatchOp>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        patch: Vec<lco_core::scenario::PatchOp>,
    }
    let t = std::fs::read_to_string(path).map_err(|e| LcoError::new(LcoError::from(e).code, format!("cannot read {}", path.display())))?;
    let f: File = toml::from_str(&t).map_err(|e| LcoError::invalid(format!("{}: {e}", path.display())))?;
    Ok(f.patch)
}

pub fn listing(dir: &Path) -> EngineResult<ExportResult> {
    let sums = std::fs::read_to_string(dir.join("SHA256SUMS"))?;
    let files = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .map(|(h, n)| Ok(ExportedFile { path: n.into(), bytes: std::fs::metadata(dir.join(n))?.len(), sha256: h.into() }))
        .collect::<EngineResult<_>>()?;
    Ok(ExportResult { directory: dir.display().to_string(), files })
}

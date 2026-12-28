//! time_run SCENARIO SEED prints the wall time and end state of one run
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = std::time::Instant::now();
    let sc = lco_core::Scenario::load(a[1].as_ref()).unwrap();
    let load = t.elapsed();
    let m = std::sync::Arc::new(lco_sim::Model::new(sc, vec![]).unwrap());
    let build = t.elapsed() - load;
    let t = std::time::Instant::now();
    let mut s = lco_sim::Sim::new(m, a[2].parse().unwrap(), lco_sim::Trace::None).unwrap();
    s.run_to_end().unwrap();
    println!("load {load:?} build {build:?} run {:?}", t.elapsed());
    println!("{}", serde_json::to_string_pretty(&s.summary()).unwrap());
}

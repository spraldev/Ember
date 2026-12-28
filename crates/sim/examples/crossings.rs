//! crossings SCENARIO prints one csv row per household car
//! id then scheduled second then exit second
//! used by scripts/sumo/compare.py
fn main() {
    let path = std::env::args().nth(1).expect("scenario path");
    let sc = lco_core::Scenario::load(path.as_ref()).unwrap();
    let m = std::sync::Arc::new(lco_sim::Model::new(sc, vec![]).unwrap());
    let mut s = lco_sim::Sim::new(m.clone(), 1, lco_sim::Trace::None).unwrap();
    s.run_to_end().unwrap();
    println!("id,scheduled_s,exit_s");
    for (p, x) in m.sc.person.iter().zip(&s.st.persons) {
        let h = m.sc.household.iter().find(|h| h.id == p.household).unwrap();
        let exit = x.crossed_ms.map_or(String::new(), |t| format!("{}", t as f64 / 1000.0));
        println!("{},{},{exit}", p.id, h.ready_s.unwrap_or(0));
    }
}

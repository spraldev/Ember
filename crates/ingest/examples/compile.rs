//! compile one dataset: manifest path first then the output directory

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = lco_ingest::compile(a[1].as_ref(), a[2].as_ref()).unwrap_or_else(|e| panic!("{e}"));
    println!("{}", serde_json::to_string_pretty(&r).unwrap());
}

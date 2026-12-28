//! downloads an area and prints what the app makes of it
//!
//! cargo run --release --example place -- 38.02 23.80 8 "Penteli" looks at any place
//! ... --example place -- show looks at the map that ships with the app
//! ... --example place -- bundle renews that map
//! ... --example place -- bundle malibu renews another map that ships with the app
//! ... --example place -- name malibu looks up the name of its fire again
//! ... --example place -- index writes the list of them that the app shows

use ember::fetch::{self, Hit};
use ember::place::{self, Place, Source};

/// maps that ship with the app as id and name and county and centre and width
/// the example fire of each starts where the app would put it for any other place
#[rustfmt::skip]
const AREAS: [(&str, &str, &str, f64, f64, f64); 20] = [
    ("pacific-palisades", "Pacific Palisades", "Los Angeles County", 34.060, -118.530, 8.0),
    ("malibu", "Malibu", "Los Angeles County", 34.045, -118.690, 8.0),
    ("topanga", "Topanga", "Los Angeles County", 34.094, -118.603, 8.0),
    ("calabasas", "Calabasas", "Los Angeles County", 34.140, -118.650, 8.0),
    ("hollywood-hills", "Hollywood Hills", "Los Angeles County", 34.122, -118.350, 5.0),
    ("sunland-tujunga", "Sunland-Tujunga", "Los Angeles County", 34.262, -118.300, 8.0),
    ("la-canada-flintridge", "La Cañada Flintridge", "Los Angeles County", 34.210, -118.205, 8.0),
    ("sierra-madre", "Sierra Madre and Monrovia", "Los Angeles County", 34.165, -118.025, 8.0),
    ("santa-clarita", "Santa Clarita", "Los Angeles County", 34.410, -118.520, 11.0),
    ("rancho-palos-verdes", "Rancho Palos Verdes", "Los Angeles County", 33.765, -118.365, 8.0),
    ("big-bear-lake", "Big Bear Lake", "San Bernardino County", 34.246, -116.900, 8.0),
    ("laguna-beach", "Laguna Beach", "Orange County", 33.550, -117.770, 8.0),
    ("mill-valley", "Mill Valley", "Marin County", 37.906, -122.545, 8.0),
    ("montecito", "Montecito", "Santa Barbara County", 34.440, -119.650, 8.0),
    ("oakland-hills", "Oakland Hills", "Alameda County", 37.855, -122.225, 8.0),
    ("ojai", "Ojai", "Ventura County", 34.450, -119.245, 8.0),
    ("paradise", "Paradise", "Butte County", 39.760, -121.610, 11.0),
    ("ramona", "Ramona", "San Diego County", 33.040, -116.870, 11.0),
    ("santa-rosa", "Santa Rosa", "Sonoma County", 38.470, -122.690, 11.0),
    ("south-lake-tahoe", "South Lake Tahoe", "El Dorado County", 38.915, -119.985, 11.0),
];
const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/places");

/// downloads one of [AREAS]
/// its fire is named after the nearest canyon or peak on the map within a kilometre
fn ship(id: &str, today: &str) -> Result<Source, String> {
    let (_, name, county, lat, lon, width) = *AREAS.iter().find(|a| a.0 == id).ok_or_else(|| format!("{id} is not in the list"))?;
    let hit = Hit { name: name.into(), detail: format!("{county}, California, United States"), lat, lon, country: "us".into() };
    label(Source::fetch(&hit, width, today)?, id)
}
fn label(s: Source, id: &str) -> Result<Source, String> {
    let p = Place::new(Source::unpack(&s.pack()?)?)?;
    let at = p.frame.lon_lat(p.ignition);
    let feature = fetch::landform(at, 1000.0)?;
    let s = place::as_bundled(s, id, feature.as_deref().unwrap_or("Ignition"), at);
    std::fs::write(format!("{FOLDER}/{id}.json.gz"), s.pack()?).map_err(|e| e.to_string())?;
    Ok(s)
}
/// the list is read at start because unpacking every map would take seconds
fn index() -> Result<(), String> {
    let mut all = vec![];
    for id in std::iter::once(place::HOME).chain(AREAS.iter().map(|a| a.0)) {
        let bytes = std::fs::read(format!("{FOLDER}/{id}.json.gz")).map_err(|e| format!("{id}: {e}"))?;
        all.push(place::Saved::of(&Source::unpack(&bytes)?));
    }
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    std::fs::write(format!("{FOLDER}/index.json"), text + "\n").map_err(|e| e.to_string())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    if args.first().is_some_and(|x| x == "index") {
        return index();
    }
    let source = if args.len() == 2 && args[0] == "bundle" {
        ship(&args[1], &today)?
    } else if args.len() == 2 && args[0] == "name" && AREAS.iter().any(|a| a.0 == args[1]) {
        label(Source::unpack(&std::fs::read(format!("{FOLDER}/{}.json.gz", args[1])).map_err(|e| e.to_string())?)?, &args[1])?
    } else if args.first().is_some_and(|x| x == "show") {
        Source::unpack(include_bytes!("../places/altadena.json.gz"))?
    } else if args.first().is_some_and(|x| x == "bundle") {
        let hit = Hit {
            name: "Altadena".into(),
            detail: "Los Angeles County, California, United States".into(),
            lat: 34.190,
            lon: -118.127,
            country: "us".into(),
        };
        let s = place::as_bundled(Source::fetch(&hit, 8.0, &today)?, place::HOME, "Eaton Canyon", [-118.094, 34.187]);
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/places/altadena.json.gz"), s.pack()?).map_err(|e| e.to_string())?;
        s
    } else {
        let n = |i: usize| args.get(i).and_then(|x| x.parse::<f64>().ok()).ok_or("usage: place LAT LON WIDTH_KM [NAME]");
        let name = args.get(3).cloned().unwrap_or("Test".into());
        let hit = Hit { name, detail: String::new(), lat: n(0)?, lon: n(1)?, country: String::new() };
        Source::fetch(&hit, n(2)?, &today)?
    };

    let bytes = source.pack()?.len();
    let t = std::time::Instant::now();
    let p = Place::new(source)?;
    println!("{} | {:.0} x {:.0} m | {} | {} KB | built in {:?}", p.name(), p.frame.w, p.frame.h, p.frame.crs(), bytes / 1000, t.elapsed());
    println!(
        "{} edges, {} signals, {} home buildings, {:.0} dwellings",
        p.net.edges.len(),
        p.net.signals.len(),
        p.homes.len(),
        p.dwellings()
    );
    println!("ignition {:?} {:?}, wind from {}", p.ignition_name, p.ignition.map(f64::round), p.wind_from);
    for x in p.exits.iter().take(10) {
        println!("  {} {} {:.0}/h at {:?}", x.id, x.name, x.capacity(), x.at.map(f64::round));
    }
    println!(
        "{} exits, through {:?}",
        p.exits.len(),
        p.through.iter().map(|t| (&p.net.edges[t.0].name, &p.exits[t.1].name, t.2)).collect::<Vec<_>>()
    );
    for s in p.care.iter().chain(&p.schools).chain([&p.shelter, &p.centre, &p.depot, &p.park]) {
        println!("  {} {:?} mapped {}", s.name, s.stop.at.map(f64::round), s.mapped);
    }
    println!("picture {} KB", serde_json::to_vec(&p.picture()).map_err(|e| e.to_string())?.len() / 1000);
    Ok(())
}

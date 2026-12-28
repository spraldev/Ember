//! real map data for any place
//! search goes through nominatim and openstreetmap features through overpass
//! elevation comes from the public terrain tiles
//!
//! requests carry the search words or the coordinates of the area and a generic client name
//! nothing about the person or the machine is sent
//! downloads are kept on disk so a place is fetched once

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CLIENT: &str = "evacuation-exercise-desktop/0.1";
const SEARCH: &str = "https://nominatim.openstreetmap.org/search";
const OVERPASS: [&str; 2] = ["https://overpass-api.de/api/interpreter", "https://overpass.kumi.systems/api/interpreter"];
const TILES: &str = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";
const MAX_BYTES: u64 = 250 << 20;

static STEP: Mutex<String> = Mutex::new(String::new());
pub fn say(s: &str) {
    s.clone_into(&mut STEP.lock().unwrap_or_else(|e| e.into_inner()));
}
pub fn step() -> String {
    STEP.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn agent(timeout_s: u64) -> ureq::Agent {
    ureq::Agent::config_builder().user_agent(CLIENT).timeout_global(Some(Duration::from_secs(timeout_s))).build().into()
}
fn trouble(what: &str, e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(429 | 504) => format!("The {what} is busy. Wait a minute and try again."),
        ureq::Error::StatusCode(n) => format!("The {what} answered with error {n}."),
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
            format!("The {what} cannot be reached. Check the internet connection. Saved places work offline.")
        }
        ureq::Error::Timeout(_) => format!("The {what} took too long to answer."),
        e => format!("The {what} failed: {e}"),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Hit {
    pub name: String,
    pub detail: String,
    pub lat: f64,
    pub lon: f64,
    /// lowercase iso country code or empty
    #[serde(default)]
    pub country: String,
}

fn coordinates(q: &str) -> Option<Hit> {
    let (a, b) = q.split_once([',', ' '])?;
    let (lat, lon) = (a.trim().parse::<f64>().ok()?, b.trim_matches([',', ' ']).parse::<f64>().ok()?);
    let ok = lat.abs() <= 80.0 && lon.abs() <= 180.0;
    ok.then(|| Hit { name: format!("{lat:.3}, {lon:.3}"), detail: "Coordinates".into(), lat, lon, country: String::new() })
}

static LAST_SEARCH: Mutex<Option<Instant>> = Mutex::new(None); // nominatim allows one request a second

pub fn search(q: &str) -> Result<Vec<Hit>, String> {
    let q = q.trim();
    if q.is_empty() || q.len() > 200 {
        return Err("Type the name of a place.".into());
    }
    if let Some(h) = coordinates(q) {
        return Ok(vec![h]);
    }
    {
        let mut last = LAST_SEARCH.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(wait) = last.and_then(|t| Duration::from_millis(1100).checked_sub(t.elapsed())) {
            std::thread::sleep(wait);
        }
        *last = Some(Instant::now());
    }

    let what = "place search";
    let mut r = agent(20)
        .get(SEARCH)
        .query_pairs([("q", q), ("format", "jsonv2"), ("limit", "8"), ("addressdetails", "1"), ("accept-language", "en")])
        .call()
        .map_err(|e| trouble(what, &e))?;
    let bytes = r.body_mut().read_to_vec().map_err(|e| trouble(what, &e))?;
    let rows: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| format!("The {what} sent something unreadable."))?;
    let number = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    Ok(rows
        .iter()
        .filter_map(|r| {
            let full = r["display_name"].as_str()?;
            let first = full.split(',').next().unwrap_or(full);
            let name = r["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(first);
            Some(Hit {
                name: name.into(),
                detail: full.split_once(", ").map_or(full, |x| x.1).into(),
                lat: number(&r["lat"])?,
                lon: number(&r["lon"])?,
                country: r["address"]["country_code"].as_str().unwrap_or("").into(),
            })
        })
        .collect())
}

fn overpass(query: &str) -> Result<Vec<Value>, String> {
    #[derive(Deserialize)]
    struct Doc {
        elements: Vec<Value>,
        /// run-time errors arrive here with status 200
        remark: Option<String>,
    }
    let what = "OpenStreetMap server";
    let mut why = String::new();
    for url in OVERPASS {
        let got =
            agent(150).post(url).send_form([("data", query)]).and_then(|mut r| r.body_mut().with_config().limit(MAX_BYTES).read_to_vec());
        match got {
            Ok(bytes) => match serde_json::from_slice::<Doc>(&bytes) {
                Ok(Doc { remark: Some(r), .. }) => why = format!("The {what} could not finish: {r}. A smaller area may work."),
                Ok(d) => return Ok(d.elements),
                Err(_) => why = format!("The {what} sent something unreadable."),
            },
            Err(e) => why = trouble(what, &e),
        }
    }
    Err(why)
}

fn keep_tags(e: &mut Value, keep: &[&str]) {
    if let Some(t) = e.get_mut("tags").and_then(Value::as_object_mut) {
        t.retain(|k, _| keep.iter().any(|p| k == p || (p.ends_with(':') && k.starts_with(p))));
    }
}

pub fn roads(b: [f64; 4]) -> Result<Value, String> {
    let [w, s, e, n] = b;
    let query = format!(
        "[out:json][timeout:120][bbox:{s},{w},{n},{e}];\
         way[highway~\"^((motorway|trunk|primary|secondary|tertiary)(_link)?|unclassified|residential|living_street)$\"]->.w;\
         node(w.w)->.n;(rel(bw.w)[type=restriction];rel(bn.n)[type=restriction];)->.r;(.n;.w;.r;);out body qt;"
    );
    let mut all = overpass(&query)?;
    #[rustfmt::skip]
    let used = ["highway", "name", "ref", "oneway", "junction", "maxspeed", "maxspeed:", "lanes", "lanes:", "busway", "busway:",
        "motorcar", "motor_vehicle", "vehicle", "access", "barrier", "stop", "type", "restriction", "restriction:", "except", "width",
        "bus", "psv", "traffic_signals", "traffic_signals:", "direction", "emergency", "maxwidth", "maxwidth:", "lit"];
    for x in &mut all {
        keep_tags(x, &used);
    }
    Ok(json!({ "elements": all }))
}

pub fn surroundings(b: [f64; 4]) -> Result<Vec<Value>, String> {
    let [w, s, e, n] = b;
    let cover = [
        ("natural", "wood|scrub|heath|grassland|fell|tundra|water|wetland|bare_rock|scree|shingle|sand|beach|glacier"),
        (
            "landuse",
            "forest|meadow|grass|farmland|farmyard|orchard|vineyard|residential|commercial|retail|industrial|reservoir|basin|quarry|cemetery|allotments|recreation_ground|village_green|railway|military",
        ),
        ("leisure", "park|golf_course|nature_reserve|pitch|garden|common"),
    ];
    let areas: String = cover.iter().map(|(k, v)| format!("way[{k}~\"^({v})$\"];rel[type=multipolygon][{k}~\"^({v})$\"];")).collect();
    let q = format!(
        "[out:json][timeout:120][bbox:{s},{w},{n},{e}];(way[building];{areas}way[natural=coastline];way[waterway~\"^(river|stream|canal)$\"];\
         way[waterway=riverbank];way[railway=rail];);out tags geom qt;\
         node[place~\"^(city|town|village|suburb|neighbourhood|quarter|hamlet|locality)$\"][name];out body qt;\
         (nwr[amenity~\"^(school|kindergarten|nursing_home|social_facility|community_centre|townhall|fire_station|bus_station|hospital|college|place_of_worship)$\"];\
         nwr[leisure~\"^(park|stadium)$\"][name];nwr[healthcare~\"^(nursing|hospice)$\"];);out tags center qt;"
    );
    let mut all = overpass(&q)?;
    #[rustfmt::skip]
    let used = ["building", "building:levels", "building:flats", "natural", "landuse", "leisure", "waterway", "railway", "place", "name",
        "name:en", "amenity", "healthcare", "social_facility", "social_facility:for", "wetland", "intermittent", "tunnel", "shop", "office", "type"];
    for x in &mut all {
        keep_tags(x, &used);
    }
    Ok(all)
}

/// name of the nearest canyon or peak or ridge within m metres of a longitude and latitude
/// or else of the nearest stream that is not a drain
/// only used when the maps that ship with the app are made
pub fn landform([lon, lat]: [f64; 2], m: f64) -> Result<Option<String>, String> {
    let q = format!(
        "[out:json][timeout:60];(nwr(around:{m},{lat},{lon})[natural~\"^(valley|gorge|peak|ridge|hill|cliff|canyon)$\"][name];\
         way(around:{m},{lat},{lon})[waterway~\"^(stream|river)$\"][name];);out tags geom;"
    );
    let far = |p: &Value| {
        let (x, y) = (p["lon"].as_f64()? - lon, p["lat"].as_f64()? - lat);
        Some((x * lat.to_radians().cos()).hypot(y) * 111_320.0)
    };
    let near = |e: &Value| match e["geometry"].as_array() {
        Some(line) => line.iter().filter_map(far).min_by(f64::total_cmp),
        None => far(e),
    };
    let all = overpass(&q)?;
    let built = |n: &str| ["Channel", "Drain", "Storm", "Ditch"].iter().any(|w| n.contains(w));
    let named = all.iter().filter_map(|e| Some((e["tags"]["natural"].is_null(), near(e)?, e["tags"]["name"].as_str()?)));
    Ok(named
        .filter(|x| !built(x.2))
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
        .map(|x| if x.2.ends_with(" Canyon Creek") { x.2.trim_end_matches(" Creek") } else { x.2 }.to_string()))
}

/// height in metres at any point inside the tiles that cover a box
pub struct Terrain {
    zoom: u32,
    tiles: BTreeMap<(u32, u32), Vec<f32>>,
}
fn pixel(lon: f64, lat: f64, zoom: u32) -> [f64; 2] {
    let n = 256.0 * f64::from(1u32 << zoom);
    let y = lat.to_radians().tan().asinh();
    [(lon + 180.0) / 360.0 * n, (1.0 - y / std::f64::consts::PI) / 2.0 * n]
}
impl Terrain {
    pub fn fetch([w, s, e, n]: [f64; 4]) -> Result<Self, String> {
        // about 15 m a pixel in mid-latitudes and coarser if the box is large
        let mut zoom = 13;
        let span = |z| {
            let (a, b) = (pixel(w, n, z), pixel(e, s, z));
            [a[0] - 1.0, a[1] - 1.0, b[0] + 1.0, b[1] + 1.0].map(|v| (v / 256.0).max(0.0) as u32)
        };
        while (span(zoom)[2] - span(zoom)[0] + 1) * (span(zoom)[3] - span(zoom)[1] + 1) > 16 {
            zoom -= 1;
        }

        let [x0, y0, x1, y1] = span(zoom);
        let agent = agent(40);
        let mut tiles = BTreeMap::new();
        for x in x0..=x1 {
            for y in y0..=y1 {
                let url = format!("{TILES}/{zoom}/{x}/{y}.png");
                let what = "elevation server";
                let bytes = agent.get(&url).call().and_then(|mut r| r.body_mut().read_to_vec()).map_err(|e| trouble(what, &e))?;
                tiles.insert((x, y), heights(&bytes).ok_or_else(|| format!("The {what} sent an unreadable tile."))?);
            }
        }
        Ok(Self { zoom, tiles })
    }
    pub fn at(&self, lon: f64, lat: f64) -> f64 {
        let p = pixel(lon, lat, self.zoom).map(|v| v - 0.5);
        let get = |x: f64, y: f64| {
            let (x, y) = (x.max(0.0) as u32, y.max(0.0) as u32);
            self.tiles.get(&(x / 256, y / 256)).map(|t| f64::from(t[(y % 256 * 256 + x % 256) as usize]))
        };
        let (x, y) = (p[0].floor(), p[1].floor());
        let (fx, fy) = (p[0] - x, p[1] - y);
        let near = get(p[0].round(), p[1].round()).unwrap_or(0.0);
        let [a, b, c, d] = [(x, y), (x + 1.0, y), (x, y + 1.0), (x + 1.0, y + 1.0)].map(|(x, y)| get(x, y).unwrap_or(near));
        (a * (1.0 - fx) + b * fx) * (1.0 - fy) + (c * (1.0 - fx) + d * fx) * fy
    }
}
fn heights(bytes: &[u8]) -> Option<Vec<f32>> {
    let mut r = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let i = r.next_frame(&mut buf).ok()?;
    let step = i.color_type.samples();
    if (i.width, i.height, i.bit_depth) != (256, 256, png::BitDepth::Eight) || step < 3 {
        return None;
    }
    Some(buf.chunks_exact(step).map(|c| f32::from(c[0]) * 256.0 + f32::from(c[1]) + f32::from(c[2]) / 256.0 - 32768.0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_coordinates_need_no_server() {
        for q in ["-33.71, 150.31", "-33.71 150.31", " -33.71,150.31 "] {
            let h = &search(q).unwrap()[0];
            assert_eq!((h.lat, h.lon), (-33.71, 150.31), "{q}");
        }
        assert!(coordinates("12 Main Street").is_none());
        assert!(coordinates("95, 10").is_none());
        assert!(search("  ").is_err());
    }
}

//! compact replay frames with quantised positions and deltas and periodic keyframes
//!
//! the layout is little endian and varint means unsigned leb128
//!
//! <pre>
//! batch  = "LCOR" u16:version u16:0 u32:frames { u32:length frame }*
//! frame  = u8:type(0 key, 1 delta) varint:index varint:tick varint:tick_ms
//!          8 x varint:people by state, in PersonState order
//!          varint:removed { varint:step_id }*            (delta only)
//!          varint:changed { varint:step_id varint:road*4+kind varint:decimetres }*
//!          varint:roads   { varint:step_road varint:vehicles varint:fill_permille }*
//!          u8:closed_present [ varint:n { varint:step_road }* ]
//! </pre>
//!
//! ids inside a list ascend and each step is the difference to the previous one
//! with the first counted from 0
//!
//! a road with zero vehicles in a delta became empty
//!
//! key frames always carry the closed roads

use lco_core::event::PersonState;
use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

pub const REPLAY_VERSION: u16 = 1;
const MAGIC: &[u8; 4] = b"LCOR";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VehicleKind {
    Household,
    Fleet,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct FrameVehicle {
    pub id: u32,
    pub kind: VehicleKind,
    pub road: u32,
    /// metres from the start of the road to the nearest 0.1 m
    pub offset_m: f64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameRoad {
    pub road: u32,
    pub vehicles: u32,
    /// occupied share of jam storage in thousandths
    pub fill_permille: u32,
}

/// dynamic state at one moment
/// contains no geometry
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Frame {
    pub index: u32,
    pub tick: u32,
    pub t_s: f64,
    pub people: BTreeMap<PersonState, u32>,
    pub vehicles: Vec<FrameVehicle>,
    /// occupied roads only in ascending order
    pub roads: Vec<FrameRoad>,
    pub closed_roads: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Raw {
    pub index: u32,
    pub tick: u32,
    pub tick_ms: u32,
    pub people: [u32; 8],
    /// id then road times 4 plus kind then decimetres from the start of the road
    pub vehicles: Vec<(u32, u32, u32)>,
    /// road then vehicles then fill in thousandths
    pub roads: Vec<(u32, u32, u32)>,
    pub closed: Vec<u32>,
}

impl Raw {
    pub fn to_frame(&self) -> Frame {
        Frame {
            index: self.index,
            tick: self.tick,
            t_s: f64::from(self.tick) * f64::from(self.tick_ms) / 1000.0,
            people: PersonState::ALL.into_iter().map(|s| (s, self.people[s as usize])).collect(),
            vehicles: self
                .vehicles
                .iter()
                .map(|&(id, rk, dm)| FrameVehicle {
                    id,
                    kind: [VehicleKind::Household, VehicleKind::Fleet, VehicleKind::Background][(rk & 3) as usize % 3],
                    road: rk >> 2,
                    offset_m: f64::from(dm) / 10.0,
                })
                .collect(),
            roads: self.roads.iter().map(|&(road, vehicles, fill_permille)| FrameRoad { road, vehicles, fill_permille }).collect(),
            closed_roads: self.closed.clone(),
        }
    }
}

fn put(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// ids that vanished since the frame before and then current entries that are new or different
fn diff(before: &[(u32, u32, u32)], now: &[(u32, u32, u32)]) -> (Vec<u32>, Vec<(u32, u32, u32)>) {
    let (mut gone, mut changed) = (vec![], vec![]);
    let (mut i, mut j) = (0, 0);
    while i < before.len() || j < now.len() {
        match (before.get(i), now.get(j)) {
            (Some(a), Some(b)) if a.0 == b.0 => {
                if a != b {
                    changed.push(*b);
                }
                i += 1;
                j += 1;
            }
            (Some(a), b) if b.is_none_or(|b| a.0 < b.0) => {
                gone.push(a.0);
                i += 1;
            }
            (_, Some(b)) => {
                changed.push(*b);
                j += 1;
            }
            _ => unreachable!("one side has entries"),
        }
    }
    (gone, changed)
}

pub(crate) fn encode(now: &Raw, before: Option<&Raw>) -> Vec<u8> {
    let mut o = vec![u8::from(before.is_some())];
    for v in [now.index, now.tick, now.tick_ms].into_iter().chain(now.people) {
        put(&mut o, v);
    }
    let ids = |o: &mut Vec<u8>, v: &[u32]| {
        put(o, v.len() as u32);
        let mut last = 0;
        for x in v {
            put(o, x - last);
            last = *x;
        }
    };
    let rows = |o: &mut Vec<u8>, v: &[(u32, u32, u32)]| {
        put(o, v.len() as u32);
        let mut last = 0;
        for (id, a, b) in v {
            put(o, id - last);
            put(o, *a);
            put(o, *b);
            last = *id;
        }
    };
    match before {
        None => {
            rows(&mut o, &now.vehicles);
            rows(&mut o, &now.roads);
        }
        Some(b) => {
            let (gone, changed) = diff(&b.vehicles, &now.vehicles);
            ids(&mut o, &gone);
            rows(&mut o, &changed);
            let (gone, mut changed) = diff(&b.roads, &now.roads);
            changed.extend(gone.into_iter().map(|r| (r, 0, 0)));
            changed.sort_unstable();
            rows(&mut o, &changed);
        }
    }
    let closed = before.is_none_or(|b| b.closed != now.closed);
    o.push(u8::from(closed));
    if closed {
        ids(&mut o, &now.closed);
    }
    o
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn byte(&mut self) -> Result<u8> {
        let (b, rest) = self.0.split_first().ok_or_else(|| LcoError::corrupt("replay data ends early"))?;
        self.0 = rest;
        Ok(*b)
    }
    fn take(&mut self) -> Result<u32> {
        let mut v = 0u64;
        for k in 0..5 {
            let b = self.byte()?;
            v |= u64::from(b & 0x7f) << (7 * k);
            if b & 0x80 == 0 {
                return u32::try_from(v).map_err(|_| LcoError::corrupt("replay number too large"));
            }
        }
        Err(LcoError::corrupt("replay number too long"))
    }
    fn count(&mut self, bytes_each: usize) -> Result<usize> {
        let n = self.take()? as usize;
        if n.saturating_mul(bytes_each) > self.0.len() {
            return Err(LcoError::corrupt("replay list longer than the data"));
        }
        Ok(n)
    }
    fn ids(&mut self) -> Result<Vec<u32>> {
        let n = self.count(1)?;
        let mut last = 0u32;
        (0..n).map(|_| self.next_id(&mut last)).collect()
    }
    fn next_id(&mut self, last: &mut u32) -> Result<u32> {
        *last = last.checked_add(self.take()?).ok_or_else(|| LcoError::corrupt("replay id overflow"))?;
        Ok(*last)
    }
    fn rows(&mut self) -> Result<Vec<(u32, u32, u32)>> {
        let n = self.count(3)?;
        let mut last = 0u32;
        (0..n).map(|_| Ok((self.next_id(&mut last)?, self.take()?, self.take()?))).collect()
    }
}

fn merge(before: &[(u32, u32, u32)], gone: &[u32], changed: Vec<(u32, u32, u32)>) -> Vec<(u32, u32, u32)> {
    let mut m: BTreeMap<u32, (u32, u32)> = before.iter().map(|r| (r.0, (r.1, r.2))).collect();
    for g in gone {
        m.remove(g);
    }
    m.extend(changed.into_iter().map(|r| (r.0, (r.1, r.2))));
    m.into_iter().map(|(a, (b, c))| (a, b, c)).collect()
}

pub(crate) fn decode(bytes: &[u8], before: Option<&Raw>) -> Result<Raw> {
    let mut r = Reader(bytes);
    let delta = match r.byte()? {
        0 => false,
        1 => true,
        _ => return Err(LcoError::corrupt("unknown replay frame type")),
    };
    let mut f = Raw { index: r.take()?, tick: r.take()?, tick_ms: r.take()?, ..Raw::default() };
    for p in &mut f.people {
        *p = r.take()?;
    }
    let base = if delta {
        let b = before.filter(|b| b.index.checked_add(1) == Some(f.index));
        Some(b.ok_or_else(|| LcoError::invalid("delta frame without its predecessor; start at a keyframe"))?)
    } else {
        None
    };

    let gone = if delta { r.ids()? } else { vec![] };
    let changed = r.rows()?;
    f.vehicles = merge(base.map_or(&[], |b| &b.vehicles), &gone, changed);
    let roads = r.rows()?;
    f.roads = merge(base.map_or(&[], |b| &b.roads), &[], roads);
    f.roads.retain(|x| x.1 > 0);
    f.closed = match (r.byte()?, base) {
        (1, _) => r.ids()?,
        (0, Some(b)) => b.closed.clone(),
        _ => return Err(LcoError::corrupt("keyframe without closures")),
    };
    if !r.0.is_empty() {
        return Err(LcoError::corrupt("trailing bytes after replay frame"));
    }
    Ok(f)
}

#[derive(Debug, Default)]
pub(crate) struct Track {
    frames: Vec<Vec<u8>>,
    last: Option<Raw>,
    pub bytes: u64,
    pub truncated: bool,
}
impl Track {
    pub fn len(&self) -> u32 {
        self.frames.len() as u32
    }
    pub fn push(&mut self, mut f: Raw, every: u32, max_bytes: u64) {
        if self.truncated {
            return;
        }
        f.index = self.len();
        let key = f.index.is_multiple_of(every.max(1));
        let b = encode(&f, self.last.as_ref().filter(|_| !key));
        if self.bytes + b.len() as u64 > max_bytes {
            self.truncated = true;
            return;
        }
        self.bytes += b.len() as u64;
        self.frames.push(b);
        self.last = Some(f);
    }
    /// random access that decodes from the keyframe at or before i
    pub fn frame(&self, i: u32, every: u32) -> Result<Raw> {
        if i >= self.len() {
            return Err(LcoError::not_found(format!("frame {i} of {}", self.len())));
        }
        let first = i - i % every.max(1);
        let mut at: Option<Raw> = None;
        for k in first..=i {
            at = Some(decode(&self.frames[k as usize], at.as_ref())?);
        }
        Ok(at.expect("at least the keyframe"))
    }
    pub fn batch(&self, from: u32, count: u32, every: u32) -> Result<Vec<u8>> {
        if from >= self.len() {
            return Err(LcoError::not_found(format!("frame {from} of {}", self.len())));
        }
        let to = from.saturating_add(count).min(self.len());
        let mut o = MAGIC.to_vec();
        o.extend(REPLAY_VERSION.to_le_bytes());
        o.extend(0u16.to_le_bytes());
        o.extend((to - from).to_le_bytes());
        let first = encode(&self.frame(from, every)?, None);
        for (k, b) in std::iter::once(&first).chain(&self.frames[from as usize + 1..to as usize]).enumerate() {
            let _ = k;
            o.extend((b.len() as u32).to_le_bytes());
            o.extend(b);
        }
        Ok(o)
    }
}

/// reference decoder for a batch
pub fn decode_batch(bytes: &[u8]) -> Result<Vec<Frame>> {
    let bad = || LcoError::corrupt("not a replay batch");
    let head = bytes.get(..12).filter(|h| &h[..4] == MAGIC).ok_or_else(bad)?;
    let version = u16::from_le_bytes([head[4], head[5]]);
    if version != REPLAY_VERSION {
        return Err(LcoError::new(lco_core::ErrorCode::UnsupportedSchema, format!("replay version {version}")));
    }
    let n = u32::from_le_bytes(head[8..12].try_into().expect("4 bytes"));
    let mut rest = &bytes[12..];
    let (mut out, mut last) = (vec![], None);
    for _ in 0..n {
        let len = rest.get(..4).ok_or_else(bad)?;
        let len = u32::from_le_bytes(len.try_into().expect("4 bytes")) as usize;
        let body = rest.get(4..).and_then(|r| r.get(..len)).ok_or_else(bad)?;
        let f = decode(body, last.as_ref())?;
        out.push(f.to_frame());
        last = Some(f);
        rest = &rest[4 + len..];
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn raws() -> impl Strategy<Value = Vec<Raw>> {
        let row = (0u32..60, 0u32..4000, 0u32..20_000);
        let one = (
            proptest::collection::btree_map(0u32..60, (0u32..4000, 0u32..20_000), 0..30),
            proptest::collection::btree_map(0u32..50, (1u32..90, 0u32..1000), 0..20),
            proptest::collection::btree_set(0u32..50, 0..4),
            proptest::array::uniform8(0u32..500),
        );
        let _ = row;
        proptest::collection::vec(one, 1..40).prop_map(|v| {
            v.into_iter()
                .enumerate()
                .map(|(i, (veh, roads, closed, people))| Raw {
                    index: i as u32,
                    tick: i as u32 * 10,
                    tick_ms: 1000,
                    people,
                    vehicles: veh.into_iter().map(|(a, (b, c))| (a, (b / 4) * 4 + b % 3, c)).collect(),
                    roads: roads.into_iter().map(|(a, (b, c))| (a, b, c)).collect(),
                    closed: closed.into_iter().collect(),
                })
                .collect()
        })
    }
    proptest! {
        #[test]
        fn any_window_decodes_to_the_original(fs in raws(), every in 1u32..9, from in 0u32..40, count in 1u32..40) {
            let mut t = Track::default();
            for f in &fs {
                t.push(f.clone(), every, u64::MAX);
            }
            for (i, f) in fs.iter().enumerate() {
                prop_assert_eq!(&t.frame(i as u32, every).unwrap(), f);
            }
            let from = from % fs.len() as u32;
            let got = decode_batch(&t.batch(from, count, every).unwrap()).unwrap();
            let want: Vec<_> = fs.iter().skip(from as usize).take(count as usize).map(Raw::to_frame).collect();
            prop_assert_eq!(got, want);
        }
        #[test]
        fn hostile_bytes_never_panic(mut b in proptest::collection::vec(any::<u8>(), 0..200), n in 0u32..5) {
            let _ = decode_batch(&b);
            let mut h = MAGIC.to_vec();
            h.extend([1, 0, 0, 0]);
            h.extend(n.to_le_bytes());
            h.append(&mut b);
            let _ = decode_batch(&h);
        }
    }
    #[test]
    fn a_full_store_stops_and_says_so() {
        let mut t = Track::default();
        for _ in 0..10 {
            t.push(Raw::default(), 4, 40);
        }
        assert!(t.truncated && t.len() < 10 && t.bytes <= 40);
    }
}

//! edie measurements over directed space-time windows
//!
//! inside a cell the trajectory is rebuilt as free-flow travel from the upstream end
//! then a standstill at the downstream end until discharge
//! this is exact for isolated vehicles and for blocked ones and needs no knowledge of the future
//! the error is bounded by one cell
//!
//! every vehicle second has one owner
//! driving through [from, to) belongs to the span that covers it
//! a vehicle standing at x belongs to the span with from < x <= to
//! because it came from upstream and has not left
//! so a queue at the end of an edge is on that edge and never on the next one
//! and of two spans that meet at x the upstream one owns it
//! time bins are [start, end)
//! there is no tolerance so a span meant to reach a stop line must end at the edge's own length

use serde::{Deserialize, Serialize};

/// window on one edge in integer millimetres from its start
/// see above for its ends
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub from_mm: i64,
    pub to_mm: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Edie {
    pub distance_mm: i64,
    pub time_ms: i64,
    pub visits: u32,
}
impl Edie {
    /// None when nobody was inside and 0 when occupied but stationary
    pub fn speed_mps(&self) -> Option<f64> {
        (self.time_ms > 0).then(|| self.distance_mm as f64 / self.time_ms as f64)
    }
    pub fn merge(self, o: Self) -> Self {
        Self { distance_mm: self.distance_mm + o.distance_mm, time_ms: self.time_ms + o.time_ms, visits: self.visits + o.visits }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Dwell {
    pub enter_ms: i64,
    pub traverse_ms: i64,
    /// discharge or the observation time if still inside
    pub exit_ms: i64,
    pub cell_start_mm: i64,
    pub cell_len_mm: i64,
}

/// the same road counted once
/// spans of one edge that overlap or meet become one
pub fn union<E: PartialEq>(spans: Vec<(E, Span)>) -> Vec<(E, Span)> {
    let mut out: Vec<(E, Span)> = vec![];
    for (e, mut s) in spans {
        let mut at = out.len();
        // each absorbed span can make another one touch so start over until nothing changes
        while let Some(i) = out.iter().position(|(f, o)| *f == e && o.from_mm <= s.to_mm && s.from_mm <= o.to_mm) {
            let (_, o) = out.remove(i);
            s = Span { from_mm: s.from_mm.min(o.from_mm), to_mm: s.to_mm.max(o.to_mm) };
            at = at.min(i);
        }
        out.insert(at.min(out.len()), (e, s));
    }
    out
}

pub fn record(bins: &mut [Edie], bin_ms: i64, span: Span, d: Dwell) {
    let end_mm = d.cell_start_mm + d.cell_len_mm;
    let (lo, hi) = (span.from_mm.max(d.cell_start_mm), span.to_mm.min(end_mm));
    if lo >= hi || d.exit_ms <= d.enter_ms {
        return;
    }
    let arrive = (d.enter_ms + d.traverse_ms).min(d.exit_ms);
    let time_at = |x: i64| d.enter_ms + (x - d.cell_start_mm) * d.traverse_ms / d.cell_len_mm;
    let pos_at = |t: i64| d.cell_start_mm + (t - d.enter_ms) * d.cell_len_mm / d.traverse_ms.max(1);
    // moving phase inside the window: [t0, t1) covers [lo, reach]
    let (t0, full) = (time_at(lo), time_at(hi));
    let (t1, reach) = if full <= arrive { (full, hi) } else { (arrive, pos_at(arrive).clamp(lo, hi)) };
    let place = |t: i64| {
        if t <= t0 {
            lo
        } else if t >= t1 {
            reach
        } else {
            pos_at(t).clamp(lo, reach)
        }
    };

    let mut last_bin = i64::MIN;
    let mut each = |a: i64, b: i64, moving: bool| {
        let mut t = a;
        while t < b {
            let k = t.div_euclid(bin_ms);
            let e = ((k + 1) * bin_ms).min(b);
            if let Some(bin) = usize::try_from(k).ok().and_then(|k| bins.get_mut(k)) {
                bin.time_ms += e - t;
                if moving {
                    // differences of one position function telescope to the exact distance
                    bin.distance_mm += place(e) - place(t);
                }
                if last_bin != k {
                    bin.visits += 1;
                    last_bin = k;
                }
            }
            t = e;
        }
    };
    each(t0, t1, true);
    // it stands at end_mm which this span owns if it reaches that far
    // from < end holds here
    if span.to_mm >= end_mm {
        each(arrive, d.exit_ms, false);
    }
    // a stretch passed in less than the clock's millisecond takes no time but is still driven
    if t1 <= t0
        && t0 <= arrive
        && let Some(bin) = usize::try_from(t0.div_euclid(bin_ms)).ok().and_then(|k| bins.get_mut(k))
    {
        bin.distance_mm += reach - lo;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const M: i64 = 1000;
    fn one(d: Dwell, span: (i64, i64), bin: i64, n: usize) -> Vec<Edie> {
        let mut b = vec![Edie::default(); n];
        record(&mut b, bin, Span { from_mm: span.0 * M, to_mm: span.1 * M }, d);
        b
    }

    #[test]
    fn t13_01_empty_detector_is_null() {
        assert_eq!(Edie::default().speed_mps(), None);
    }
    #[test]
    fn t13_02_occupied_stationary_is_zero() {
        // arrived at 10 s and still there at 1800 s so the second bin saw no motion
        let d = Dwell { enter_ms: 0, traverse_ms: 10_000, exit_ms: 1_800_000, cell_start_mm: 0, cell_len_mm: 100 * M };
        let b = one(d, (0, 100), 900_000, 2);
        assert_eq!(b[1].speed_mps(), Some(0.0));
        assert_eq!(b[1].time_ms, 900_000);
    }
    #[test]
    fn t13_03_moving_and_stopped_vehicle_seconds_give_5_mps() {
        // 100 m in 10 s plus 10 stopped vehicle seconds
        let d = Dwell { enter_ms: 0, traverse_ms: 10_000, exit_ms: 20_000, cell_start_mm: 0, cell_len_mm: 100 * M };
        assert_eq!(one(d, (0, 100), 900_000, 1)[0].speed_mps(), Some(5.0));
    }
    #[test]
    fn t13_04_partial_window_clips_distance() {
        let d = Dwell { enter_ms: 0, traverse_ms: 10_000, exit_ms: 10_000, cell_start_mm: 0, cell_len_mm: 100 * M };
        let b = one(d, (25, 65), 900_000, 1);
        assert_eq!((b[0].distance_mm, b[0].time_ms), (40 * M, 4_000));
        assert_eq!(b[0].speed_mps(), Some(10.0));
    }
    #[test]
    fn t13_05_stopped_queue_is_included() {
        let d = Dwell { enter_ms: 0, traverse_ms: 10_000, exit_ms: 110_000, cell_start_mm: 0, cell_len_mm: 100 * M };
        let e = one(d, (0, 100), 900_000, 1)[0];
        assert_eq!(e.time_ms, 110_000);
        assert!(e.speed_mps().unwrap() < 1.0);
    }
    #[test]
    fn t13_11_timestamp_on_right_boundary_belongs_to_next_bin() {
        let d = Dwell { enter_ms: 900_000, traverse_ms: 10_000, exit_ms: 910_000, cell_start_mm: 0, cell_len_mm: 100 * M };
        let b = one(d, (0, 100), 900_000, 2);
        assert_eq!(b[0], Edie::default());
        assert_eq!(b[1].distance_mm, 100 * M);
    }
    #[test]
    fn traversal_split_over_bins_keeps_total_distance() {
        let d = Dwell { enter_ms: 895_123, traverse_ms: 10_007, exit_ms: 905_130, cell_start_mm: 7, cell_len_mm: 99_991 };
        let b = one(d, (0, 200), 900_000, 2);
        assert_eq!(b[0].distance_mm + b[1].distance_mm, 99_991);
        assert_eq!(b[0].time_ms + b[1].time_ms, 10_007);
    }
    /// 100 m in 10 s then stop_s at the stop line
    fn queued(stop_s: i64) -> Dwell {
        Dwell { enter_ms: 0, traverse_ms: 10_000, exit_ms: 10_000 + stop_s * 1000, cell_start_mm: 0, cell_len_mm: 100 * M }
    }
    fn in_mm(d: Dwell, from_mm: i64, to_mm: i64, bin: i64, n: usize) -> Vec<Edie> {
        let mut b = vec![Edie::default(); n];
        record(&mut b, bin, Span { from_mm, to_mm }, d);
        b
    }

    #[test]
    fn a_span_that_reaches_the_stop_line_owns_the_queue() {
        let e = in_mm(queued(60), 40 * M, 100 * M, 900_000, 1)[0];
        assert_eq!((e.distance_mm, e.time_ms), (60 * M, 6_000 + 60_000));
        // longer than the cell but the same queue counted once
        assert_eq!(in_mm(queued(60), 40 * M, 180 * M, 900_000, 1)[0], e);
    }
    #[test]
    fn a_span_that_ends_upstream_of_the_queue_gains_no_waiting() {
        for to in [60 * M, 100 * M - 1] {
            let e = in_mm(queued(3_600), 0, to, 9_000_000, 1)[0];
            assert_eq!((e.distance_mm, e.time_ms), (to, to / 10));
        }
        assert_eq!(in_mm(queued(3_600), 100 * M, 150 * M, 9_000_000, 1)[0], Edie::default());
    }
    #[test]
    fn adjacent_spans_share_every_vehicle_second_without_duplication() {
        // two cells with a stop at the end of each
        // cut at every kind of place over three bins
        let first = Dwell { enter_ms: 5_123, traverse_ms: 7_777, exit_ms: 40_009, cell_start_mm: 0, cell_len_mm: 97_531 };
        let second = Dwell { enter_ms: 40_009, traverse_ms: 7_779, exit_ms: 88_888, cell_start_mm: 97_531, cell_len_mm: 97_532 };
        let whole = |from, to| {
            let mut b = vec![Edie::default(); 3];
            [first, second].iter().for_each(|d| record(&mut b, 30_000, Span { from_mm: from, to_mm: to }, *d));
            b
        };
        let all = whole(0, 195_063);
        assert_eq!(all.iter().map(|e| e.time_ms).sum::<i64>(), 88_888 - 5_123);
        assert_eq!(all.iter().map(|e| e.distance_mm).sum::<i64>(), 195_063);
        for cut in [1, 50_000, 97_530, 97_531, 97_532, 150_001, 195_062] {
            let (a, b) = (whole(0, cut), whole(cut, 195_063));
            for (k, e) in all.iter().enumerate() {
                assert_eq!(
                    (a[k].time_ms + b[k].time_ms, a[k].distance_mm + b[k].distance_mm),
                    (e.time_ms, e.distance_mm),
                    "cut {cut}, bin {k}"
                );
            }
        }
    }
    #[test]
    fn a_stop_over_several_bins_is_split_at_their_edges() {
        let b = in_mm(queued(80), 0, 100 * M, 30_000, 4);
        assert_eq!(b.iter().map(|e| e.time_ms).collect::<Vec<_>>(), [30_000, 30_000, 30_000, 0]);
        assert_eq!(b.iter().map(|e| e.distance_mm).collect::<Vec<_>>(), [100 * M, 0, 0, 0]);
        assert_eq!((b[1].speed_mps(), b[3].speed_mps()), (Some(0.0), None));
    }
    #[test]
    fn a_vehicle_seen_halfway_has_driven_half_the_distance() {
        let d = Dwell { exit_ms: 5_000, ..queued(0) };
        assert_eq!(in_mm(d, 0, 100 * M, 900_000, 1)[0], Edie { distance_mm: 50 * M, time_ms: 5_000, visits: 1 });
        assert_eq!(in_mm(d, 60 * M, 100 * M, 900_000, 1)[0], Edie::default());
    }
    #[test]
    fn overlapping_spans_of_one_edge_become_one() {
        let s = |a, b| Span { from_mm: a, to_mm: b };
        let u = union(vec![("a", s(0, 10)), ("b", s(0, 10)), ("a", s(20, 30)), ("a", s(8, 20)), ("a", s(40, 50))]);
        assert_eq!(u, [("a", s(0, 30)), ("b", s(0, 10)), ("a", s(40, 50))]);
    }
}

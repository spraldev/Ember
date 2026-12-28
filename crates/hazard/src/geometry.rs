//! planar predicates in metres
//! polygons are closed sets so touching counts as affected

use lco_core::{LcoError, Result};

pub type P = [f64; 2];
/// shell followed by holes
/// rings may or may not repeat their first vertex
pub type Polygon = Vec<Vec<P>>;

fn cross(o: P, a: P, b: P) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}
fn on_segment(p: P, a: P, b: P) -> bool {
    let tol = 1e-9 * (1.0 + (a[0] - b[0]).abs() + (a[1] - b[1]).abs());
    cross(a, b, p).abs() <= tol
        && p[0] >= a[0].min(b[0]) - 1e-9
        && p[0] <= a[0].max(b[0]) + 1e-9
        && p[1] >= a[1].min(b[1]) - 1e-9
        && p[1] <= a[1].max(b[1]) + 1e-9
}
pub fn segments_touch(a: P, b: P, c: P, d: P) -> bool {
    let (d1, d2, d3, d4) = (cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return true;
    }
    on_segment(a, c, d) || on_segment(b, c, d) || on_segment(c, a, b) || on_segment(d, a, b)
}

fn point_segment(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}
fn segment_distance(a: P, b: P, c: P, d: P) -> f64 {
    if segments_touch(a, b, c, d) {
        return 0.0;
    }
    point_segment(a, c, d).min(point_segment(b, c, d)).min(point_segment(c, a, b)).min(point_segment(d, a, b))
}

/// ring edges with the ring closed if needed
fn sides(r: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    let n = if r.len() > 1 && r.first() == r.last() { r.len() - 1 } else { r.len() };
    (0..n).map(move |i| (r[i], r[(i + 1) % n]))
}
fn in_ring(p: P, r: &[P]) -> bool {
    let mut inside = false;
    for (a, b) in sides(r) {
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

/// closed point-in-polygon test where every boundary is inside even around a hole
pub fn contains(poly: &Polygon, p: P) -> bool {
    let Some(shell) = poly.first() else { return false };
    if poly.iter().any(|r| sides(r).any(|(a, b)| on_segment(p, a, b))) {
        return true;
    }
    in_ring(p, shell) && !poly[1..].iter().any(|h| in_ring(p, h))
}

/// whether a polyline comes within buffer_m of a polygon
/// a line wholly inside a hole and farther than the buffer from its edge is clear
pub fn line_hits(poly: &Polygon, line: &[P], buffer_m: f64) -> bool {
    if line.iter().any(|p| contains(poly, *p)) {
        return true;
    }
    line.windows(2).any(|w| {
        poly.iter().any(|r| {
            sides(r).any(|(a, b)| segments_touch(w[0], w[1], a, b) || (buffer_m > 0.0 && segment_distance(w[0], w[1], a, b) <= buffer_m))
        })
    })
}

pub fn check_polygon(poly: &Polygon) -> Result<()> {
    if poly.is_empty() {
        return Err(LcoError::invalid("polygon has no shell"));
    }
    for r in poly {
        let s: Vec<(P, P)> = sides(r).collect();
        if s.len() < 3 {
            return Err(LcoError::invalid("ring has fewer than three vertices"));
        }
        if s.iter().any(|(a, b)| !a.iter().chain(b).all(|v| v.is_finite())) {
            return Err(LcoError::invalid("ring has non-finite coordinates"));
        }

        // sweep on x so large perimeters stay well below quadratic time
        let mut order: Vec<usize> = (0..s.len()).collect();
        let lo = |i: usize| s[i].0[0].min(s[i].1[0]);
        order.sort_by(|a, b| lo(*a).total_cmp(&lo(*b)));
        for (k, &i) in order.iter().enumerate() {
            let hi = s[i].0[0].max(s[i].1[0]);
            for &j in &order[k + 1..] {
                if lo(j) > hi {
                    break;
                }
                let (a, b) = (i.min(j), i.max(j));
                let adjacent = b == a + 1 || (a == 0 && b == s.len() - 1);
                if !adjacent && segments_touch(s[i].0, s[i].1, s[j].0, s[j].1) {
                    return Err(LcoError::invalid(format!("ring crosses itself (sides {a} and {b})")));
                }
            }
        }
    }
    Ok(())
}

pub fn area(poly: &Polygon) -> f64 {
    let ring = |r: &[P]| sides(r).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() / 2.0;
    poly.first().map_or(0.0, |s| ring(s)) - poly.iter().skip(1).map(|h| ring(h)).sum::<f64>()
}

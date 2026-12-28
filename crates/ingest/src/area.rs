//! which part of an area a disc covers in projected metres
//! areas and discs are closed sets so touching counts

use lco_core::{LcoError, Result};
use serde::{Deserialize, Serialize};

pub type P = [f64; 2];
/// shell followed by holes
/// rings may or may not repeat their first vertex
pub type Rings = Vec<Vec<P>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cover {
    None,
    /// some of it but this says nothing about who lives in that part
    Part,
    Whole,
}

fn sides(r: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()]))
}
fn gap(p: P, (a, b): (P, P)) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}
fn in_ring(p: P, r: &[P]) -> bool {
    sides(r).filter(|(a, b)| (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]).count() % 2 == 1
}
/// inside the shell and in no hole
/// the boundary is left to the caller
fn encloses(poly: &Rings, p: P) -> bool {
    poly.first().is_some_and(|s| in_ring(p, s)) && !poly[1..].iter().any(|h| in_ring(p, h))
}

pub fn within(p: P, centre: P, radius: f64) -> bool {
    (p[0] - centre[0]).hypot(p[1] - centre[1]) <= radius
}

/// cover of one or several polygons by the disc
/// a disc inside the area counts and so does an area inside the disc
/// a boundary that crosses the disc between two corners counts too
/// a disc inside a hole does not
pub fn cover(polys: &[Rings], centre: P, radius: f64) -> Cover {
    // a disc is convex so it holds a polygon exactly if it holds the corners of the shell
    if !polys.is_empty() && polys.iter().all(|p| p[0].iter().all(|q| within(*q, centre, radius))) {
        return Cover::Whole;
    }
    let part = |p: &Rings| encloses(p, centre) || p.iter().any(|r| sides(r).any(|s| gap(centre, s) <= radius));
    if polys.iter().any(part) { Cover::Part } else { Cover::None }
}

/// refuse outlines that enclose nothing since no home could ever be placed in them
pub fn check(poly: &Rings) -> Result<()> {
    if poly.is_empty() {
        return Err(LcoError::corrupt("polygon without a shell"));
    }
    for r in poly {
        let twice: f64 = sides(r).map(|(a, b)| (a[0] - r[0][0]) * (b[1] - r[0][1]) - (b[0] - r[0][0]) * (a[1] - r[0][1])).sum();
        // NaN fails too
        if r.len() < 3 || !twice.is_finite() || twice.abs() < 1e-6 {
            return Err(LcoError::corrupt(format!("ring of {} points encloses no area", r.len())));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sq(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<P> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]]
    }

    #[test]
    fn containment_counts_both_ways() {
        let z = [vec![sq(0.0, 0.0, 1000.0, 1000.0)]];
        assert_eq!(cover(&z, [500.0, 500.0], 100.0), Cover::Part, "a disc far from every corner");
        assert_eq!(cover(&z, [500.0, 500.0], 800.0), Cover::Whole);
        assert_eq!(cover(&z, [5000.0, 500.0], 800.0), Cover::None);
    }
    #[test]
    fn a_side_may_cross_the_disc_with_no_corner_inside() {
        let strip = [vec![sq(-5000.0, 90.0, 5000.0, 95.0)]];
        assert_eq!(cover(&strip, [0.0, 0.0], 100.0), Cover::Part);
        assert_eq!(cover(&strip, [0.0, 0.0], 89.9), Cover::None);
    }
    #[test]
    fn touching_counts() {
        let z = [vec![sq(100.0, -50.0, 200.0, 50.0)]];
        assert_eq!(cover(&z, [0.0, 0.0], 100.0), Cover::Part);
        assert!(within([100.0, 0.0], [0.0, 0.0], 100.0) && !within([100.001, 0.0], [0.0, 0.0], 100.0));
    }
    #[test]
    fn a_disc_inside_a_hole_reaches_nothing() {
        let z = [vec![sq(0.0, 0.0, 1000.0, 1000.0), sq(300.0, 300.0, 700.0, 700.0)]];
        assert_eq!(cover(&z, [500.0, 500.0], 199.0), Cover::None);
        assert_eq!(cover(&z, [500.0, 500.0], 200.0), Cover::Part);
    }
    #[test]
    fn any_part_of_a_multipolygon_can_be_reached() {
        let z = [vec![sq(0.0, 0.0, 10.0, 10.0)], vec![sq(5000.0, 0.0, 9000.0, 4000.0)]];
        assert_eq!(cover(&z, [7000.0, 2000.0], 50.0), Cover::Part);
        assert_eq!(cover(&z, [5.0, 5.0], 50.0), Cover::Part, "one part whole is not the whole");
        assert_eq!(cover(&[], [0.0, 0.0], 1.0e9), Cover::None);
    }
    #[test]
    fn outlines_without_an_area_are_refused() {
        assert!(check(&vec![sq(0.0, 0.0, 1.0, 1.0)]).is_ok());
        for bad in [vec![], vec![vec![]], vec![vec![[0.0, 0.0], [1.0, 1.0]]], vec![vec![[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [0.0, 0.0]]]] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
        assert!(check(&vec![vec![[0.0, 0.0], [f64::NAN, 1.0], [1.0, 0.0]]]).is_err());
    }
}

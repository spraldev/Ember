//! wgs84 to utm and back by the krueger series to fourth order
//! sub-millimetre within a zone

use crate::{LcoError, Result};

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const K0: f64 = 0.9996;
const E0: f64 = 500_000.0;

/// northern-hemisphere utm zone so 11 means EPSG:32611
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utm(pub u8);

/// longitude first then latitude
/// always named so the axes cannot be swapped silently
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LonLat {
    pub lon: f64,
    pub lat: f64,
}

struct Series {
    a: f64,
    alpha: [f64; 4],
    beta: [f64; 4],
    e: f64,
}
fn series() -> Series {
    let n = F / (2.0 - F);
    let (n2, n3, n4) = (n * n, n * n * n, n * n * n * n);
    Series {
        a: A / (1.0 + n) * (1.0 + n2 / 4.0 + n4 / 64.0),
        alpha: [
            n / 2.0 - 2.0 / 3.0 * n2 + 5.0 / 16.0 * n3 + 41.0 / 180.0 * n4,
            13.0 / 48.0 * n2 - 3.0 / 5.0 * n3 + 557.0 / 1440.0 * n4,
            61.0 / 240.0 * n3 - 103.0 / 140.0 * n4,
            49561.0 / 161_280.0 * n4,
        ],
        beta: [
            n / 2.0 - 2.0 / 3.0 * n2 + 37.0 / 96.0 * n3 - 1.0 / 360.0 * n4,
            1.0 / 48.0 * n2 + 1.0 / 15.0 * n3 - 437.0 / 1440.0 * n4,
            17.0 / 480.0 * n3 - 37.0 / 840.0 * n4,
            4397.0 / 161_280.0 * n4,
        ],
        e: (F * (2.0 - F)).sqrt(),
    }
}

impl Utm {
    /// zone named by an epsg code string if it is a northern utm zone
    pub fn from_crs(crs: &str) -> Option<Self> {
        let z: u8 = crs.strip_prefix("EPSG:326")?.parse().ok()?;
        (1..=60).contains(&z).then_some(Self(z))
    }
    fn lon0(self) -> f64 {
        f64::from(self.0) * 6.0 - 183.0
    }

    /// metres east and north
    /// refuses points outside the neighbourhood of the zone since swapped axes look like that
    pub fn forward(self, p: LonLat) -> Result<[f64; 2]> {
        let d = p.lon - self.lon0();
        if !(p.lon.is_finite() && (0.0..=84.0).contains(&p.lat) && d.abs() <= 6.0) {
            return Err(LcoError::invalid(format!("lon {} lat {} is outside UTM zone {}N; are the axes swapped?", p.lon, p.lat, self.0)));
        }
        let s = series();
        let (phi, lam) = (p.lat.to_radians(), d.to_radians());
        let t = (phi.sin().atanh() - s.e * (s.e * phi.sin()).atanh()).sinh();
        let (xi, eta) = (t.atan2(lam.cos()), (lam.sin() / (1.0 + t * t).sqrt()).atanh());

        let (mut x, mut y) = (eta, xi);
        for (j, a) in s.alpha.iter().enumerate() {
            let k = 2.0 * (j + 1) as f64;
            x += a * (k * xi).cos() * (k * eta).sinh();
            y += a * (k * xi).sin() * (k * eta).cosh();
        }
        Ok([E0 + K0 * s.a * x, K0 * s.a * y])
    }

    pub fn inverse(self, p: [f64; 2]) -> LonLat {
        let s = series();
        let (eta, xi) = ((p[0] - E0) / (K0 * s.a), p[1] / (K0 * s.a));
        let (mut x, mut y) = (eta, xi);
        for (j, b) in s.beta.iter().enumerate() {
            let k = 2.0 * (j + 1) as f64;
            x -= b * (k * xi).cos() * (k * eta).sinh();
            y -= b * (k * xi).sin() * (k * eta).cosh();
        }

        // conformal to geodetic latitude by fixed-point iteration
        let chi = (y.sin() / x.cosh()).asin();
        let q = chi.sin().atanh();
        let mut phi = chi;
        for _ in 0..12 {
            phi = (q + s.e * (s.e * phi.sin()).atanh()).tanh().asin();
        }
        LonLat { lon: self.lon0() + x.sinh().atan2(y.cos()).to_degrees(), lat: phi.to_degrees() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const Z: Utm = Utm(11);

    #[test]
    fn t02_01_lon_lat_round_trip_within_1_m() {
        for (lon, lat) in [(-118.64, 33.99), (-118.43, 34.13), (-118.5269, 34.0453), (-117.0, 34.0), (-120.0, 40.0)] {
            let p = LonLat { lon, lat };
            let q = Z.inverse(Z.forward(p).unwrap());
            let m = ((q.lat - lat) * 111_000.0).hypot((q.lon - lon) * 92_000.0);
            assert!(m < 1e-3, "{lon} {lat}: {m} m");
        }
    }
    #[test]
    fn agrees_with_independent_constants() {
        // on the central meridian the easting is 500 km
        // and the northing is k0 times the meridian arc
        // published wgs84 arc to 45 degrees is 4984944.378 m
        let p = Z.forward(LonLat { lon: -117.0, lat: 45.0 }).unwrap();
        assert!((p[0] - 500_000.0).abs() < 1e-6);
        assert!((p[1] - 0.9996 * 4_984_944.378).abs() < 0.01, "{}", p[1]);
    }
    #[test]
    fn t02_02_swapped_la_axes_rejected() {
        let e = Z.forward(LonLat { lon: 34.04, lat: -118.52 }).unwrap_err();
        assert!(e.message.contains("swapped"), "{e}");
    }
    #[test]
    fn t02_03_metric_segment_of_100_m_measures_100() {
        let a = [360_000.0, 3_768_000.0];
        let (p, q) = (Z.inverse(a), Z.inverse([a[0] + 60.0, a[1] + 80.0]));
        let (p, q) = (Z.forward(p).unwrap(), Z.forward(q).unwrap());
        assert!(((p[0] - q[0]).hypot(p[1] - q[1]) - 100.0).abs() < 1e-3);
    }
}

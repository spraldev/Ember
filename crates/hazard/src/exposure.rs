//! when fire evidence first touched a road and what a scenario may infer from it

use crate::geometry::{P, check_polygon, line_hits};
use lco_core::scenario::{Disruption, DisruptionMode, Hazard, HazardKind, HazardRule};
use lco_core::{DisruptionId, EdgeId, LcoError, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FirstAffected {
    /// clear at clear_s and affected at affected_s so the contact lies in between
    Interval {
        clear_s: i64,
        affected_s: i64,
    },
    LeftCensored {
        affected_s: i64,
    },
    RightCensored {
        clear_s: i64,
    },
    /// no observation covered this road
    Unknown,
}
impl FirstAffected {
    /// early then central then late assumption for the contact time
    pub fn assumptions(&self) -> Option<[i64; 3]> {
        match *self {
            Self::Interval { clear_s, affected_s } => Some([clear_s, clear_s + (affected_s - clear_s) / 2, affected_s]),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Observation<'a> {
    pub hazard: &'a Hazard,
    /// None means coverage is not documented so an absent overlap proves nothing
    pub coverage: Option<&'a [Vec<Vec<P>>]>,
}

pub fn hits(h: &Hazard, line: &[P], buffer_m: f64) -> bool {
    if h.kind == HazardKind::Hotspot {
        // one-point rings so this is the distance to the detection centre
        return h.geometry.iter().flatten().flatten().any(|p| {
            line.windows(2).any(|w| {
                let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 0.0 { (((p[0] - w[0][0]) * dx + (p[1] - w[0][1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                (p[0] - w[0][0] - t * dx).hypot(p[1] - w[0][1] - t * dy) <= buffer_m
            })
        });
    }
    h.geometry.iter().any(|poly| line_hits(poly, line, buffer_m))
}

/// classify the first contact from fire perimeters in observation order
pub fn first_affected(obs: &[Observation<'_>], line: &[P], buffer_m: f64) -> FirstAffected {
    let mut fires: Vec<&Observation<'_>> = obs.iter().filter(|o| o.hazard.kind == HazardKind::FirePerimeter).collect();
    fires.sort_by(|a, b| (a.hazard.observed_s, &a.hazard.id).cmp(&(b.hazard.observed_s, &b.hazard.id)));

    let mut clear = None;
    for o in fires {
        if hits(o.hazard, line, buffer_m) {
            let affected_s = o.hazard.observed_s;
            return match clear {
                Some(clear_s) => FirstAffected::Interval { clear_s, affected_s },
                None => FirstAffected::LeftCensored { affected_s },
            };
        }
        let covered = o.coverage.is_some_and(|c| c.iter().any(|poly| line.iter().all(|p| crate::geometry::contains(poly, *p))));
        if covered {
            clear = Some(o.hazard.observed_s);
        }
    }
    clear.map_or(FirstAffected::Unknown, |clear_s| FirstAffected::RightCensored { clear_s })
}

/// apply the explicit rules of the scenario
/// hazards without a rule change nothing
///
/// a driver never learns of the effect before the observation was available
/// even though the physical effect may begin earlier
pub fn derive_disruptions(hazards: &[Hazard], rules: &[HazardRule], edges: &[(EdgeId, Vec<P>)]) -> Result<Vec<Disruption>> {
    for r in rules {
        let closes = matches!(r.mode, DisruptionMode::EntryBan | DisruptionMode::HardBlock);
        if r.kind == HazardKind::FinalScar {
            return Err(LcoError::invalid(format!("rule {}: a final burn scar has no closure times", r.id)));
        }
        if r.kind == HazardKind::Hotspot && closes {
            return Err(LcoError::invalid(format!("rule {}: a hotspot alone cannot close a road", r.id)));
        }
        if r.kind == HazardKind::Smoke && closes {
            return Err(LcoError::invalid(format!("rule {}: smoke slows traffic; close roads explicitly", r.id)));
        }
    }
    for h in hazards.iter().filter(|h| h.kind != HazardKind::Hotspot) {
        for p in &h.geometry {
            check_polygon(p).map_err(|e| LcoError::invalid(format!("hazard {}: {}", h.id, e.message)))?;
        }
    }

    let mut out: Vec<Disruption> = vec![];
    for r in rules {
        for (edge, line) in edges {
            let first =
                hazards.iter().filter(|h| h.kind == r.kind && hits(h, line, r.buffer_m)).min_by_key(|h| (h.observed_s, h.id.clone()));
            let Some(h) = first else { continue };
            let start_s = (h.observed_s + r.lag_s).max(0);
            out.push(Disruption {
                id: DisruptionId(format!("{}:{}:{edge}", r.id, h.id)),
                edge: edge.clone(),
                start_s,
                end_s: r.duration_s.map(|d| start_s + d),
                mode: r.mode,
                factor: r.factor,
                reason: format!("rule {} on {}", r.id, h.id),
                known_at_s: h.available_s.max(start_s),
                assumption_id: Some(r.assumption_id.clone()),
            });
        }
    }
    Ok(out)
}

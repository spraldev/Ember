//! checked integer simulation time and strict wall-clock parsing

use crate::{LcoError, Result};
use chrono::{DateTime, LocalResult, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Earlier,
    Later,
}

/// parse an iso-8601 instant
/// incident times must carry an explicit offset
pub fn parse_instant(s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| LcoError::invalid(format!("time {s:?} needs an explicit UTC offset (RFC 3339): {e}")))
}

/// resolve a zone-local wall time
/// ambiguous times need fold and nonexistent ones are errors
pub fn resolve_local(s: &str, tz: Tz, fold: Option<Fold>) -> Result<DateTime<Utc>> {
    let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").map_err(|e| LcoError::invalid(format!("local time {s:?}: {e}")))?;
    match (tz.from_local_datetime(&naive), fold) {
        (LocalResult::Single(t), _) => Ok(t.with_timezone(&Utc)),
        (LocalResult::Ambiguous(a, _), Some(Fold::Earlier)) => Ok(a.with_timezone(&Utc)),
        (LocalResult::Ambiguous(_, b), Some(Fold::Later)) => Ok(b.with_timezone(&Utc)),
        (LocalResult::Ambiguous(..), None) => Err(LcoError::invalid(format!("{s} occurs twice in {tz}; specify a fold"))),
        (LocalResult::None, _) => Err(LcoError::invalid(format!("{s} does not exist in {tz}"))),
    }
}

/// seconds from epoch to t with an error if t is not a whole second away
pub fn seconds_since(epoch: DateTime<Utc>, t: DateTime<Utc>) -> Result<i64> {
    let ms = (t - epoch).num_milliseconds();
    if ms % 1000 != 0 {
        return Err(LcoError::invalid("sub-second instants are not supported"));
    }
    Ok(ms / 1000)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub tick_ms: i64,
    pub ticks: u32,
}
impl Clock {
    pub fn new(tick_ms: i64, horizon_s: i64) -> Result<Self> {
        if tick_ms <= 0 {
            return Err(LcoError::invalid(format!("tick_ms must be > 0, got {tick_ms}")));
        }
        if horizon_s <= 0 {
            return Err(LcoError::invalid(format!("horizon_s must be > 0, got {horizon_s}")));
        }

        let ms = horizon_s.checked_mul(1000).ok_or_else(|| LcoError::overflow(format!("horizon {horizon_s} s in ms")))?;
        if ms % tick_ms != 0 {
            return Err(LcoError::invalid("horizon_s must be a whole number of ticks"));
        }
        let ticks = u32::try_from(ms / tick_ms).map_err(|_| LcoError::overflow(format!("{} ticks", ms / tick_ms)))?;
        Ok(Self { tick_ms, ticks })
    }
    pub fn ms(&self, tick: u32) -> i64 {
        i64::from(tick) * self.tick_ms
    }
}

/// milliseconds for a duration in seconds that must not be negative
pub fn duration_ms(name: &str, s: f64) -> Result<i64> {
    crate::units::finite(name, s)?;
    if s < 0.0 {
        return Err(LcoError::invalid(format!("{name} must not be negative, got {s}")));
    }
    if s > 1.0e12 {
        return Err(LcoError::overflow(format!("{name} {s} s")));
    }
    Ok((s * 1000.0).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    const LA: Tz = chrono_tz::America::Los_Angeles;

    #[test]
    fn t01_04_1145_pst_is_1945_utc() {
        let t = parse_instant("2025-01-07T11:45:00-08:00").unwrap();
        assert_eq!(t.to_rfc3339(), "2025-01-07T19:45:00+00:00");
        assert_eq!(resolve_local("2025-01-07T11:45:00", LA, None).unwrap(), t);
    }
    #[test]
    fn t01_05_offset_free_incident_time_rejected() {
        assert!(parse_instant("2025-01-07T11:45:00").is_err());
    }
    #[test]
    fn t01_06_ambiguous_autumn_time_requires_fold() {
        let s = "2025-11-02T01:30:00";
        assert!(resolve_local(s, LA, None).is_err());
        let a = resolve_local(s, LA, Some(Fold::Earlier)).unwrap();
        let b = resolve_local(s, LA, Some(Fold::Later)).unwrap();
        assert_eq!((b - a).num_seconds(), 3600);
    }
    #[test]
    fn t01_07_nonexistent_spring_time_rejected() {
        assert!(resolve_local("2025-03-09T02:30:00", LA, None).is_err());
        assert!(resolve_local("2025-03-09T02:30:00", LA, Some(Fold::Later)).is_err());
    }
    #[test]
    fn t01_08_negative_duration_rejected() {
        assert!(duration_ms("prep", -1.0).is_err());
        assert_eq!(duration_ms("prep", 0.0).unwrap(), 0);
        assert!(Clock::new(1000, -5).is_err());
    }
    #[test]
    fn t01_09_horizon_times_ticks_overflow_rejected() {
        assert_eq!(Clock::new(1, i64::MAX / 10).unwrap_err().code, crate::ErrorCode::Overflow);
        assert_eq!(Clock::new(1, 10_000_000).unwrap_err().code, crate::ErrorCode::Overflow);
        assert_eq!(Clock::new(1000, 60).unwrap().ticks, 60);
    }
}

//! from an issued cue to a household that is ready to leave
//!
//! receipt and comprehension and decision and preparation are separate draws
//! cue draws are addressed by household and cue
//! so a new cue cannot change how another one is received

use lco_core::rng::{Process, draw_unit, entity_key};
use lco_core::scenario::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Missed,
    Received,
    NotUnderstood,
    DecidedToStay,
    DecidedToLeave,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CueStep {
    pub cue: u32,
    pub kind: StepKind,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    /// first moment the household is packed and ready or None if it never leaves
    pub ready_ms: Option<i64>,
    pub cue: Option<u32>,
    pub steps: Vec<CueStep>,
    pub informed: bool,
}

/// whether a channel is down for a zone at t_s
/// one draw per outage shared by the zone
pub fn channel_down(sc: &Scenario, seed: u64, zone: &lco_core::ZoneId, ch: Channel, t_s: i64) -> bool {
    sc.outage.iter().enumerate().any(|(i, o)| {
        o.zone == *zone
            && (o.start_s..o.end_s).contains(&t_s)
            && (o.scope == OutageScope::All || o.channel == Some(ch))
            && draw_unit(seed, Process::ZoneOutage, entity_key(zone.as_str()), i as u64) < o.probability
    })
}

/// earliest completed cue wins and each cue carries its own delays
/// a failed first cue does not stop a later one from succeeding
pub fn respond(sc: &Scenario, seed: u64, household: &str, zone: &lco_core::ZoneId) -> Response {
    let b = &sc.behavior;
    let h = entity_key(household);
    let mut steps = vec![];
    let mut best: Option<(i64, u32)> = None;
    let mut informed = false;
    let prepare = b.preparation.sample_ms(draw_unit(seed, Process::Preparation, h, 0));
    for (i, c) in sc.cue.iter().enumerate() {
        if c.zone != *zone || !b.enabled_kinds.contains(&c.kind) {
            continue;
        }
        let Some(m) = b.channels.iter().find(|m| m.channel == c.channel) else { continue };
        let k = entity_key(c.id.as_str());
        let u = |p: Process| draw_unit(seed, p, h, k);
        let i = i as u32;
        let available = c.available_s * 1000;
        if channel_down(sc, seed, zone, c.channel, c.available_s) || u(Process::CueReceipt) >= c.p_receive.unwrap_or(m.p_receive) {
            steps.push(CueStep { cue: i, kind: StepKind::Missed, at_ms: available });
            continue;
        }
        let got = available + m.delay.sample_ms(u(Process::CueDelay));
        informed = true;
        steps.push(CueStep { cue: i, kind: StepKind::Received, at_ms: got });
        if u(Process::CueComprehension) >= m.p_comprehend {
            steps.push(CueStep { cue: i, kind: StepKind::NotUnderstood, at_ms: got });
            continue;
        }
        let decided = got + b.decision.sample_ms(u(Process::Decision));
        // willingness needs its own address
        // reusing Decision would correlate it with how long the decision took
        if draw_unit(seed, Process::Compliance, h, k) >= m.p_act {
            steps.push(CueStep { cue: i, kind: StepKind::DecidedToStay, at_ms: decided });
            continue;
        }
        steps.push(CueStep { cue: i, kind: StepKind::DecidedToLeave, at_ms: decided });
        if best.is_none_or(|b| (decided, i) < b) {
            best = Some((decided, i));
        }
    }

    steps.sort_by_key(|s| (s.at_ms, s.cue));
    Response { ready_ms: best.map(|b| b.0 + prepare), cue: best.map(|b| b.1), steps, informed }
}

pub fn follow_delay_ms(sc: &Scenario, seed: u64, household: &str, n: u32) -> i64 {
    (1..=n)
        .map(|k| sc.behavior.second_vehicle.sample_ms(draw_unit(seed, Process::SecondVehicle, entity_key(household), u64::from(k))))
        .sum()
}

pub fn departing_cars(h: &Household, present_drivers: u32) -> u32 {
    if h.policy != HouseholdPolicy::SelfDrive {
        return 0;
    }
    h.vehicles.min(h.drivers).min(present_drivers).min(h.vehicles_used)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lco_core::ZoneId;

    fn sure(channel: Channel) -> ChannelModel {
        ChannelModel { channel, p_receive: 1.0, delay: Triangular::ZERO, p_comprehend: 1.0, p_act: 1.0 }
    }
    fn cue(id: &str, kind: CueKind, channel: Channel, at: i64) -> Cue {
        Cue {
            id: id.into(),
            zone: "Z".into(),
            kind,
            channel,
            issued_s: at,
            available_s: at,
            source: String::new(),
            assumption_id: None,
            p_receive: None,
        }
    }
    /// deterministic behaviour where everything succeeds instantly unless a test says otherwise
    fn sc(cues: Vec<Cue>) -> Scenario {
        let mut s = Scenario::from_toml(
            "schema_version = 1\n[run]\nid='t'\nepoch='2025-01-07T09:00:00-08:00'\ntick_ms=1000\nhorizon_s=3600\nseed=1\ncrs='local'\nmode='synthetic'\n",
        )
        .unwrap();
        s.behavior.channels = vec![sure(Channel::Cellular), sure(Channel::InPerson), sure(Channel::Visual)];
        s.behavior.decision = Triangular::ZERO;
        s.behavior.preparation = Triangular::ZERO;
        s.cue = cues;
        s
    }
    fn z() -> ZoneId {
        "Z".into()
    }
    use CueKind::*;

    #[test]
    fn t04_02_missed_warning_later_order_succeeds() {
        let mut w = cue("w", Warning, Channel::Cellular, 100);
        w.p_receive = Some(0.0);
        let r = respond(&sc(vec![w, cue("o", Order, Channel::Cellular, 500)]), 1, "H", &z());
        assert_eq!((r.ready_ms, r.cue), (Some(500_000), Some(1)));
        assert_eq!(r.steps[0].kind, StepKind::Missed);
    }
    #[test]
    fn t04_03_outage_blocks_only_its_channel() {
        let mut s = sc(vec![cue("w", Warning, Channel::Cellular, 100), cue("v", ObservedSign, Channel::Visual, 200)]);
        s.outage = vec![Outage {
            zone: z(),
            scope: OutageScope::Channel,
            channel: Some(Channel::Cellular),
            start_s: 0,
            end_s: 3600,
            probability: 1.0,
        }];
        assert_eq!(respond(&s, 1, "H", &z()).cue, Some(1));
        s.outage[0].scope = OutageScope::All;
        assert!(!respond(&s, 1, "H", &z()).informed);
    }
    #[test]
    fn t04_04_shared_outage_affects_everyone_in_the_zone() {
        let mut s = sc(vec![cue("w", Warning, Channel::Cellular, 100)]);
        s.outage = vec![Outage {
            zone: z(),
            scope: OutageScope::Channel,
            channel: Some(Channel::Cellular),
            start_s: 0,
            end_s: 3600,
            probability: 0.5,
        }];
        let mut both = [false; 2];
        for seed in 0..40 {
            let hit: Vec<bool> = (0..20).map(|h| respond(&s, seed, &format!("H{h}"), &z()).informed).collect();
            assert!(hit.iter().all(|x| *x == hit[0]), "outage must be common to the zone");
            both[usize::from(hit[0])] = true;
        }
        assert_eq!(both, [true; 2]);
    }
    #[test]
    fn t04_05_door_knock_bypasses_cellular_loss() {
        let mut s = sc(vec![cue("w", Order, Channel::Cellular, 100), cue("k", DoorKnock, Channel::InPerson, 300)]);
        s.behavior.channels[0].p_receive = 0.0;
        assert_eq!(respond(&s, 1, "H", &z()).ready_ms, Some(300_000));
    }
    #[test]
    fn t04_06_failed_comprehension_does_not_start_preparation() {
        let mut s = sc(vec![cue("w", Order, Channel::Cellular, 100)]);
        s.behavior.channels[0].p_comprehend = 0.0;
        let r = respond(&s, 1, "H", &z());
        assert_eq!((r.ready_ms, r.informed), (None, true));
        assert_eq!(r.steps.last().unwrap().kind, StepKind::NotUnderstood);
    }
    #[test]
    fn t04_07_positive_preparation_prevents_immediate_departure() {
        let mut s = sc(vec![cue("w", Order, Channel::Cellular, 100)]);
        s.behavior.preparation = Triangular::new(600.0, 600.0, 600.0);
        assert_eq!(respond(&s, 1, "H", &z()).ready_ms, Some(700_000));
    }
    #[test]
    fn t04_09_earliest_completed_cue_wins() {
        // the first cue issued is slow to arrive so the second overtakes it
        let mut s = sc(vec![cue("a", Order, Channel::Cellular, 100), cue("b", ObservedSign, Channel::Visual, 150)]);
        s.behavior.channels[0].delay = Triangular::new(500.0, 500.0, 500.0);
        let r = respond(&s, 1, "H", &z());
        assert_eq!((r.ready_ms, r.cue), (Some(150_000), Some(1)));
    }
    #[test]
    fn t04_12_preorder_evacuation_absent_when_only_orders_count() {
        let mut s = sc(vec![cue("w", Warning, Channel::Cellular, 100), cue("o", Order, Channel::Cellular, 900)]);
        assert_eq!(respond(&s, 1, "H", &z()).ready_ms, Some(100_000));
        s.behavior.enabled_kinds = vec![Order];
        assert_eq!(respond(&s, 1, "H", &z()).ready_ms, Some(900_000));
        s.behavior.enabled_kinds = vec![];
        assert_eq!(respond(&s, 1, "H", &z()).ready_ms, None);
    }
    #[test]
    fn a_new_cue_leaves_other_draws_alone() {
        let mut s = sc(vec![cue("a", Order, Channel::Cellular, 100)]);
        s.behavior.channels[0].delay = Triangular::new(0.0, 100.0, 1000.0);
        let before = respond(&s, 9, "H", &z()).steps;
        s.cue.push(cue("late", Order, Channel::Visual, 3000));
        let after = respond(&s, 9, "H", &z()).steps;
        assert_eq!(before[..], after[..before.len()]);
    }

    fn home(vehicles: u32, drivers: u32, used: u32) -> Household {
        Household {
            id: "H".into(),
            building: "B".into(),
            vehicles,
            drivers,
            policy: HouseholdPolicy::SelfDrive,
            ready_s: None,
            vehicles_used: used,
        }
    }
    #[test]
    fn t03_19_zero_vehicles_prevents_self_drive() {
        assert_eq!(departing_cars(&home(0, 2, 1), 2), 0);
    }
    #[test]
    fn t03_20_vehicle_without_driver_is_insufficient() {
        assert_eq!(departing_cars(&home(1, 0, 1), 0), 0);
        assert_eq!(departing_cars(&home(1, 1, 1), 0), 0, "the driver is elsewhere");
    }
    #[test]
    fn t03_21_one_driver_cannot_take_two_cars() {
        assert_eq!(departing_cars(&home(2, 1, 2), 1), 1);
        assert_eq!(departing_cars(&home(2, 2, 2), 2), 2);
    }
}

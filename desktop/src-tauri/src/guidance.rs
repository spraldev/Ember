//! which exits each part of the area is told to use
//! pure functions of loads and travel times and capacities so small cases can be worked out by hand

/// cars in one area and their free-flow minutes by road to every exit
/// None where no road leads there
pub struct Demand {
    pub cars: f64,
    pub minutes: Vec<Option<f64>>,
}

const PARTS: usize = 40;
const LEAST_PARTS: usize = 4; // least share of an area worth sending to an exit of its own
const ROUNDS: usize = 200;

/// exits by area so that nobody gains by going to another one
/// the cost is the drive plus the time the queue at the exit takes to pass
/// capacity is what can reach and pass the exit in cars an hour
///
/// nearby streams stay apart because two areas never both gain by swapping exits
/// an exit that no road reaches is never assigned
/// an area without any gets an empty list which means no advice
pub fn by_road(areas: &[Demand], capacity: &[f64]) -> Vec<Vec<usize>> {
    let mut load = vec![0.0; capacity.len()];
    let mut parts = vec![vec![0usize; capacity.len()]; areas.len()];
    let best = |a: &Demand, load: &[f64]| {
        let part = a.cars / PARTS as f64;
        let cost = |x: usize| Some(a.minutes[x]? + 60.0 * (load[x] + part) / capacity[x]);
        (0..capacity.len())
            .filter(|x| capacity[*x] > 0.0)
            .filter_map(|x| Some((cost(x)?, x)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| x.1)
    };
    // take one part of each area away in turn and put it where it does best until none moves
    for round in 0..ROUNDS {
        let mut moved = false;
        for (a, own) in areas.iter().zip(&mut parts) {
            let part = a.cars / PARTS as f64;
            for k in 0..PARTS {
                let from = if round == 0 {
                    None
                } else {
                    let Some(x) = (0..own.len())
                        .scan(0, |n, x| {
                            *n += own[x];
                            Some((*n, x))
                        })
                        .find(|(n, _)| *n > k)
                        .map(|x| x.1)
                    else {
                        continue;
                    };
                    own[x] -= 1;
                    load[x] -= part;
                    Some(x)
                };
                let Some(to) = best(a, &load) else { continue };
                own[to] += 1;
                load[to] += part;
                moved |= from != Some(to);
            }
        }
        if !moved {
            break;
        }
    }

    parts
        .iter()
        .map(|own| {
            let mut v: Vec<usize> = (0..own.len()).filter(|x| own[*x] >= LEAST_PARTS).collect();
            v.sort_by_key(|x| std::cmp::Reverse(own[*x]));
            v
        })
        .collect()
}

/// the first version kept for comparison
/// distances are straight lines and capacities are those of the exit roads alone
/// every area gets three exits with a third of its cars each however few there are nearby
/// streams from neighbouring areas can cross and lock each other in
pub fn by_distance(share: &[Option<f64>], km: &[Vec<f64>], capacity: &[f64], open: &[usize]) -> Vec<Vec<usize>> {
    let all: f64 = open.iter().map(|i| capacity[*i]).sum();
    let mut use_exits = vec![vec![]; share.len()];
    let mut order: Vec<(usize, f64)> = share.iter().enumerate().filter_map(|(i, s)| Some((i, (*s)?))).collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut load = vec![0.0; capacity.len()];
    for (i, people) in order {
        for _ in 0..3.min(open.len()) {
            let cost = |x: usize| km[i][x] / 3.0 + 2.0 * (load[x] + people / 3.0) / (capacity[x] / all);
            let free = open.iter().copied().filter(|x| !use_exits[i].contains(x));
            if let Some(x) = free.min_by(|a, b| cost(*a).total_cmp(&cost(*b))) {
                load[x] += people / 3.0;
                use_exits[i].push(x);
            }
        }
    }
    use_exits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(cars: f64, minutes: &[Option<f64>]) -> Demand {
        Demand { cars, minutes: minutes.to_vec() }
    }

    #[test]
    fn a_symmetric_town_is_split_down_the_middle() {
        let (near, far) = (Some(3.0), Some(12.0));
        let areas = [area(500.0, &[near, far]), area(500.0, &[far, near])];
        assert_eq!(by_road(&areas, &[1000.0, 1000.0]), [[0], [1]]);
        let mut both = by_road(&[area(900.0, &[near, near])], &[1000.0, 1000.0]).remove(0);
        both.sort_unstable();
        assert_eq!(both, [0, 1]);
    }

    #[test]
    fn the_nearest_exit_without_a_road_is_never_assigned() {
        let areas = [area(800.0, &[None, Some(9.0), Some(10.0)]), area(300.0, &[None, None, None])];
        let out = by_road(&areas, &[2000.0, 1000.0, 1000.0]);
        assert!(!out[0].contains(&0) && !out[0].is_empty());
        assert!(out[1].is_empty(), "no road out: no advice rather than a wrong one");
        assert_eq!(by_road(&[area(10.0, &[Some(1.0), Some(5.0)])], &[0.0, 500.0]), [[1]], "a closed exit has no capacity");
    }

    #[test]
    fn a_queue_sends_the_rest_elsewhere_only_when_the_detour_is_shorter() {
        // 1000 cars at 1000 an hour means the last one waits an hour
        // a detour of 20 minutes is better
        let one = |cars| by_road(&[area(cars, &[Some(5.0), Some(25.0)])], &[1000.0, 1000.0]).remove(0);
        assert_eq!(one(1000.0), [0, 1]);
        assert_eq!(one(200.0), [0], "12 minutes of queue are no reason to drive 20 more");
    }

    #[test]
    fn a_narrow_way_to_a_wide_exit_counts_as_narrow() {
        let out = by_road(&[area(1000.0, &[Some(5.0), Some(8.0)])], &[300.0, 2000.0]).remove(0);
        assert_eq!(out[0], 1, "most go where the way there is wide");
    }

    /// four areas in a row with four exits in the same order and the assigned streams do not cross
    #[test]
    fn neighbours_do_not_cross() {
        let at = |i: usize, x: usize| Some(4.0 + 3.0 * (i as f64 - x as f64).abs());
        let areas: Vec<Demand> =
            [900.0, 100.0, 100.0, 900.0].iter().enumerate().map(|(i, c)| area(*c, &[at(i, 0), at(i, 1), at(i, 2), at(i, 3)])).collect();
        let out = by_road(&areas, &[800.0; 4]);
        for (w, e) in out.iter().zip(&out[1..]) {
            assert!(w.iter().max() <= e.iter().max() && w.iter().min() <= e.iter().min(), "{out:?}");
        }
        assert_eq!(out, by_road(&areas, &[800.0; 4]), "the same every time");
    }
}

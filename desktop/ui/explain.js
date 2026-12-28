// what results mean in words
// pure functions of values that rust computed
// no page state so desktop/ui-tests can check each by itself
'use strict'

const EXPLAIN = {
  /** what the best fleet schedule establishes as [short label, sentence, tone] */
  proof(answer, proof) {
    const least = proof === 'exhausted' ? '' : ' The proof covers the number served, not how soon they arrive.'
    if (answer.kind === 'feasible')
      return ['Feasible (verified)', 'This schedule serves every rider and passed an independent check.', 'ok']
    if (answer.kind === 'infeasible' && answer.best === answer.at_most)
      return [
        'Proven optimal',
        `No schedule serves more than ${answer.best} of ${answer.required} riders under these constraints.${least}`,
        ''
      ]
    if (answer.kind === 'infeasible')
      return [
        'Proven shortage',
        `At most ${answer.at_most} of ${answer.required} riders can be served. The best schedule found serves ${answer.best}; whether ${answer.best + 1} is possible is unresolved.`,
        'x'
      ]
    return [
      'Best found',
      `Not proven optimal. The search ${answer.reason}. The best schedule found serves ${answer.best_found}; a better one may exist.`,
      ''
    ]
  },
  /** a tested change to the fleet */
  repair(r) {
    if (r.resolves) return r.least || !r.added ? 'Sufficient' : 'Sufficient; fewer not ruled out'
    return r.proven ? 'Proven insufficient' : 'Inconclusive'
  },

  /**
   * what a vehicle bound establishes as {title, tone, lines, note}
   * numbers are vehicles and never people
   */
  limits(p) {
    const n = x => Math.round(x).toLocaleString('en-US'),
      cars = x => n(x) + (x === 1 ? ' vehicle' : ' vehicles'),
      short = p.demand - p.most
    const scope = `Upper bound for ${cars(p.demand)} with fixed departure readiness, in ${p.stepS} s steps. Closures, signals, queue spillback and other traffic are not included, so simulated clearance can only be lower.`
    if (p.claim === 'unverified')
      return {
        title: 'Not verified',
        tone: '',
        lines: [],
        note: 'This bound did not pass its independent check and cannot be used.'
      }
    if (p.claim === 'empty')
      return {title: 'No vehicles', tone: '', lines: [], note: 'No household vehicle has to leave in this scenario.'}
    const span = q =>
      q.fromMin == null ? '' : q.fromMin === q.toMin ? ` at ${q.fromMin} min` : `, ${q.fromMin} to ${q.toMin} min`
    const WORDS = {
      ready: q => ['Vehicles ready in time to clear', cars(q.cars)],
      street: q => [`${n(q.places)} ${q.places === 1 ? 'street' : 'streets'}${span(q)}`, `capacity ${cars(q.cars)}`],
      exit: q => [`${n(q.places)} exit ${q.places === 1 ? 'road' : 'roads'}${span(q)}`, `capacity ${cars(q.cars)}`],
      waiting: q => [`Queue storage${span(q)}`, `holds ${cars(q.cars)}`]
    }

    const lines = p.parts.map(q => WORDS[q.kind](q)),
      physical = p.parts.some(q => q.kind !== 'ready')
    if (p.claim === 'open')
      return {
        title: 'Full clearance is not ruled out',
        tone: 'ok',
        lines: [],
        note: `All ${cars(p.demand)} fit within the bound. This does not show that they would clear by the deadline. ${scope}`
      }
    if (!lines.length)
      return {
        title: `At least ${cars(short)} ${short === 1 ? 'misses' : 'miss'} the deadline`,
        tone: 'x',
        lines,
        note: `No route reaches an exit in the remaining time. ${scope}`
      }
    const early = p.readyTooLate
      ? `${cars(p.readyTooLate)} ${p.readyTooLate === 1 ? 'is' : 'are'} not ready before the deadline. `
      : ''
    const why = !physical
      ? `${early}${
        p.readyTooLate < short
          ? `${cars(short - p.readyTooLate)} more ${short - p.readyTooLate === 1 ? 'is' : 'are'} ready too late to reach an exit. `
          : ''
      }The constraint is departure readiness, not a street or an exit.`
      : p.parts.length === 1
        ? `${early}Streets and exits cannot carry more vehicles in the remaining time.`
        : `${early}Two constraints combine: departure readiness for some vehicles, and street and exit capacity for the rest.`
    return {
      title: `At least ${cars(short)} ${short === 1 ? 'misses' : 'miss'} the deadline`,
      tone: 'x',
      lines,
      note: `${why} Other constraints may be equally tight. ${scope}`
    }
  },

  /** where somebody stood at a moment according to the engine ledger */
  standing: {
    accepted: 'Arrived',
    arriving: 'Arriving',
    own_car: 'Traveling by household vehicle',
    ride_under_way: 'In transit by van or bus',
    ride_assigned: 'Vehicle en route to pickup',
    ride_planned: 'Pickup scheduled',
    ride_all_busy: 'Awaiting transportation: all suitable vehicles in use',
    ride_not_found: 'Awaiting transportation: no trip found',
    ride_not_searched: 'Awaiting transportation: request not yet processed',
    ride_ran_out_of_time: 'Awaiting transportation: vehicle available too late',
    ride_too_late: 'Awaiting transportation: no vehicle can arrive in time',
    ride_incompatible: 'Awaiting transportation: no suitable staffed vehicle',
    ride_unreachable: 'Awaiting transportation: no open road for a vehicle',
    no_request: 'Transportation required, not requested',
    not_informed: 'Alert not received',
    not_understood: 'Alert not understood',
    declined: 'Decided to stay',
    preparing: 'Preparing',
    no_route: 'No open route',
    destination_refused: 'Shelter at capacity, no alternative open'
  },

  /** first moment at which two event lists differ or null
   *  each entry is [second, words] */
  divergence(a, b) {
    const n = Math.max(a.length, b.length)
    for (let i = 0; i < n; i++)
      if (!a[i] || !b[i] || a[i][0] !== b[i][0] || a[i][1] !== b[i][1])
        return Math.min(a[i]?.[0] ?? Infinity, b[i]?.[0] ?? Infinity)
    return null
  },
  bearing: d => ((d % 360) + 360) % 360, // compass degrees in [0, 360)
  /** degrees the wind of settings s comes from at a minute */
  windAt(s, minute) {
    const all = [...(s.shift ? [{min: s.shift, angle: s.shiftAngle}] : []), ...s.laterShifts].filter(
      x => x.min <= minute
    )
    return EXPLAIN.bearing(all.reduce((a, x) => (x.min >= a.min ? x : a), {min: 0, angle: s.dir * 45}).angle)
  },
  /** two bearings less than a degree apart count as the same direction */
  sameWind: (a, b) => {
    const d = EXPLAIN.bearing(a - b)
    return Math.min(d, 360 - d) < 1
  }
}
if (typeof module !== 'undefined') module.exports = EXPLAIN

// the two small example scenarios
// they keep their own state and results so nothing mixes with the town
// every number is read from the scenario or from the engine result for the shown inputs
'use strict'

let exercise = 'town'
const EXERCISES = [
  {id: 'ride', source: 'no-ride', name: 'Neighborhood evacuation'},
  {id: 'fleet', source: 'shared-vans', name: 'Shared fleet assessment'},
  {id: 'town', name: 'Wildfire scenario'}
]
const RIDE = {at: 300, who: 'resident-1'},
  AS_SHIPPED = {vans: 4, drivers: 4, deadlineMin: 15}
const E = {ride: {...RIDE}, fleet: {...AS_SHIPPED}, t: 0, playing: 0, scenario: 'shared-vans'}
const small = () => exercise !== 'town'
const example = () => EXERCISES.find(e => e.id === exercise)
const smallWorkspace = () => page === 0 || (page === 1 && exercise === 'ride')

/** pages an example has nothing to say on and why */
const UNSUPPORTED = {
  ride: {4: 'This scenario has a single road that does not reach capacity, so road clearance is not constrained.'},
  fleet: {
    2: 'Riders in this scenario are scheduled directly from facilities. Individual households are not modeled.',
    4: 'Travel times in this scenario are fixed and traffic is not modeled, so road clearance is not constrained.'
  }
}

function chooseExercise(i) {
  const id = EXERCISES[i].id
  if (id === exercise) return
  halt()
  exercise = id
  E.t = 0
  go(0)
}
function resetExercise() {
  halt()
  E.t = 0
  exercise === 'ride' ? (E.ride = {...RIDE}) : (E.fleet = {...AS_SHIPPED})
  render()
}
/** compute again even if nothing changed */
function rerunExercise() {
  halt()
  for (const s of exercise === 'ride' ? ['ride'] : ['fleet-small', 'ladder']) {
    slots.get(s)?.drop?.()
    slots.delete(s)
  }
  go(exercise === 'ride' ? 1 : 3)
}
function halt() {
  clearInterval(E.playing)
  E.playing = 0
}
const T = s => {
  const n = Math.floor(s)
  return `${Math.floor(n / 60)}:${String(n % 60).padStart(2, '0')}`
}
/** a time in words with seconds only where there are some */
const after = s => (s % 60 ? T(s) : s / 60) + ' min after order'

/** the definition of an example as the engine holds it */
const definition = () => {
  const id = example().source
  return result('facts-' + id, '', () =>
    withScenario('exercise', {id}, async info => ({
      info,
      def: await lco('scenario_definition', {scenario: info.handle})
    }))
  )
}
const factsOf = () => {
  const x = definition()
  return x.state === 'done' ? x.value : null
}
const twoWay = def => new Set(def.edge.map(e => [e.from, e.to].sort().join('|'))).size

const rideKey = () => 'at ' + E.ride.at
const rideResult = () =>
  result('ride', rideKey(), async task => {
    const atS = E.ride.at,
      x = await studio('exercise', {id: 'no-ride'}),
      scenario = x.info.handle,
      runs = []
    const free = () => runs.forEach(run => lco('release_run', {run}).catch(() => {}))
    try {
      const roads = (await lco('get_geometry', {scenario})).roads,
        buildings = (await lco('get_geometry', {scenario})).buildings
      const step = async info => {
        runs.push(info.run)
        const s = await finished(info.run)
        task.done = runs.length
        task.total = 2
        task.tell()
        if (task.stop) throw cancelled()
        return s
      }
      const a = await step(
        await lco('start_run', {scenario, frame_interval_s: 10, trace: 'events', checkpoint_every_s: 60})
      )
      const b = await step(await studio('rescue', {run: runs[0], atS}))
      const homes = await Promise.all(
        runs.map(run => lco('household_trajectories', {run, households: [], limit: 1000}))
      )
      const frames = await Promise.all(
        runs.map(async run => {
          const r = await lco('replay_info', {run})
          return decodeReplay(await invoke('lco_replay_batch', {range: {run, from: 0, count: r.frames}}))
        })
      )
      task.drop = free
      return {atS, info: x.info, roads, buildings, runs, summary: [a, b], frames, homes: homes.map(h => h.items)}
    } catch (e) {
      free()
      throw e
    } finally {
      lco('release_scenario', {scenario}).catch(() => {})
    }
  })
const people = homes => homes.flatMap(h => h.persons)
const riders = homes => people(homes).filter(p => p.request)
const by = (s, t) => s != null && s <= t

/** head counts at second t from the recorded times of every person and car */
function countAt(homes, t) {
  const all = people(homes),
    cars = homes
      .filter(h => !h.persons.some(p => p.request))
      .flatMap(h => h.vehicles.map(() => h.persons.map(p => p.crossed_s)))
  return {
    people: all.length,
    arrived: all.filter(p => by(p.accepted_s, t)).length,
    cars: cars.length,
    crossed: cars.filter(c => c.some(s => by(s, t))).length,
    waiting: all.filter(p => p.request && !by(p.departed_s, t)).length,
    riding: all.filter(p => p.request && by(p.departed_s, t) && !by(p.accepted_s, t)).length
  }
}
/** what was recorded about a person as [second, words] */
function lifeOf(p, horizon) {
  const out = [[0, p.request ? 'Transportation requested' : 'Evacuation order']],
    put = (s, w) => s != null && out.push([s, w])
  if (!p.request) {
    put(p.informed_s, 'Alert received')
    put(p.ready_s, 'Ready to depart')
  }
  put(p.departed_s, p.request ? 'Departed by van' : 'Departed by household vehicle')
  if (!p.request) put(p.crossed_s, 'Left the study area')
  put(p.accepted_s, 'Arrived at shelter')
  if (p.accepted_s == null) out.push([horizon, EXPLAIN.standing[p.at_horizon] || 'Not at shelter'])
  return out.sort((a, b) => a[0] - b[0])
}

// diagrams drawn from the scenario and never from memory
const NET = {
  road: '#fffefa',
  edge: '#c4b9a4',
  ink: '#20211f',
  soft: '#686a65',
  house: '#cbbfac',
  houseEdge: '#a8997f',
  wait: '#d08a2e',
  safe: '#397b59',
  van: '#cd4923',
  shade: '#3a322224'
}
const say = (x, y, text, more = '') => `<text x="${x}" y="${y}" ${more}>${text}</text>`
const many = (n, f) => join(Array.from({length: n}, (_, i) => f(i)))
/** the road network of the first example to scale along the road
 *  v and i add the people and vehicles of one run at second t */
function network(def, v = null, i = 0, t = 0) {
  const at = Object.fromEntries(def.node.map(n => [n.id, n.x_m])),
    xs = Object.values(at),
    lo = Math.min(...xs),
    hi = Math.max(...xs),
    W = 1000,
    Y = 110,
    X = x => 50 + ((x - lo) / (hi - lo)) * (W - 100)
  const spot = id => X(def.building.find(b => b.id === id).x_m),
    house = def.household.filter(h => h.vehicles),
    care = def.household.find(h => !h.vehicles).building,
    shelter = def.destination[0].site
  const c = v ? countAt(v.homes[i], t) : {waiting: def.request.length, arrived: 0},
    homes = house.map(h => spot(h.building)),
    middle = (Math.min(...homes) + Math.max(...homes)) / 2,
    out = X(at[def.edge.find(e => e.id === def.portal[0].edge).to])
  const left = h => v && by(least(v.homes[i].find(q => q.household === h.id)?.persons || [], 'departed_s'), t)
  const yard = def.building.find(b => b.id !== care && b.id !== shelter && !house.some(h => h.building === b.id))
  const cars = [],
    frame = v && [i, 0].map(k => v.frames[k].findLast(f => f.t <= t)).find(Boolean)
  // engine positions in metres along each road and kinds 0 household and 1 fleet
  if (frame)
    for (let k = 0; k < frame.n; k++) {
      const r = v.roads[frame.road[k]],
        a = r.line[0][0],
        b = r.line.at(-1)[0],
        own = frame.kind[k] === FLEET
      cars.push(
        `<rect x="${
          (X(a + (b - a) * Math.min(1, frame.at[k] / r.length_m)) - 7).toFixed(1)
        }" y="${own ? Y - 9 : Y + 2}" width="14" height="7" rx="2" fill="${own ? NET.van : NET.ink}"/>`
      )
    }
  const site = (x, name, color, note) =>
    `<path d="M${x} ${Y + 12}v26" stroke="${color}"/><circle cx="${x}" cy="${Y + 44}" r="7" fill="${color}"/>${
      say(x, Y + 68, name, 'class=name')
    }${note ? say(x, Y + 84, note) : ''}`
  return `<svg class=network viewBox="0 20 ${W} 215" role=img aria-label="Road network diagram. ${c.waiting} people awaiting transportation, ${c.arrived} at the shelter.">
<path d="M${X(lo)} ${Y + 3}H${X(hi)}" stroke="${NET.shade}" stroke-width="25" stroke-linecap="round"/><path d="M${X(lo)} ${Y}H${X(hi)}" stroke="${NET.edge}" stroke-width="24" stroke-linecap="round"/><path d="M${X(lo)} ${Y}H${X(hi)}" stroke="${NET.road}" stroke-width="21" stroke-linecap="round"/><path d="M${X(lo)} ${Y}H${X(hi)}" stroke="${NET.edge}" stroke-dasharray="8 8"/>
${
    join(xs.filter(x => x > lo && x < hi).map(x => `<path d="M${X(x)} ${Y - 11}v22" stroke="${NET.edge}"/>`))
  }${
    say((X(lo) + X(hi)) / 2, Y - 22, esc(def.edge[0].name))
  }
${
    join(house.map(
      (h, k) =>
        `<rect x="${(homes[k] - 5).toFixed(1)}" y="${Y - 36}" width="10" height="10" fill="${left(h) ? 'none' : NET.house}" stroke="${NET.houseEdge}"/>`
    ))
  }${
    say(middle, Y - 48, `${house.length} households`, 'class=name')
  }
${
    site(spot(care), 'Care facility', NET.wait, '')
  }${
    many(c.waiting, k => `<circle cx="${spot(care) + 16 + k * 10}" cy="${Y + 44}" r="3.6" fill="${NET.wait}"/>`)
  }
${site(spot(yard.id), 'Vehicle yard', NET.soft, '')}${site(spot(shelter), 'Shelter', NET.safe, v ? `${c.arrived} arrived` : '')}
<path d="M${out} ${Y - 26}v52" stroke="${NET.safe}" stroke-width="2" stroke-dasharray="4 4"/>${
    say(out, Y - 34, 'Exit', 'class=name')
  }${join(cars)}
<path d="M${X(lo)} 222v-5h${(X(500) - X(0)).toFixed(1)}v5" stroke="${NET.soft}" fill="none"/>${
    say(X(lo) + (X(500) - X(0)) / 2, 212, '500 m')
  }</svg>`
}

function playExercise() {
  if (E.playing) {
    halt()
    return render()
  }
  const v = known('ride', rideKey())
  if (!v) return
  if (E.t >= v.info.horizon_s) E.t = 0
  E.playing = setInterval(() => {
    E.t = Math.min(v.info.horizon_s, E.t + 6)
    const end = E.t >= v.info.horizon_s
    if (end || exercise !== 'ride' || page !== 1) halt()
    if (page === 1) end ? render() : moment()
  }, 60)
  render()
}
const PLANS = ['Baseline', 'Additional van']
const sides = v => [
  [PLANS[0], 'No vehicle assigned'],
  [PLANS[1], 'Available ' + after(v.atS)]
]
const outcomeTable = v => {
  const c = v.homes.map(h => countAt(h, E.t)),
    row = (k, f, tone = () => '') => [k, ...c.map(q => `<b class="${tone(q)}">${f(q)}</b>`)]
  return table(
    ['', ...PLANS],
    [
      row(
        'Residents at shelter',
        q => `${q.arrived} of ${q.people}`,
        q => (q.arrived === q.people ? 'ok' : '')
      ),
      row('Household vehicles cleared', q => `${q.crossed} of ${q.cars}`),
      row(
        'Awaiting transportation',
        q => q.waiting,
        q => (q.waiting ? 'warn' : '')
      ),
      row('In transit by van', q => q.riding)
    ]
  )
}
/** update around the slider so dragging it is not interrupted */
function moment() {
  const v = known('ride', rideKey()),
    facts = factsOf()
  if (!v || !facts || !$('now0')) return
  $('outcomes').innerHTML = outcomeTable(v)
  $('now0').innerHTML = network(facts.def, v, 0, E.t)
  $('now1').innerHTML = network(facts.def, v, 1, E.t)
  $('when').innerHTML = momentStamp(v)
  if ($('scrub2').value !== String(E.t)) $('scrub2').value = E.t
}
const momentStamp = v => `${T(E.t)}<small>${E.t >= v.info.deadline_s ? 'After deadline' : 'min after order'}</small>`

const waitingFor = (x, what) => `<div class=sheet>${busy(x, what)}</div>`
const rideAt = () =>
  field(
    'Van available after',
    `<select onchange="E.ride.at=+this.value;render()" aria-label="Van available after">${
      join([60, 180, 300, 600, 900, 1200, 1380].map(s => `<option value=${s} ${s === E.ride.at ? 'selected' : ''}>${s / 60} min</option>`))
    }</select>`,
    'Minutes after the evacuation order'
  )

/** side panel and diagram of an example */
function smallShell(body, foot, stage, dock = '') {
  return `<aside class=side aria-label="Scenario configuration"><div class=sidebody id=sidebody>${
    sideHead(
      'Example network',
      'Synthetic data',
      btn(icon('reset', 14) + 'Reset', 'resetExercise()', 'soft', 'title="Reset to the original configuration"')
    )
  }<div class=scenario><span>Scenario</span>${scenarioSelect()}</div>${body}</div><div class=sidefoot>${foot}</div></aside>
<div id=viewport class=stage>${stage}</div>${dock}`
}
const inputs = a =>
  `<div class="dock strip" role=group aria-label="Scenario inputs">${
    join(a.map(([v, k]) => `<div><strong>${v}</strong><span>${k}</span></div>`))
  }</div>`
const span = s => (s >= 60 && s % 60 === 0 ? s / 60 + ' min' : s + ' s')

function smallDetails() {
  const v = factsOf()
  if (!v) return toast('The scenario is still loading.')
  const {def, info} = v,
    range = r => `${span(r.min_s)} to ${span(r.max_s)}, typically ${span(r.mode_s)}`,
    ride = exercise === 'ride'
  modelInfo({
    'Data sources':
      line('Scenario type', 'Synthetic') +
      line('Locations and people', 'Fictional') +
      line('Map or incident data', 'None'),
    'Population assumptions':
      line('Residents', def.person.length) +
      (ride
        ? line('Decision time', range(def.behavior.decision)) +
          line('Preparation time', range(def.behavior.preparation)) +
          line('Alert delivery', range(def.behavior.channels[0].delay)) +
          line('Boarding, household vehicle', span(def.behavior.boarding_s)) +
          '<p class=note>Response times are drawn from assumed ranges.</p>'
        : line('Riders', 'All use wheelchairs')),
    'Fire spread assumptions': line('Wildfire', def.hazard.length ? 'Enabled' : 'Disabled'),
    'Traffic assumptions': ride
      ? line('Road network', plural(twoWay(def), 'segment')) + line('Through traffic', 'None')
      : line('Travel times', 'Fixed') + line('Traffic', 'Not modeled'),
    'Transportation assumptions': ride
      ? line('Additional van', '4 seats, 1 driver') +
        line('Comparison starts', after(E.ride.at)) +
        '<p class=note>Both plans share households, response times and random draws until the comparison starts.</p>'
      : line('Facilities per trip', def.dispatch.single_pickup ? 1 : 'Any') +
        line('Driver assignment', 'One van for the full period') +
        line('Schedule search', 'Exact'),
    'Model validation': VALIDATION(),
    Limitations: LIMITS_TEXT([
      ride
        ? 'Single simulation with one random seed. The result does not estimate how often this outcome occurs.'
        : 'Traffic delays and vehicle breakdowns are not included.'
    ])
  })
}

const RIDE_PAGES = {
  0: () => {
    const x = definition(),
      v = factsOf(),
      d = v?.def,
      cars = d?.household.reduce((n, h) => n + h.vehicles, 0)
    return smallShell(
      `<section><h2>Network</h2>${
        fact('Scenario type', 'Synthetic')
      }${
        fact('Road segments', d ? twoWay(d) : '—')
      }${
        fact('Destinations', d ? d.destination.length : '—')
      }${
        fact('Wildfire', d ? (d.hazard.length ? 'Enabled' : 'Disabled') : '—')
      }</section>
<section><h2>Population</h2>${
        fact('Residents', d ? d.person.length : '—')
      }${
        fact('Household vehicles', d ? cars : '—')
      }${
        fact('Residents requiring transport', d ? d.request.length : '—')
      }${
        fact('Response times', 'Simulated', 'Alert, decision and preparation times are drawn from assumed ranges')
      }</section>
<section><h2>Transportation</h2>${
        fact('Assigned vehicles, baseline', d ? d.vehicle.length : '—')
      }${
        fact('Additional van', '4 seats, 1 driver')
      }${rideAt()}${
        fact('Clearance deadline', v ? v.info.deadline_s / 60 + ' min' : '—')
      }</section>`,
      btn('Compare plans', 'rerunExercise()', 'primary'),
      v ? `<figure>${network(d)}</figure>` : busy(x, 'Loading scenario'),
      d
        ? inputs([
            [d.person.length, 'Residents'],
            [cars, 'Household vehicles'],
            [d.request.length, 'Requiring transportation'],
            [v.info.deadline_s / 60 + ' min', 'Clearance deadline']
          ])
        : inputs([])
    )
  },
  1: () => {
    const x = rideResult(),
      v = x.state === 'done' ? x.value : null,
      facts = factsOf()
    const plan = i =>
      `<figure><figcaption><strong>${sides(v)[i][0]}</strong> ${sides(v)[i][1]}</figcaption><div id=now${i}>${network(facts.def, v, i, E.t)}</div></figure>`
    return smallShell(
      `<section><h2>Outcomes</h2><div id=outcomes class=outcomes>${v ? outcomeTable(v) : ''}</div></section><section><h2>Comparison</h2>${rideAt()}${
        fact('Comparison starts', after(E.ride.at), 'Both plans are identical until then')
      }${
        v ? fact('Clearance deadline', v.info.deadline_s / 60 + ' min') : ''
      }</section>
<section class=legend><h2>Legend</h2><div class=keys><span><i class=key style="background:${NET.ink}"></i>Household vehicle</span><span><i class=key style="background:${NET.van}"></i>Van</span><span><i class=dot style="background:${NET.wait}"></i>Awaiting transportation</span></div></section>`,
      btn('View resident outcomes', 'go(2)', 'dark'),
      v && facts ? plan(0) + plan(1) : busy(v ? definition() : x, 'Simulating both plans'),
      dockHtml(
        btn(
          icon(E.playing ? 'pause' : 'play'),
          'playExercise()',
          'dark',
          `aria-label="${E.playing ? 'Pause' : 'Play'}" ${v ? '' : 'disabled'}`
        ),
        `<input id=scrub2 type=range aria-label="Simulation time in seconds" min=0 max=${v?.info.horizon_s ?? 1800} step=6 value=${E.t} ${v ? '' : 'disabled'} oninput="E.t=+this.value;moment()">`,
        v ? v.info.deadline_s / v.info.horizon_s : 0,
        `<b id=when>${v ? momentStamp(v) : ''}</b>`,
        ''
      )
    )
  },
  2: () => {
    const x = rideResult(),
      v = x.state === 'done' ? x.value : null
    if (!v) return pageTitle('Resident outcomes') + waitingFor(x, 'Simulating both plans')
    const ids = people(v.homes[0])
        .map(p => p.person)
        .sort((a, b) => b.startsWith('resident') - a.startsWith('resident') || a.localeCompare(b)),
      [a, b] = v.homes.map(h => people(h).find(p => p.person === E.ride.who))
    const lives = [a, b].map(p => lifeOf(p, v.info.horizon_s)),
      split = EXPLAIN.divergence(...lives)
    const side = (p, i) =>
      `<div><header class=planhead><strong>${sides(v)[i][0]}</strong><span>${sides(v)[i][1]}</span></header><div class=events>${
        join(lives[i].map(([s, w]) => `<div class=event><small>${T(s)}</small>${w}</div>`))
      }</div>${
        line(
          'Outcome',
          `<span class="${p.accepted_s == null ? 'x' : 'ok'}">${
            p.accepted_s == null ? 'Not evacuated' : p.missed_deadline ? 'At shelter after deadline' : 'At shelter before deadline'
          }</span>`
        )
      }</div>`
    return (
      pageTitle(
        'Resident outcomes',
        sel(
          ids.map(personName),
          ids.indexOf(E.ride.who),
          `E.ride.who=${esc(JSON.stringify(ids))}[this.selectedIndex];render()`,
          'aria-label=Resident'
        )
      ) +
      `<div class="grid narrow"><div class=sheet><h2>${esc(personName(E.ride.who))}</h2>${
        line('Transportation required', a.request ? 'Yes' : 'No')
      }${
        line('Household vehicle', a.request ? 'None' : 'Available')
      }${
        line('Plans differ from', split == null ? 'No difference' : T(split) + ' after order')
      }${
        line('Van available', after(v.atS))
      }</div><div class=sheet><div class=two>${side(a, 0)}${side(b, 1)}</div></div></div>`
    )
  },
  3: () => {
    const x = rideResult(),
      v = x.state === 'done' ? x.value : null
    if (!v) return pageTitle('Transportation requests') + waitingFor(x, 'Simulating both plans')
    const [a, b] = v.homes.map(riders),
      served = r => r.filter(p => p.accepted_s != null).length
    return (
      pageTitle('Transportation requests') +
      `<div class=grid><div class=sheet><h2>Requests</h2>${table(
        ['Resident', ...PLANS, 'Departure, min', 'Arrival, min'],
        a.map(p => {
          const q = b.find(q => q.person === p.person)
          return [
            esc(personName(p.person)),
            EXPLAIN.standing[p.at_horizon] || '—',
            EXPLAIN.standing[q.at_horizon] || '—',
            q.departed_s == null ? '—' : T(q.departed_s),
            q.accepted_s == null ? '—' : T(q.accepted_s)
          ]
        })
      )}</div><div class=sheet><h2>Service</h2>${line('Requests', a.length)}${line('Served, baseline', served(a))}${line('Served, additional van', served(b))}${line('Unserved, baseline', a.length - served(a))}${line('Unserved, additional van', b.length - served(b))}</div></div>`
    )
  },
  5: () => {
    const x = rideResult(),
      v = x.state === 'done' ? x.value : null
    const row = (k, f) => [k, ...v.summary.map(f)]
    return (
      pageTitle('Plan comparison') +
      `<div class=grid><div class=sheet>${
        !v
          ? busy(x, 'Simulating both plans')
          : table(
            ['Outcome', ...PLANS],
            [
              row('Residents at shelter by deadline', s => `${s.persons.accepted_by_deadline} of ${s.persons.total}`),
              row('Residents at shelter by end of period', s => `${s.persons.accepted} of ${s.persons.total}`),
              row('Household vehicles cleared', s => `${s.civilian_cars_crossed} of ${s.civilian_cars}`),
              row('Last arrival', s => (s.full_acceptance_s == null ? 'Not all arrived' : T(s.full_acceptance_s) + ' after order'))
            ]
          )
      }</div><div class=sheet><h2>Additional van</h2>${
        line('Capacity', '4 seats, 1 driver')
      }${rideAt()}</div></div>`
    )
  },
  6: () => smallReport(rideResult(), 'Simulating both plans', rideSections)
}
const personName = id =>
  id
    .replace(/^family-(\d+)-(.)$/, (_, n, p) => `Household ${+n + 1}, person ${p.toUpperCase()}`)
    .replace(/^resident-/, 'Resident ')
function rideSections(v) {
  const [a, b] = v.summary,
    s = (x, name) =>
      `${name}: ${x.persons.accepted} of ${x.persons.total} residents at the shelter, ${x.persons.accepted_by_deadline} by the deadline; ${x.civilian_cars_crossed} of ${x.civilian_cars} household vehicles cleared.`
  const lost = riders(v.homes[0]).filter(p => p.accepted_s == null)
  return [
    [
      'Scenario',
      `Synthetic scenario with fictional locations and people. Seed ${a.seed}, content hash ${
        v.info.content_sha256.slice(0, 12)
      }. Deadline ${v.info.deadline_s / 60} min, simulated period ${v.info.horizon_s / 60} min.`
    ],
    ['Outcomes', `${s(a, PLANS[0])} ${s(b, `${PLANS[1]}, available ${after(v.atS)}`)}`],
    [
      'Unserved requests, baseline',
      lost.length
        ? `${lost.map(p => personName(p.person)).join(', ')}. ${EXPLAIN.standing[lost[0].at_horizon] || ''}.`
        : 'None.'
    ],
    [
      'Definitions',
      'A household vehicle is cleared when it leaves the study area. A resident is counted at the shelter once accepted there. Both are read from the recorded times of each person.'
    ],
    [
      'Limitations',
      'Single simulation with one random seed and assumed response times. The result does not estimate how often this outcome occurs.'
    ]
  ]
}

const fleetAsk = change => ({id: 'shared-vans', ...E.fleet, ...change})
async function solveSmall(ask, task, replay = false) {
  const x = await studio('exercise', ask)
  try {
    return {...x, report: await job({kind: 'conflicts', scenario: x.info.handle, node_limit: 1000000, replay}, task)}
  } finally {
    lco('release_scenario', {scenario: x.info.handle}).catch(() => {})
  }
}
const smallKey = () => JSON.stringify(E.fleet)
const smallFleet = () => result('fleet-small', smallKey(), task => solveSmall(fleetAsk(), task, true))

/** changes to the plan as it is set and each is solved again from the start */
const LADDER = f => [
  ['1 additional van, 1 driver', {vans: f.vans + 1, drivers: f.drivers + 1}],
  ['2 additional vans, 2 drivers', {vans: f.vans + 2, drivers: f.drivers + 2}],
  ['2 additional drivers', {drivers: f.drivers + 2}],
  ['2 additional vans, no drivers', {vans: f.vans + 2}],
  ['Deadline extended by 9 min', {deadlineMin: Math.min(30, f.deadlineMin + 9)}]
]
const ladder = () =>
  result('ladder', smallKey(), async task => {
    const f = {...E.fleet},
      out = []
    for (const [name, change] of LADDER(f)) {
      const r = (await solveSmall({id: 'shared-vans', ...f, ...change}, {stop: task.stop, tell: () => {}})).report
      out.push([name, r])
      task.done = out.length
      task.total = 5
      task.tell()
      if (task.stop) throw cancelled()
    }
    return out
  })

const site = id => id.replace('site-', 'Facility ')
const setFleet = change => {
  Object.assign(E.fleet, change)
  render()
}
const stepper = (label, k, min, max, unit = '') =>
  `<div class=field><span>${label}</span><span class=stepper>${
    btn(icon('minus', 12), `setFleet({${k}:Math.max(${min},E.fleet.${k}-1)})`, 'soft', `aria-label="Fewer: ${label}"`)
  }<output>${E.fleet[k]}${unit}</output>${
    btn(icon('plus', 12), `setFleet({${k}:Math.min(${max},E.fleet.${k}+1)})`, 'soft', `aria-label="More: ${label}"`)
  }</span></div>`
const fleetControls = () =>
  stepper('Vans', 'vans', 0, 20) +
  stepper('Drivers', 'drivers', 0, 20) +
  stepper('Deadline', 'deadlineMin', 1, 30, ' min')
/** a schedule as bars over time with one row per van */
function timeline(s, vans, until) {
  const W = 640,
    end = Math.max(until, ...s.trips.map(t => t.stops.at(-1).end_s)) * 1.04,
    X = v => 64 + (v / end) * (W - 74),
    names = Array.from({length: vans}, (_, i) => 'van-' + (i + 1)),
    rows = names.length
  const bars = s.trips.map(t => {
    const y = 8 + names.indexOf(t.vehicle) * 24,
      p = t.stops[0],
      d = t.stops.at(-1)
    return `<g><title>${esc(vanName(t.vehicle))}, ${
      esc(t.crew.replace('driver-', 'driver '))
    }: ${
      esc(p.requests.map(requestName).join(', '))
    }</title><rect x="${X(t.depart_s)}" y="${y}" width="${X(d.end_s) - X(t.depart_s)}" height="16" rx="2" fill="#dcd9cf"/><rect x="${X(p.start_s)}" y="${y}" width="${X(p.end_s) - X(p.start_s)}" height="16" fill="#cd4923"/><rect x="${X(d.start_s)}" y="${y}" width="${X(d.end_s) - X(d.start_s)}" height="16" fill="#397b59"/><text x="${X(p.end_s) + 5}" y="${y + 11}" font-size="9" fill="#33312b">${esc(site(p.site))}, ${
      plural(p.requests.length, 'rider')
    }</text></g>`
  })
  return `<svg class=chart viewBox="0 0 ${W} ${rows * 24 + 26}" role=img aria-label="Vehicle schedule">${
    join(names.map((n, i) => `<text x="0" y="${19 + i * 24}" font-size="9.5" fill="#55524a">${vanName(n)}</text>`))
  }${join(bars)}<path d="M${X(until)} 2V${rows * 24 + 6}" stroke="#db3926" stroke-dasharray="4 4"/><text x="${Math.min(X(until) + 36, W)}" y="${rows * 24 + 21}" text-anchor="end" font-size="9" fill="#c53222">Deadline ${until / 60} min</text></svg>`
}
const vanName = id => id.replace(/^van-0*/, 'Van '),
  requestName = id => id.replace('req-', 'Rider ')

/** depot and facilities and destination of the second example with the travel times between them */
function fleetNetwork(def) {
  const minutes = (a, b) => span(def.dispatch.travel.find(q => q.from === a && q.to === b).seconds),
    sites = def.household.map(h => h.building),
    end = def.destination[0].site,
    H = 330,
    Y = i => 60 + (i * (H - 120)) / Math.max(1, sites.length - 1),
    mid = H / 2
  const legs = sites.flatMap((s, i) => [
    [120, mid, 500, Y(i), minutes('depot', s)],
    [500, Y(i), 875, mid, minutes(s, end)]
  ])
  const stroke = (color, width) =>
    join(
      legs.map(
        ([a, b, c, d]) =>
          `<path d="M${a} ${b}L${c} ${d}" stroke="${color}" stroke-width="${width}" stroke-linecap="round"/>`
      )
    )
  const staffed = Math.min(E.fleet.vans, E.fleet.drivers)
  return `<svg class=network viewBox="0 0 1000 ${H}" role=img aria-label="Fleet network diagram: one depot, ${sites.length} facilities, one shelter.">
<g transform="translate(0 2.5)">${stroke(NET.shade, 14)}</g>${stroke(NET.edge, 13)}${stroke(NET.road, 10)}${
    join(legs.map(([a, b, c, d, text]) => say((a + c) / 2, (b + d) / 2 - 12, text)))
  }
<circle cx="120" cy="${mid}" r="11" fill="${NET.soft}"/>${
    say(120, mid + 32, 'Vehicle depot', 'class=name')
  }${
    many(
      E.fleet.vans,
      k =>
        `<rect x="${
          120 - (Math.min(7, E.fleet.vans) * 17 - 4) / 2 + (k % 7) * 17
        }" y="${mid + 44 + Math.floor(k / 7) * 12}" width="13" height="7" rx="2" fill="${k < staffed ? NET.van : 'none'}" stroke="${NET.van}"/>`
    )
  }
${join(
  sites.map((s, i) => {
    const n = def.request.filter(q => q.pickup === s).length
    return `<circle cx="500" cy="${Y(i)}" r="11" fill="${NET.wait}"/>${
      say(500, Y(i) + 30, site(s), 'class=name')
    }${
      say(500, Y(i) + 45, plural(n, 'rider'))
    }`
  })
)}
<circle cx="875" cy="${mid}" r="11" fill="${NET.safe}"/>${say(875, mid + 32, 'Shelter', 'class=name')}</svg>`
}
function putFleet(k, min, max, el) {
  const v = Math.round(+el.value)
  el.value = E.fleet[k] = el.value === '' || !Number.isFinite(v) ? E.fleet[k] : Math.max(min, Math.min(max, v))
  const x = factsOf()
  if (x && $('diagram')) $('diagram').innerHTML = fleetNetwork(x.def)
}
const fleetNumber = (k, label, min, max, unit = '') =>
  field(
    label,
    `<span class=num><input type=number min=${min} max=${max} value=${E.fleet[k]} onchange="putFleet('${k}',${min},${max},this)">${unit ? `<i>${unit}</i>` : ''}</span>`
  )

const FLEET_PAGES = {
  0: () => {
    const x = definition(),
      v = factsOf(),
      d = v?.def,
      places = d?.vehicle[0].seat_layouts[0].wheelchairs,
      n = d?.household.length
    return smallShell(
      `<section><h2>Demand</h2>${
        fact('Scenario type', 'Synthetic')
      }${fact('Facilities', d ? n : '—')}${
        fact('Riders using wheelchairs', d ? d.person.length : '—')
      }${
        fact('Destinations', d ? d.destination.length : '—')
      }</section>
<section><h2>Shared fleet</h2>${
        fleetNumber('vans', 'Vans', 0, 20)
      }${
        fleetNumber('drivers', 'Drivers', 0, 20)
      }${
        fact('Accessible positions per van', d ? places : '—')
      }</section>
<section><h2>Schedule</h2>${
        fleetNumber('deadlineMin', 'Arrival deadline', 1, 30, 'min')
      }${
        fact('Travel time per leg', d ? span(d.dispatch.travel[0].seconds) : '—')
      }${
        fact('Boarding', d ? span(d.request[0].board_s) : '—')
      }${
        fact('Unloading', d ? span(d.request[0].unload_s) : '—')
      }</section>`,
      btn('Assess fleet', 'rerunExercise()', 'primary'),
      v
        ? `<figure id=diagram>${fleetNetwork(d)}</figure><p class=note>Schematic, not to scale</p>`
        : busy(x, 'Loading scenario'),
      d
        ? inputs([
            [n, 'Facilities'],
            [d.request.length, 'Riders'],
            [places, 'Positions per van'],
            [span(d.dispatch.travel[0].seconds), 'Travel time per leg']
          ])
        : inputs([])
    )
  },
  1: () => {
    const x = smallFleet(),
      v = x.state === 'done' ? x.value : null,
      r = v?.report
    return (
      pageTitle('Dispatch simulation', btn('View schedule', 'go(3)', 'dark')) +
      (!v
        ? waitingFor(x, 'Solving and simulating the schedule')
        : `<div class=sheet>${table(
            ['Plan', 'Best schedule', 'Simulated arrivals by deadline'],
            r.replays.map(q => {
              const fix = q.repair == null ? null : r.repairs[q.repair]
              return [
                fix ? esc(repairName(fix)) : 'Baseline',
                `${fix ? fix.persons_served : r.joint_schedule.persons_served} of ${q.requested}`,
                `<b class="${q.in_time < q.requested ? 'x' : 'ok'}">${q.in_time} of ${q.requested}</b>`
              ]
            })
          )}<p class=note>Vehicles are assigned as requests arrive. Seed ${r.replays[0]?.seed}.</p></div>`)
    )
  },
  3: () => {
    const x = smallFleet(),
      v = x.state === 'done' ? x.value : null,
      r = v?.report,
      s = r?.joint_schedule,
      p = r && EXPLAIN.proof(r.joint_answer, r.joint_proof),
      n = r?.conflict?.counting,
      fix = r?.repairs[r.smallest_repair]
    return (
      pageTitle(
        'Shared fleet assessment',
        btn('Reset', 'resetExercise()') + btn('Compare alternatives', 'go(5)', 'dark')
      ) +
      `<div class=grid><div class=sheet>${
        !v
          ? busy(x, 'Solving facility combinations')
          : `<h2>Facility requirements</h2>${table(
              ['Facilities served', 'Riders', 'Best schedule', 'Status'],
              r.subsets.map(q => [
                esc(q.facilities.map(site).join(' + ')),
                q.persons_requested,
                `<b class="${q.persons_served < q.persons_requested ? 'x' : 'ok'}">${q.persons_served} of ${q.persons_requested}</b>`,
                EXPLAIN.proof(q.answer, q.proof)[0]
              ])
            )}<section><h2>Vehicle schedule, all facilities</h2>${s.trips.length
              ? timeline(s, v.vans, v.deadlineMin * 60)
              : '<p>No trip can be completed before the deadline.</p>'}<div class="keys row"><span><i class=key style="background:#cd4923"></i>Boarding</span><span><i class=key style="background:#397b59"></i>Unloading</span></div></section>`
      }</div>
<div class=sheet><h2>Fleet utilization</h2>${line(
  'Riders served',
  s ? `<b class="${s.unserved.length ? 'x' : 'ok'}">${s.persons_served} of ${s.persons_total}</b>` : '—'
)}${line('Unserved requests', s ? s.unserved.length : '—')}${s?.unserved.length
  ? line('Unserved riders', esc(s.unserved.join(', ').replaceAll('req-', '')))
  : ''}${line('Trips', s ? s.trips.length : '—')}<section><h2>Fleet</h2>${fleetControls()}</section>${v
  ? `<section><h2>Result</h2>${
    line('Status', `<span class="${p[2]}">${p[0]}</span>`)
  }${
    n
      ? line(
        'Capacity limit',
        `${n.staffed_vehicles} staffed vans × ${plural(n.trips_per_vehicle, 'trip')} × ${n.places_per_trip} positions = ${n.upper_bound}`
      )
      : ''
  }${
    fix ? line('Minimum tested addition', esc(repairName(fix))) : ''
  }<p class=note>${esc(p[1])}</p></section>`
  : ''}</div></div>`
    )
  },
  5: () => {
    const x = smallFleet(),
      v = x.state === 'done' ? x.value : null,
      y = v && ladder(),
      rows = y?.state === 'done' ? y.value : null,
      r = v?.report
    const served = q =>
      `<b class="${
        q.joint_schedule.unserved.length ? 'x' : 'ok'
      }">${q.joint_schedule.persons_served} of ${q.joint_schedule.persons_total}</b>`
    return (
      pageTitle('Fleet alternatives') +
      `<div class=grid><div class=sheet><h2>Alternatives</h2>${
        !v
          ? busy(x, 'Solving the baseline schedule')
          : !rows
            ? busy(y, 'Solving alternatives')
            : table(
                ['Fleet', 'Riders served', 'Status'],
                [
                  [
                    `Baseline: ${plural(E.fleet.vans, 'van')}, ${plural(E.fleet.drivers, 'driver')}, ${E.fleet.deadlineMin} min`,
                    r
                  ],
                  ...rows
                ].map(([name, q]) => [esc(name), served(q), EXPLAIN.proof(q.joint_answer, q.joint_proof)[0]])
              )
      }${
        v && r.repairs.length
          ? `<section><h2>Constraint analysis</h2>${table(
              ['Change tested', 'Riders served', 'Result'],
              r.repairs.map(q => [
                esc(repairName(q)),
                `${q.persons_served} of ${r.joint_schedule.persons_total}`,
                EXPLAIN.repair(q)
              ])
            )}</section>`
          : ''
      }</div><div class=sheet><h2>Baseline fleet</h2>${fleetControls()}</div></div>`
    )
  },
  6: () => smallReport(smallFleet(), 'Solving the schedule', fleetSections)
}
function fleetSections(v) {
  const rows = known('ladder', smallKey()),
    r = v.report,
    s = r.joint_schedule,
    p = EXPLAIN.proof(r.joint_answer, r.joint_proof),
    fix = r.repairs[r.smallest_repair]
  return [
    [
      'Scenario',
      `Synthetic scenario with fictional facilities and riders. ${plural(v.vans, 'van')}, ${plural(v.drivers, 'driver')}, deadline ${v.deadlineMin} min. Content hash ${
        v.info.content_sha256.slice(0, 12)
      }.`
    ],
    [
      'Facilities separately and in pairs',
      r.subsets
        .filter(q => q.facilities.length < 3)
        .map(q => `${q.facilities.map(site).join(' + ')}: ${q.persons_served} of ${q.persons_requested}`)
        .join('; ') + '.'
    ],
    [
      'All facilities',
      `${s.persons_served} of ${s.persons_total} riders served in ${plural(s.trips.length, 'trip')}. ${p[0]}. ${p[1]}${
        s.unserved.length ? ' Unserved: ' + s.unserved.map(requestName).join(', ') + '.' : ''
      }`
    ],
    [
      'Minimum tested addition',
      fix
        ? `${repairName(fix)}: ${fix.persons_served} of ${s.persons_total}. ${EXPLAIN.repair(fix)}.`
        : s.unserved.length
          ? 'None of the changes tested serves all riders.'
          : 'Not required.'
    ],
    [
      'Alternatives',
      rows
        ? rows
            .map(
              ([name, q]) =>
                `${name}: ${q.joint_schedule.persons_served} of ${q.joint_schedule.persons_total}, ${
                  EXPLAIN.proof(q.joint_answer, q.joint_proof)[0].toLowerCase()
                }`
            )
            .join('; ') + '.'
        : 'Not calculated. Open Improve Plan to calculate.'
    ],
    [
      'Dispatch simulation',
      r.replays
        .map(
          q =>
            `${
              q.repair == null ? 'Baseline' : repairName(r.repairs[q.repair])
            }: ${q.in_time} of ${q.requested} arrived by the deadline (seed ${q.seed})`
        )
        .join('; ') + '.'
    ],
    [
      'Definitions and limitations',
      `A rider is served if a staffed van collects and unloads them before the deadline. Travel times are fixed, a van serves one facility per trip, and each van keeps its driver. Scope of the proof: ${
        r.joint_answer.scope || 'the schedule shown was verified'
      }.`
    ]
  ]
}

function smallReport(x, what, sections) {
  const v = x.state === 'done' ? x.value : null
  if (!v) return pageTitle('Report') + waitingFor(x, what)
  return (
    pageTitle(
      'Report',
      btn('Print or save PDF', "invoke('print_page')") +
        btn('Export summary', "saveSmall('md')") +
        btn('Export data', "saveSmall('json')", 'red')
    ) +
    `<article class="sheet paper"><div class=reporthead><h2>${example().name}</h2><span>Draft</span></div>${
      join(sections(v).map(([k, t]) => `<h3>${k}</h3><p>${esc(t)}</p>`))
    }<p class=legal>${esc(INFO.disclaimer)}</p></article>`
  )
}
/** the report as text or everything it was read from */
function saveSmall(kind) {
  const ride = exercise === 'ride',
    v = known(ride ? 'ride' : 'fleet-small', ride ? rideKey() : smallKey())
  if (!v) return toast('The calculation is still running.')
  const name = example().name.toLowerCase().replaceAll(' ', '-'),
    parts = (ride ? rideSections : fleetSections)(v),
    created = new Date().toISOString()
  if (kind === 'md')
    return save(
      name + '.md',
      `# ${example().name}\n\n${INFO.disclaimer}\n\nCreated ${created}, engine ${INFO.engine_version}.\n\n` +
        join(parts.map(([k, t]) => `## ${k}\n\n${t}\n\n`))
    )
  const evidence = ride
    ? {van_available_s: v.atS, summaries: v.summary, households: v.homes}
    : {
        settings: {vans: v.vans, drivers: v.drivers, deadline_min: v.deadlineMin},
        conflicts: v.report,
        changes_compared:
          known('ladder', smallKey())?.map(([change, q]) => ({
            change,
            persons_served: q.joint_schedule.persons_served,
            persons_total: q.joint_schedule.persons_total,
            answer: q.joint_answer,
            proof: q.joint_proof,
            schedule: q.joint_schedule
          })) ?? null
      }
  save(
    name + '.json',
    JSON.stringify(
      {
        notice: INFO.disclaimer,
        created,
        engine: INFO.engine_version,
        scenario: v.info.id,
        scenario_sha256: v.info.content_sha256,
        sections: Object.fromEntries(parts),
        evidence
      },
      null,
      1
    )
  )
}

function smallPage() {
  const why = UNSUPPORTED[exercise][page]
  if (why)
    return (
      pageTitle(pages[page]) +
      `<div class=sheet><h2>Not available for this scenario</h2><p>${why}</p>${
        btn('View results', `go(${exercise === 'ride' ? 1 : 3})`, 'dark')
      } ${
        btn('Open wildfire scenario', `chooseExercise(2)`)
      }</div>`
    )
  return (exercise === 'ride' ? RIDE_PAGES : FLEET_PAGES)[page]()
}

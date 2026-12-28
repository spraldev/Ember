// every page after the map from household to reports
'use strict'

// household: the same seed with and without the selected interventions
let hh = '',
  ht = 0,
  watching = 0,
  group = 0
const selectedNames = () => C.projects.filter((p, i) => S.chosen & (1 << i)).map(p => p.name)
const pairKey = () => settingsKey('costs')
function pair() {
  const who = [...new Set([...C.followed, hh])]
  const x = result('pair', pairKey(), async (task, s) => {
    const out = await withScenario('load', s, async base => {
      const one = async info => {
        const {run} = await lco('start_run', {scenario: info.handle, frame_interval_s: 600, trace: 'none'})
        try {
          return {run, summary: await finished(run)}
        } catch (e) {
          lco('release_run', {run}).catch(() => {})
          throw e
        }
      }
      const plan = await lco('create_scenario', {base: base.handle, interventions: projectIds(s.chosen)})
      try {
        const both = await Promise.all([one(base), one(plan)])
        return {
          both,
          geo: await geometry(base),
          homes: new Map(),
          groups: await studio('households', {base: both[0].run, plan: both[1].run})
        }
      } finally {
        lco('release_scenario', {scenario: plan.handle}).catch(() => {})
      }
    })
    task.drop = () => out.both.forEach(b => lco('release_run', {run: b.run}).catch(() => {}))
    await trace(out, who)
    return out
  })
  return x
}

const projectIds = mask => C.projects.flatMap((p, i) => (mask & (1 << i) ? ['project-' + (i + 1)] : []))
async function trace(out, who) {
  const pages = await Promise.all(
    out.both.map(b => lco('household_trajectories', {run: b.run, households: who, limit: who.length}))
  )
  who.forEach((h, i) =>
    out.homes.set(
      h,
      pages.map(p => p.items[i])
    )
  )
}
function follow(id) {
  hh = id
  go(2)
  const x = slots.get('pair')
  if (x?.state === 'done' && !x.value.homes.has(id)) trace(x.value, [id]).then(refresh)
}
const short = id => id.replace('household-', '')
const WHY = {
  no_ride_available: 'Transportation unavailable',
  no_route: 'No open route',
  horizon_reached: 'Still traveling at the end',
  never_informed: 'Alert not received',
  cue_missed: 'Alert missed',
  cue_not_understood: 'Alert not understood',
  decided_to_stay: 'Decided to stay',
  chose_to_remain: 'Chose to remain',
  gridlock: 'Gridlock',
  destination_full: 'Shelter at capacity',
  no_vehicle: 'No vehicle',
  no_driver: 'No driver'
}
const WHERE = {
  outside: 'Left the study area',
  'civic-shelter': 'Arrived at shelter',
  'evacuation-centre': 'Arrived at evacuation center'
}
const least = (a, k) => {
  const v = a.map(p => p[k]).filter(x => x != null)
  return v.length ? Math.min(...v) : null
}
const most = (a, k) => (a.some(p => p[k] == null) ? null : Math.max(...a.map(p => p[k])))

/** what happened to a household as [second, words]
 *  everything here is recorded by the engine */
function story(h, geo) {
  const p = h.persons,
    out = S.orderDelay
      ? [
          [0, 'Simulation start'],
          [S.orderDelay * 60, 'Evacuation order']
        ]
      : [[0, 'Evacuation order']],
    put = (s, w) => s != null && out.push([s, w])
  put(least(p, 'informed_s'), 'Alert received')
  put(least(p, 'ready_s'), 'Ready to depart')
  const left = least(p, 'departed_s')
  if (h.vehicles.length) {
    put(left, 'Departed by household vehicle')
    const seen = new Set(),
      turns = []
    for (const r of h.vehicles[0].path) {
      const n = geo.roads[r.road].name
      if (!seen.has(n)) {
        seen.add(n)
        turns.push([r.enter_s, n])
      }
    }
    for (const [s, n] of turns.length > 4 ? [turns[0], turns[1], ...turns.slice(-2)] : turns)
      put(s, 'Entered ' + esc(n))
  } else put(left, 'Picked up')
  const end = most(p, 'accepted_s')
  if (end != null) out.push([end, WHERE[p[0].destination] || 'Arrived'])
  else {
    const q = p.find(x => x.accepted_s == null)
    out.push([
      C.horizonS,
      WHY[q.reason] && q.reason !== 'no_ride_available'
        ? WHY[q.reason]
        : EXPLAIN.standing[q.at_horizon] || WHY[q.reason] || 'Not evacuated'
    ])
  }
  return {events: out.sort((a, b) => a[0] - b[0]), end}
}

function house() {
  const x = pair(),
    ids = [...new Set([...C.followed, hh])]
  const head = pageTitle(
    'Household ' + esc(short(hh)),
    sel(
      ids.map(n => 'Household ' + short(n)),
      ids.indexOf(hh),
      `follow(${esc(JSON.stringify(ids))}[this.selectedIndex])`,
      'aria-label=Household'
    ) +
      btn(
        icon(watching ? 'pause' : 'play', 14) + (watching ? 'Pause' : 'Replay'),
        'replayHouse()',
        'dark',
        x.state === 'done' ? '' : 'disabled'
      )
  )
  const both = x.state === 'done' && x.value.homes.get(hh)
  if (!both)
    return (
      head +
      `<div class="sheet">${
        x.state === 'done' ? '<small>Loading household…</small>' : busy(x, 'Simulating baseline and selected interventions')
      }</div>`
    )
  const [base, plan] = both,
    p = base.persons,
    b = x.value.geo.buildings[base.building],
    names = selectedNames()
  const wheel = p.filter(q => q.assistance === 'wheelchair').length,
    rides = p.some(q => q.assistance !== 'none')
  const child = S.time === 1 && b.id.startsWith('school')
  const side = (h, title, note) => {
    const {events, end} = story(h, x.value.geo),
      last = end ?? C.horizonS,
      exposed = h.persons.some(q => q.possible_exposure)
    const verdict =
      ht < last
        ? 'In progress'
        : end == null
          ? `Not evacuated within ${C.horizonS / 60} min`
          : end > C.deadlineS
            ? `Evacuated ${mins(end - C.deadlineS)} after deadline`
            : `Evacuated ${mins(C.deadlineS - end)} before deadline`
    return `<div><header class=planhead><strong>${title}</strong><span>${note}</span></header><section>${
      join(events.map(([s, w]) => `<div class="event ${s > ht ? 'future' : ''}"><small>${clock(s)}</small>${w}</div>`))
    }</section>${
      line('Outcome', `<span class="${ht < last ? '' : end == null || end > C.deadlineS ? 'x' : 'ok'}">${verdict}</span>`)
    }${
      exposed && ht >= last
        ? line('Possible exposure', '<span class=warn title="Position inside the fire perimeter. Not an injury estimate.">Yes</span>')
        : ''
    }</div>`
  }

  const total = x.value.both.map(q => q.summary.persons.accepted_by_deadline),
    split = EXPLAIN.divergence(story(base, x.value.geo).events, story(plan, x.value.geo).events)
  const differ = !names.length ? 'No interventions selected' : split == null ? 'None' : 'From ' + clock(split)
  return (
    head +
    `<div class="grid narrow"><div><div class=sheet>${
      near(b.at, icon('home', 13) + esc(short(hh)))
    }<section>${line('Residents', p.length)}${
      line('Household vehicles', base.vehicles.length)
    }${
      line('Transportation required', rides ? 'Yes' : 'No')
    }${
      wheel ? line('Wheelchair users', wheel) : ''
    }${
      line('Alert to departure readiness', mins(least(p, 'ready_s') == null ? null : least(p, 'ready_s') - (least(p, 'informed_s') || 0)))
    }${
      line(child ? 'Departs from school on' : 'Street', esc(x.value.geo.roads[b.road].name))
    }</section></div>${groupsHtml(x.value)}</div>
<div class=sheet><div class=row><h2>Event timeline</h2><strong>${clock(ht)}</strong></div><input type=range aria-label="Household time" value=${ht} max=${C.horizonS} step=60 oninput="ht=+this.value" onchange="render()"><div class="two space">${
      side(base, 'Baseline', 'As configured')
    }${
      side(plan, 'Improved plan', names.length ? plural(names.length, 'intervention') : 'None selected')
    }</div><section>${
      line('Difference between plans', differ)
    }${
      line('All households, reached safety by deadline', `${fmt(total[0])} baseline, ${fmt(total[1])} improved`)
    }</section><div class=space>${
      btn('View improvement plan', 'go(5)')
    }</div></div></div>`
  )
}
const GROUPS = {
  improved: ['Improved', 'ok'],
  worsened: ['Worse', 'x'],
  stillUnserved: ['Not improved, not fully evacuated', ''],
  unchanged: ['Unchanged, evacuated', '']
}
/** every household of the town by what the selected interventions change for it */
function groupsHtml(v) {
  const g = v.groups[group],
    all = v.groups.reduce((n, q) => n + q.households, 0)
  return `<div class=sheet><h2>All households</h2>${line('Total', fmt(all))}${
    join(v.groups.map(
      (q, i) =>
        `<div class=line><span>${GROUPS[q.change][0]}</span>${
          btn(
            `<b class="${i === group ? '' : GROUPS[q.change][1]}">${fmt(q.households)}</b>`,
            `group=${i};render()`,
            i === group ? 'soft on' : 'soft',
            `aria-pressed=${i === group} aria-label="${GROUPS[q.change][0]}: ${plural(q.households, 'household')}"`
          )
        }</div>`
    ))
  }
${
    g.ids.length
      ? `<label class=line title="Compared by residents evacuated by the deadline, then by the end, then by arrival time in steps of one minute">Select household<select aria-label="Household from this group" onchange="follow(this.value)"><option value="">${
        g.ids.length < g.households ? `First ${g.ids.length}` : 'Choose'
      }</option>${
        join(g.ids.map(h => `<option value="${esc(h)}" ${h === hh ? 'selected' : ''}>${esc(short(h))}</option>`))
      }</select></label>`
      : line('Select household', 'None')
  }</div>`
}

const near = ([x, y], label) => mini([x - 420, y - 270, 840, 540].map(Math.round), [[x, y, label, '']])
function replayHouse() {
  if (watching) {
    clearInterval(watching)
    watching = 0
  } else {
    ht = 0
    watching = setInterval(() => {
      ht += 60
      if (ht >= C.horizonS || page !== 2) {
        clearInterval(watching)
        watching = 0
      }
      if (page === 2) refresh()
    }, 120)
  }
  render()
}

// transportation: exact search over the shared vans
let tab = 0
const fleetKey = () => settingsKey('costs', 'chosen')
const solveFleet = (node_limit, total_limit, replay) => (task, s) =>
  withScenario('fleet', s, async info => {
    const report = await job({kind: 'conflicts', scenario: info.handle, node_limit, total_limit, replay}, task)
    return {report, geo: await geometry(info), info, computed: new Date().toISOString()}
  })
/** a quick answer first
 *  checked schedules and bounds plus as much search as takes about a second */
const fleetQuick = () => result('fleet', fleetKey(), solveFleet(20000, 200000, true))
const openQuestions = r =>
  r.joint_answer.kind === 'unknown' ||
  r.joint_proof === 'open' ||
  r.unknown_alone.length ||
  r.repairs.some(q => !q.proven)
/** a longer search that can be cancelled
 *  only runs where the quick answer left something open */
const fleetMore = () => result('fleet-more', fleetKey(), solveFleet(5000000, 40000000, true))
function fleetResult() {
  const x = fleetQuick()
  if (x.state !== 'done' || !openQuestions(x.value.report)) return x
  const y = fleetMore()
  // the longer search starts from the same schedules so its answer is never worse
  // the quick answer stays until then or if the search is stopped
  return y.state === 'done' ? y : {...x, more: y}
}
const fleetKnown = () => known('fleet-more', fleetKey()) || known('fleet', fleetKey())

const trip = id => id.replace(/^trip-/, '').replace(/-trip-\d+$/, '')
const facilities = () => [
  ...C.facilities.map(f => ({id: f.building, mapped: f.mapped, name: f.name, residents: f.residents, trips: f.trips})),
  ...S.imports.map((f, i) => ({
    id: 'facility-' + (C.facilities.length + i + 1),
    name: f.name,
    residents: f.residents,
    trips: f.trips,
    plan: i
  })),
  {id: C.followed[0], name: 'Household ' + short(C.followed[0]), residents: 2, trips: 1}
]
const letter = i => String.fromCharCode(65 + i)
const CAUSES = {
  destination: 'Destination capacity',
  loading_bay: 'Loading bays',
  route: 'Road traffic',
  driver: 'Drivers',
  fleet: 'Vehicles'
}
/** a tested change to the fleet in the words of a schedule */
const repairName = q =>
  ({
    destination: 'Remove destination capacity limit',
    loading_bay: 'Remove loading bay limit',
    route: 'Exclude shared road traffic',
    driver: `Add ${plural(q.added, 'driver')}`,
    fleet: `Add ${plural(q.added, 'staffed van')}${q.like && !small() ? `, ${vanName(q.like)} type` : ''}`
  })[q.cause] || q.description
const answer = (a, proof) => {
  const [label, text, tone] = EXPLAIN.proof(a, proof)
  return `<b class="${tone}" title="${esc(text)}">${label}</b>`
}
function fleetFacts(v) {
  const r = v.report,
    q = r.joint_schedule,
    missing = q.unserved
  return {
    need: q.served.length + missing.length,
    missing,
    served: q.served.length,
    proven: r.joint_proof !== 'open',
    trips: q.trips.length,
    vans: new Set(q.trips.map(t => t.vehicle)).size,
    riders: q.persons_served,
    people: q.persons_total
  }
}

function transport() {
  const x = fleetResult(),
    v = x.state === 'done' ? x.value : null,
    k = v && fleetFacts(v),
    fac = facilities(),
    r = v?.report
  const where = v ? fac.map(f => v.geo.places.get(f.id === C.followed[0] ? 'home-1842' : f.id)?.at) : []
  const trips = new Map(r?.joint_schedule.trips.map(q => [q.vehicle, []]))
  r?.joint_schedule.trips.forEach(q => trips.get(q.vehicle).push(q))
  const vans = () =>
    Array.from({length: S.vans}, (_, i) => {
      const own = trips.get('van-' + String(i + 1).padStart(2, '0')) || [],
        stops = own.flatMap(q => q.stops.filter(s => s.kind === 'pickup'))
      const route = stops
        .map(s => letter(fac.findIndex(f => f.id === (s.site === 'home-1842' ? C.followed[0] : s.site))))
        .join(', ')
      return [
        'Van ' + (i + 1),
        ...(i === 2 ? [4, 3] : [6, 2]),
        route || '—',
        own.length,
        i >= S.drivers ? '<b class=x>No driver</b>' : own.length ? 'Departs ' + clock(own[0].depart_s) : 'Available'
      ]
    })

  const body = [
    () =>
      `${
        v
          ? mini(
              boxAround(where.filter(Boolean), 10 / 3),
              where.flatMap((w, i) =>
                w ? [[...w, letter(i) + ' · ' + plural(fac[i].trips, 'request'), 'facility(' + i + ')']] : []
              )
            )
          : ''
      }<section>${table(
        [
          'Pickup location',
          'Residents',
          'Requests',
          '<span title="Whether the fleet can serve this location if no other location needs it">Served separately</span>',
          'Unserved'
        ],
        fac.map((f, i) => {
          const alone = r?.subsets.find(
              s => s.facilities.length === 1 && s.facilities[0] === (f.id === C.followed[0] ? 'home-1842' : f.id)
            ),
            u = k?.missing.filter(m => trip(m) === f.id).length
          return [
            btn(letter(i) + ' · ' + esc(f.name), 'facility(' + i + ')', ''),
            fmt(f.residents),
            f.trips,
            alone ? answer(alone.answer, alone.proof) : '—',
            v ? `<b class="${u ? 'x' : 'ok'}">${u}</b>` : '—'
          ]
        })
      )}</section>${line('Pickup window', clock(300) + ' – ' + clock(3000))}`,
    () =>
      table(
        ['Vehicle', 'Seats', 'Wheelchair positions', 'Pickups', 'Trips', 'Status'],
        [
          ...vans(),
          ...Array.from({length: S.buses}, (_, i) => [
            'Bus ' + (12 + i),
            50,
            0,
            'Neighborhood stops',
            '—',
            S.vans + i < S.drivers ? 'Staffed' : '<b class=x>No driver</b>'
          ])
        ]
      ) + '<p class=note>Buses are dispatched during the simulation.</p>',
    () =>
      `<div class="flex space">${
        join(['Van', 'Bus'].map(
          (n, i) =>
            `<button class=soft draggable=true ondragstart="event.dataTransfer.setData('text/plain','${i}')" onclick="stage(${i},...PLACE.park.at)" title="Click to stage at ${esc(PLACE.park.name)}, or drag onto the map">${icon('plus', 13)}Add ${n.toLowerCase()}</button>`
        ))
      }<small>Drag onto the map to place. Select a staged vehicle to remove it.</small></div><div class=space>${
        mini(
          wholeBox(),
          [
            [...PLACE.depot.at, 'Vehicle depot', "siteInfo('depot')"],
            [...PLACE.park.at, esc(PLACE.park.name) + (S.staged ? ' · Van 3' : ''), 'set({staged:!S.staged})'],
            ...S.saved.map((q, i) => [q.x, q.y, q.bus ? 'Bus' : 'Van', 'unstage(' + i + ')'])
          ],
          'ondragover="event.preventDefault()" ondrop="dropFleet(event)"'
        )
      }</div>`,
    () => conflictHtml(r)
  ][tab]
  const p = r && EXPLAIN.proof(r.joint_answer, r.joint_proof),
    fix = r?.repairs[r.smallest_repair],
    c = pv?.counts,
    more = x.more
  const again = more ? `<section>${busy(more, 'Extending the search. The schedule shown is valid.')}</section>` : ''
  const count = (label, key, max) =>
    `<div class=line><span>${label}</span><span class=stepper>${
      btn(icon('minus', 12), `set({${key}:Math.max(0,S.${key}-1)})`, 'soft', `aria-label="Remove one: ${label}"`)
    }<output>${S[key]}</output>${
      btn(icon('plus', 12), `set({${key}:Math.min(${max},S.${key}+1)})`, 'soft', `aria-label="Add one: ${label}"`)
    }</span></div>`
  return (
    pageTitle('Transportation', btn('Import facility plan', 'importPlan()') + btn('Edit fleet', 'fleet()')) +
    `<div class=grid><div class=sheet><div class=tabs role=group aria-label=View>${
      join(['Facilities', 'Vehicle schedule', 'Staging', 'Capacity conflicts'].map(
        (s, i) => btn(s, 'tab=' + i + ';render()', tab === i ? 'on' : '', `aria-pressed=${tab === i}`)
      ))
    }</div><div class=space>${
      v ? again : busy(x, 'Scheduling the shared fleet')
    }${body()}</div>${
      join(S.imports.map(
        (a, i) =>
          line(esc(a.name) + (a.provider ? ', ' + esc(a.provider) : ''), btn('Details', 'facility(' + (i + C.facilities.length) + ')'))
      ))
    }</div>
<div><div class=sheet><h2>Schedule</h2>${
      line('Requests served', k ? `${fmt(k.served)} of ${fmt(k.need)}` : '—')
    }${
      line('Unserved requests', k ? `<span class="${k.missing.length ? 'x' : 'ok'}">${fmt(k.missing.length)}</span>` : '—')
    }${
      line('Riders served', k ? `${fmt(k.riders)} of ${fmt(k.people)}` : '—')
    }${
      line('Trips', k ? fmt(k.trips) : '—')
    }${
      line('Vans in use', k ? `${fmt(k.vans)} of ${fmt(S.vans)}` : '—')
    }${
      p ? line('Status', `<span class="${p[2]}">${p[0]}</span>`) + `<p class=note>${esc(p[1])}</p>` : ''
    }</div><div class=sheet><h2>Fleet</h2>${
      count('Accessible vans', 'vans', 100)
    }${count('Drivers', 'drivers', 200)}<label class=line>Stage Van 3 at ${esc(PLACE.park.name)}<input type=checkbox ${S.staged ? 'checked' : ''} ${S.vans < 3 ? 'disabled' : ''} onchange="set({staged:this.checked})"></label>${
      v && k.missing.length
        ? line(
          'Minimum tested addition',
          fix
            ? esc(repairName(fix)) + (fix.least ? '' : '<br><small>Fewer not ruled out</small>')
            : 'None of the tested additions is sufficient'
        )
        : ''
    }${
      c
        ? `<section><h3>Dispatched during simulation</h3>${
          line('Bus requests', `${fmt(c.busRequests)}, ${plural(c.busPeople, 'person', 'people')}`)
        }${
          line('Riding with a neighbor', plural(c.guests, 'person', 'people'))
        }</section>`
        : ''
    }<div class=space>${
      btn('Run simulation', 'rerun()', 'primary')
    }</div></div></div></div>`
  )
}

const placeName = id =>
  esc(facilities().find(f => f.id === id || (id === 'home-1842' && f.id === C.followed[0]))?.name || id)
function repairTable(rows, total) {
  return rows.length
    ? table(
        ['Constraint', 'Change tested', 'Riders served', 'Result'],
        rows.map(q => [
          CAUSES[q.cause] || esc(q.cause),
          esc(repairName(q)),
          `${fmt(q.persons_served)} of ${fmt(total)}`,
          `<b class="${q.resolves ? 'ok' : ''}">${EXPLAIN.repair(q)}</b>`
        ])
      )
    : ''
}
function conflictHtml(r) {
  if (!r) return ''
  const c = r.conflict,
    q = r.joint_schedule
  const replays = r.replays
    .map(p =>
      line(
        p.repair == null ? 'Baseline fleet' : esc(repairName(r.repairs[p.repair])),
        `${fmt(p.requests_in_time)} of ${fmt(p.requests)} requests on time`
      )
    )
    .join('')
  const apart = replays
    ? `<section><h3 title="The dispatcher assigns vehicles as requests arrive, on roads without other traffic. Traffic in the full simulation can reduce these numbers.">Simulated dispatch, no traffic</h3>${replays}</section>`
    : ''
  const state = `<section><h3>Search</h3>${
    line('States evaluated', fmt(r.nodes) + (r.exhausted ? ', limit reached' : ''))
  }${
    line('Travel times', r.same_travel ? 'Uncongested roads' : 'Separate plans exclude traffic from other plans')
  }</section>`
  if (r.joint_answer.kind === 'feasible') return line('Capacity conflict', '<span class=ok>None</span>') + apart + state
  const alone = r.infeasible_alone.length
    ? line('Cannot be served in time separately', r.infeasible_alone.map(placeName).join(', '))
    : r.unknown_alone.length
      ? line('Separate service not resolved', r.unknown_alone.map(placeName).join(', '))
      : ''
  if (!c)
    return (
      alone +
      (r.joint_answer.kind === 'unknown' ? line('Search status', 'Stopped before a conclusion') : '') +
      repairTable(r.repairs, q.persons_total) +
      apart +
      state
    )
  const n = c.counting
  return (
    `<h3>${
      c.facilities.map(placeName).join(' + ')
    }</h3>${line('Served separately', 'Yes')}${
      line('Served together', '<span class=x>No</span>')
    }${
      line('Riders requesting transportation', fmt(c.requested))
    }${
      line(c.at_most === c.available ? 'Maximum served (proven)' : `Best found; proven upper limit ${fmt(c.at_most)}`, fmt(c.available))
    }${
      line('Pickup window', clock(c.interval_s[0]) + ' – ' + clock(c.interval_s[1]))
    }${
      line('Binding constraint', CAUSES[c.primary_cause] || 'Not isolated')
    }${
      c.undecided_causes.length ? line('Constraints not resolved', c.undecided_causes.map(x => CAUSES[x]).join(', ')) : ''
    }${
      n
        ? line(
          'Capacity limit',
          `${n.staffed_vehicles} vans × ${plural(n.trips_per_vehicle, 'trip')} × ${n.places_per_trip} positions = ${n.upper_bound}`
        )
        : ''
    }${
      line('Smaller conflict', c.globally_smallest ? 'None' : c.minimality_unknown.length ? 'Not resolved' : 'Possible')
    }<section><h3>Changes for these facilities</h3>${
      repairTable(c.repairs, c.requested)
    }</section>${
      c.facilities.length < facilities().length
        ? `<section><h3>Changes for all pickup locations</h3>${repairTable(r.repairs, q.persons_total)}</section>`
        : ''
    }` +
    apart +
    state
  )
}

function stage(i, x, y) {
  set({
    [i ? 'buses' : 'vans']: S[i ? 'buses' : 'vans'] + 1,
    drivers: S.drivers + 1,
    saved: [...S.saved, {bus: !!i, x, y}]
  })
  toast(`${i ? 'Bus' : 'Van'} and driver added.`)
}
function unstage(i) {
  const b = S.saved[i].bus,
    k = b ? 'buses' : 'vans'
  set({[k]: Math.max(0, S[k] - 1), drivers: Math.max(0, S.drivers - 1), saved: S.saved.filter((_, j) => j !== i)})
}
function dropFleet(e) {
  e.preventDefault()
  const r = e.currentTarget.getBoundingClientRect()
  stage(
    +e.dataTransfer.getData('text/plain') === 1 ? 1 : 0,
    (PLACE.size[0] * (e.clientX - r.left)) / r.width,
    (PLACE.size[1] * (e.clientY - r.top)) / r.height
  )
}
const FIELDS = [
    ['name', 'Facility'],
    ['residents', 'Residents'],
    ['trips', 'Trips'],
    ['provider', 'Provider'],
    ['arrival', 'Arrival'],
    ['pickup', 'Pickup'],
    ['destination', 'Destination'],
    ['boarding', 'Boarding'],
    ['staff', 'Staff']
  ],
  UNITS = {boarding: ', min'},
  NUMBERS = [1, 2, 7, 8]
const asFacility = a => Object.fromEntries(FIELDS.map(([k], i) => [k, a[i]]))
function facility(i) {
  const f = facilities()[i]
  const p = f.plan == null ? null : S.imports[f.plan]
  pop(
    'Facility plan',
    p
      ? join(FIELDS.map(([k, n]) => line(n + (UNITS[k] || ''), esc(p[k])))) +
          btn('Remove plan', `modal.close();set({imports:S.imports.filter((_,j)=>j!==${f.plan})})`)
      : line('Facility', esc(f.name)) +
          line('Residents', f.residents) +
          line('Transportation requests', f.trips) +
          line(
            'Riders per request',
            f.id === C.followed[0] ? '2, one using a wheelchair' : '2 using wheelchairs, 1 attendant'
          ) +
          line('Provider', 'Shared accessible fleet') +
          line('Ready from', clock(f.id === C.followed[0] ? 900 : 600)) +
          line('Destination', esc(PLACE.shelter.name)) +
          line('Boarding', '9 min') +
          line('Data', 'Synthetic') +
          (f.id === C.followed[0]
            ? ''
            : line('Location', f.mapped ? 'Mapped care facility' : 'Placed by the application'))
  )
}
/** one attendant on each accessible trip and one driver for every five other residents */
const staffNeeded = (residents, trips) => trips + Math.ceil(Math.max(0, residents - 2 * trips) / 5)
const TEMPLATE = FIELDS.map(f => f[1]).join(',') + '\nCenter,20,3,Shared,14:10,Park,Shelter,9,6\n'
function importPlan() {
  pop(
    'Import facility plan',
    `<label class=line>CSV file<input type=file accept=".csv,text/csv" aria-label="CSV file" onchange="loadCSV(this.files[0])"></label><p id=error class=bad role=alert></p>${
      line('Maximum accessible trips, all facilities', C.maxTrips)
    }${
      line('Riders per trip', '2 using wheelchairs, 1 attendant')
    }${
      line('Residents per staff vehicle', 5)
    }${
      line('Location', 'Placed by the application')
    }<div class="flex space">${btn('Enter manually', 'manual()')}${
      btn('Download template', "save('facility.csv',TEMPLATE)")
    }</div>`
  )
}
function manual() {
  form(
    'New facility',
    FIELDS.map(([, n], i) => [n, ['Center', 20, 3, 'Shared', '14:10', 'Park', 'Shelter', 9, 6][i]]),
    a => {
      tab = 0
      set({imports: [...S.imports, asFacility(a)]})
    }
  )
}
async function loadCSV(file) {
  if (!file) return
  const [h, ...a] = (await file.text())
      .replace(/^\uFEFF/, '')
      .trim()
      .split(/\r?\n/),
    rows = a.filter(s => s.trim()).map(s => s.split(',').map(x => x.trim()))
  if (h.trim() !== FIELDS.map(f => f[1]).join(',') || !rows.length)
    return ($('error').textContent = 'The first line must match the template header exactly.')
  const bad = rows.findIndex(v => v.length !== 9 || v.some(x => !x) || NUMBERS.some(i => !/^\d{1,5}$/.test(v[i])))
  if (bad >= 0)
    return ($('error').textContent =
      `Line ${bad + 2}: nine completed fields are required, with whole numbers for residents, trips, boarding and staff.`)
  const few = rows.findIndex(v => 2 * v[2] > +v[1] || +v[8] < staffNeeded(+v[1], +v[2]))
  if (few >= 0) {
    const v = rows[few]
    return ($('error').textContent =
      2 * v[2] > +v[1]
        ? `Line ${few + 2}: ${v[2]} trips carry ${2 * v[2]} residents, but there are ${v[1]}.`
        : `Line ${few + 2}: ${v[0]} requires at least ${staffNeeded(+v[1], +v[2])} staff and lists ${v[8]}.`)
  }

  tab = 0
  modal.close()
  set({imports: [...S.imports, ...rows.map(v => asFacility(v.map((x, i) => (NUMBERS.includes(i) ? +x : x))))]})
}

let delay = 0
const SEEDS = 4
const curveKey = () => settingsKey('costs', 'chosen', 'orderDelay')
/** one bound per order delay and four at a time */
const curveResult = () =>
  result('curve', curveKey(), async (task, s) => {
    const todo = Array.from({length: C.curveMaxMin / C.curveStepMin + 1}, (_, i) => i * C.curveStepMin),
      out = []
    task.unit = 'bounds'
    task.total = todo.length
    const work = async () => {
      while (todo.length) {
        if (task.stop) throw cancelled()
        out.push(await studio('curve_point', {settings: s, delayMin: todo.shift()}))
        task.done = out.length
        task.tell()
      }
    }
    await Promise.all([work(), work(), work(), work()])
    return out.sort((a, b) => a.delayMin - b.delayMin)
  })
const failKey = () => settingsKey('costs', 'chosen')
const failResult = () =>
  result('failures', failKey(), (task, s) =>
    withScenario('load', s, info =>
      job({kind: 'stress', scenario: info.handle, max_order: 3, seeds: {start: s.seed, end: s.seed}}, task)
    )
  )
const zonesResult = () =>
  result('zones', settingsKey('costs', 'chosen'), (task, s) =>
    withScenario('load', s, async info => {
      const {run} = await lco('start_run', {scenario: info.handle, frame_interval_s: 600, trace: 'none'})
      try {
        await finished(run)
        return await studio('zones', {run})
      } finally {
        lco('release_run', {run}).catch(() => {})
      }
    })
  )

const curveFacts = v => {
  const full = v.filter(p => p.claim === 'open')
  return {full: full.at(-1), last: v.at(-1)}
}
function stress() {
  const x = curveResult(),
    v = x.state === 'done' ? x.value : null,
    f = failResult(),
    z = zonesResult()
  return (
    pageTitle('Evacuation clearance', btn('Uncertainty', 'ranges()') + btn('Clearance by zone', 'neighborhoods()')) +
    `<div class=grid><div class=sheet>${
      v ? chart(v) : '<div class=plothead><h2>Clearance by order delay</h2></div>' + busy(x, 'Calculating clearance bounds')
    }</div>
<div><div class=sheet><h2>Critical failure combinations</h2>${
      f.state === 'done' ? failuresHtml(f.value) : busy(f, 'Testing up to three simultaneous failures')
    }</div>${variantsHtml()}</div></div>`
  )
}
function chart(v) {
  const p = v.find(q => q.delayMin === delay) || v[0],
    lost = p.demand - p.most,
    max = C.curveMaxMin,
    W = 510
  const X = d => 38 + (d / max) * W,
    Y = q => 18 + (1 - (q.demand ? q.most / q.demand : 0)) * 160,
    pct = p.demand ? (p.most / p.demand) * 100 : 0,
    x = X(p.delayMin),
    y = Y(p),
    dots = v.map(q => X(q.delayMin) + ',' + Y(q)).join(' ')
  const {full} = curveFacts(v)
  return `<div class=plothead><h2>Clearance by order delay</h2><strong class="${
    p.claim === 'shortfall' ? 'x' : p.claim === 'open' ? 'ok' : ''
  }">${
    p.claim === 'shortfall' ? `At least ${plural(lost, 'vehicle')} ${lost === 1 ? 'misses' : 'miss'} the deadline` : EXPLAIN.limits(p).title
  }</strong></div>
<svg class="chart space" viewBox="0 -8 580 215" role=img aria-label="Upper bound on the share of household vehicles clearing by the deadline, by order delay">${
    join([100, 75, 50, 25, 0].map(
      (n, i) =>
        `<text x="0" y="${22 + i * 40}" fill="#686a65" font-size="8">${n}%</text><path d="M38 ${18 + i * 40}H548" stroke="#e6e5de"/>`
    ))
  }<polygon points="38,178 ${dots} 548,178" fill="#db3926" fill-opacity=".07"/><polyline points="${dots}" stroke="#db3926" stroke-width="2" fill="none"/>${
    join(v.map(q => `<circle cx="${X(q.delayMin)}" cy="${Y(q)}" r="2" fill="#db3926"/>`))
  }<path d="M${x} 18V178" stroke="#20211f" stroke-dasharray="3 3"/><circle cx="${x}" cy="${y}" r="4.5" stroke="white" stroke-width="1.5" fill="#db3926"/><g transform="translate(${x + (x > 470 ? -60 : 9)} ${Math.max(-6, y - 9)})"><rect width="40" height="16" fill="#20211f" rx="4"/><text x="20" y="11.3" fill="white" text-anchor="middle" font-size="9" font-weight="600">${pct.toFixed(1)}%</text></g>${
    join([0, 20, 40, 60, 80].filter(n => n <= max).map(
      n => `<text x="${X(n)}" y="196" fill="#686a65" font-size="8" text-anchor="middle">${n} min</text>`
    ))
  }</svg>
<div class="row space"><span>Order delay</span><strong>${p.delayMin} min</strong></div><input aria-label="Order delay" type=range min=0 max=${max} step=${C.curveStepMin} value=${p.delayMin} oninput="delay=+this.value;moveDelay()">
<div class=space>${metrics([
    [fmt(p.demand), 'Household vehicles'],
    [p.claim === 'unverified' ? 'Not verified' : fmt(p.most), 'Upper bound, cleared by deadline'],
    [full ? full.delayMin + ' min' : 'None', 'Longest delay with full clearance not ruled out']
  ])}</div><p class=note>Upper bound. Simulated clearance can only be lower.${
    v.every(q => q.verified) ? '' : ' <span class=x>Some points did not pass the independent check. Treat this curve as unverified.</span>'
  }</p><div class=space>${
    btn('View binding constraint', 'cut()')
  }</div>`
}

/** swap everything but the slider so dragging it is not interrupted */
function moveDelay() {
  const el = app.querySelector('.sheet'),
    tmp = document.createElement('div')
  tmp.innerHTML = chart(slots.get('curve').value)
  ;[...tmp.children].forEach((c, i) => {
    if (el.children[i].type !== 'range') el.children[i].replaceWith(c.cloneNode(true))
  })
}
function cut() {
  const v = slots.get('curve').value,
    p = v.find(q => q.delayMin === delay) || v[0],
    e = EXPLAIN.limits(p),
    on = p.exits.map(i => C.exits[i])
  // only exits that are in the cut are marked
  // without any there is no map to show
  pop(
    'Binding constraint',
    `${
      on.length
        ? mini(
            wholeBox(),
            on.slice(0, 20).map(x => [...x.at, esc(x.name), 'modal.close()'])
          )
        : ''
    }<h3 class="${e.tone} space">${e.title}</h3>${line('Order delay', p.delayMin + ' min')}${line('Deadline', C.deadlineS / 60 + ' min after start')}${p.claim === 'unverified'
      ? ''
      : line(
        'Upper bound, cleared by deadline',
        fmt(p.most) + ' of ' + fmt(p.demand)
      )}${join(e.lines.map(([a, b]) => line(a, b)))}<p>${esc(e.note)}</p>${p.cut.length
      ? `${line('Limiting roads', esc(p.cut.slice(0, 12).join(', ')) + (p.cut.length > 12 ? ` and ${p.cut.length - 12} more` : ''))}`
      : ''}${line(
      'Independent check',
      p.verified ? 'Passed' : '<span class=x>Failed or incomplete</span>'
    )}`
  )
}
function neighborhoods() {
  const x = zonesResult()
  pop(
    'Clearance by zone',
    x.state === 'done'
      ? table(
          ['Zone', 'People', 'Reached safety by deadline', 'No open route', 'No transportation'],
          x.value.map(q => [
            esc(q.name.replace('Centre', 'Center')),
            fmt(q.people),
            share(q.onTime, q.people),
            fmt(q.noRoute),
            fmt(q.noRide)
          ])
        ) + `<p class=note>Single simulation, seed ${S.seed}.</p>`
      : '<p>Calculating. Reopen this panel when the simulation is complete.</p>'
  )
}
function failuresHtml(r) {
  const scope = `<p class=note title="${esc(r.claim)}">Exit capacity only. Queues inside the area are not included.</p>`
  if (!r.minimal_failures.length) return line('Up to three failures', 'Exit capacity remains sufficient') + scope
  const missing = f => {
    const c = r.cases.find(c => c.fails && c.failures.length === f.length && f.every(x => c.failures.includes(x)))
    return c ? c.demand - c.served : null
  }
  return (
    join(
      r.minimal_failures
        .slice(0, 5)
        .map(
          f =>
            `<div class=line><span><b>${esc(f.join(' + '))}</b><br><small>${plural(missing(f), 'vehicle')} over exit capacity</small></span>${
              btn('Simulate', `failure(${esc(JSON.stringify(f))})`)
            }</div>`
        )
    ) + scope
  )
}

/** run the town with these losses from the start */
function failure(f) {
  const s = structuredClone(S),
    events = []
  for (const x of f) {
    const exit = C.exits.findIndex(q => x === q.name + ' exit closed')
    if (exit >= 0) events.push({at: 0, trouble: {kind: 'exit_closed', exit}})
    else if (x.startsWith('10%')) s.people = Math.min(C.maxPeople, Math.round(s.people * 1.1))
    else if (x.startsWith('Order')) s.orderDelay = Math.min(90, s.orderDelay + 10)
  }

  stop()
  t = 0
  page = 1
  simulate(s, events)
  sim.restored = true
  play()
}

const variantsKey = () => settingsKey('costs')
function runVariants() {
  result('variants', variantsKey(), async (task, s) => {
    const all = await studio('variants', s),
      n = SEEDS * 2,
      rows = []
    try {
      for (const [i, q] of all.entries()) {
        const r = await job(
          {
            kind: 'compare',
            scenario: q.scenario,
            plans: ['base', 'selected'],
            seeds: {start: s.seed, end: s.seed + SEEDS}
          },
          task,
          i * n,
          all.length * n
        )
        rows.push({
          name: q.name,
          shares: r.plans.map(p => (p.stats.accepted_by_deadline.mean / p.stats.persons_total) * 100),
          halves: r.plans.map(p => average(p, half))
        })
      }
    } finally {
      all.forEach(q => lco('release_scenario', {scenario: q.scenario}).catch(() => {}))
    }
    return rows
  })
  render()
}
function variantsHtml() {
  const x = slots.get('variants'),
    mine = x?.key === variantsKey() ? x : null
  return `<div class=sheet><h2>Disruption scenarios</h2>${
    mine?.state === 'done'
      ? table(
          ['Disruption', 'Baseline', 'Improved plan'],
          mine.value.map(r => [
            esc(r.name),
            ...r.shares.map(
              (n, i) =>
                `${n.toFixed(1)}%<br><small>${r.halves[i] == null ? '—' : (r.halves[i] / 60).toFixed(1) + ' min'}</small>`
            )
          ])
        ) + `<p class=note>Reached safety by deadline and median time to safety. Mean of ${SEEDS} runs.</p>`
      : mine
        ? busy(mine, 'Simulating five disruptions')
        : `${line('Disruptions', 5)}${line('Runs per plan', SEEDS)}<div class=space>${btn('Compare plans', 'runVariants()')}</div>`
  }</div>`
}

let objective = 0,
  budget = 500000,
  searched = ''
const seedsFrom = s => ({start: s.seed, end: s.seed + SEEDS})
const compare = plans => (task, s) =>
  withScenario('load', s, info => job({kind: 'compare', scenario: info.handle, plans, seeds: seedsFrom(s)}, task))
const projectsKey = () => settingsKey('costs', 'chosen')
const projectsResult = () =>
  result('projects', projectsKey(), compare(['base', ...C.projects.map((p, i) => 'project-' + (i + 1))]))
const pickedKey = () => settingsKey('costs')
const pickedResult = () => result('picked', pickedKey(), compare(['base', 'selected']))
const MANY = 40 // seeds for the same comparison and only when asked for
const manyResult = () =>
  result('many', pickedKey(), (task, s) =>
    withScenario('load', s, info =>
      job(
        {
          kind: 'compare',
          scenario: info.handle,
          plans: ['base', 'selected'],
          seeds: {start: s.seed, end: s.seed + MANY}
        },
        task
      )
    )
  )

const average = (p, f) => {
  const v = p.runs.map(f)
  return v.some(x => x == null) ? null : v.reduce((a, b) => a + b, 0) / v.length
}
const half = r => r.p50_accept_s
const spent = (mask = S.chosen) => S.costs.reduce((n, c, i) => n + (mask & (1 << i) ? c : 0), 0)
function gains(v) {
  const base = v.plans.find(p => p.plan === 'base')
  return C.projects.map((q, i) => {
    const name = 'project-' + (i + 1),
      p = v.plans.find(p => p.plan === name),
      d = v.deltas.find(d => d.plan === name)
    const a = average(base, half),
      b = average(p, half)
    return {
      out: d.accepted_by_deadline.mean,
      d,
      idle: pv?.idleProjects?.[i],
      half: a == null || b == null ? null : (b - a) / 60
    }
  })
}
/** mean change and under it what single runs did */
const deltaCell = d => {
  const a = d.accepted_by_deadline
  return `<span class="${
    d.wins && !d.losses ? 'ok' : d.losses && !d.wins ? 'x' : ''
  }">${change(a.mean)}</span><br><small>${change(a.min)} to ${change(a.max)}, ${betterIn(d)}</small>`
}
const betterIn = d =>
  `better in ${d.wins} of ${plural(d.wins + d.ties + d.losses, 'run')}` + (d.losses ? `, worse in ${d.losses}` : '')
const GROUP_NAMES = {
  none: 'people without assistance needs',
  ride: 'people requiring transportation',
  wheelchair: 'wheelchair users'
}

/** baseline against the selection on many seeds with everything a decision should not miss */
function manyHtml() {
  const x = slots.get('many'),
    mine = x?.key === pickedKey() ? x : null
  if (!S.chosen) return ''
  if (!mine) return `<section>${btn(`Run ${MANY} paired simulations`, 'manyResult();render()', 'soft')}</section>`
  if (mine.state !== 'done') return `<section>${busy(mine, `Simulating ${MANY} runs of each plan`)}</section>`
  const v = mine.value,
    d = v.deltas[0],
    a = d.accepted_by_deadline,
    w = d.assistance_unresolved
  return `<section><h3>${MANY} paired simulations</h3>${
    line('Mean change, reached safety by deadline', change(a.mean))
  }${
    line('95% interval of the mean', `${change(a.mean95.low)} to ${change(a.mean95.high)}`)
  }${
    line('Range of single runs', `${change(a.min)} to ${change(a.max)}`)
  }${
    line('Better, same, worse', `${d.wins}, ${d.ties}, ${d.losses}`)
  }${
    line('Mean change, awaiting transportation', change(w.mean))
  }${
    d.groups_worse_off.length
      ? line('Fewer evacuated on average', `<span class=x>${d.groups_worse_off.map(g => GROUP_NAMES[g] || g).join(', ')}</span>`)
      : ''
  }${
    line('Seeds', `${v.seeds.start}–${v.seeds.end - 1}`)
  }<div class=space>${
    btn('Export runs as CSV', 'saveRuns()', 'soft')
  }</div></section>`
}
/** one row per run so every number above can be recomputed */
function runsCsv(v) {
  const rows = v.plans.flatMap(p =>
    p.runs.map(r => [
      r.seed,
      p.plan,
      r.persons.total,
      r.persons.accepted_by_deadline,
      r.persons.accepted,
      p.stats.persons_total - r.persons.accepted,
      r.requests_done,
      r.requests_total,
      r.civilian_cars,
      r.civilian_cars_crossed,
      r.p50_accept_s ?? '',
      r.p95_accept_s ?? '',
      r.civilian_clearance_s ?? '',
      r.gridlock_s ?? '',
      r.scenario_sha256
    ])
  )
  return (
    [
      [
        'seed',
        'plan',
        'people',
        'out_by_deadline',
        'out_by_end',
        'not_out',
        'requests_done',
        'requests',
        'cars',
        'cars_out',
        'half_out_s',
        'p95_out_s',
        'last_car_out_s',
        'gridlock_s',
        'scenario_sha256'
      ],
      ...rows
    ]
      .map(r => r.join(','))
      .join('\n') + '\n'
  )
}
const manyWords = v => {
  const d = v.deltas[0],
    a = d.accepted_by_deadline
  return `Over ${a.runs} paired simulations (seeds ${v.seeds.start}–${v.seeds.end - 1}), the selection changes the number of people who reach safety by the deadline by ${change(a.mean)} on average (95% interval of the mean ${change(a.mean95.low)} to ${change(a.mean95.high)}; single runs ${change(a.min)} to ${change(a.max)}); ${betterIn(d)}.`
}
function saveRuns() {
  save('paired-runs.csv', runsCsv(known('many', pickedKey())))
}

function pick(i) {
  const n = S.chosen ^ (1 << i)
  if (spent(n) > budget) {
    toast('Exceeds the budget. Remove an intervention or increase the budget.')
    return render()
  }
  set({chosen: n})
}
function editCost(i) {
  form('Estimated cost', [['US dollars', S.costs[i], 1, 9999999]], a => {
    const costs = S.costs.with(i, a[0])
    S.costs = costs
    if (spent() > budget) S.chosen &= ~(1 << i)
    set({})
  })
}
function changeBudget() {
  form('Budget', [['US dollars', budget, 1, 9999999]], a => {
    budget = a[0]
    if (spent() > budget) toast('The selection exceeds this budget. Optimize or remove an intervention.')
    render()
  })
}

/** other seeds than the ones every comparison on this page uses
 *  that keeps the check independent */
const SEARCHED = 2,
  searchSeeds = s => ({start: s.seed + 1000, end: s.seed + 1000 + SEARCHED})
const searchKey = () => settingsKey('chosen') + budget
function optimize() {
  searched = searchKey()
  result(
    'search',
    searched,
    (task, s) =>
      withScenario('load', s, info =>
        job(
          {
            kind: 'optimize',
            scenario: info.handle,
            config: {budget, search_seeds: searchSeeds(s), evaluation_seeds: seedsFrom(s), max_candidates: 64}
          },
          task
        )
      ),
    v => choosePlan(v)
  )
  if (known('search', searched)) choosePlan(known('search', searched))
  render()
}
/** the best plan the search found for the chosen goal
 *  ties go to the cheaper one */
function choosePlan(v) {
  const score = [o => -o.accepted_by_deadline, o => o.p95_accept_s, o => o.assistance_unresolved][objective]
  const best = [v.best, ...v.pareto].sort(
    (a, b) => score(a.objective) - score(b.objective) || a.objective.cost - b.objective.cost
  )[0]
  set({chosen: best.interventions.reduce((m, id) => m | (1 << (id.split('-')[1] - 1)), 0)})
}

function planner() {
  const x = projectsResult(),
    v = x.state === 'done' ? x.value : null,
    g = v && gains(v),
    y = pickedResult(),
    w = y.state === 'done' ? y.value : null
  const search = slots.get('search'),
    mine = search?.key === searchKey() ? search : null,
    over = spent() > budget
  const per = g?.map((q, i) => (q.d.accepted_by_deadline.mean95?.low > 0 ? S.costs[i] / q.out : null)),
    cheap = per && per.reduce((b, n, i) => (n != null && (b < 0 || n < per[b]) ? i : b), -1),
    big = g && g.reduce((b, q, i) => (q.out > (g[b]?.out ?? 0) ? i : b), -1)
  const row = (name, f, show, better) => {
    const [a, b] = w.plans.map(f),
      d = a == null || b == null ? 0 : Math.sign(Math.round((b - a) * 100)) * better
    return [name, show(a), `<b class="${d > 0 ? 'ok' : d < 0 ? 'x' : ''}">${show(b)}</b>`]
  }
  const names = selectedNames()
  return (
    pageTitle('Improve plan', btn('Strategy and resources', 'allocate()') + btn('View report', 'go(6)')) +
    `<div class=grid><div class=sheet><div class=top><div class=flex><h2>Interventions</h2></div><div class=flex><small>Objective</small>${
      sel(
        ['Most people reaching safety', 'Fastest 95% clearance', 'Fewest awaiting transportation'],
        objective,
        "objective=this.selectedIndex;if(known('search',searchKey()))optimize()",
        'aria-label=Objective'
      )
    }${
      btn('Optimize', 'optimize()', 'red')
    }</div></div>
${metrics([
  [
    btn(money(budget) + icon('edit', 13), 'changeBudget()', '', 'aria-label="Edit budget" title="Edit budget"'),
    'Available budget'
  ],
  [money(spent()), 'Estimated expenditure'],
  [
    over ? `<span class=x>−${money(spent() - budget)}</span>` : money(budget - spent()),
    over ? 'Over budget' : 'Remaining'
  ]
])}${bar((spent() / budget) * 100)}
${
      mine && mine.state !== 'done' ? busy(mine, 'Evaluating affordable combinations') : ''
    }${
      mine?.state === 'done'
        ? `<p class=note><b>Provisional ranking.</b> ${fmt(mine.value.evaluated)} ${
          mine.value.exhaustive ? 'combinations, all that fit the budget' : 'combinations'
        }, ${SEARCHED} runs each (seeds ${S.seed + 1000}–${S.seed + 999 + SEARCHED}). Close combinations are not distinguished.</p>`
        : ''
    }
<section>${v ? '' : busy(x, 'Simulating each intervention')}${table(
      [
        'Intervention',
        'Estimated cost',
        '<span title="Mean change over paired runs, with the lowest and highest single run">Additional people reaching safety</span>',
        '<span title="Change in the time until half of all people have reached safety">Median time</span>',
        '<span title="Shown only where the 95% interval of the mean lies above zero">Cost per person</span>'
      ],
      C.projects.map((p, i) => [
        `<label class=pick><input type=checkbox ${
          S.chosen & (1 << i) ? 'checked' : ''
        } onchange="pick(${i})"><span><b>${esc(p.name)}</b><small>${esc(p.detail)}</small></span></label>`,
        btn(money(S.costs[i]), 'editCost(' + i + ')', '', `title="Edit estimated cost"`),
        g ? (g[i].idle ? `No effect<br><small>${esc(g[i].idle)}</small>` : deltaCell(g[i].d)) : '—',
        g ? (g[i].half == null ? '—' : signed(g[i].half) + ' min') : '—',
        per?.[i] == null ? (g ? '<small>Inconclusive</small>' : '—') : money(per[i])
      ])
    )}</section><p class=note><b>Preliminary.</b> ${SEEDS} paired runs, by the deadline. Effects of combined interventions do not add up.</p></div>
<div><div class=sheet><h2>Plan comparison</h2>${
      w
        ? table(
            ['Outcome', 'Baseline', 'Improved plan'],
            [
              row('Reached safety by deadline', p => p.stats.accepted_by_deadline.mean, fmt, 1),
              row('Median time to safety', p => average(p, half), mins, -1),
              row('Awaiting transportation at end', p => p.stats.assistance_unresolved.mean, fmt, -1),
              row('Transportation requests served', p => average(p, r => r.requests_done), fmt, 1),
              row(
                'Runs with gridlock',
                p => p.stats.gridlock.events,
                n => n + ' of ' + SEEDS,
                -1
              )
            ]
          ) +
          `${line('Interventions', names.length || 'None selected')}<p class=note>Preliminary. Mean of ${SEEDS} paired runs.</p>`
        : busy(y, 'Simulating the selected plan')
    }${w ? manyHtml() : ''}</div>${
      cheap >= 0 && g
        ? `<div class=sheet><h2>Cost effectiveness</h2>${
          line('Lowest cost per person', `${esc(C.projects[cheap].name)}<br><small>${money(per[cheap])} per person</small>`)
        }${
          big >= 0
            ? line(
              'Largest effect',
              `${esc(C.projects[big].name)}<br><small>${plural(g[big].out, 'additional person', 'additional people')}</small>`
            )
            : ''
        }</div>`
        : ''
    }<div class=space>${
      btn('Compare household outcomes', "ht=0;follow(C.followed[0]);if(slots.get('pair').state==='done'&&!watching)replayHouse()", 'soft')
    }</div></div></div>`
  )
}
function allocate() {
  const number = (label, k, max) =>
    `<label class=line>${label}<input type=number min=0 max=${max} value=${S[k]} name=${k}></label>`
  pop(
    'Strategy and resources',
    `<form id=plan>${line(
      'Strategy',
      sel(
        C.strategies.map(s => s.name),
        S.strategy,
        "$('about').textContent=C.strategies[this.selectedIndex].detail",
        'name=strategy aria-label=Strategy'
      )
    )}<p id=about class=note>${esc(C.strategies[S.strategy].detail)}</p>${number('Buses', 'buses', 100)}${number('Accessible vans', 'vans', 100)}${number('Drivers', 'drivers', 200)}${number('Traffic control staff', 'trafficStaff', 99)}${number('Backup signals', 'signals', 4)}${line(
      'Per three traffic control staff',
      '+15% capacity at one exit'
    )}${line('Per backup signal', '+10% capacity at one exit')}${line(
      'Priority',
      esc(
        C.exits
          .slice(0, 2)
          .map(x => x.name)
          .join(', ')
      )
    )}<button class=primary>Apply</button></form>`
  )
  $('plan').onsubmit = e => {
    e.preventDefault()
    const f = e.target.elements
    modal.close()
    set({
      strategy: f.strategy.selectedIndex,
      ...Object.fromEntries(
        ['buses', 'vans', 'drivers', 'trafficStaff', 'signals'].map(k => [k, Math.max(0, Math.floor(+f[k].value || 0))])
      )
    })
  }
}

/** everyone who is not out at the end by reason with the largest group first
 *  the groups add up */
const notOut = s => {
  const n = s.persons.total - s.persons.accepted,
    by = Object.entries(s.unresolved)
      .filter(x => x[1])
      .sort((a, b) => b[1] - a[1])
  return n
    ? `Not evacuated by then: ${fmt(n)} (${
      by.map(([k, v]) => `${fmt(v)} ${(WHY[k] || k.replaceAll('_', ' ')).replace(/^./, c => c.toLowerCase())}`).join('; ')
    }).`
    : 'Everyone has reached safety by then.'
}

let visible = [true, true, true, true, true],
  format = 0
const current = () => (sim?.state === 'done' && sim.key === JSON.stringify(S) ? sim : null)
function sections() {
  const NOT = 'Not calculated.',
    c = pv?.counts,
    run = current(),
    p = known('pair', pairKey()),
    f = fleetKnown(),
    v = known('curve', curveKey()),
    w = known('picked', pickedKey()),
    e = known('ranges', settingsKey() + runs),
    names = selectedNames()
  const s = run?.summary || p?.both[0].summary,
    k = f && fleetFacts(f),
    full = v && curveFacts(v).full,
    at = v && (v.find(q => q.delayMin === delay) || v[0])
  const performance = s
    ? `With seed ${s.seed}, ${
      fmt(s.persons.accepted_by_deadline)
    } of ${fmt(s.persons.total)} people at risk reach safety by the deadline, ${C.deadlineS / 60} min after the start, and ${fmt(s.persons.accepted)} within ${C.horizonS / 60} min. ${
      s.p50_accept_s == null ? 'Fewer than half reach safety.' : `Median time to safety: ${mins(s.p50_accept_s)}.`
    } ${notOut(s)} ${
      run?.events.length ? 'Disruptions: ' + run.events.map(q => q.name + ' at ' + Math.round(q.at / 60) + ' min').join(', ') + '. ' : ''
    }` +
      (e
        ? `Across ${e.stats.accepted_by_deadline.runs} runs, ${
          fmt(e.stats.accepted_by_deadline.p05)
        } to ${
          fmt(e.stats.accepted_by_deadline.p95)
        } people reach safety by the deadline (5th to 95th percentile).`
        : 'Uncertainty range not calculated.')
    : NOT
  const lim = at && EXPLAIN.limits(at),
    proof = k && EXPLAIN.proof(f.report.joint_answer, f.report.joint_proof)
  const conflicts = [
    k
      ? `${facilities().length} pickup locations submit ${
        plural(k.need, 'transportation request')
      } for ${plural(k.people, 'rider')}. The best schedule found serves ${fmt(k.served)} requests and ${fmt(k.riders)} riders in ${plural(k.trips, 'trip')} with ${plural(k.vans, 'van')}. ${proof[0]}: ${proof[1]}${
        f.report.replays[0] ? ` Simulated dispatch without other traffic serves ${f.report.replays[0].requests_in_time} on time.` : ''
      }`
      : 'Shared fleet: ' + NOT.toLowerCase(),
    v
      ? `Clearance bound with ${
        at.delayMin ? `an order delay of ${at.delayMin} min` : 'no order delay'
      }: ${lim.title.toLowerCase()}. ${
        at.claim === 'unverified' ? '' : `At most ${fmt(at.most)} of ${fmt(at.demand)} household vehicles can clear by the deadline. `
      }${lim.note} ${
        full
          ? `Among the delays tested, full clearance is not ruled out up to ${full.delayMin} min.`
          : 'Full clearance is ruled out at every delay tested.'
      }`
      : 'Clearance bound: ' + NOT.toLowerCase()
  ].join(' ')
  const plan =
    `${names.join(', ') || 'None'}. Estimated cost: ${money(spent())}. Strategy: ${C.strategies[S.strategy].name}. ` +
    (w
      ? `${
        known('many', pickedKey()) ? manyWords(known('many', pickedKey())) + ' ' : ''
      }Preliminary mean of ${SEEDS} paired runs, baseline to improved plan: reached safety by the deadline ${
        fmt(w.plans[0].stats.accepted_by_deadline.mean)
      } to ${
        fmt(w.plans[1].stats.accepted_by_deadline.mean)
      }; awaiting transportation at the end ${
        fmt(w.plans[0].stats.assistance_unresolved.mean)
      } to ${
        fmt(w.plans[1].stats.assistance_unresolved.mean)
      }.`
      : 'Effect: ' + NOT.toLowerCase())
  return [
    [
      'Scenario',
      `${S.title} in ${PLACE.name}${
        PLACE.detail ? ' (' + PLACE.detail + ')' : ''
      }, ${S.date}, ${times[S.time]}. ${fmt(S.people)} residents; ${fmt(c?.inArea)} people at risk. Seed ${S.seed}. ${
        plural(S.points.length, 'ignition')
      }${
        S.poly.length >= 3 ? ', drawn perimeter' : ''
      }, ${S.wind} mph wind from ${dirs[S.dir]}${
        [...(S.shift ? [{min: S.shift, angle: S.shiftAngle}] : []), ...S.laterShifts].map(
          x => `, from ${windName(x.angle)} after ${x.min} min`
        ).join(
          ''
        )
      }, ${S.fuel}% fuel moisture. ${
        S.orderDelay ? `Order delay ${S.orderDelay} min. ` : ''
      }${plural(S.buses, 'bus', 'buses')}, ${plural(S.vans, 'accessible van')}, ${plural(S.drivers, 'driver')}.`
    ],
    ['Evacuation performance', performance],
    ['Transportation and capacity', conflicts],
    ['Selected interventions', plan],
    [
      'Assumptions and limitations',
      `Streets, buildings, land cover and public facilities: OpenStreetMap, downloaded ${PLACE.fetched}. Lanes and speeds follow map tags, or typical values for the road class where tags are missing. Terrain: public elevation tiles. The population is synthetic, in households of one to five people in a fixed pattern, not from census data. Homes: ${homesText()}. Placed by the application, not mapped: ${madeUp().join(', ')}. Fire spread uses an experimental, uncalibrated model with example rates over actual terrain and land cover; it is not a prediction or a reconstruction of ${
        PLACE.id === C.home ? 'the 2025 Eaton fire' : 'any past fire'
      }. A road closes when the fire perimeter reaches it. Four in five households without a driver ride with a neighbor. Seven in eight drivers are available from 5 min and the others from 21 min. Costs and intervention effects are example values. All results are simulated. This scenario has not been compared with observations; an earlier version of the traffic engine did not meet its accuracy targets against five speed readings from the 2025 Palisades fire. Engine ${INFO.engine_version}${
        run ? ', scenario ' + run.info.content_sha256.slice(0, 12) : ''
      }.`
    ]
  ]
}
const missingResults = () => !current() || !fleetKnown() || !known('curve', curveKey()) || !known('picked', pickedKey())
const FORMATS = [
  ['PDF', 'Opens the print dialog'],
  ['CSV', 'Selected sections'],
  ['GeoJSON', 'Fire perimeters, ignitions, exits and streets'],
  ['Run data', 'All result files of the current simulation'],
  ['JSON', 'Settings, seeds, definitions, warnings and results']
]
const DEFINITIONS = {
  out_by_deadline:
    'People accepted at a safe site, or across the edge of the area, by the deadline. Leaving home does not count.',
  household_cars:
    'Cars of households with a driver. People without one are in the people count, never in the car count.',
  requests: 'Party trips asked for with an accessible vehicle or bus. One trip can serve several riders.',
  vehicle_bound:
    'Most household cars any routing could get out by the deadline, without queues inside the area or fire. An upper limit, not a forecast.',
  gridlock: 'Full roads that wait for each other in a ring. The model has no way to dissolve one.'
}

/**
 * everything known for exactly these settings
 * what was not computed for them is null and never left over from others
 */
function evidence() {
  const run = current(),
    many = known('many', pickedKey()),
    pair = known('pair', pairKey()),
    f = fleetKnown()
  return {
    notice: INFO.disclaimer,
    created: new Date().toISOString(),
    engine: INFO.engine_version,
    place: {name: PLACE.name, id: PLACE.id, map_downloaded: PLACE.fetched},
    settings: structuredClone(S),
    chosen_projects: selectedNames(),
    deadline_s: C.deadlineS,
    horizon_s: C.horizonS,
    definitions: DEFINITIONS,
    warnings: [
      ...(pv?.notes || []),
      ...Object.entries(pv?.idleProjects || {}).map(([i, why]) => `${C.projects[i].name}: ${why}`)
    ],
    sections: Object.fromEntries(sections()),
    population: pv?.counts ?? null,
    simulation: run && {
      seed: run.summary.seed,
      scenario_sha256: run.summary.scenario_sha256,
      disruptions: run.events,
      summary: run.summary
    },
    fleet: f && {computed: f.computed, scenario_sha256: f.info.content_sha256, report: f.report},
    vehicle_bound: known('curve', curveKey()),
    smallest_failures: known('failures', failKey()),
    households: pair && {seed: pair.both[0].summary.seed, groups: pair.groups},
    preliminary_comparison: known('picked', pickedKey()),
    comparison: many,
    projects: known('projects', projectsKey())
  }
}
function report() {
  const x = slots.get('fill'),
    filling = x?.state === 'running',
    s = current()?.summary || known('pair', pairKey())?.both[0].summary,
    k = fleetKnown() && fleetFacts(fleetKnown())
  return (
    pageTitle('Report', btn('Preparation drill', 'drill()') + btn('Export report', 'exportReport()', 'red')) +
    `<div class="grid narrow"><div class="sheet noprint"><h2>Sections</h2>${
      join(sections().map(
        ([s], i) =>
          `<label class=line>${s}<input type=checkbox ${visible[i] ? 'checked' : ''} onchange="visible[${i}]=this.checked;render()"></label>`
      ))
    }${
      missingResults()
        ? `<section>${filling ? '<small>Calculating…</small>' : btn('Calculate missing results', 'fill()', 'dark')}</section>`
        : ''
    }<section><h2>Export format</h2><div class=tabs role=group aria-label="Export format">${
      join(FORMATS.map(([s], i) => btn(s, 'format=' + i + ';render()', format === i ? 'on' : '', `aria-pressed=${format === i}`)))
    }</div><p class=note>${FORMATS[format][1]}</p></section></div><article class="sheet paper"><div class=reporthead><h2>${esc(PLACE.name)} evacuation report</h2><span>Draft</span></div><p class=note>${
      new Date().toLocaleString('en-US', {dateStyle: 'medium', timeStyle: 'short'})
    }, seed ${S.seed}${
      missingResults() ? '. <b class=warn>Incomplete: some results are not calculated for these settings.</b>' : ''
    }</p><div class=keyresults>${
      metrics(
      [
        [fmt(pv?.counts.inArea), 'People at risk'],
        [s ? fmt(s.persons.accepted_by_deadline) : '—', 'Reached safety by deadline'],
        [k ? fmt(k.missing.length) : '—', 'Unserved facility requests'],
        [money(spent()), 'Estimated cost']
      ]
    )
    }</div>${
      join(sections().map(([s, v], i) => (visible[i] ? '<h3>' + s + '</h3><p>' + esc(v) + '</p>' : '')))
    }<p class=legal>${esc(INFO.disclaimer)}</p><p><small>Map data © OpenStreetMap contributors (ODbL). Elevation: Terrain Tiles.</small></p></article></div>`
  )
}

function fill() {
  slots.delete('fill')
  result('fill', '', async () => {
    if (!current()) await simulate()
    for (const f of [fleetQuick, curveResult, pickedResult]) {
      const x = f()
      while (x.state === 'running') await sleep(150)
      if (x.state === 'failed') throw x.error
    }
  }).tell = () => {}
  render()
}
async function save(name, text) {
  const path = await invoke('save_text', {name, text})
  if (path) toast('Saved to ' + path)
}
async function exportReport() {
  if (format === 0) return invoke('print_page')
  if (format === 3) {
    const x = current() || (sim?.state === 'done' ? sim : null)
    if (!x) return toast('Run the simulation first.')
    const r = await invoke('export_run', {run: x.segs.at(-1).run, name: 'ember-seed-' + x.s.seed})
    return r && toast(plural(r.files.length, 'file') + ' saved to ' + r.directory)
  }
  if (format === 4) return save('evacuation-report.json', JSON.stringify(evidence(), null, 1))

  const parts = sections().filter((v, i) => visible[i])
  // spreadsheets would run a leading = + - @ as a formula
  const cell = v =>
    '"' +
    String(v)
      .replace(/^[=+\-@\t]/, "'$&")
      .replaceAll('"', '""') +
    '"'
  if (format === 1)
    return save(
      'evacuation-report.csv',
      [['Section', 'Content'], ['Notice', INFO.disclaimer], ['Residents', S.people], ['Seed', S.seed], ...parts]
        .map(r => r.map(cell).join(','))
        .join('\r\n') + '\r\n'
    )

  const {fire} = await studio('preview', S),
    geo = sim?.geo || (await withScenario('load', S, geometry)),
    all = []
  // collect every position then convert them in one go and put them back
  const at = p => {
      const q = []
      all.push([p, q])
      return q
    },
    ring = r => {
      const q = r.map(at)
      return [...q, q[0]]
    }
  const feature = (properties, type, coordinates) => ({
    type: 'Feature',
    properties: {synthetic: true, ...properties},
    geometry: {type, coordinates}
  })
  const features = [
    ...S.points.map(p => feature({kind: 'ignition'}, 'Point', at(p))),
    ...fire.map(f =>
      feature(
        {kind: 'fire outline', minute: f.t_s / 60},
        'MultiPolygon',
        f.rings.map(r => [ring(r)])
      )
    ),
    ...C.exits.map(x => feature({kind: 'exit', name: x.name, cars_per_hour: x.pcuH}, 'Point', at(x.at))),
    ...geo.roads.map(r =>
      feature({kind: 'street', id: r.id, name: r.name, lanes: r.lanes}, 'LineString', r.line.map(at))
    )
  ]
  const places = await studio('lon_lat', {id: PLACE.id, points: all.map(a => a[0])})
  places.forEach((p, i) => all[i][1].push(+p[0].toFixed(6), +p[1].toFixed(6)))
  save(
    'evacuation-map.geojson',
    JSON.stringify({
      type: 'FeatureCollection',
      notice: INFO.disclaimer,
      attribution: 'Streets © OpenStreetMap contributors, ODbL',
      place: PLACE.name,
      sections: Object.fromEntries(parts),
      features
    })
  )
}

let milestones = [],
  began = 0
function drill() {
  form(
    'Preparation drill',
    [
      ['Area', PLACE.name],
      ['Household size', 2, 1, 50],
      ['Vehicles', 1],
      ['Expected preparation, min', 7],
      ['Accessible transportation', false],
      ['Depends on a driver', false]
    ],
    a => {
      began = Date.now()
      milestones = []
      stepDrill(a[3])
    }
  )
}
function stepDrill(n) {
  const steps = ['Alert received', 'Alert understood', 'Preparing', 'Ready', 'Vehicle ready', 'Drill complete']
  pop(
    'Preparation drill',
    '<p class=note>Remain stationary during the drill. Entries are not saved.</p>' +
      milestones.map((v, i) => line(steps[i], v + ' s')).join('') +
      (milestones.length === 6
        ? line('Preparation, expected and recorded', n + ' min, ' + (milestones[3] - milestones[2]) + ' s')
        : btn(
            steps[milestones.length],
            'milestones.push(Math.round((Date.now()-began)/1000));stepDrill(' + n + ')',
            'primary'
          ))
  )
}

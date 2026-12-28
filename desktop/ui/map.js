// scenario setup on the map and playback of what the engine computed
// a simulation is a chain of runs that starts at second 0
// each disruption is a branch that takes over at its second
'use strict'

const STEP = 10,
  WINDOW = 40 // seconds between frames then frames per fetch
const MINUTE = 60 // disruptions fall on whole minutes and the engine keeps a checkpoint at each
let sim = null,
  t = 0,
  rate = 1,
  playing = 0,
  branch = [],
  simToken = 0
let view = null // {s, x, y} as pixels per metre and the map metre at the top left

const runsOf = x => (x ? x.segs.map(s => s.run) : [])
const owned = new Set(),
  towns = new Set()
/** free every run and scenario that nothing on screen or in a saved branch refers to */
function sweep() {
  const used = new Set([sim, ...branch.map(b => b.sim)].map(x => x?.info?.handle))
  for (const scenario of towns)
    if (!used.has(scenario)) {
      towns.delete(scenario)
      lco('release_scenario', {scenario}).catch(() => {})
    }

  const keep = new Set([...runsOf(sim), ...branch.flatMap(b => runsOf(b.sim))])
  for (const run of owned)
    if (!keep.has(run)) {
      owned.delete(run)
      windows.forEach((_, k) => k.startsWith(run + ':') && windows.delete(k))
      lco('release_run', {run}).catch(() => {})
    }
}

/** compute the town under s and then let events happen to it in order */
async function simulate(s = structuredClone(S), events = []) {
  const token = ++simToken,
    stale = () => {
      if (token !== simToken) throw cancelled()
    }
  const x = {s, key: JSON.stringify(s), state: 'running', segs: [], events: [], fraction: 0, note: 'Preparing scenario'}
  sim = x
  refresh()
  try {
    const [loaded, shape] = await Promise.all([studio('load', s), studio('preview', s)])
    towns.add(loaded.info.handle) // disruptions are written against it
    stale()
    Object.assign(x, {info: loaded.info, counts: loaded.counts, fire: shape.fire, geo: await geometry(loaded.info)})
    const run = await lco('start_run', {
      scenario: loaded.info.handle,
      frame_interval_s: STEP,
      trace: 'events',
      checkpoint_every_s: MINUTE
    })
    x.note = 'Simulating'
    await follows(x, run)
    stale()
    await strike(x, events, stale)
    await settle(x)
    stale()
  } catch (e) {
    if (token !== simToken) return
    x.state = 'failed'
    x.error = says(e)
  }
  sweep()
  refresh()
}

/** add a run to the end of the chain and wait for it */
async function follows(x, info) {
  owned.add(info.run)
  const seg = {run: info.run, start: info.start_s, first: info.start_s, frames: 0}
  x.segs.push(seg)
  x.summary = await finished(info.run, p => {
    x.fraction = p.fraction
    if (sim === x) showProgress()
  })
  const r = await lco('replay_info', {run: info.run})
  Object.assign(seg, {frames: r.frames, first: r.first_s, step: r.frame_interval_s})
}
/**
 * let events happen in order of time with one branch per minute
 * the same minute shares a branch because the engine cannot branch a branch at its own first second
 * it has no checkpoint there and would replay the past under the new conditions
 */
async function strike(x, events, stale) {
  x.note = 'Applying disruption'
  for (let i = 0; i < events.length;) {
    const same = events.filter(e => e.at === events[i].at),
      earlier = [...x.events]
    const troubles = same.map(e => {
      const kind = e.trouble.kind,
        nth = earlier.filter(o => o.trouble.kind === kind).length
      earlier.push(e)
      return {van_out: {kind, nth}, bus_late: {kind, nth}, notice_late: {kind, nth: nth + 1}}[kind] || e.trouble
    })

    const r = await studio('disrupt', {run: x.segs.at(-1).run, place: x.s.place, atS: same[0].at, troubles})
    await follows(x, r.run)
    stale()
    x.events.push(...same.map((e, k) => ({...e, name: r.names[k]})))
    i += same.length
  }
}

async function settle(x) {
  const last = x.segs.at(-1).run
  const [homes, cars] = await Promise.all([
    lco('household_trajectories', {run: last, households: C.followed, limit: 3}),
    studio('car_exits', {run: last})
  ])
  x.homes = homes.items
  x.cars = cars
  x.state = 'done'
}

/** the same simulation with one more event
 *  later events are applied again after it */
async function happen(e) {
  if (sim?.state !== 'done') return toast('The simulation is still running.')
  if (e.at >= C.horizonS) return toast('The simulated period has ended. Select an earlier time.')
  const old = sim,
    token = ++simToken
  stop()
  const events = [...old.events, e].sort((a, b) => a.at - b.at)
  const x = {
    ...old,
    state: 'running',
    fraction: 0,
    events: old.events.filter(o => o.at < e.at),
    segs: old.segs.filter((g, i) => !i || g.start < e.at)
  }
  sim = x
  render()
  try {
    await strike(
      x,
      events.filter(o => o.at >= e.at),
      () => {
        if (token !== simToken) throw cancelled()
      }
    )
    await settle(x)
  } catch (err) {
    if (token !== simToken) return
    sim = old
    toast(says(err))
  }
  sweep()
  refresh()
}

const windows = new Map()
let shown = null
function frameAt(s) {
  if (!sim) return null
  const seg = sim.segs.findLast(g => g.start <= s && g.frames)
  if (!seg) return null
  const i = Math.max(0, Math.min(seg.frames - 1, Math.floor((s - seg.first) / seg.step + 1e-6)))
  const w = Math.floor(i / WINDOW)
  if ((w + 1) * WINDOW < seg.frames) fetchWindow(seg, w + 1)
  const got = fetchWindow(seg, w)
  return Array.isArray(got) ? got[i - w * WINDOW] : null
}

function fetchWindow(seg, w) {
  const key = seg.run + ':' + w
  if (windows.has(key)) {
    const v = windows.get(key)
    windows.delete(key)
    windows.set(key, v)
    return v
  }
  const from = w * WINDOW
  const p = invoke('lco_replay_batch', {range: {run: seg.run, from, count: Math.min(WINDOW, seg.frames - from)}}).then(
    b => {
      windows.set(key, decodeReplay(b))
      if (page === 1) paint()
    },
    e => {
      windows.delete(key)
      if (owned.has(seg.run)) toast(says(e))
    }
  )
  windows.set(key, p)
  if (windows.size > 10) windows.delete(windows.keys().next().value)
  return p
}

let layersOpen = false
const LAYERS = {
  cover: true,
  terrain: true,
  buildings: true,
  names: true,
  fire: true,
  exits: true,
  sites: true,
  schools: false
}
const LAYER_NAMES = {
  cover: 'Vegetation and land cover',
  terrain: 'Terrain and contours',
  buildings: 'Buildings',
  names: 'Labels',
  fire: 'Fire perimeter',
  exits: 'Evacuation exits',
  sites: 'Shelter and vehicle sites',
  schools: 'Schools'
}
function toggleLayers() {
  layersOpen = !layersOpen
  render()
}
function layer(k, on) {
  LAYERS[k] = on
  baseView = null
  place()
}

function mapPage() {
  const live = page === 1,
    changed = live && sim && sim.key !== JSON.stringify(S) && !sim.restored
  const tools = live
    ? btn(icon('disruption') + 'Add disruption', 'disrupt()', '') +
      btn(icon('snapshot') + 'Save snapshot', 'fork()', '') +
      (branch.length ? btn(`Snapshots (${branch.length})`, 'branches()', '') : '')
    : join(
        TOOLS.map((s, i) =>
          btn(
            icon(['ignition', 'perimeter', 'spot'][i]) + s,
            `choose('${s}')`,
            tool === s ? 'on' : '',
            `aria-pressed=${tool === s} title="${['Place the ignition point', 'Draw the initial fire perimeter', 'Add a spot fire'][i]}"`
          )
        )
      )
  return `<aside class=side aria-label="${
    live ? 'Simulation results' : 'Scenario configuration'
  }">${
    live ? statsHtml(changed) : setupHtml()
  }</aside>
<div id=viewport><div id=world tabindex=0 role=application aria-label="Map of ${esc(PLACE.name)}. Arrow keys pan, plus and minus zoom."><canvas id=base></canvas><canvas id=cars></canvas><div id=marks></div></div>
<div class=mapbar role=toolbar aria-label="Map tools">${tools}</div>
${
    !live && tool
      ? `<div class=hint role=status>${HINTS[tool]}${btn(tool === 'Perimeter' ? 'Done' : 'Cancel', `choose('${tool}')`, '')}</div>`
      : ''
  }
<div class=maptools>${
    btn(icon('layers'), 'toggleLayers()', layersOpen ? 'on' : '', `aria-label="Map layers" title="Map layers" aria-expanded=${layersOpen}`)
  }${
    btn(icon('plus'), 'zoom(1.5)', '', 'aria-label="Zoom in" title="Zoom in"')
  }${
    btn(icon('minus'), 'zoom(1/1.5)', '', 'aria-label="Zoom out" title="Zoom out"')
  }${
    btn(icon('recenter'), 'recenter()', '', 'aria-label="Recenter map" title="Recenter map"')
  }</div>
${
    layersOpen
      ? `<div class=layers role=group aria-label="Map layers"><h3>Layers</h3>${
        join(Object.entries(LAYER_NAMES).map(
          ([k, n]) => `<label><input type=checkbox ${LAYERS[k] ? 'checked' : ''} onchange="layer('${k}',this.checked)">${n}</label>`
        ))
      }</div>`
      : ''
  }
<div class=mapfoot><span id=scalebar></span><span class=attrib>© OpenStreetMap contributors, Terrain Tiles</span></div></div>
${
    live
      ? dockHtml(
        `${
          btn(icon('start'), 'seek(0)', '', 'aria-label="Return to start" title="Return to start"')
        }${
          btn(icon(playing ? 'pause' : 'play'), 'play()', 'dark', `aria-label="${playing ? 'Pause' : 'Play'}"`)
        }`,
        `<input aria-label="Simulation time in seconds" type=range min=0 max=${C.horizonS} step=${STEP} value=${t} oninput="seek(+this.value)" id=scrub>`,
        C.deadlineS / C.horizonS,
        '<b id=stamp></b>'
      )
      : `<div class="dock strip" id=counts role=group aria-label="Scenario inputs">${footerHtml()}</div>`
  }`
}
/** playback along the bottom with the deadline marked where it falls */
const dockHtml = (
  buttons,
  slider,
  deadline,
  stamp,
  rates = `<div class=segments role=group aria-label="Playback speed">${
    join([1, 4, 16].map(v => btn(v + '×', 'rate=' + v + ';render()', v === rate ? 'on' : '', `aria-pressed=${v === rate}`)))
  }</div>`
) =>
  `<div class="dock player">${buttons}${rates}<div class=track>${slider}<span class=deadline style="left:calc(7px + (100% - 14px) * ${deadline})">Deadline</span></div>${stamp}</div>`

const windName = d => `${dirs[Math.round(EXPLAIN.bearing(d) / 45) % 8]} (${Math.round(EXPLAIN.bearing(d))}°)`
const shiftLines = s =>
  join(
    [...(s.shift ? [{min: s.shift, angle: s.shiftAngle}] : []), ...s.laterShifts].map(x =>
      line(`Wind shift, ${x.min} min`, 'From ' + windName(x.angle))
    )
  )
/** a choice of the side panel that is applied without drawing the page again */
const choice = (k, label, options, tip = '') =>
  field(
    label,
    `<select id=f-${k} onchange="S.${k}=this.selectedIndex;preview()">${
      join(options.map((o, i) => `<option ${i === S[k] ? 'selected' : ''}>${esc(o)}</option>`))
    }</select>`,
    tip
  )
const flag = (k, label, tip = '') =>
  field(label, `<input type=checkbox ${S[k] ? 'checked' : ''} onchange="S.${k}=this.checked;preview()">`, tip)
const areaName = () => PLACE.detail.split(',')[0]
function sideHead(title, detail, action = '') {
  return `<div class=sidehead><div><h1>${title}</h1><small>${detail}</small></div>${action}</div>`
}

function setupHtml() {
  return `<div class=sidebody id=sidebody><h1 class=heard>${esc(PLACE.name) + (inCalifornia(PLACE) ? ', CA' : '')}</h1>${areaSelect()}
<div class=scenario><span>Scenario</span>${scenarioSelect()}</div>
<section><h2>Fire conditions${btn(
  icon('reset', 14),
  'preset(scenario)',
  'quiet',
  'aria-label="Reset fire conditions and start time" title="Reset fire conditions and start time"'
)}</h2>
<div class=field><span>Ignition<small id=ignition-at>${spotted}</small></span>${btn(
  icon('ignition', 14) + (tool === 'Ignition' ? 'Placing…' : 'Set on map'),
  "choose('Ignition')",
  tool === 'Ignition' ? 'soft on' : 'soft',
  `aria-pressed=${tool === 'Ignition'}`
)}</div>
${S.poly.length >= 3 || S.points.length > 1
  ? fact(
    'Additional sources',
    [S.poly.length >= 3 ? 'Perimeter' : '', S.points.length > 1 ? plural(S.points.length - 1, 'spot fire') : ''].filter(Boolean).join(', ')
  )
  : ''}
${number('wind', 'Wind speed', 0, 80, 'mph')}
${field(
  'Wind direction',
  `<span class=with><i id=needle style="transform:rotate(${S.dir * 45 + 180}deg)">${icon('wind', 14)}</i><select id=f-dir onchange="S.dir=this.selectedIndex;$('needle').style.transform='rotate('+(S.dir*45+180)+'deg)';preview()">${
    join(DIRECTIONS.map((d, i) => `<option ${i === S.dir ? 'selected' : ''}>${d}</option>`))
  }</select></span>`,
  'Direction the wind blows from. The arrow points where it blows to.'
)}
${number('fuel', 'Fuel moisture', 1, 25, '%', 'Dead fuel moisture content')}</section>
<section><h2>Evacuation</h2>
${choice('time', 'Simulation start', times, 'Occupancy and through traffic are defined for these three start times')}
${number('orderDelay', 'Order delay', 0, 90, 'min', 'Minutes from the simulation start to the evacuation order')}
${fact('Clearance deadline', C.deadlineS / 60 + ' min', 'Minutes after the simulation start. Fixed in this version.')}
${choice(
  'strategy',
  'Strategy',
  C.strategies.map(x => x.name),
  'Departure and routing strategy'
)}</section>
<section><h2>Transportation</h2>
${number('buses', 'Buses', 0, 100)}${number('vans', 'Accessible vans', 0, 100)}${number('drivers', 'Drivers', 0, 200)}
${fact('Staffed vehicles', vehicles(pv?.counts), 'Vehicles with a qualified driver. Vans are staffed first.', 'staffed')}</section>
<details id=additional ${more ? 'open' : ''} ontoggle="more=this.open"><summary>Additional settings${icon('chevron')}</summary>
${field(
  'Date',
  `<input type=date id=f-date value="${esc(S.date)}" min=1900-01-01 max=2100-12-31 onchange="if(this.value){S.date=this.value;preview()}">`
)}
${number('people', 'Residents', 100, C.maxPeople)}
${number('need', 'Households without a driver', 0, 60000)}
${number('prep', 'Preparation time', 1, 60, 'min', 'Typical time from decision to departure')}
${number('trafficStaff', 'Traffic control staff', 0, 99, '', 'Every three staff raise the capacity of one exit by 15%')}
${number('signals', 'Backup signals', 0, 4, '', 'Each signal raises the capacity of one exit by 10%')}
${flag('school', 'School pickup trips')}
${field(
  'Vegetation density',
  `<select id=f-vegetation onchange="S.vegetation=this.selectedIndex;preview()">${
    join(['Sparse', 'Moderate', 'Dense'].map((o, i) => `<option ${i === Math.round(S.vegetation) ? 'selected' : ''}>${o}</option>`))
  }</select>`
)}
${flag('spot', 'Ember spotting', 'Wind-carried embers can start new fires ahead of the perimeter')}
${number('shift', 'Wind shift after', 0, C.horizonS / 60, 'min', '0 disables the wind shift')}
${number('shiftAngle', 'Wind shift from', 0, 360, '°', 'Compass bearing the wind blows from after the shift')}
${field(
  'Runs for uncertainty',
  `<span class=num><input type=number min=2 max=1000 value=${runs} onchange="this.value=runs=Math.max(2,Math.min(1000,Math.round(+this.value)||40))"></span>`,
  'Number of simulations used for uncertainty ranges'
)}
${number('seed', 'Random seed', 1, 999999, '', 'Runs with the same seed and settings are identical')}
</details>
<p id=notes class="note x" role=status>${esc((pv?.notes || []).join(' '))}</p></div>
<div class=sidefoot>${btn('Run simulation', 'rerun()', 'primary')}</div>`
}
// head counts of a frame by what people are doing and each person is in exactly one
const STATS = [
  ['Reached safety', ['accepted'], '#397b59', 'Accepted at a shelter or outside the study area'],
  [
    'Traveling',
    ['boarding', 'traveling', 'transferring', 'unloading'],
    '#3a3b37',
    'In a household vehicle, van or bus'
  ],
  ['Preparing', ['at_origin'], '#c3bfb1', 'Not yet departed'],
  ['Awaiting transportation', ['waiting'], '#d08a2e', 'Waiting for a van or bus'],
  ['Not evacuated', ['unresolved'], '#db3926', 'Not in safety at the end of the simulated period']
]
function statsHtml(changed) {
  if (!sim) return ''
  if (sim.state === 'failed')
    return `<div class=sidebody><h2>Simulation failed</h2><p class=bad>${esc(sim.error)}</p></div><div class=sidefoot>${
      btn('Try again', 'rerun()', 'primary')
    }</div>`
  const total = sim.counts?.inArea,
    cars = sim.cars?.cars ?? sim.counts?.cars
  return `<div class=sidebody id=sidebody>${
    sideHead(
      esc(titles()[scenario]),
      `${esc(PLACE.name)}, ${times[sim.s.time]}, ${sim.s.wind} mph from ${dirs[sim.s.dir]}, seed ${sim.s.seed}`
    )
  }
<div id=stats><div class=headline><span>People at risk</span><strong>${fmt(total)}</strong></div><div class=stack id=stack>${
    join(STATS.map(([, , color]) => `<i style="background:${color}"></i>`))
  }</div><div id=computing></div>
${
    join(STATS.map(
      ([s, , color, tip], i) =>
        `<div class=field title="${tip}"><span><i class=dot style="background:${color}"></i>${s}</span><output id=stat${i}>—</output></div>`
    ))
  }
<section><h2>Road network</h2>${
    fact('Household vehicles cleared', `<b id=carsOut>—</b> of ${fmt(cars)}`, 'Household vehicles that have left the study area')
  }${
    fact('Vehicles moving', '—', 'All vehicles on the road network, including through traffic', 'moving')
  }${
    fact('Road sections closed', '—', '', 'shut')
  }${
    fact('Time remaining', '—', 'Until the clearance deadline', 'margin')
  }</section>
${
    sim.events.length || sim.s.shift || sim.s.laterShifts.length
      ? `<section><h2>Events</h2>${shiftLines(sim.s)}${
        join(sim.events.map(e => line(esc(e.name), Math.round(e.at / 60) + ' min')))
      }</section>`
      : ''
  }
<section class=legend><h2>Legend</h2><div class=keys><span><i class=key style="background:#292922"></i>Household vehicle</span><span><i class=key style="background:#cd4923"></i>Bus or van</span><span><i class=key style="background:#5f7f8c"></i>Through traffic</span><span><i class=closed></i>Closed road</span><span class=contour>Next fire perimeter</span></div></section></div></div>
<div class=sidefoot>${
    changed
      ? btn('Run updated scenario', 'rerun()', 'primary')
      : `<div class=pairbtn>${btn('Road closures', 'roads()')}${btn('Uncertainty', 'ranges()')}</div>${
        btn('View household outcomes', 'follow(C.followed[0])', 'dark')
      }`
  }</div>`
}
function showProgress() {
  if ($('computing'))
    $('computing').innerHTML =
      sim?.state === 'running'
        ? `${bar((sim.fraction || 0) * 100)}<small>${sim.note}${sim.fraction ? ' ' + Math.round(sim.fraction * 100) + '%' : '…'}</small>`
        : ''
}

const MAX_SCALE = 2.2,
  EXIT_ROOM = 50
const smallest = (W, H) => Math.min(W / PLACE.size[0], H / PLACE.size[1]) * 0.8

/** zoom by a factor around a point of the viewport
 *  the default point is its middle */
function zoom(k, X, Y) {
  const w = $('world'),
    W = w.offsetWidth,
    H = w.offsetHeight
  X ??= W / 2
  Y ??= H / 2
  const s = Math.max(smallest(W, H), Math.min(MAX_SCALE, view.s * k))
  view = {s, x: view.x + X / view.s - X / s, y: view.y + Y / view.s - Y / s}
  place()
}
function recenter() {
  view = null
  place()
}

/**
 * the camera a scenario opens with
 * the area fills the window from its southern exits up and the fire is in sight
 */
function first(W, H) {
  const [mw, mh] = PLACE.size,
    s = Math.max(W / mw, (H - EXIT_ROOM) / mh),
    [fx, fy] = S.points[0] ?? [mw / 2, mh / 2],
    edge = 150 / s
  const keep = (v, f, seen, all) =>
    Math.max(0, Math.min(Math.max(0, all - seen), Math.max(f + edge - seen, Math.min(f - edge, v))))
  const seen = (H - EXIT_ROOM) / s
  return {
    s,
    x: keep((mw - W / s) / 2, fx, W / s, mw),
    y: seen >= mh ? mh - seen : keep(mh - seen, fy, seen, mh),
    auto: true
  }
}

let baseTimer = 0,
  baseView = null
function place() {
  const w = $('world'),
    W = w.offsetWidth,
    H = w.offsetHeight,
    [mw, mh] = PLACE.size
  if (!W) return
  if (!view || view.auto) view = first(W, H)
  view.x = Math.max(-W / 2 / view.s, Math.min(mw - W / 2 / view.s, view.x))
  view.y = Math.max(-H / 2 / view.s, Math.min(mh - H / 2 / view.s, view.y))
  const m = $('marks').style
  m.setProperty('--s', view.s)
  m.setProperty('--x', view.x)
  m.setProperty('--y', view.y)
  scaleBar()

  // the last picture is shifted while the map moves
  // a sharp one follows when it rests
  if (baseView && $('base').width > 300) {
    const k = view.s / baseView.s
    $('base').style.transform =
      `translate(${(baseView.x - view.x) * view.s}px,${(baseView.y - view.y) * view.s}px) scale(${k})`
    clearTimeout(baseTimer)
    baseTimer = setTimeout(paintBase, 90)
  } else paintBase()
  paint()
}
/** the longest round distance that fits into a tenth of a wide window */
function scaleBar() {
  const miles = /United States|United Kingdom/.test(PLACE.detail),
    unit = miles ? 1609.344 : 1000,
    n = [0.1, 0.25, 0.5, 1, 2, 5].findLast(d => d * unit * view.s <= 130) || 0.05
  $('scalebar').textContent = n + (miles ? ' mi' : ' km')
  $('scalebar').style.width = n * unit * view.s + 'px'
}
/** the map picture with a margin around the window so short moves show no gap */
function paintBase() {
  const c = $('base'),
    w = $('world')
  if (!c || !w.offsetWidth) return
  const M = 160,
    W = w.offsetWidth + 2 * M,
    H = w.offsetHeight + 2 * M,
    dpr = devicePixelRatio || 1
  baseView = {s: view.s, x: view.x - M / view.s, y: view.y - M / view.s}
  c.width = W * dpr
  c.height = H * dpr
  c.style.width = W + 'px'
  c.style.height = H + 'px'
  drawMap(c.getContext('2d'), W, H, baseView, dpr, LAYERS, [
    ...(LAYERS.sites ? sites().map(q => q.at) : []),
    ...(LAYERS.exits ? C.exits.map(x => x.at) : [])
  ])
  c.style.transform = `translate(${-M}px,${-M}px)`
}

function bindMap() {
  const w = $('world')
  let drag,
    moved = 0
  baseView = null
  drawn = ''
  const xy = e => {
    const r = w.getBoundingClientRect()
    return [view.x + (e.clientX - r.left) / view.s, view.y + (e.clientY - r.top) / view.s]
  }
  const inside = p =>
    [Math.max(1, Math.min(PLACE.size[0] - 1, p[0])), Math.max(1, Math.min(PLACE.size[1] - 1, p[1]))].map(
      n => Math.round(n * 10) / 10
    )
  w.style.cursor = tool && !page ? 'crosshair' : 'grab'
  w.onpointerdown = e => {
    if (e.target.closest('button')) return
    w.setPointerCapture(e.pointerId)
    drag = {X: e.clientX, Y: e.clientY, x: view.x, y: view.y}
    moved = 0
    if (page || !tool) return
    if (tool === 'Perimeter') {
      S.poly.push(inside(xy(e)))
      paint()
    }
  }

  w.onpointermove = e => {
    if (!drag) return
    moved += Math.abs(e.movementX) + Math.abs(e.movementY)
    if (!page && tool === 'Perimeter') {
      const p = inside(xy(e))
      if (Math.hypot(...p.map((n, i) => n - S.poly.at(-1)[i])) * view.s > 8) {
        S.poly.push(p)
        paint()
      }
    } else if (page || !tool) {
      delete view.auto
      view.x = drag.x - (e.clientX - drag.X) / view.s
      view.y = drag.y - (e.clientY - drag.Y) / view.s
      place()
    }
  }
  w.onpointerup = e => {
    if (!drag) return
    if (!page && tool === 'Perimeter') {
      if (S.poly.length >= 3) preview()
    } else if (!page && tool) {
      const p = inside(xy(e)),
        main = tool === 'Ignition'
      tool = ''
      set(main ? {points: [p, ...S.points.slice(1)], poly: []} : {points: [...S.points, p]})
    } else if (page && moved < 5) inspectAt(e)
  }
  w.onlostpointercapture = () => (drag = null)
  w.onwheel = e => {
    e.preventDefault()
    const r = w.getBoundingClientRect()
    zoom(
      Math.exp(-Math.max(-60, Math.min(60, e.deltaY)) * (e.ctrlKey ? 0.012 : 0.004)),
      e.clientX - r.left,
      e.clientY - r.top
    )
  }

  w.onkeydown = e => {
    const pan = {ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1]}[e.key]
    if (e.metaKey || e.ctrlKey || e.target !== w) return
    if (pan) {
      delete view.auto
      view.x += (pan[0] * 80) / view.s
      view.y += (pan[1] * 80) / view.s
      place()
    } else if (e.key === '+' || e.key === '=') zoom(1.5)
    else if (e.key === '-') zoom(1 / 1.5)
    else return
    e.preventDefault()
  }

  new ResizeObserver(() => {
    if ($('world') === w) {
      baseView = null
      place()
    }
  }).observe(w)
  showProgress()
  place()
}

/** a label at a map position that moves with the map through the variables of its parent */
const pin = (x, y, label, action, c = '', more = '') =>
  `<button class="pin ${c}" style="--px:${x.toFixed(1)};--py:${y.toFixed(1)}" onclick="${action}" ${more}>${label}</button>`
/** the places vans and buses drive from and to */
const sites = () =>
  [
    ['shelter', 'Shelter'],
    ['depot', 'Vehicle depot'],
    ['park', 'Staging area']
  ].map(([k, kind]) => ({k, kind, ...PLACE[k]}))
function siteInfo(k) {
  const q = sites().find(q => q.k === k)
  pop(q.kind, line('Name', esc(q.name)) + line('Location', q.mapped ? 'OpenStreetMap' : 'Placed by the application'))
}
function schoolInfo(i) {
  const q = PLACE.schools[i]
  pop(
    'School',
    line('Name', esc(q.name)) +
      line('Location', q.mapped ? 'OpenStreetMap' : 'Placed by the application') +
      line('People at school, all schools', fmt(pv?.counts.atSchool))
  )
}
/** what the main ignition is called on the map */
const ignitionLabel = ([x, y]) =>
  x === PLACE.defaults.points[0][0] && y === PLACE.defaults.points[0][1] ? esc(PLACE.ignitionName) : 'Ignition'
let drawn = ''
function paint() {
  if (page > 1 || small() || !$('cars') || !view) return
  const live = page === 1,
    s = live && sim ? sim.s : S,
    fire = live ? sim?.fire : pv?.fire
  const c = $('cars'),
    w = $('world'),
    W = w.offsetWidth,
    H = w.offsetHeight,
    dpr = devicePixelRatio || 1
  if (c.width !== Math.round(W * dpr) || c.height !== Math.round(H * dpr)) {
    c.width = Math.round(W * dpr)
    c.height = Math.round(H * dpr)
    c.style.width = W + 'px'
    c.style.height = H + 'px'
  }
  const g = c.getContext('2d'),
    X = p => (p[0] - view.x) * view.s,
    Y = p => (p[1] - view.y) * view.s
  g.setTransform(dpr, 0, 0, dpr, 0, 0)
  g.clearRect(0, 0, W, H)
  g.lineJoin = 'round'

  const trace = (line, close) => {
    line.forEach((p, i) => (i ? g.lineTo(X(p), Y(p)) : g.moveTo(X(p), Y(p))))
    if (close) g.closePath()
  }
  const outline = (rings, fill, color, width, dash = []) => {
    g.beginPath()
    rings.forEach(r => trace(r, true))
    if (fill) {
      g.fillStyle = fill
      g.fill()
    }
    g.strokeStyle = color
    g.lineWidth = width
    g.setLineDash(dash)
    g.stroke()
    g.setLineDash([])
  }

  let pins = ''
  if (fire && LAYERS.fire) {
    // outlines are observations every five minutes
    // nothing is drawn between two of them
    const now = fire.findLastIndex(f => f.t_s <= (live ? t : 0))
    outline(fire[now].rings, '#e72a1b59', '#dc3020', 2.4)
    if (live && fire[now + 1]) outline(fire[now + 1].rings, '', '#a12717', 1.6, [7, 6])
  }
  if (!live && tool === 'Perimeter' && S.poly.length) {
    g.beginPath()
    trace(S.poly)
    g.strokeStyle = '#dc3020'
    g.lineWidth = 2.4
    g.stroke()
    if (S.poly.length < 3)
      for (const p of S.poly) {
        g.beginPath()
        g.arc(X(p), Y(p), 5, 0, 7)
        g.fillStyle = 'red'
        g.fill()
      }
  }
  const frame = live && sim?.geo ? liveFrame() : null
  if (frame) {
    g.beginPath()
    for (const r of new Set(frame.closed)) trace(sim.geo.roads[r].line)
    g.strokeStyle = '#8f1d10'
    g.lineWidth = Math.max(2.5, 7 * view.s)
    g.setLineDash([2, 5])
    g.stroke()
    g.setLineDash([])
    paintCars(g, frame, W, H)
  }
  s.points.forEach(([x, y], j) => {
    g.beginPath()
    g.arc(X([x, y]), Y([x, y]), 6, 0, 7)
    g.fillStyle = '#dc3020'
    g.fill()
    g.strokeStyle = 'white'
    g.lineWidth = 2.5
    g.stroke()
    pins += pin(
      x,
      y,
      j ? 'Spot fire ' + j : ignitionLabel([x, y]),
      live ? 'roads()' : "choose('Ignition')",
      'above',
      live ? 'title="Road closures"' : 'title="Move the ignition point"'
    )
  })

  // closed exits get their names first and then the larger ones
  // an arrow stands for an exit whose name has no room
  // where not even that fits zooming in brings it back
  // the map controls keep their corners and labels stay inside the window
  const taken = [
      [0, 0, 340, 62],
      [W - 64, 0, W, 170],
      [W - 400, H - 26, W, H]
    ],
    fits = box => !taken.some(q => q[0] < box[2] && box[0] < q[2] && q[1] < box[3] && box[1] < q[3]) && taken.push(box)
  const ways = C.exits
    .map((x, i) => {
      const shut = !!frame && sim.geo.exits[i].roads.every(r => frame.closed.includes(r)),
        at = [Math.max(0, Math.min(PLACE.size[0], x.at[0])), Math.max(0, Math.min(PLACE.size[1], x.at[1]))]
      const side = [at[1], PLACE.size[0] - at[0], PLACE.size[1] - at[1], at[0]].reduce(
          (b, v, k, a) => (v < a[b] ? k : b),
          0
        ),
        label = `${x.name}${shut ? ' closed' : ''}`
      return {
        i,
        at,
        side,
        shut,
        label,
        off: X(at) < 0 || X(at) > W || Y(at) < 0 || Y(at) > H,
        arrow: shut ? '×' : '↑→↓←'[side],
        title: x.name
      }
    })
    .filter(e => !e.off)
    .sort((a, b) => b.shut - a.shut)
  const room = (e, w) => {
    const l = X(e.at) - [w / 2, w + 3, w / 2, -3][e.side],
      y = Y(e.at) + [15, 0, 0, 0][e.side]
    return l >= 4 && l + w <= W - 4 && fits([l, y - 12, l + w, y + 12])
  }
  if (LAYERS.sites)
    for (const q of sites()) {
      fits([X(q.at) - 11, Y(q.at) - 11, X(q.at) + 11, Y(q.at) + 11])
      pins += pin(
        ...q.at,
        icon({shelter: 'shelter', depot: 'depot', park: 'staging'}[q.k], 14),
        `siteInfo('${q.k}')`,
        'site ' + q.k,
        `aria-label="${q.kind}: ${esc(q.name)}" title="${q.kind}: ${esc(q.name)}"`
      )
    }
  if (LAYERS.schools)
    PLACE.schools.forEach((q, i) => {
      pins += pin(
        ...q.at,
        icon('school', 14),
        `schoolInfo(${i})`,
        'site',
        `aria-label="School: ${esc(q.name)}" title="${esc(q.name)}"`
      )
    })
  const way = (e, text) => {
    pins += pin(
      ...e.at,
      text,
      `exitInfo(${e.i})`,
      'way side' + e.side + (e.shut ? ' shut' : ''),
      `title="${esc(e.title)} exit" aria-label="${esc(e.title)} exit${e.shut ? ', closed' : ''}"`
    )
  }
  if (LAYERS.exits)
    for (const e of ways.filter(e => !room(e, e.label.length * 6.1 + 28) || way(e, `${e.arrow} ${esc(e.label)}`)))
      if (room(e, 26)) way(e, e.arrow)
  if (live && sim?.geo) {
    for (const h of sim.homes || []) {
      const at = sim.geo.buildings[h.building].at,
        n = h.persons.filter(p => p.departed_s == null || p.departed_s > t).length
      pins += pin(
        ...at,
        `${icon('home', 13)}${esc(short(h.household))}<small>${n ? 'At home' : 'Departed'}</small>`,
        `follow('${esc(h.household)}')`,
        'household',
        `title="Household ${esc(short(h.household))}, ${plural(n, 'person', 'people')} at home"`
      )
    }
    numbers(frame)
  } else if ($('stamp')) $('stamp').textContent = clock(t)
  // replacing a button between press and release would swallow the click
  if (drawn !== pins) $('marks').innerHTML = drawn = pins
}

function liveFrame() {
  const f = frameAt(t)
  if (f) shown = {f, sim}
  return shown?.sim.geo === sim.geo ? shown.f : null
}
/** how many entries of an ascending list are at most limit */
function countUpTo(a, limit) {
  let lo = 0,
    hi = a.length
  while (lo < hi) {
    const m = (lo + hi) >> 1
    if (a[m] <= limit) lo = m + 1
    else hi = m
  }
  return lo
}

function numbers(f) {
  $('stamp').innerHTML = `${clock(t)}<small>${Math.floor(t / 60)} min</small>`
  $('scrub').value = t
  if (!f || !$('stat0')) return
  const total = Math.max(1, sim.counts.inArea),
    parts = $('stack').children
  STATS.forEach(([, k], i) => {
    const n = k.reduce((n, x) => n + f.people[x], 0)
    $('stat' + i).textContent = fmt(n)
    if (parts[i]) parts[i].style.width = (n / total) * 100 + '%'
  })
  $('carsOut').textContent = sim.cars ? fmt(countUpTo(sim.cars.crossedS, t)) : '—'
  $('shut').textContent = fmt(new Set(f.closed.map(r => sim.geo.roads[r].id.slice(0, -1))).size)
  $('moving').textContent = fmt(f.n)
  $('margin').textContent = t <= C.deadlineS ? Math.ceil((C.deadlineS - t) / 60) + ' min' : 'Deadline passed'
}

const COLORS = ['#292922', '#cd4923', '#5f7f8c']
/** screen position and direction of vehicle i
 *  it keeps to its side of the street and is spread over the lanes */
function spot(f, i) {
  const r = sim.geo.roads[f.road[i]],
    end = r.at.at(-1),
    d = Math.min(1, f.at[i] / r.length) * end
  let k = 1
  while (k < r.at.length - 1 && r.at[k] < d) k++
  const a = r.line[k - 1],
    b = r.line[k],
    l = r.at[k] - r.at[k - 1] || 1,
    u = (d - r.at[k - 1]) / l,
    ux = (b[0] - a[0]) / l,
    uy = (b[1] - a[1]) / l
  const off = Math.max(1.2, (1.8 + (f.id[i] % r.lanes) * 3.2) * view.s) * (PLACE.left ? -1 : 1)
  return [
    (a[0] + (b[0] - a[0]) * u - view.x) * view.s - uy * off,
    (a[1] + (b[1] - a[1]) * u - view.y) * view.s + ux * off,
    ux,
    uy
  ]
}
function paintCars(g, f, W, H) {
  const grow = Math.max(1, view.s / 0.55)
  for (const kind of [2, HOUSEHOLD, FLEET]) {
    const big = kind === FLEET,
      l = (big ? 5.5 : 2.2) * grow,
      b = (big ? 3 : 1.05) * grow
    g.beginPath()
    for (let i = 0; i < f.n; i++) {
      if (f.kind[i] !== kind) continue
      const [x, y, ux, uy] = spot(f, i)
      if (x < -9 || y < -9 || x > W + 9 || y > H + 9) continue
      const lx = ux * l,
        ly = uy * l,
        bx = -uy * b,
        by = ux * b
      g.moveTo(x + lx + bx, y + ly + by)
      g.lineTo(x + lx - bx, y + ly - by)
      g.lineTo(x - lx - bx, y - ly - by)
      g.lineTo(x - lx + bx, y - ly + by)
      g.closePath()
    }
    if (big) {
      g.strokeStyle = 'white'
      g.lineWidth = 2
      g.stroke()
    }
    g.fillStyle = COLORS[kind]
    g.fill()
  }
}

function exitInfo(i) {
  const x = C.exits[i],
    f = page === 1 && sim?.geo ? shown?.f : null,
    shut = f && sim.geo.exits[i].roads.every(r => f.closed.includes(r))
  pop(
    esc(x.name) + ' exit',
    line('Assumed capacity', fmt(x.pcuH) + ' vehicles/h') +
      (f ? line('Status', shut ? '<b class=x>Closed</b>' : 'Open') : '') +
      (page === 1 && !shut ? btn('Close exit at current time', `closeExit(${i})`) : '') +
      ''
  )
}
const minute = () => Math.floor(t / MINUTE) * MINUTE
function closeExit(i) {
  modal.close()
  happen({at: minute(), trouble: {kind: 'exit_closed', exit: i}})
}

function seek(s) {
  t = Math.max(0, Math.min(C.horizonS, s))
  paint()
}
function stop() {
  if (playing) cancelAnimationFrame(playing)
  playing = 0
}
/** one minute of the exercise takes 0.7 seconds at rate 1 */
function play() {
  if (playing) {
    stop()
    return render()
  }
  if (t >= C.horizonS) t = 0
  let last = performance.now(),
    exact = t,
    set = t
  const tick = now => {
    if (t !== set) exact = t
    // wait for the engine rather than run ahead of it
    if (sim?.state === 'done' && Array.isArray(peek(exact)))
      exact += ((Math.min(100, now - last) / 1000) * rate * 60) / 0.7
    last = now
    if (exact >= C.horizonS) {
      stop()
      seek(C.horizonS)
      return render()
    }
    const s = Math.floor(exact / STEP) * STEP
    if (s !== t) seek(s)
    set = t
    playing = requestAnimationFrame(tick)
  }
  playing = requestAnimationFrame(tick)
  render()
}
function peek(s) {
  const seg = sim.segs.findLast(g => g.start <= s && g.frames)
  if (!seg) return null
  return fetchWindow(
    seg,
    Math.floor(Math.max(0, Math.min(seg.frames - 1, Math.floor((s - seg.first) / seg.step + 1e-6))) / WINDOW)
  )
}
function rerun() {
  t = 0
  stop()
  page = 1
  simulate()
  play()
}

async function inspectAt(e) {
  const f = shown?.sim.geo === sim?.geo ? shown?.f : null
  if (!f) return
  const box = $('viewport').getBoundingClientRect(),
    X = e.clientX - box.left,
    Y = e.clientY - box.top
  let best = -1,
    d = 10
  for (let i = 0; i < f.n; i++) {
    const [x, y] = spot(f, i),
      near = Math.hypot(x - X, y - Y)
    if (near < d) {
      d = near
      best = i
    }
  }

  if (best < 0) return inspectRoad(f, view.x + X / view.s, view.y + Y / view.s)
  const kind = f.kind[best],
    road = sim.geo.roads[f.road[best]],
    where =
      line('Road', esc(road.name)) +
      line('Vehicles on this section', fmt(f.road.reduce((n, r) => n + (r === f.road[best]), 0)))
  if (kind !== HOUSEHOLD)
    return pop(
      kind === FLEET ? 'Bus or van' : 'Through traffic',
      where + (kind === FLEET ? btn('Vehicle schedule', 'go(3)') : '<p class=note>Not included in people at risk.</p>')
    )
  const h = await studio('vehicle', {run: sim.segs.findLast(g => g.start <= t).run, vehicle: f.id[best]}),
    v = h?.vehicles.find(v => v.vehicle === f.id[best])
  if (!v) return pop('Household vehicle', where)
  const out = h.persons.find(p => v.riders.includes(p.person))
  pop(
    'Household vehicle',
    line('Household', esc(short(h.household))) +
      line('Occupants', v.riders.length) +
      where +
      line(
        'Reaches safety',
        out?.accepted_s == null ? 'Not within ' + C.horizonS / 60 + ' min' : clock(out.accepted_s)
      ) +
      btn('View household', `follow('${esc(h.household)}')`)
  )
}

/** the street under the pointer if there is one */
function inspectRoad(f, x, y) {
  let best = -1,
    d = 9 / view.s
  sim.geo.roads.forEach((r, i) => {
    for (let k = 1; k < r.line.length; k++) {
      const a = r.line[k - 1],
        b = r.line[k],
        dx = b[0] - a[0],
        dy = b[1] - a[1],
        u = Math.max(0, Math.min(1, ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy || 1))),
        near = Math.hypot(a[0] + u * dx - x, a[1] + u * dy - y)
      if (near < d) {
        d = near
        best = i
      }
    }
  })
  if (best < 0) return
  const r = sim.geo.roads[best],
    same = sim.geo.roads.map((q, i) => (q.id.slice(0, -1) === r.id.slice(0, -1) ? i : -1)).filter(i => i >= 0),
    shut = same.every(i => f.closed.includes(i))
  pop(
    esc(r.name),
    line('Section length', fmt(r.length) + ' m') +
      line('Lanes in this direction', r.lanes) +
      line('Vehicles on section', fmt(f.road.reduce((n, q) => n + same.includes(q), 0))) +
      (shut ? line('Status', '<b class=x>Closed</b>') : btn('Close section at current time', `blockRoadAt(${best})`))
  )
}
function blockRoadAt(road) {
  modal.close()
  happen({at: minute(), trouble: {kind: 'road_blocked', road}})
}

/** when fire first touches each street according to the engine */
async function roads() {
  if (!sim?.info) return toast('Run a simulation first.')
  const spread = await withScenario('load', sim.s, info => lco('fire_progression', {scenario: info.handle}))
  const by = new Map()
  for (const r of spread.roads) {
    const n = sim.geo.roads[r.road].name
    const v = by.get(n) || []
    v.push(r.first_observed_s)
    by.set(n, v)
  }
  const sections = n => sim.geo.roads.filter(r => r.name === n).length
  const rows = [...by]
    .map(([n, v]) => [esc(n), Math.min(...v) / 60, Math.max(...v) / 60, `${v.length} of ${sections(n)}`])
    .sort((a, b) => a[1] - b[1])
    .map(([n, a, b, c]) => [n, a + ' min', b + ' min', c])
  pop(
    'Road closures',
    rows.length
      ? table(['Road', 'First closure', 'Last closure', 'Sections closed'], rows) +
          `<p class=note>Minutes after start. Closures caused by the fire perimeter.${
            sim.events.length ? ' Added disruptions are not included.' : ''
          }</p>`
      : '<p>The fire perimeter does not reach a road in this scenario.</p>'
  )
}

function ranges() {
  const n = runs,
    seed = S.seed
  const x = result(
    'ranges',
    settingsKey() + n,
    (task, s) =>
      withScenario('load', s, info =>
        job({kind: 'ensemble', scenario: info.handle, seeds: {start: seed, end: seed + n}}, task)
      ),
    showRanges
  )
  pop('Clearance uncertainty', x.state === 'done' ? rangesHtml(x.value.stats) : busy(x, `Simulating ${n} runs`))
  if (x.state === 'running') watch(x)
}
/** keep an open dialog in step with a running result */
async function watch(x) {
  while (x.state === 'running') await sleep(200)
  if (modal.open && $('heading').textContent === 'Clearance uncertainty' && x.state !== 'done')
    $('content').innerHTML = busy(x, '')
}
function showRanges(v) {
  if (modal.open && $('heading').textContent === 'Clearance uncertainty') $('content').innerHTML = rangesHtml(v.stats)
}
function rangesHtml(s) {
  const span = (v, f) => (v.p05 == null ? 'Not reached' : f(v.p05) + ' – ' + f(v.p95))
  return (
    line('Runs', `${s.seeds.end - s.seeds.start}, seeds ${s.seeds.start}–${s.seeds.end - 1}`) +
    line('Reached safety by deadline, 5th–95th percentile', span(s.accepted_by_deadline, fmt)) +
    line('Median', `${fmt(s.accepted_by_deadline.p50)} of ${fmt(s.persons_total)}`) +
    line(
      'All household vehicles cleared, 5th–95th percentile',
      s.civilian_clearance_s.undefined
        ? `Not within ${C.horizonS / 60} min in ${s.civilian_clearance_s.undefined} runs`
        : span(s.civilian_clearance_s, mins)
    ) +
    line('Unserved transportation requests, people', span(s.assistance_unresolved, fmt)) +
    line('Runs with gridlock', `${s.gridlock.events} of ${s.gridlock.runs}`) +
    '<p class=note>Random variation only. Fire, roads and households are fixed, so actual uncertainty is larger.</p>'
  )
}

const TROUBLES = ['Van unavailable', 'Road closed', 'Wind shift', 'Bus delayed', 'Notification delayed']
function disrupt() {
  pop(
    'Add disruption',
    join(TROUBLES.map((v, i) => line(v, btn('Add', 'addEvent(' + i + ')')))) +
      `<p class=note>Takes effect at ${clock(minute())}, ${Math.floor(t / 60)} min after start.</p>`
  )
}
function addEvent(i) {
  const at = minute()
  if (i === 1) return blockRoad()
  modal.close()
  if (i === 2) {
    if (sim?.state !== 'done') return toast('The simulation is still running.')
    // the fire is part of the scenario
    // so this one is a new run up to now and not a branch
    const min = Math.max(1, Math.round(at / 60)),
      now = EXPLAIN.windAt(sim.s, min)
    return form(`Wind shift at ${min} min`, [['Wind from, degrees', EXPLAIN.bearing(now + 90), 0, 360]], a => {
      if (EXPLAIN.sameWind(now, a[0])) return toast(`The wind already blows from ${windName(now)}.`)
      if (min * 60 >= C.horizonS) return toast('The simulated period has ended.')
      simulateAfterShift(
        {...sim.s, laterShifts: [...sim.s.laterShifts, {min, angle: EXPLAIN.bearing(a[0])}]},
        sim.events
      )
    })
  }
  happen({at, trouble: {kind: ['van_out', , , 'bus_late', 'notice_late'][i]}})
}
async function simulateAfterShift(s, events) {
  stop()
  const x = simulate(s, events)
  sim.restored = true
  await x
}
/** the frame at the slider with a fetch if necessary */
async function frameNow() {
  const w = sim?.geo && peek(t)
  if (w) await w
  return frameAt(t)
}
async function blockRoad() {
  if (sim?.state !== 'done') return toast('The simulation is still running.')
  const load = new Map(),
    f = await frameNow()
  sim.geo.roads.forEach(r => load.has(r.name) || load.set(r.name, 0))
  f?.road.forEach(r => load.set(sim.geo.roads[r].name, load.get(sim.geo.roads[r].name) + 1))
  const names = [...load].filter(([n]) => !/^Unnamed/.test(n)).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
  pop(
    'Close a road',
    `<label class=line>Road <select id=which>${
      join(names.map(([n, v]) => `<option value="${esc(n)}">${esc(n)} (${plural(v, 'vehicle')})</option>`))
    }</select></label><p class=note>Closes the section with the most vehicles at the current time, in both directions, until the end of the simulation. To close another section, select it on the map.</p>${
      btn('Close road', 'blockIt(which.value)', 'primary')
    }`
  )
}
async function blockIt(name) {
  const f = await frameNow(),
    n = new Map()
  f?.road.forEach(r => n.set(r, (n.get(r) || 0) + 1))
  const road = sim.geo.roads.map((r, i) => [i, r.name === name ? n.get(i) || 0 : -1]).sort((a, b) => b[1] - a[1])[0][0]
  modal.close()
  happen({at: minute(), trouble: {kind: 'road_blocked', road}})
}

function fork() {
  if (sim?.state !== 'done') return toast('The simulation is still running.')
  branch.push({t, sim: {...sim}, settings: structuredClone(S), scenario})
  toast(`Snapshot ${branch.length} saved at ${clock(t)}`)
  render()
}
function branches() {
  pop(
    'Snapshots',
    branch
      .map((b, i) =>
        line(
          `Snapshot ${i + 1}, ${Math.floor(b.t / 60)} min${
            b.sim.events.length ? ', ' + esc(b.sim.events.map(e => e.name).join(', ')) : ''
          }<br><small>${
            fmt(b.sim.summary.persons.accepted_by_deadline)
          } reached safety by deadline</small>`,
          btn('Restore', 'restore(' + i + ')') +
            ' ' +
            btn(icon('close'), 'drop(' + i + ')', '', 'aria-label="Delete snapshot" title="Delete snapshot"')
        )
      )
      .join('') || '<p>No snapshots saved.</p>'
  )
}
function drop(i) {
  branch.splice(i, 1)
  sweep()
  render()
  branches()
}
function restore(i) {
  const b = branch[i]
  simToken++
  sim = {...b.sim, restored: true}
  S = structuredClone(b.settings)
  scenario = b.scenario
  t = b.t
  go(1)
  preview()
  sweep()
}

document.addEventListener('keydown', e => {
  if (e.key !== 'Escape' || modal.open) return
  if (tool) choose(tool)
  else if (layersOpen) toggleLayers()
})
// scrolling the panel over a focused number would change it
document.addEventListener(
  'wheel',
  e => {
    if (e.target.type === 'number') e.target.blur()
  },
  {passive: true, capture: true}
)

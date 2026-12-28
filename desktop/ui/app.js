// state and small helpers plus the dialogs and scenario controls
// numbers on screen come from rust and the page only formats them
'use strict'

const $ = id => document.getElementById(id),
  nav = $('nav'),
  app = $('app'),
  modal = $('modal')
const pages = ['Scenario', 'Simulation', 'Household', 'Transportation', 'Stress Test', 'Improve Plan', 'Reports']
const join = a => a.join('')
const fmt = n => (n == null ? '—' : Math.round(n).toLocaleString('en-US'))
const money = n => '$' + fmt(n)
const mins = s => (s == null ? '—' : fmt(s / 60) + ' min')
const signed = n => (n == null ? '—' : (Math.round(n) > 0 ? '+' : Math.round(n) < 0 ? '−' : '') + fmt(Math.abs(n)))
/** a mean difference with one decimal where rounding would hide its sign or size */
const change = n =>
  n == null ? '—' : Math.abs(n) >= 9.95 ? signed(n) : (n > 0.049 ? '+' : n < -0.049 ? '−' : '') + Math.abs(n).toFixed(1)
const share = (a, b) => (b ? Math.round((a / b) * 100) + '%' : '—')
const plural = (n, one, many = one + 's') => fmt(n) + ' ' + (n === 1 ? one : many)

const esc = s =>
  String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;').replaceAll('>', '&gt;')
const btn = (label, action, c = 'soft', more = '') =>
  `<button class="${c}" onclick="${action}" ${more}>${label}</button>`
const line = (a, b) => `<div class=line><span>${a}</span><strong>${b}</strong></div>`
const metrics = a =>
  '<div class=metrics>' + join(a.map(([v, k]) => `<div><span>${k}</span><strong>${v}</strong></div>`)) + '</div>'
const table = (h, a) =>
  `<div class=scroll><table><thead><tr>${
    join(h.map(v => '<th>' + v + '</th>'))
  }</tr></thead><tbody>${
    join(a.map(r => '<tr>' + join(r.map(v => '<td>' + v + '</td>')) + '</tr>'))
  }</tbody></table></div>`
const bar = n => `<div class=progress><i style="width:${Math.max(0, Math.min(100, n || 0))}%"></i></div>`
const sel = (a, v, change, more = '') =>
  `<select onchange="${change}" ${more}>${join(a.map((x, i) => `<option ${i === v ? 'selected' : ''}>${esc(x)}</option>`))}</select>`
const pageTitle = (title, actions = '') =>
  `<div class=top><div><h1>${title}</h1></div><div class=flex>${actions}</div></div>`

const ICONS = {
  play: '<path d="M5 3.2v9.6l8-4.8z" fill="currentColor" stroke-linejoin="round"/>',
  pause: '<path d="M5.5 3.5v9M10.5 3.5v9" stroke-width="2.4"/>',
  start: '<path d="M4 3.5v9M12.5 3.8 6.8 8l5.7 4.2z"/>',
  ignition:
    '<circle cx="8" cy="8" r="2.2" fill="currentColor"/><circle cx="8" cy="8" r="5"/><path d="M8 1v2M8 13v2M1 8h2M13 8h2"/>',
  perimeter:
    '<path d="M3 5.2 8.6 2.6l4.8 4-1.8 6-7 .4z"/><g fill="currentColor" stroke="none"><circle cx="3" cy="5.2" r="1.4"/><circle cx="8.6" cy="2.6" r="1.4"/><circle cx="13.4" cy="6.6" r="1.4"/><circle cx="11.6" cy="12.6" r="1.4"/><circle cx="4.6" cy="13" r="1.4"/></g>',
  spot: '<circle cx="6.4" cy="9.4" r="3.6"/><circle cx="12.6" cy="4" r="1.5" fill="currentColor"/>',
  layers: '<path d="m8 2 6 3.2-6 3.2-6-3.2zM2.6 8.3 8 11.2l5.4-2.9M2.6 11 8 13.9l5.4-2.9"/>',
  plus: '<path d="M8 3v10M3 8h10"/>',
  minus: '<path d="M3 8h10"/>',
  recenter:
    '<path d="M2.5 5.5v-3h3M10.5 2.5h3v3M13.5 10.5v3h-3M5.5 13.5h-3v-3"/><circle cx="8" cy="8" r="1.6" fill="currentColor"/>',
  info: '<circle cx="8" cy="8" r="6"/><path d="M8 7.4v3.6M8 5v.1"/>',
  reset: '<path d="M3 8a5 5 0 1 0 1.6-3.7M3 2.6v2.6h2.6"/>',
  close: '<path d="m4 4 8 8M12 4l-8 8"/>',
  chevron: '<path d="m4.5 6.5 3.5 3.5 3.5-3.5"/>',
  wind: '<path d="M8 13V3M4.6 6.4 8 3l3.4 3.4"/>',
  home: '<path d="M2.8 7.6 8 3l5.2 4.6M4.4 6.6v6h7.2v-6"/>',
  shelter: '<path d="M8 3.6v8.8M3.6 8h8.8" stroke-width="2.2"/>',
  depot: '<rect x="3" y="4" width="10" height="7" rx="1.4"/><path d="M3 8h10M5.2 11v1.6M10.8 11v1.6"/>',
  staging: '<path d="M6 13V3.4h3.2a2.7 2.7 0 0 1 0 5.4H6"/>',
  school: '<path d="M2 6.4 8 3.6l6 2.8-6 2.8zM4.6 8v3.2c1.8 1.4 5 1.4 6.8 0V8"/>',
  disruption: '<path d="M8 2.6 14 13H2zM8 6.6v3M8 11.2v.1"/>',
  snapshot: '<path d="M4 2.8h8v10.4l-4-2.8-4 2.8z"/>',
  edit: '<path d="m3 13 .6-2.8 7-7 2.2 2.2-7 7z"/>'
}
const icon = (k, size = 16) =>
  `<svg class=ico width=${size} height=${size} viewBox="0 0 16 16" fill=none stroke=currentColor stroke-width=1.4 stroke-linecap=round stroke-linejoin=round aria-hidden=true>${ICONS[k]}</svg>`
/** a row of the side panel with its name on the left and one control or value on the right */
const field = (label, control, tip = '') =>
  `<label class=field ${tip ? `title="${esc(tip)}"` : ''}><span>${label}</span>${control}</label>`
const fact = (label, value, tip = '', id = '') =>
  `<div class=field ${tip ? `title="${esc(tip)}"` : ''}><span>${label}</span><output ${id ? 'id=' + id : ''}>${value}</output></div>`
const LIMITS = {}
function number(k, label, min, max, unit = '', tip = '') {
  LIMITS[k] = [min, max, label]
  return field(
    label,
    `<span class=num><input type=number id=f-${k} inputmode=numeric min=${min} max=${max} step=1 value="${S[k]}" onchange="put('${k}',this)">${unit ? `<i>${unit}</i>` : ''}</span>`,
    tip
  )
}

const dirs = ['N', 'NE', 'E', 'SE', 'S', 'SW', 'W', 'NW'],
  DIRECTIONS = ['North', 'Northeast', 'East', 'Southeast', 'South', 'Southwest', 'West', 'Northwest'],
  times = ['2:00 AM', '2:00 PM', '5:00 PM']
// constants and engine info
// then the settings and the last ones the engine accepted
let C, INFO, S, good
let PLACE = null
let page = 0,
  scenario = 0,
  runs = 40,
  tool = '',
  more = false,
  toastTimer
let pv = null

/** wall clock s seconds after the start of the simulation */
function clock(s) {
  const n = ((Math.floor([120, 840, 1020][S.time] + s / 60) % 1440) + 1440) % 1440
  return (Math.floor(n / 60) % 12 || 12) + ':' + String(n % 60).padStart(2, '0') + (n < 720 ? ' AM' : ' PM')
}

async function boot() {
  $('info').innerHTML = icon('info', 17)
  $('close').innerHTML = icon('close')
  window.addEventListener('unhandledrejection', e => {
    if (e.reason?.code !== 'cancelled') toast(says(e.reason))
  })
  try {
    [C, INFO] = await Promise.all([studio('catalogue'), lco('engine_info')])
  } catch (e) {
    app.innerHTML = `<div class=wrap><h1>The simulation engine did not start</h1><p>${esc(says(e))}</p></div>`
    return
  }
  await openPlace(C.home)
  await listDownloads()
}

const titles = () => [
  PLACE.ignitionName === 'Ignition' ? 'Wildfire' : PLACE.ignitionName + ' wildfire',
  'Overnight wildfire',
  'Evening peak wildfire'
]
const area = km => `${km} × ${+(km / 1.6).toFixed(1)} km`
const COUNTY = 'Los Angeles County',
  inCalifornia = p => /\bCalifornia\b/.test(p.detail)
const isBundled = id => C.bundled.some(p => p.id === id)
let downloads = []
async function listDownloads() {
  downloads = (await studio('places')).filter(p => !isBundled(p.id))
  if ($('area-select')) $('area-select').innerHTML = areaOptions()
}
function areaOptions() {
  const by = (a, b) => a.name.localeCompare(b.name),
    group = (label, all, name = p => p.name) =>
      all.length
        ? `<optgroup label="${label}">${
          join(all.sort(by).map(p => `<option value="${esc(p.id)}" ${p.id === PLACE.id ? 'selected' : ''}>${esc(name(p))}</option>`))
        }</optgroup>`
        : ''
  const local = p => p.detail.startsWith(COUNTY)
  return (
    group(COUNTY, C.bundled.filter(local)) +
    group(
      'Other California areas',
      C.bundled.filter(p => !local(p)),
      p => `${p.name}, ${p.detail.split(',')[0]}`
    ) +
    group('Downloaded areas', [...downloads], p => `${p.name} (${area(p.widthKm)})`) +
    '<option value="">Search for another area…</option>'
  )
}
/** the study area and the scenario in it */
const areaSelect = () =>
  `<div class="scenario areas"><span>Study area<small>${esc(areaName())}</small></span><select id=area-select aria-label="Study area" onchange="pickArea(this.value)">${areaOptions()}</select></div>`
async function pickArea(id) {
  if (!id) {
    $('area-select').innerHTML = areaOptions()
    return community()
  }
  const el = $('area-select')
  el.disabled = true
  $('viewport')?.insertAdjacentHTML?.('beforeend', '<div class=hint role=status>Loading map…</div>')
  try {
    await openPlace(id)
  } catch (e) {
    toast(says(e))
    render()
  }
}
async function openPlace(id) {
  await usePlace(await studio('place', {id}))
}
/** switch to another area where nothing computed for the old one applies */
async function usePlace(info) {
  const pic = await studio('picture', {id: info.id})
  stop()
  simToken++
  slots.forEach(x => {
    x.stop = true
    x.drop?.()
  })
  slots.clear()
  geometries.clear()
  minis.clear()
  sim = null
  branch = []
  pv = null
  t = 0
  scenario = 0
  tool = ''
  drawn = ''
  view = null
  spotted = ''
  sweep()

  PLACE = info
  Object.assign(C, {
    projects: info.projects,
    strategies: info.strategies,
    facilities: info.facilities,
    exits: info.exits
  })
  MAP = readMap(pic)
  S = structuredClone(info.defaults)
  good = structuredClone(S)
  hh = C.followed[0]
  go(0)
  await preview()
}

let hits = [],
  adding = false
async function community() {
  pop(
    'Add a study area',
    `<form id=find class=find><input type=search id=query required maxlength=120 placeholder="Town, address or coordinates" aria-label="Search for a place"><button class="dark">Search</button></form><label class=line>Extent ${
      sel(C.widthsKm.map(area), 1, '', 'id=width')
    }</label><div id=found></div><section><h3>Downloaded areas</h3><div id=saved><small>Loading…</small></div></section><p class=note>Search text is sent to OpenStreetMap Nominatim. New areas are downloaded from OpenStreetMap and public terrain tiles, then stored on this Mac for offline use.</p>`
  )
  $('find').onsubmit = async e => {
    e.preventDefault()
    $('found').innerHTML = '<small>Searching…</small>'
    try {
      hits = await studio('search', {text: $('query').value})
      if ($('found'))
        $('found').innerHTML =
          hits
            .map(
              (h, i) =>
                `<div class=line><span><b>${esc(h.name)}</b><br><small>${esc(h.detail)}</small></span>${
                  btn('Open', 'addPlace(' + i + ')')
                }</div>`
            )
            .join('') || '<p>No results. Include the region or country.</p>'
    } catch (err) {
      if ($('found')) $('found').innerHTML = `<p class=bad>${esc(says(err))}</p>`
    }
  }

  await listDownloads()
  if ($('saved'))
    $('saved').innerHTML = !downloads.length
      ? '<small>None</small>'
      : join(
          downloads.map(
            p =>
              `<div class=line><span><b>${esc(p.name)}</b> <small>${area(p.widthKm)}</small><br><small>${esc(p.detail)}</small></span><span>${
                p.id === PLACE?.id ? '<small>Current</small>' : btn('Open', `chooseSaved('${esc(p.id)}')`)
              }${
                p.id === PLACE?.id
                  ? ''
                  : ' '
                    + btn(
                      icon('close'),
                      `forgetPlace('${esc(p.id)}')`,
                      'soft',
                      'aria-label="Remove from this Mac" title="Remove from this Mac"'
                    )
              }</span></div>`
          )
        )
}
async function chooseSaved(id) {
  $('content').innerHTML = '<p>Loading map data…</p>'
  try {
    await openPlace(id)
  } catch (e) {
    toast(says(e))
    community()
  }
}
async function forgetPlace(id) {
  await studio('forget_place', {id})
  community()
}
async function addPlace(i) {
  if (adding) return
  adding = true
  const hit = hits[i],
    widthKm = C.widthsKm[$('width').selectedIndex]
  pop(
    esc(hit.name),
    `<p id=step>Starting…</p>${bar(0)}<p class=note>Extent ${area(widthKm)}. Typical download time is 10 to 60 seconds.</p>`
  )
  let n = 0
  const watch = setInterval(async () => {
    const step = await studio('add_step').catch(() => '')
    if (!$('step') || !step) return
    if ($('step').textContent !== step + '…') {
      $('step').textContent = step + '…'
      n++
    }
    const el = $('content').querySelector('.progress i')
    if (el) el.style.width = Math.min(95, n * 18) + '%'
  }, 300)

  try {
    await usePlace(await studio('add_place', {hit, widthKm}))
    await listDownloads()
  } catch (e) {
    pop(
      esc(hit.name),
      `<p class=bad>${esc(says(e))}</p>${
        btn('Try again', 'addPlace(' + i + ')')
      } ${btn('Back', 'community()')}<select id=width hidden>${
        join(C.widthsKm.map(w => `<option ${w === widthKm ? 'selected' : ''}>${w}</option>`))
      }</select>`
    )
  }
  clearInterval(watch)
  adding = false
}

const says = e => e?.message || String(e)
function pop(title, html) {
  $('heading').innerHTML = title
  $('content').innerHTML = html
  if (!modal.open) modal.showModal()
  paintMinis(modal)
}
function toast(s) {
  $('msg').textContent = s
  $('msg').hidden = false
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => ($('msg').hidden = true), 2800 + s.length * 30)
}
/** names of the sites that are not on the map and were placed by the app */
const madeUp = () => [
  ...PLACE.facilities.filter(f => !f.mapped).map(f => f.name),
  ...[...PLACE.schools, PLACE.shelter, PLACE.depot, PLACE.park].filter(x => !x.mapped).map(x => x.name),
  'Evacuation center'
]
const homesText = () =>
  PLACE.homesInvented
    ? `${fmt(PLACE.homes)}, placed along streets where building data is missing`
    : `${fmt(PLACE.homes)} estimated from mapped buildings${
      PLACE.homesLeftOut ? `; ${fmt(PLACE.homesLeftOut)} without street access are excluded` : ''
    }`

/** everything about sources and assumptions and limits in one dialog
 *  parts holds the html of each section by its title */
function modelInfo(parts) {
  pop(
    'Model information',
    `<div class=info>${
      line('Status', 'Planning simulation, not for live evacuation decisions')
    }${
      join(Object.entries(parts).map(([k, v]) => `<details name=info><summary>${k}${icon('chevron')}</summary><div>${v}</div></details>`))
    }</div>`
  )
}
const VALIDATION = () =>
  line('Results in this application', 'Simulated') +
  line('Observed data', 'Used only in the comparison below') +
  line('Comparison with observed traffic', '<span class=x>Accuracy targets not met</span>') +
  '<p class=note>Five public speed readings from the 2025 Palisades fire were compared with an earlier version of the traffic engine. Mean error was 18.1 mph at the four points that could be scored; a constant estimate of 10 mph has a mean error of 1.6 mph.</p>' +
  line('Comparison with the SUMO traffic simulator', '30 of 35 measures within tolerance') +
  '<p class=note>Earlier version of the traffic engine. All five differences are at merges, where Ember clears traffic too quickly.</p>' +
  line('Engine version', esc(INFO.engine_version))
const LIMITS_TEXT = more =>
  `<ul>${
    join([INFO.disclaimer, 'Not calibrated to an actual evacuation. Differences between plans are properties of the model.', ...more].map(
      t => `<li>${esc(t)}</li>`
    ))
  }</ul>`

function help() {
  if (small()) return smallDetails()
  const c = pv?.counts,
    home = PLACE.id === C.home
  modelInfo({
    'Data sources':
      line('Streets, buildings, land cover, facilities', 'OpenStreetMap') +
      line('Downloaded', esc(PLACE.fetched)) +
      line('Terrain', 'Terrain Tiles') +
      line('Census data', 'None') +
      line('Live incident data', 'None') +
      '<p class=note>Map data © OpenStreetMap contributors, available under the Open Database License (openstreetmap.org/copyright). Terrain Tiles by Mapzen, with data from USGS 3DEP, SRTM, GMTED2010, ETOPO1 and other public sources. Software licenses are included with the application.</p>',
    'Population assumptions':
      line('Population', 'Synthetic') +
      line('Homes', homesText()) +
      (c
        ? line('Residents', fmt(c.residents)) +
          line(`People in the area at ${times[S.time]}`, fmt(c.inArea)) +
          line('Households', fmt(c.households)) +
          line('Household vehicles', fmt(c.cars)) +
          line('At school', fmt(c.atSchool))
        : '') +
      '<p class=note>Households have one to five people in a fixed pattern. Occupancy and second vehicles are fixed shares for each start time. Alert, decision and preparation times are simulated from assumed ranges. Care facility staff are counted as people at risk, not as residents.</p>',
    'Fire spread assumptions':
      line('Spread model', 'Experimental, not calibrated') +
      line('Inputs', 'Wind, fuel moisture, terrain, land cover') +
      line('Spread rates', 'Example values') +
      line('Perimeter interval', '5 min') +
      line('Road closure', 'When the perimeter reaches the road') +
      `<p class=note>The wildfire is a modeled scenario, not a prediction. It is not a reconstruction of ${
        home ? 'the 2025 Eaton fire' : 'any past fire'
      }.</p>`,
    'Traffic assumptions':
      line('Lanes and speeds', 'Map tags, or typical values by road class') +
      line('Exit capacity', 'Derived from road class, lanes and junctions') +
      line('Through traffic', 'Counted as vehicles, not people') +
      line('Merging', 'No capacity loss') +
      '<p class=note>Vehicles that block each other in a closed loop do not clear. Crashes and breakdowns are not modeled.</p>',
    'Transportation assumptions':
      line('Households without a driver', '4 in 5 ride with a neighbor') +
      (c
        ? line('Riding with a neighbor', plural(c.guests, 'person', 'people')) +
          line('Requiring a van or bus', plural(c.ridePeople, 'person', 'people'))
        : '') +
      line('Driver availability', '7 in 8 from 5 min, others from 21 min') +
      line('Care facility residents and requests', 'Synthetic') +
      line('Intervention costs and effects', 'Example values') +
      line('Locations placed by the application', esc(madeUp().join(', '))),
    'Model validation': VALIDATION() + line('This study area', 'Not compared with observations'),
    Limitations: LIMITS_TEXT([
      'Uncertainty ranges cover random variation in response times only. The fire, road network and households are fixed, so actual uncertainty is larger.',
      'The clearance bound is an upper limit. It can rule a plan out but does not show that a plan works.',
      'Possible exposure means a position inside the modeled perimeter. It is not an injury estimate.'
    ])
  })
}
function form(title, fields, save) {
  pop(
    title,
    '<form id=fields>' +
      join(
        fields.map(([k, v, min = 0, max = 99999]) => {
          const type =
            typeof v === 'number' ? 'number' : typeof v === 'boolean' ? 'checkbox' : k === 'Date' ? 'date' : 'text'
          return `<label class=line>${esc(k)}<input ${
            type === 'checkbox' ? (v ? 'checked' : '') : 'required value="' + esc(v) + '"'
          } type="${type}" min="${min}" max="${max}" maxlength=80></label>`
        })
      ) +
      '<button class=primary>Apply</button></form>'
  )
  $('fields').onsubmit = e => {
    e.preventDefault()
    const values = [...e.target.querySelectorAll('input')].map(el =>
      el.type === 'checkbox' ? el.checked : el.type === 'number' ? +el.value : el.value.trim()
    )
    modal.close()
    save(values)
  }
}

let held = false,
  late = false
document.addEventListener('pointerdown', () => (held = true), true)
for (const e of ['pointerup', 'pointercancel'])
  document.addEventListener(
    e,
    () => {
      held = false
      if (late) setTimeout(refresh)
    },
    true
  )
/** redraw after a result arrived but never under a finger that is dragging something */
function refresh() {
  late = held
  if (!held) render()
}

function go(i) {
  stop()
  page = i
  modal.close()
  render()
  scrollTo(0, 0)
  halt()
  if (i === 1 && !sim && !small()) simulate()
}
let shownPage = ''
function render() {
  const back = focusKeeper(),
    was = shownPage,
    top = $('sidebody')?.scrollTop
  draw()
  if (was === shownPage && top && $('sidebody')) $('sidebody').scrollTop = top
  back()
}

/**
 * drawing replaces every control
 * the one the keyboard is on is found again by what it does
 * otherwise people would tab through the whole page after each step
 */
function focusKeeper() {
  const e = document.activeElement,
    root = e?.closest?.('#nav,#app')
  if (!root) return () => {}
  const does = x => [x.tagName, x.id, ...['onclick', 'onchange', 'oninput'].map(k => x.getAttribute(k) || '')].join('|')
  const like = () => [...root.querySelectorAll(e.tagName)].filter(x => does(x) === does(e)),
    n = like().indexOf(e)
  return () => {
    const all = like()
    ;(all[n] || all[0])?.focus({preventScroll: true})
  }
}

/** pages that are a side panel next to a map or a network diagram */
const workspace = () => (small() ? smallWorkspace() : page < 2)
function draw() {
  const off = small() ? UNSUPPORTED[exercise] : {}
  shownPage = exercise + page
  nav.innerHTML = join(
    pages.map((s, i) =>
      btn(
        s,
        'go(' + i + ')',
        (i === page ? 'active' : '') + (off[i] ? ' off' : ''),
        (i === page ? 'aria-current=page' : '') + (off[i] ? ` title="${esc(off[i])}"` : '')
      )
    )
  )
  app.className = workspace() ? 'map' : ''
  if (small()) {
    app.innerHTML = workspace() ? smallPage() : '<div class=wrap>' + smallPage() + '</div>'
    return
  }
  app.innerHTML =
    page < 2 ? mapPage() : '<div class=wrap>' + [, , house, transport, stress, planner, report][page]() + '</div>'
  if (page < 2) bindMap()
  else paintMinis(app)
}

/** every scenario there is by what it is used for */
function scenarioSelect() {
  const option = (value, name, on) => `<option value="${value}" ${on ? 'selected' : ''}>${esc(name)}</option>`
  return `<select id=scenario-select class=wide aria-label=Scenario onchange="pickScenario(this.value)"><optgroup label="Wildfire scenarios">${
    join(titles().map((n, i) => option('town:' + i, `${PLACE.name} — ${n}`, !small() && i === scenario)))
  }</optgroup><optgroup label="Example scenarios">${
    join(EXERCISES.map((e, i) => (e.id === 'town' ? '' : option('example:' + i, e.name, e.id === exercise))))
  }</optgroup></select>`
}
function pickScenario(value) {
  const [kind, i] = value.split(':')
  if (kind === 'example') return chooseExercise(+i)
  const same = +i === scenario
  if (small()) chooseExercise(EXERCISES.findIndex(e => e.id === 'town'))
  if (!same) preset(+i)
}

let asking = false,
  askAgain = false
/** send the settings to rust and show what they mean
 *  refused settings are taken back */
async function preview() {
  if (asking) {
    askAgain = true
    return
  }
  asking = true
  const sent = structuredClone(S)
  try {
    pv = await studio('preview', sent)
    good = sent
  } catch (e) {
    toast(says(e))
    if (!askAgain) {
      S = structuredClone(good)
      refresh()
    }
  }

  asking = false
  if (askAgain) {
    askAgain = false
    return preview()
  }
  if (page === 5 && !small()) refresh()
  if (page === 0 && !small()) {
    showCounts()
    showIgnition()
    if ($('notes')) $('notes').textContent = pv.notes.join(' ')
    paint()
  }
}
/** change settings then redraw and let rust work out the consequences */
function set(change) {
  Object.assign(S, change)
  render()
  preview()
}

/** one number of the side panel
 *  nothing is drawn again so the keyboard can move on to the next field */
function put(k, el) {
  const [min, max, label] = LIMITS[k],
    typed = Math.round(+el.value),
    v = el.value === '' || !Number.isFinite(typed) ? S[k] : Math.max(min, Math.min(max, typed))
  if (typed !== v && el.value !== '') toast(`${label}: enter a value from ${fmt(min)} to ${fmt(max)}`)
  el.value = v
  if (S[k] === v) return
  S[k] = v
  if (k === 'people' && S.need > v) {
    S.need = v
    if ($('f-need')) $('f-need').value = v
  }
  preview()
}
/** opens the further settings of the side panel */
function config() {
  more = true
  if (page || small()) return go(0)
  render()
  $('additional')?.scrollIntoView?.({block: 'start'})
}
function fleet() {
  form(
    'Fleet',
    [
      ['Buses', S.buses, 0, 100],
      ['Accessible vans', S.vans, 0, 100],
      ['Drivers', S.drivers, 0, 200]
    ],
    a => set({buses: a[0], vans: a[1], drivers: a[2]})
  )
}
function preset(i) {
  scenario = i
  tool = ''
  const d = PLACE.defaults,
    [time, dir, wind, fuel, shift] = [
      [1, d.dir, 38, 6, 0],
      [0, d.dir, 25, 10, 40],
      [2, (d.dir + 7) % 8, 42, 5, 0]
    ][i]
  set({
    title: i ? titles()[i] + ' near ' + PLACE.name : d.title,
    time,
    dir,
    wind,
    fuel,
    shift,
    shiftAngle: EXPLAIN.bearing(dir * 45 + 90),
    laterShifts: [],
    points: i === 2 ? [d.points[0], PLACE.second] : [d.points[0]],
    poly: []
  })
}

const TOOLS = ['Ignition', 'Perimeter', 'Spot fire'],
  HINTS = {
    Ignition: 'Click the map to place the ignition point',
    Perimeter: 'Draw on the map, or click three or more points',
    'Spot fire': 'Click the map to add a spot fire'
  }
let polyBefore = null
function choose(v) {
  const was = tool
  if (was === 'Perimeter' && S.poly.length < 3 && polyBefore) S.poly = polyBefore
  tool = tool === v ? '' : v
  if (tool === 'Perimeter') {
    polyBefore = S.poly
    S.poly = []
  }
  render()
  if (was === 'Perimeter') preview()
}
const vehicles = c =>
  c ? fmt(S.vans + S.buses - c.undrivenVans - c.undrivenBuses) + ' of ' + fmt(S.vans + S.buses) : '—'
/** inputs of the scenario that are known before anything is simulated */
function footerHtml() {
  const c = pv?.counts
  return join(
    [
      [fmt(c?.inArea), 'People at risk', 'People in the area at the start of the simulation'],
      [fmt(c?.cars), 'Household vehicles', 'Household vehicles with a driver'],
      [fmt(c?.ridePeople), 'Requiring transportation', 'People who need a van or bus'],
      [fmt(MAP?.buildings), 'Mapped buildings', 'Building footprints in the study area, from OpenStreetMap'],
      [C.deadlineS / 60 + ' min', 'Clearance deadline', 'Minutes after the start of the simulation']
    ].map(([v, k, tip]) => `<div title="${tip}"><strong>${v}</strong><span>${k}</span></div>`)
  )
}
function showCounts() {
  if ($('counts')) $('counts').innerHTML = footerHtml()
  if ($('staffed')) $('staffed').textContent = vehicles(pv?.counts)
}

let spotted = '' // where the main ignition is in degrees
const degrees = ([lon, lat]) =>
  `${Math.abs(lat).toFixed(4)}° ${lat < 0 ? 'S' : 'N'}, ${Math.abs(lon).toFixed(4)}° ${lon < 0 ? 'W' : 'E'}`
async function showIgnition() {
  const p = S.points[0],
    id = PLACE.id,
    [at] = await studio('lon_lat', {id, points: [p]})
  if (id !== PLACE.id || p !== S.points[0]) return
  spotted = degrees(at)
  if ($('ignition-at')) $('ignition-at').textContent = spotted
}

// results that take a while
// one slot per kind of result and it belongs to the settings it was computed from
// ask with other settings and the old work is cancelled and replaced
const slots = new Map()
const settingsKey = (...without) =>
  JSON.stringify({...S, ...Object.fromEntries(['title', ...without].map(k => [k, 0]))})

function result(slot, key, work, onDone) {
  let x = slots.get(slot)
  if (x && x.key === key) return x
  if (x) {
    x.stop = true
    x.drop?.()
  }
  x = {slot, key, state: 'running', done: 0, total: 0, stop: false, tell: () => progress(x)}
  slots.set(slot, x)
  work(x, structuredClone(S))
    .then(
      v => {
        x.value = v
        x.state = 'done'
        onDone?.(v, x)
      },
      e => {
        x.error = e
        x.state = e?.code === 'cancelled' ? 'cancelled' : 'failed'
      }
    )
    .then(() => {
      if (slots.get(slot) === x) refresh()
      else x.drop?.()
    })
  return x
}
/** the current result of a slot if it still belongs to these settings */
const known = (slot, key) => {
  const x = slots.get(slot)
  return x && x.key === key && x.state === 'done' ? x.value : null
}

function progress(x) {
  const el = $('busy-' + x.slot)
  if (el) el.innerHTML = progressHtml(x)
}
const progressHtml = x =>
  (x.total ? bar((x.done / x.total) * 100) : '') +
  `<small>${x.total ? fmt(x.done) + ' of ' + fmt(x.total) + ' ' + (x.unit || 'runs') : 'Working…'}</small>`
/** stands in for a missing result: still running or cancelled or failed */
function busy(x, what) {
  if (x.state === 'running')
    return `<div class=busy><div class=line><span>${what}</span>${
      btn('Cancel', `cancel('${x.slot}')`, 'smallbtn')
    }</div><div id="busy-${x.slot}">${progressHtml(x)}</div></div>`
  if (x.state === 'cancelled')
    return `<div class=busy><div class=line><span>Cancelled</span>${btn('Restart', `retry('${x.slot}')`)}</div></div>`
  return `<div class=busy><p class=bad>${esc(says(x.error))}</p>${btn('Try again', `retry('${x.slot}')`)}</div>`
}
function cancel(slot) {
  const x = slots.get(slot)
  if (x) x.stop = true
}
function retry(slot) {
  slots.delete(slot)
  if (modal.open && slot === 'ranges') ranges()
  else render()
}

/** loads a scenario for as long as the use callback runs */
async function withScenario(operation, settings, use) {
  const r = await studio(operation, settings),
    info = r.info || r
  try {
    return await use(info)
  } finally {
    lco('release_scenario', {scenario: info.handle}).catch(() => {})
  }
}

const geometries = new Map()
/** streets and buildings of a scenario in map metres
 *  x runs east and y runs south */
async function geometry(info) {
  const g = await lco('get_geometry', {scenario: info.handle})
  if (geometries.has(g.geometry_id)) return geometries.get(g.geometry_id)
  const [cx, cy] = PLACE.corner,
    map = p => p && [p[0] - cx, cy - p[1]]
  const out = {
    roads: g.roads.map(r => {
      const line = r.line.map(map),
        at = [0]
      for (let i = 1; i < line.length; i++)
        at.push(at[i - 1] + Math.hypot(line[i][0] - line[i - 1][0], line[i][1] - line[i - 1][1]))
      return {id: r.id, name: r.name, line, at, length: r.length_m, lanes: r.lanes}
    }),
    places: new Map(g.buildings.map((b, i) => [b.id, {index: i, at: map(b.position), road: b.road}])),
    buildings: g.buildings.map(b => ({id: b.id, at: map(b.position), road: b.road})),
    // several roads can belong to one exit
    // exit-03-1 and exit-03-2 are both the third
    exits: C.exits.map(x => ({...x, roads: g.portals.filter(p => p.id.startsWith(x.id + '-')).map(p => p.road)}))
  }

  if (geometries.size > 4) geometries.clear()
  geometries.set(g.geometry_id, out)
  return out
}

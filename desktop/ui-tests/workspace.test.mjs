// what the app opens with and that every control of the workspace reaches the engine
// real pages and the real engine but no window
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import test, {after, before} from 'node:test'
import {fileURLToPath} from 'node:url'
import {openPage} from './page.mjs'

let p
const json = code => JSON.parse(p.run(`JSON.stringify(${code})`))
const settled = () => p.until('the preview', () => p.run('!asking && !!pv'))
/** types into a number field of the side panel like a person who leaves it afterwards */
const type = async (k, v) => { p.run(`put('${k}', {value: '${v}'})`); await settled() }
/** what the engine holds for the settings on screen */
const held = () => p.run("withScenario('load', S, info => lco('scenario_definition', {scenario: info.handle}))")

before(async () => { p = openPage(); p.run('boot()'); await p.until('the first page', () => p.run('!!S && !!pv')) })
after(() => p?.close())

test('a fresh launch opens the Altadena wildfire ready to run', () => {
  assert.deepEqual(json('[page, exercise, PLACE.id === C.home, scenario, modal.open]'), [0, 'town', true, 0, false])
  p.run('render()')
  const t = p.text()
  for (const want of ['Altadena, CA', 'Los Angeles County', 'Eaton Canyon wildfire', 'Set on map', 'Run simulation', '30,611 People at risk', '23,310 Mapped buildings', '90 min Clearance deadline']) assert.ok(t.includes(want), want)
  assert.deepEqual(json('[S.wind, S.dir, S.fuel, S.time, S.buses, S.vans, S.drivers, S.seed]'), [38, 2, 6, 1, 6, 8, 11, 1842])
  assert.equal(p.run('sim'), null, 'nothing is computed before it is asked for')
  assert.doesNotMatch(t, /Reached safety|evacuated|served/i)
})
test('no explanations, disclaimers or implementation details on any first view', async () => {
  const banned = /\.toml|\.rs\b|command line|scenarios\/|bundled|invented|illustrative|fictional|what this is|unsuitable|not a reconstruction|imagine|T\+\d|\bexercise\b|undefined|NaN/i
  for (const id of [2, 0, 1]) {
    p.run(`chooseExercise(${id})`)
    if (id < 2) await p.until('the inputs', () => p.run('!!factsOf()'))
    assert.doesNotMatch(p.text(), banned)
    assert.doesNotMatch(p.html(), /<p(?! id=notes)[^>]*>[^<]{60,}/, 'no paragraph on a first view')
  }
  p.run('chooseExercise(2)')
  const shell = readFileSync(fileURLToPath(new URL('../ui/index.html', import.meta.url)), 'utf8')
  assert.equal(shell.match(/Planning simulation/g).length, 1)
  assert.doesNotMatch(shell, /id="legal"|Unsuitable/)
})
test('model information holds all seven sections and the limits', async () => {
  for (const id of [2, 0, 1]) {
    p.run(`chooseExercise(${id})`)
    if (id < 2) await p.until('the inputs', () => p.run('!!factsOf()'))
    p.run('help()')
    const d = p.dialog()
    for (const s of ['Data sources', 'Population assumptions', 'Fire spread assumptions', 'Traffic assumptions', 'Transportation assumptions', 'Model validation', 'Limitations']) assert.ok(d.includes(s), s)
    assert.match(d, /Unsuitable for live evacuation decisions/)
    assert.match(d, /Results in this application Simulated.*Accuracy targets not met.*18\.1 mph/)
    p.run('modal.close()')
  }
  p.run('chooseExercise(2); help()')
  assert.match(p.dialog(), /not a prediction\. It is not a reconstruction of the 2025 Eaton fire/)
  p.run('modal.close()')
})

test('the scenario list has every scenario and choosing one opens it', async () => {
  const list = p.html().match(/<select id=scenario-select[\s\S]*?<\/select>/)[0]
  assert.deepEqual([...list.matchAll(/value="([^"]+)"/g)].map(m => m[1]), ['town:0', 'town:1', 'town:2', 'example:0', 'example:1'])
  assert.match(list, /Wildfire scenarios[\s\S]*Example scenarios[\s\S]*Neighborhood evacuation[\s\S]*Shared fleet assessment/)
  await type('wind', 33)
  for (const [value, id] of [['example:0', 'ride'], ['example:1', 'fleet'], ['town:0', 'town']]) { p.run(`pickScenario('${value}')`); assert.equal(p.run('exercise'), id) }
  assert.equal(p.run('S.wind'), 33, 'coming back keeps the settings')
  p.run("pickScenario('town:1')"); await settled()
  assert.deepEqual(json('[scenario, S.time, S.wind]'), [1, 0, 25])
  p.run("pickScenario('town:0')"); await settled()
  assert.deepEqual(json('[scenario, S.time, S.wind]'), [0, 1, 38])
})
test('the study area list has communities across Los Angeles County and California', () => {
  p.run('render()')
  const list = p.html().match(/<select id=area-select[\s\S]*?<\/select>/)[0], groups = Object.fromEntries([...list.matchAll(/<optgroup label="([^"]+)">([\s\S]*?)<\/optgroup>/g)].map(m => [m[1], [...m[2].matchAll(/<option[^>]*>([^<]+)/g)].map(x => x[1])]))
  assert.ok(groups['Los Angeles County'].length >= 10 && groups['Los Angeles County'].includes('Altadena') && groups['Los Angeles County'].includes('Malibu'))
  assert.ok(groups['Other California areas'].length >= 8 && groups['Other California areas'].includes('Paradise, Butte County'))
  assert.match(list, /value="altadena" selected/)
  assert.match(list, /Search for another area…/)
})
test('choosing another area opens its own map, fire and population', async () => {
  const home = json('[S.people, C.exits.length]')
  await p.run("pickArea('malibu')"); await settled()
  assert.deepEqual(json('[page, PLACE.name, S.place, scenario, modal.open]'), [0, 'Malibu', 'malibu', 0, false])
  assert.notDeepEqual(json('[S.people, C.exits.length]'), home)
  assert.match(p.text(), /Malibu, CA/)
  assert.doesNotMatch(p.html().replace(/<select id=area-select[\s\S]*?<\/select>/, ''), /Altadena|Eaton/)
  p.run('help()')
  assert.match(p.dialog(), /not a reconstruction of any past fire/)
  assert.doesNotMatch(p.dialog(), /Eaton/)
  const d = await held()
  assert.match(JSON.stringify(d), /malibu/i)
  await p.run('pickArea(C.home)'); await settled()
  assert.deepEqual(json('[S.people, C.exits.length]'), home)
})
test('saved areas can be opened again', async () => {
  const all = await p.run("studio('places')")
  assert.ok(all.some(q => q.id === p.run('C.home')))
  await p.run("pickArea('')")
  assert.equal(p.run('modal.open'), true, 'the last entry opens the search')
  assert.match(p.run("$('saved').innerHTML"), /None/)
  await p.run('chooseSaved(C.home)')
  await settled()
  assert.deepEqual(json('[page, PLACE.id === C.home, S.wind]'), [0, true, 38])
  p.run('modal.close()')
})

test('every setting of the panel reaches the scenario the engine runs', async () => {
  const before = await held(), windOf = d => JSON.stringify(d.hazard)
  await type('wind', 20)
  const windy = await held()
  assert.notEqual(windOf(windy), windOf(before), 'the wind changes the fire')
  await type('wind', 38)
  assert.equal(windOf(await held()), windOf(before))

  p.run('S.time = 0'); await p.run('preview()')
  const night = await held()
  assert.notDeepEqual(night.run, before.run, 'the start time of the run')
  assert.notEqual(night.person.length, before.person.length)
  p.run('S.time = 1'); await p.run('preview()')

  await type('vans', 5); await type('drivers', 9)
  const fleet = await held()
  assert.deepEqual([before.vehicle.length, before.crew.length, fleet.vehicle.length, fleet.crew.length], [11, 11, 9, 9], 'vehicles with a driver')
  p.run('go(3); go(0)')
  assert.deepEqual(json('[S.buses, S.vans, S.drivers]'), [6, 5, 9], 'kept while moving between pages')
  await type('vans', 8); await type('drivers', 11)

  await type('orderDelay', 20)
  assert.notEqual(JSON.stringify((await held()).zone), JSON.stringify(before.zone))
  await type('orderDelay', 0)
  assert.deepEqual(await held(), before, 'everything set back is the scenario as it was')
})
test('numbers outside their range are corrected with a message', async () => {
  const el = {value: '500'}
  p.run('put')('wind', el)
  assert.deepEqual([el.value, p.run('S.wind')], [80, 80])
  assert.match(p.toast(), /Wind speed: enter a value from 0 to 80/)
  await type('wind', '')
  assert.equal(p.run('S.wind'), 80)
  await type('wind', 38)
})

test('a click on the map moves the ignition and the fire', async () => {
  p.run('choose("Ignition")')
  assert.match(p.text(), /Click the map to place the ignition point/)
  const w = p.run("$('world')"), fire = json('pv.fire[0].rings')
  Object.assign(w, {offsetWidth: 1100, offsetHeight: 780, setPointerCapture() {}, getBoundingClientRect: () => ({left: 0, top: 0})})
  p.run('view = {s: .15, x: 0, y: 0}; bindMap()')
  const at = {clientX: 1020, clientY: 420, movementX: 0, movementY: 0, pointerId: 1, target: {closest: () => null}}
  w.onpointerdown(at); w.onpointerup(at)
  await settled()
  const [x, y] = json('S.points[0]'), v = json('view')
  assert.ok(Math.abs(x - (v.x + 1020 / v.s)) < 60 || Math.abs(x - 6800) < 60, `${x}`)
  assert.equal(p.run('tool'), '')
  assert.notDeepEqual(json('pv.fire[0].rings'), fire)
  assert.deepEqual((await held()).hazard.length > 0, true)
  p.run('preset(0)'); await settled()
  assert.ok(y > 0)
})
test('every tab opens and is marked, and the comparison pages still work', async () => {
  const titles = ['Fire conditions', '', 'Household', 'Transportation', 'Evacuation clearance', 'Improve plan', 'Report']
  for (const i of [0, 2, 3, 4, 5, 6]) {
    p.run(`go(${i})`)
    assert.ok(p.text().includes(titles[i]), titles[i])
    assert.equal(p.nav().match(/aria-current=page/g).length, 1)
  }
})
test('run simulation starts a calculation in the engine', async () => {
  p.run('go(0)')
  const n = p.log.filter(x => x === 'start_run').length
  p.click('Run simulation')
  assert.equal(p.run('page'), 1)
  await p.until('the run', () => p.run("sim?.state === 'done'"), 110)
  assert.ok(p.log.filter(x => x === 'start_run').length > n)
  const s = json('sim.summary')
  // the numbers of the default scenario before the redesign
  assert.deepEqual([s.seed, s.persons.total, s.persons.accepted_by_deadline, s.persons.accepted], [1842, 30611, 29531, 29726])
  for (const w of ['Reached safety', 'Traveling', 'Preparing', 'Awaiting transportation', 'Road sections closed', 'Vehicles moving', 'Time remaining']) assert.ok(p.text().includes(w), w)
})
test('numbers and plurals', () => {
  assert.deepEqual(json("[plural(1, 'van'), plural(2, 'van'), plural(0, 'driver'), plural(1, 'person', 'people'), plural(1200, 'person', 'people')]"), ['1 van', '2 vans', '0 drivers', '1 person', '1,200 people'])
  assert.deepEqual(json('[fmt(30611), fmt(null), money(250000), signed(-39), signed(12), change(-0.5), mins(5400), share(1, 4)]'), ['30,611', '—', '$250,000', '−39', '+12', '−0.5', '90 min', '25%'])
  assert.deepEqual(json('[after(300), after(330), span(120), span(90), degrees([-118.094, 34.187])]'), ['5 min after order', '5:30 min after order', '2 min', '90 s', '34.1870° N, 118.0940° W'])
})
test('exported reports carry the limits, the data exports the notice', async () => {
  p.run('go(6)')
  assert.match(p.text(), /Assumptions and limitations.*population is synthetic.*All results are simulated.*Unsuitable for live evacuation decisions/)
  p.run('format = 1'); await p.run('exportReport()')
  assert.match(p.saved.at(-1).text, /Unsuitable for live evacuation decisions[\s\S]*experimental, uncalibrated/)
  p.run('format = 0')
})

// the two example scenarios from the selector to the saved report
// real pages and the real engine but no window
import assert from 'node:assert/strict'
import test, {after, before} from 'node:test'
import {openPage} from './page.mjs'

let p
before(async () => { p = openPage(); p.run('boot()'); await p.until('the first page', () => p.run('!!S && !!pv')) })
after(() => p?.close())
const show = async (i, words) => { p.run(`go(${i})`); await p.until(words, () => p.text().includes(words)) }

test('neighborhood: the cars are the same, the people are not', async () => {
  p.run('chooseExercise(0)')
  await p.until('the inputs', () => p.text().includes('Household vehicles 10'))
  // inputs only and no outcome before anything ran
  assert.match(p.text(), /Residents 24 Household vehicles 10 Residents requiring transport 4/)
  assert.match(p.text(), /Road segments 3 Destinations 1 Wildfire Disabled/)
  assert.doesNotMatch(p.text(), /at shelter|cleared|arrived/i)
  p.click('Compare plans')
  await p.until('both branches', () => p.text().includes('Household vehicles cleared'))
  const now = t => { p.run(`E.t=${t};render()`); return JSON.parse(p.run("JSON.stringify(known('ride', rideKey()).homes.map(h => countAt(h, E.t)))")) }
  assert.deepEqual(now(0).map(c => [c.arrived, c.crossed, c.waiting]), [[0, 0, 4], [0, 0, 4]])
  const [a, b] = now(1800)
  assert.deepEqual([a.arrived, a.people, a.crossed, a.cars, a.waiting], [20, 24, 10, 10, 4])
  assert.deepEqual([b.arrived, b.people, b.crossed, b.cars, b.waiting], [24, 24, 10, 10, 0])
  assert.match(p.text(), /Residents at shelter 20 of 24 24 of 24 Household vehicles cleared 10 of 10 10 of 10 Awaiting transportation 4 0/)

  // counted from people and cars and the same as the engine summary
  const s = JSON.parse(p.run("JSON.stringify(known('ride', rideKey()).summary)"))
  ;[a, b].forEach((c, i) => assert.deepEqual([c.arrived, c.people, c.crossed, c.cars], [s[i].persons.accepted, s[i].persons.total, s[i].civilian_cars_crossed, s[i].civilian_cars]))
  // the van is where the engine recorded it and only in the plan that has one
  p.run('E.t=430;render()')
  const vans = JSON.parse(p.run("JSON.stringify([0, 1].map(i => network(factsOf().def, known('ride', rideKey()), i, 430).split(NET.van).length - 1))"))
  assert.deepEqual(vans, [0, 1])
  // no difference at any time before the van
  for (const t of [60, 180, 299]) { const [x, y] = now(t); assert.deepEqual(x, y) }
})
test('neighborhood: one resident in both plans', async () => {
  await show(2, 'Resident outcomes')
  await p.until('the resident', () => p.text().includes('Plans differ from'))
  assert.match(p.text(), /Plans differ from 6:52 after order/)
  assert.match(p.text(), /no suitable staffed vehicle.*Not evacuated/)
  assert.match(p.text(), /Departed by van.*At shelter before deadline/)
  p.run("E.ride.who=people(known('ride', rideKey()).homes[0]).find(q => !q.request).person;render()")
  assert.match(p.text(), /Plans differ from No difference/)
})
test('neighborhood: a later van changes the result, and a too late one is shown as such', async () => {
  p.run('E.ride.at=1380;render()')
  await p.until('the new branch', () => p.run("!!known('ride', rideKey())"))
  const s = JSON.parse(p.run("JSON.stringify(known('ride', rideKey()).summary[1].persons)"))
  assert.ok(s.accepted_by_deadline < 24, JSON.stringify(s))
  p.run('resetExercise()')
  assert.equal(p.run('E.ride.at'), 300)
})

test('pages without anything to show say why', () => {
  p.run('go(4)')
  assert.match(p.text(), /Not available for this scenario.*does not reach capacity/)
  assert.match(p.nav(), /class="active off"/)
})

test('fleet: alone, in pairs, together', async () => {
  p.run('chooseExercise(1)')
  await p.until('the inputs', () => p.text().includes('Riders using wheelchairs 12'))
  p.click('Assess fleet')
  await p.until('the answer', () => p.text().includes('Vehicle schedule, all facilities'))
  for (const f of ['Facility A', 'Facility B', 'Facility C']) assert.match(p.text(), new RegExp(`${f} 4 4 of 4 Feasible \\(verified\\)`))
  for (const f of ['Facility A \\+ Facility B', 'Facility A \\+ Facility C', 'Facility B \\+ Facility C']) assert.match(p.text(), new RegExp(`${f} 8 8 of 8`))
  assert.match(p.text(), /Facility A \+ Facility B \+ Facility C 12 8 of 12 Proven optimal/)
  assert.match(p.text(), /4 staffed vans × 1 trip × 2 positions = 8/)
  assert.match(p.text(), /Unserved requests 4/)
})
test('fleet: what would be enough', async () => {
  p.run('go(5)')
  await p.until('the ladder', () => p.text().includes('Deadline extended by 9 min'))
  const t = p.text()
  assert.match(t, /1 additional van, 1 driver 10 of 12 Proven optimal/)
  assert.match(t, /2 additional vans, 2 drivers 12 of 12 Feasible/)
  assert.match(t, /2 additional drivers 8 of 12 Proven optimal/)
  assert.match(t, /2 additional vans, no drivers 8 of 12 Proven optimal/)
  assert.match(t, /Deadline extended by 9 min 12 of 12 Feasible/)
  assert.match(t, /Add 4 drivers 8 of 12 Proven insufficient/)
})

test('fleet: every change is solved again, and rapid ones end at the last', async () => {
  p.run('go(3)')
  for (let i = 0; i < 4; i++) p.click('More: Vans')
  p.click('More: Drivers')
  p.click('More: Drivers')
  await p.until('6 staffed vans', () => p.run("!!known('fleet-small', smallKey())"))
  assert.deepEqual(JSON.parse(p.run('JSON.stringify(E.fleet)')), {vans: 8, drivers: 6, deadlineMin: 15})
  assert.match(p.text(), /Riders served 12 of 12 Unserved requests 0/)
  p.click('Reset')
  await p.until('the plan as shipped', () => p.text().includes('Unserved requests 4'))
})
test('fleet: the dispatcher is a separate check', async () => {
  await show(1, 'Simulated arrivals by deadline')
  assert.match(p.text(), /Baseline 8 of 12 8 of 12/)
  assert.match(p.text(), /Add 2 staffed vans 12 of 12 12 of 12/)
})
test('reports hold the shown inputs and can be saved', async () => {
  await show(6, 'Minimum tested addition')
  p.click('Export data')
  const file = p.saved.at(-1), x = JSON.parse(file.text)
  assert.equal(file.name, 'shared-fleet-assessment.json')
  assert.deepEqual(x.evidence.settings, {vans: 4, drivers: 4, deadline_min: 15})
  assert.equal(x.evidence.conflicts.conflict.available, 8)
  assert.ok(x.notice && x.scenario_sha256 && x.engine && x.created)
  assert.equal(x.evidence.changes_compared.length, 5)
  for (const q of x.evidence.changes_compared) assert.equal(q.persons_served, q.schedule.served.length, q.change)
  assert.deepEqual(x.evidence.changes_compared.map(q => [q.change, q.persons_served]).slice(0, 4), [['1 additional van, 1 driver', 10], ['2 additional vans, 2 drivers', 12], ['2 additional drivers', 8], ['2 additional vans, no drivers', 8]])
  p.click('Export summary')
  assert.match(p.saved.at(-1).text, /Unsuitable for live evacuation decisions[\s\S]*8 of 12 riders[\s\S]*Proven optimal/)
})

test('the town is as it was, and nothing is left behind', async () => {
  const s = p.run('JSON.stringify(S)')
  p.run('chooseExercise(2)')
  assert.equal(p.run('JSON.stringify(S)'), s)
  assert.match(p.text(), /Run simulation/)
  p.run('for (const s of ["ride", "fleet-small", "ladder"]) { slots.get(s)?.drop?.(); slots.delete(s) }')
  await p.until('released runs', async () => (await p.run("lco('list_runs')")).length === 0)
  assert.equal((await p.run("lco('list_scenarios')")).length, 0)
})

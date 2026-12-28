// the planning exercise on the bundled altadena map page by page
// real pages and the real engine
import assert from 'node:assert/strict'
import test, {after, before} from 'node:test'
import {openPage} from './page.mjs'

let p
const json = code => JSON.parse(p.run(`JSON.stringify(${code})`))
const idle = slot => p.until(slot, () => p.run(`slots.get('${slot}') && slots.get('${slot}').state !== 'running'`), 120)

before(async () => {
  p = openPage()
  p.run('boot()')
  await p.until('the first page', () => p.run('!!S && !!pv'))
  p.run('S = {...S, people: 8000, need: 400, prep: 2}; good = structuredClone(S)')
  await p.run('preview()')
})
after(() => p?.close())

test('transportation: requests, riders, trips and vans are different numbers', async () => {
  p.run('go(3)')
  await idle('fleet')
  if (p.run('!!slots.get("fleet-more")')) await idle('fleet-more')
  const r = json('fleetKnown().report'), k = json('fleetFacts(fleetKnown())')
  assert.equal(k.need, json('facilities().reduce((n, f) => n + f.trips, 0)'))
  assert.equal(k.riders, r.joint_schedule.persons_served)
  assert.equal(k.people, r.joint_schedule.persons_total)
  assert.match(p.text(), new RegExp(`Requests served ${k.served} of ${k.need} Unserved requests ${k.missing.length} `))
  const proof = {exhausted: 'Proven optimal', bound_met: 'Proven optimal', open: 'Best found'}[r.joint_proof]
  assert.ok(p.text().includes(r.joint_answer.kind === 'feasible' ? 'Feasible (verified)' : proof), p.text().slice(0, 900))
  p.run('tab=3;render()')
  assert.match(p.text(), r.conflict ? /Served separately Yes Served together No/ : /States evaluated/)
})
test('transportation: a change while searching is answered for the last settings', async () => {
  p.run('tab=0;go(3)')
  for (let i = 0; i < 3; i++) p.click('Add one: Accessible vans')
  p.click('Add one: Drivers')
  const want = json('({vans: S.vans, drivers: S.drivers})')
  await p.until('the answer', () => p.run('!!fleetKnown()'))
  assert.deepEqual(json('({vans: S.vans, drivers: S.drivers})'), want)
  assert.equal(p.run('slots.get("fleet").key === fleetKey()'), true)
  p.run(`set({vans: ${want.vans - 3}, drivers: ${want.drivers - 1}})`)
})

test('transportation: only complete plans are imported', async () => {
  const load = text => { p.run('importPlan()'); return p.run('loadCSV')({text: async () => text}) }
  const head = p.run('TEMPLATE').split('\n')[0]
  await load('Name,Residents\nA,1\n')
  assert.match(p.run("$('error').textContent"), /match the template header exactly/)
  await load(head + '\nA,20,3,Shared,14:10,Park,Shelter,9\n')
  assert.match(p.run("$('error').textContent"), /Line 2: nine completed fields/)
  await load(head + '\nA,20,3,Shared,14:10,Park,Shelter,9,2\n')
  assert.match(p.run("$('error').textContent"), /requires at least 6 staff/)
  await load(head + '\nA,3,2,Shared,14:10,Park,Shelter,9,6\n')
  assert.match(p.run("$('error').textContent"), /2 trips carry 4 residents, but there are 3/)
  assert.equal(p.run('S.imports.length'), 0)
  await load('\uFEFF' + p.run('TEMPLATE').replaceAll('\n', '\r\n'))
  assert.equal(p.run('S.imports.length'), 1)
  assert.match(p.text(), /D · Center 20 3/)
  p.run('importPlan()')
  assert.match(p.dialog(), /Location Placed by the application/)
  p.run('modal.close()')
  p.run('set({imports: []})')
})

test('stress test: every delay has its own bound, and the words match the numbers', async () => {
  p.run('go(4)')
  await idle('curve')
  const v = json('known("curve", curveKey())')
  assert.equal(v.length, p.run('C.curveMaxMin / C.curveStepMin + 1'))
  assert.ok(v.every((q, i) => !i || q.most <= v[i - 1].most), 'never rises with the delay')
  for (const q of v) {
    p.run(`delay=${q.delayMin};render()`)
    const t = p.text()
    if (q.claim === 'shortfall') assert.match(t, new RegExp(`At least ${(q.demand - q.most).toLocaleString('en-US')} vehicles? miss(es)? the deadline`))
    else assert.doesNotMatch(t, /miss(es)? the deadline/)
    p.run('cut()')
    const d = p.dialog(), marks = p.run("$('content').innerHTML.includes('<canvas') || $('content').innerHTML.includes('class=mini')")
    assert.equal(marks, q.exits.length > 0, `map only with exits in the cut, at +${q.delayMin}`)
    if (q.claim === 'shortfall' && q.parts.every(x => x.kind === 'ready')) assert.match(d, /ready/i)
    if (q.claim === 'open') assert.doesNotMatch(d, /can clear|will clear/)
  }
  p.run('modal.close();delay=0')
})
test('stress test: cancel stops, and starting again finishes', async () => {
  p.run('S.seed++; go(4)')
  p.run("cancel('failures')")
  await idle('failures')
  assert.equal(p.run("slots.get('failures').state"), 'cancelled')
  assert.match(p.text(), /Cancelled/)
  p.run("retry('failures')")
  await idle('failures')
  assert.equal(p.run("slots.get('failures').state"), 'done')
  assert.match(p.text(), /Exit capacity only/)
})

test('household: four groups cover everyone, and 1842 is where its own outcome puts it', async () => {
  p.run('set({chosen: 0b111})')
  p.run('hh = C.followed[0]; go(2)')
  await idle('pair')
  const {groups, both} = json('(({groups, both}) => ({groups, both}))(known("pair", pairKey()))')
  assert.equal(groups.reduce((n, g) => n + g.people, 0), both[0].summary.persons.total)
  await p.until('the household', () => p.text().includes('All households'))
  for (const w of ['Improved', 'Worse', 'Not improved, not fully evacuated', 'Unchanged, evacuated']) assert.ok(p.text().includes(w), w)
  assert.match(p.text(), /Difference between plans (From \d|None)/)
  p.run('ht = C.horizonS; render()')
  const [a, b] = json("known('pair', pairKey()).homes.get('household-1842')").map(h => h.persons.every(q => q.accepted_s != null))
  if (!a && !b) assert.match(p.text(), /Not evacuated within 120 min/)

  const other = groups.find(g => g.change === 'improved').ids[0]
  p.run(`follow('${other}')`)
  await p.until('another household', () => p.text().includes('Household ' + other.replace('household-', '') + ' '))
})

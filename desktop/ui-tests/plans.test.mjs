// the planning exercise on the bundled altadena map from improvement to report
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

test('improve plan and report: from the same runs, none left from other settings', async () => {
  p.run('go(5)')
  await idle('picked')
  await idle('projects')
  const own = json('gains(known("projects", projectsKey()))'), raw = json('known("projects", projectsKey()).plans.map(q => q.runs.map(r => r.persons.accepted_by_deadline))')
  own.forEach((g, i) => {
    const d = raw[i + 1].map((n, k) => n - raw[0][k])
    assert.ok(Math.abs(g.out - d.reduce((a, b) => a + b, 0) / d.length) < 1e-9)
    assert.deepEqual([g.d.accepted_by_deadline.min, g.d.accepted_by_deadline.max, g.d.wins, g.d.losses], [Math.min(...d), Math.max(...d), d.filter(x => x > 0).length, d.filter(x => x < 0).length])
  })
  assert.match(p.text(), /Preliminary/)
  assert.doesNotMatch(p.text(), /±/)
  p.run('go(6)')
  assert.doesNotMatch(p.text().split('Selected interventions')[2], /Effect: not calculated/)
  p.run('set({people: 8001})')
  assert.match(p.text(), /Effect: not calculated/)
  assert.match(p.text(), /Shared fleet: not calculated|Clearance bound: not calculated/)
  p.run('set({people: 8000})')
})

test('improve plan: the search is provisional and checked on other seeds', async () => {
  p.run('go(5)')
  p.run('budget = 200000; optimize()')
  await idle('search')
  const c = json('known("search", searchKey()).config')
  assert.ok(c.search_seeds.start >= c.evaluation_seeds.end || c.evaluation_seeds.start >= c.search_seeds.end)
  assert.deepEqual(json('seedsFrom(S)'), c.evaluation_seeds)
  assert.ok(json('spent()') <= 200000)
  assert.match(p.text(), /Provisional ranking/)
})
test('improve plan: a project that is already in the settings says so', async () => {
  p.run('set({staged: false, strategy: 8})')
  await p.until('the note', () => p.run('Object.keys(pv.idleProjects).length > 0'))
  assert.match(json('pv.idleProjects')[2], /already include/)
  p.run('set({strategy: 0})')
})

test('report: the evidence holds these settings only, and nothing stale', async () => {
  p.run('set({chosen: 0b1101}); go(5)')
  await idle('picked')
  p.run('go(6); format = 4; render()')
  await p.run('exportReport()')
  const x = JSON.parse(p.saved.at(-1).text)
  assert.deepEqual(x.settings, json('S'))
  assert.equal(x.preliminary_comparison.plans[1].plan, 'selected')
  assert.equal(x.preliminary_comparison.seeds.end - x.preliminary_comparison.seeds.start, 4)
  assert.ok(x.created && x.engine && x.notice && x.definitions.gridlock)
  p.run('set({chosen: 0b0001})')
  await p.run('exportReport()')
  assert.equal(JSON.parse(p.saved.at(-1).text).preliminary_comparison, null, 'the comparison of the old selection is not exported')
})

test('simulation: people and cars side by side, each with its own total', async () => {
  p.run('go(1)')
  await p.until('the run', () => p.run("sim?.state === 'done'"), 110)
  const x = json('({cars: sim.cars, s: sim.summary})')
  assert.equal(x.cars.crossedS.length, x.s.civilian_cars_crossed)
  assert.equal(x.cars.cars, x.s.civilian_cars)
  assert.match(p.text(), new RegExp(`People at risk ${x.s.persons.total.toLocaleString('en-US')}.*Household vehicles cleared — of ${x.s.civilian_cars.toLocaleString('en-US')}`))
  assert.deepEqual([p.run('countUpTo([1, 2, 2, 5], 2)'), p.run('countUpTo([], 9)'), p.run('countUpTo([1], 0)')], [3, 0, 0])
})
test('simulation: cancelling and changing settings leaves no older result behind', async () => {
  p.run('S.seed++; rerun(); S.seed++; rerun()')
  await p.until('the last run', () => p.run("sim?.state === 'done'"), 110)
  assert.equal(p.run('sim.summary.seed'), p.run('S.seed'))
})

test('what is assumed is said with the numbers in use', async () => {
  p.run('help()')
  const t = p.dialog(), c = JSON.parse(p.run('JSON.stringify(pv.counts)')), n = x => x.toLocaleString('en-US')
  for (const want of [`Residents ${n(c.residents)}`, `People in the area at 2:00 PM ${n(c.inArea)}`, `Households ${n(c.households)} Household vehicles ${n(c.cars)}`, `Riding with a neighbor ${n(c.guests)} people`, `Requiring a van or bus ${n(c.ridePeople)} people`, 'Census data None', 'without street access are excluded'])
    assert.ok(t.includes(want), want + '\n' + t)
  p.run('modal.close()')
})
test('an operation that fails says so on its page, stops spinning and can be tried again', async () => {
  const error = {code: 'io', message: 'The disk is full', subject: null}
  p.run('set({seed: S.seed + 7})')
  for (const [page, op, slot] of [[3, 'fleet', 'fleet'], [4, 'curve_point', 'curve'], [5, 'start_job', 'projects'], [2, 'households', 'pair']]) {
    p.refuse.set(op, error)
    p.run(`go(${page})`)
    await idle(slot)
    assert.equal(p.run(`slots.get('${slot}').state`), 'failed', op)
    assert.match(p.text(), /The disk is full.*Try again/, op)
    assert.ok(!p.html().includes(`busy-${slot}`), op + ' still looks busy')
    p.refuse.clear()
    const failed = json("[...slots.values()].filter(x => x.state === 'failed').map(x => x.slot)")
    for (const x of failed) p.run(`retry('${x}')`)
    for (const x of failed) await idle(x)
    assert.equal(p.run(`slots.get('${slot}').state`), 'done', op)
    assert.doesNotMatch(p.text(), /The disk is full/, op)
    await p.until('the rest of the page', () => p.run("![...slots.values()].some(x => x.state === 'running')"), 120)
  }

  p.refuse.set('load', error)
  p.run('go(1); rerun()')
  await p.until('the refusal', () => p.run("sim?.state === 'failed'"))
  assert.match(p.text(), /Simulation failed The disk is full Try again/)
  p.refuse.clear()
  p.click('Try again')
  await p.until('the second try', () => p.run("sim?.state === 'done'"), 110)
})
test('report: the groups of people who are not out add up to everyone who is not', () => {
  const s = json('sim.summary'), words = p.run('notOut(sim.summary)'), n = x => +x.replaceAll(',', '')
  const [, all, groups] = /^Not evacuated by then: ([\d,]+) \((.*?)\)\.$/.exec(words)
  assert.equal(n(all), s.persons.total - s.persons.accepted)
  assert.equal(groups.split('; ').reduce((a, g) => a + n(g.split(' ')[0]), 0), n(all), words)
  assert.doesNotMatch(words, /_/)
})

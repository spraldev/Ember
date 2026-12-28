// what the interface says about results that are partial or unproven or short
import assert from 'node:assert/strict'
import {createRequire} from 'node:module'
import test from 'node:test'
import {copyFileSync, mkdtempSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {fileURLToPath} from 'node:url'

const dir = mkdtempSync(join(tmpdir(), 'lco-ui-')), copy = join(dir, 'explain.cjs')
copyFileSync(fileURLToPath(new URL('../ui/explain.js', import.meta.url)), copy)
const X = createRequire(import.meta.url)(copy)
const point = o => ({delayMin: 60, demand: 10410, most: 9610, verified: true, claim: 'shortfall', limiting: 'supply', readyTooLate: 800, cut: [], exits: [], stepS: 60, deadlineS: 5400,
  parts: [{kind: 'ready', cars: 9610, places: 3, fromMin: 69, toMin: 90}], ...o})

test('late households are not blamed on streets', () => {
  const e = X.limits(point())
  assert.equal(e.title, 'At least 800 vehicles miss the deadline')
  assert.match(e.note, /800 vehicles are not ready before the deadline/)
  assert.match(e.note, /not a street or an exit/)
  assert.doesNotMatch(e.note, /could cross|every vehicle|people out/i)
})
test('mixed and physical limits name what they consist of', () => {
  const exit = {kind: 'exit', cars: 2493, places: 19, fromMin: 88, toMin: 90}
  const mixed = X.limits(point({most: 9474, readyTooLate: 0, parts: [{kind: 'ready', cars: 6981, places: 3, fromMin: 78, toMin: 79}, exit]}))
  assert.equal(mixed.title, 'At least 936 vehicles miss the deadline')
  assert.match(mixed.note, /Two constraints combine/)
  assert.deepEqual(mixed.lines[1], ['19 exit roads, 88 to 90 min', 'capacity 2,493 vehicles'])
  const physical = X.limits(point({most: 2493, readyTooLate: 0, parts: [exit]}))
  assert.match(physical.note, /cannot carry more vehicles/)
  assert.doesNotMatch(physical.note, /departure readiness\./)
})

test('full flow does not promise clearance, and nothing follows from an unverified bound', () => {
  const open = X.limits(point({claim: 'open', most: 10410, readyTooLate: 0}))
  assert.match(open.note, /does not show that they would/)
  assert.equal(open.title, 'Full clearance is not ruled out')
  assert.equal(open.lines.length, 0)
  const bad = X.limits(point({claim: 'unverified', verified: false}))
  assert.doesNotMatch(bad.title + bad.note, /\d/)
  assert.match(X.limits(point({claim: 'empty', demand: 0, most: 0, parts: []})).title, /No vehicles/)
  assert.match(X.limits(point({most: 0, parts: [], readyTooLate: 0})).note, /No route/)
  assert.equal(X.limits(point({most: 10409, readyTooLate: 1})).title, 'At least 1 vehicle misses the deadline')
})
test('an unfinished search is never called impossible or best', () => {
  const words = (a, p) => X.proof(a, p).slice(0, 2).join(' ')
  const unknown = words({kind: 'unknown', reason: 'stopped after 5 states', best_found: 21}, 'open')
  assert.match(unknown, /Best found.*Not proven optimal.*21.*may exist/)
  assert.doesNotMatch(unknown.replace('Not proven optimal', ''), /proven|optimal|impossible|No schedule/i)
  const gap = words({kind: 'infeasible', best: 21, at_most: 24, required: 59}, 'open')
  assert.match(gap, /At most 24 of 59.*serves 21.*22 is possible is unresolved/)
  assert.match(words({kind: 'infeasible', best: 24, at_most: 24, required: 59}, 'bound_met'), /Proven optimal.*not how soon/)
  assert.doesNotMatch(words({kind: 'infeasible', best: 24, at_most: 24, required: 59}, 'exhausted'), /how soon/)
  assert.equal(X.repair({resolves: false, proven: false}), 'Inconclusive')
  assert.equal(X.repair({resolves: false, proven: true}), 'Proven insufficient')
  assert.equal(X.repair({resolves: true, proven: true, least: false, added: 3}), 'Sufficient; fewer not ruled out')
})

test('two timelines part at the first difference', () => {
  assert.equal(X.divergence([[0, 'a'], [5, 'b']], [[0, 'a'], [5, 'b']]), null)
  assert.equal(X.divergence([[0, 'a'], [5, 'b']], [[0, 'a'], [3, 'c']]), 3)
  assert.equal(X.divergence([[0, 'a']], [[0, 'a'], [9, 'c']]), 9)
})
test('winds are compared as directions, not as numbers', () => {
  for (const [a, b, same] of [[90, 90, true], [90, 450, true], [90, 270, false], [0, 360, true], [359.5, 0, true], [350, 10, false], [-90, 270, true]]) assert.equal(X.sameWind(a, b), same, `${a} ${b}`)
})

test('the wind of a moment is the last shift up to it', () => {
  const s = {dir: 2, shift: 40, shiftAngle: 180, laterShifts: [{min: 70, angle: 450}, {min: 40, angle: -90}]}
  assert.deepEqual([0, 39, 40, 69, 70, 120].map(m => X.windAt(s, m)), [90, 90, 270, 270, 90, 90])
  assert.equal(X.windAt({dir: 7, shift: 0, shiftAngle: 90, laterShifts: []}, 60), 315)
})

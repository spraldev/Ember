// saves the evidence files of the three scenarios as shipped
// goes through the app pages and the buttons a person would use
// node demo-evidence.mjs NEW_DIRECTORY takes about a minute
import {mkdirSync, writeFileSync} from 'node:fs'
import {openPage} from './page.mjs'

const dir = process.argv[2]
if (!dir) throw new Error('usage: demo-evidence.mjs NEW_DIRECTORY')
mkdirSync(dir)

const p = openPage(), done = slot => p.until(slot, () => p.run(`slots.get('${slot}')?.state === 'done'`), 200)
const keep = name => writeFileSync(`${dir}/${name}`, p.saved.at(-1).text + '\n')
try {
  p.run('boot()')
  await p.until('the first page', () => p.run('!!S && !!pv'))
  p.run('chooseExercise(0)'); p.click('Compare plans'); await done('ride')
  p.run('go(6)'); await p.click('Export data'); keep('exercise-a.json')
  p.run('chooseExercise(1)'); p.click('Assess fleet'); await done('fleet-small')
  p.run('go(5)'); await done('ladder'); p.run('go(6)'); await p.click('Export data'); keep('exercise-b.json')
  p.run('chooseExercise(2); go(1)')
  await p.until('the simulation', () => p.run("sim?.state === 'done'"), 200)
  p.run('hh = C.followed[0]; go(2)'); await done('pair')
  p.run('go(3)'); await done('fleet')
  p.run('go(4)'); await done('curve'); await done('failures')
  p.run('go(5)'); await done('projects'); await done('picked')
  p.click('Run 40 paired simulations'); await done('many')
  p.run('go(6); format = 4; render()'); await p.click('Export report'); keep('exercise-c.json')
} finally { p.close() }

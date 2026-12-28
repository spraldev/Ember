// the comparison behind the 40 paired runs button but without a window
// node paired.mjs [first seed] > runs.csv
import {openPage} from './page.mjs'

const p = openPage()
p.run('boot()')
await p.until('the first page', () => p.run('!!S && !!pv'))
p.run(`S = {...S, seed: ${Number(process.argv[2] ?? 0)}}; good = structuredClone(S); page = 5; manyResult()`)
await p.until('all runs', () => p.run("slots.get('many').state !== 'running'"), 600)
if (p.run("slots.get('many').state") !== 'done') throw p.run("slots.get('many').error")
process.stdout.write(p.run("runsCsv(slots.get('many').value)"))
process.stderr.write(p.run("manyWords(slots.get('many').value)") + '\n')
p.close()

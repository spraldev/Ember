// everything that crosses into rust
// failures reject with an EngineError of {code, message, subject}
'use strict'

const {invoke, Channel} = window.__TAURI__.core
const lco = (name, request = null) => invoke('lco_call', {name, request})
const studio = (name, request = null) => invoke('studio_call', {name, request})
const sleep = ms => new Promise(r => setTimeout(r, ms))
const cancelled = () => ({code: 'cancelled', message: 'Cancelled', subject: null})

/** resolves with the summary once a run has finished
 *  rejects if it failed or was cancelled */
function finished(run, onProgress = () => {}) {
  return new Promise((resolve, reject) => {
    const events = new Channel()
    events.onmessage = e => {
      if (e.kind === 'progress') onProgress(e.progress)
      else if (e.kind === 'finished') resolve(e.summary)
      else if (e.kind === 'cancelled') reject(cancelled())
      else if (e.kind === 'failed') reject(e.error)
    }
    invoke('lco_subscribe', {run, events}).catch(reject)
  })
}

/**
 * runs an engine job to its end
 * task.stop cancels it while task.done and task.total show progress
 */
async function job(request, task, before = 0, all = 0) {
  if (task.stop) throw cancelled()
  const {job} = await lco('start_job', request)
  try {
    for (let wait = 40; ; wait = Math.min(250, wait * 1.5)) {
      const j = await lco('job_info', {job})
      task.done = before + j.done
      task.total = all || j.total
      task.tell()
      if (j.state === 'finished') return (await lco('job_result', {job})).value
      if (j.state === 'failed') throw j.error
      if (j.state === 'cancelled') throw cancelled()
      if (task.stop) await lco('cancel_job', {job})
      await sleep(wait)
    }
  } finally {
    lco('release_job', {job}).catch(() => {})
  }
}

// compact version of bindings/replay.ts
// a frame keeps its vehicles in typed arrays
// a town has thousands of them and a window holds dozens of frames
const PEOPLE = ['at_origin', 'waiting', 'boarding', 'traveling', 'transferring', 'unloading', 'accepted', 'unresolved']
const HOUSEHOLD = 0,
  FLEET = 1

function decodeReplay(data) {
  const b = new Uint8Array(data),
    head = new DataView(b.buffer, b.byteOffset, b.byteLength)
  if (b.length < 12 || String.fromCharCode(...b.subarray(0, 4)) !== 'LCOR' || head.getUint16(4, true) !== 1)
    throw new Error('Not a replay this app can read')

  let at = 12,
    closed = []
  const cars = new Map(),
    out = []
  const num = () => {
    let v = 0,
      scale = 1,
      x
    do {
      if (at >= b.length || scale > 2 ** 28) throw new Error('Damaged replay')
      x = b[at++]
      v += (x & 127) * scale
      scale *= 128
    } while (x > 127)
    return v
  }
  for (let n = head.getUint32(8, true); n > 0; n--) {
    const end = at + 4 + head.getUint32(at, true)
    at += 4
    const delta = b[at++] === 1
    if (!delta) cars.clear()
    else if (!out.length) throw new Error('Damaged replay')
    const index = num(),
      t = (num() * num()) / 1000
    const people = Object.fromEntries(PEOPLE.map(s => [s, num()]))
    if (delta) for (let k = num(), id = 0; k > 0; k--) cars.delete((id += num()))
    for (let k = num(), id = 0; k > 0; k--) {
      id += num()
      const road = num()
      cars.set(id, [road, num()])
    }
    for (let k = num(); k > 0; k--) {
      num()
      num()
      num()
    }
    if (b[at++] === 1) {
      closed = []
      for (let k = num(), id = 0; k > 0; k--) closed.push((id += num()))
    }
    if (at !== end) throw new Error('Damaged replay')

    const f = {
      index,
      t,
      people,
      closed,
      n: cars.size,
      id: new Uint32Array(cars.size),
      road: new Uint32Array(cars.size),
      kind: new Uint8Array(cars.size),
      at: new Float32Array(cars.size)
    }
    let i = 0
    for (const [id, [rk, dm]] of cars) {
      f.id[i] = id
      f.road[i] = rk >> 2
      f.kind[i] = rk & 3
      f.at[i++] = dm / 10
    }
    out.push(f)
  }
  return out
}

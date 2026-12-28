// runs the app pages in node with a minimal document and the real engine behind invoke
import {spawn} from 'node:child_process'
import {readFileSync} from 'node:fs'
import {createInterface} from 'node:readline'
import {fileURLToPath} from 'node:url'
import vm from 'node:vm'

const here = p => fileURLToPath(new URL(p, import.meta.url))
const BRIDGE = process.env.LCO_BRIDGE || here('../src-tauri/target/release/examples/bridge')

class Element {
  constructor(id = '') { this.id = id; this.html = ''; this.textContent = ''; this.hidden = false; this.open = false; this.style = {setProperty() {}}; this.dataset = {}; this.children = []; this.offsetWidth = 0; this.offsetHeight = 0; this.value = '' }
  get innerHTML() { return this.html }
  set innerHTML(v) { this.html = String(v); if (this.id) seen.set(this.id, this) }
  querySelector() { return null }
  querySelectorAll() { return [] }
  addEventListener() {}
  showModal() { this.open = true }
  close() { this.open = false }
  getContext() { return new Proxy({}, {get: (t, k) => k in t ? t[k] : k === 'createImageData' ? (w, h) => ({data: new Uint8ClampedArray(w * h * 4), width: w, height: h}) : k === 'measureText' ? t => ({width: 6 * String(t).length}) : () => ({addColorStop() {}}), set: (t, k, v) => (t[k] = v, true)}) }
}
const seen = new Map(), fixed = new Map(['nav', 'app', 'modal', 'close', 'heading', 'content', 'msg', 'info'].map(id => [id, new Element(id)]))

/** elements the static page has plus those whose id occurs in what was last rendered */
function byId(id) {
  if (fixed.has(id)) return fixed.get(id)
  if (![...fixed.values()].some(e => new RegExp(`id="?${id}["\\s>/]`).test(e.html))) return null
  if (!seen.has(id)) seen.set(id, new Element(id))
  return seen.get(id)
}

export function openPage(dir) {
  const child = spawn(BRIDGE, dir ? [dir] : [], {stdio: ['pipe', 'pipe', 'inherit']}), waiting = new Map(), log = []
  let next = 1, closed = false
  createInterface({input: child.stdout}).on('line', l => {
    if (closed) return
    const m = JSON.parse(l), w = waiting.get(m.id)
    if ('event' in m) return w?.channel?.onmessage?.(m.event)
    waiting.delete(m.id)
    'error' in m ? w.reject(m.error) : w.resolve(w.command === 'lco_replay_batch' ? Uint8Array.from(m.ok).buffer : m.ok)
  })

  class Channel { onmessage = null }
  const saved = [], refuse = new Map()
  const invoke = (command, args = {}) => {
    if (command === 'save_text') { saved.push(args); return Promise.resolve('/saved/' + args.name) }
    if (command === 'print_page') return Promise.resolve(null)
    if (refuse.has(args.name)) return Promise.reject(refuse.get(args.name))
    const id = next++, {events, ...rest} = args
    log.push(command.endsWith('_call') ? args.name : command)
    return new Promise((resolve, reject) => { waiting.set(id, {resolve, reject, channel: events, command}); child.stdin.write(JSON.stringify({id, command, args: rest}) + '\n') })
  }
  Object.assign(globalThis, {
    window: Object.assign(globalThis, {addEventListener() {}, __TAURI__: {core: {invoke, Channel}}}), scrollTo() {}, devicePixelRatio: 1,
    document: {getElementById: byId, addEventListener() {}, createElement: () => new Element(), body: new Element()},
    ResizeObserver: class { observe() {} }, requestAnimationFrame: () => 0, cancelAnimationFrame() {}, Path2D: class { moveTo() {} lineTo() {} closePath() {} rect() {} arc() {} addPath() {} }, OffscreenCanvas: class extends Element { constructor(w, h) { super(); this.width = w; this.height = h } }, ImageData: class { constructor(d, w, h) { Object.assign(this, {data: d, width: w, height: h}) } },
  })

  // the script list and its order come from the page itself
  // all of them share one global scope as in a browser
  const page = readFileSync(here('../ui/index.html'), 'utf8')
  try {
    for (const [, src] of page.matchAll(/<script src="([^"]+)"/g)) vm.runInThisContext(readFileSync(here('../ui/' + src), 'utf8'), {filename: src})
  } catch (e) { child.kill(); throw e }

  const run = code => vm.runInThisContext(code)
  const text = id => fixed.get(id).html.replace(/<(style|script)[\s\S]*?<\/\1>/g, '').replace(/<[^>]+>/g, ' ').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&').replace(/\s+/g, ' ')
  return {
    /** while a name is set here its operation fails with that error */
    refuse, run, log, saved, text: () => text('app'), html: () => fixed.get('app').html, nav: () => fixed.get('nav').html, dialog: () => text('heading') + ' ' + text('content'), toast: () => fixed.get('msg').textContent,
    /** runs what a button with this label would run
     *  the label must be on screen exactly once */
    click(label, root = 'app') {
      const found = [...fixed.get(root).html.matchAll(/<button[^>]*onclick="([^"]*)"[^>]*>([\s\S]*?)<\/button>/g)].filter(m => m[2].replace(/<[^>]+>/g, '').trim() === label || m[0].includes(`aria-label="${label}"`))
      if (found.length !== 1) throw new Error(`${found.length} buttons "${label}"`)
      if (/ disabled/.test(found[0][0].split('>')[0])) throw new Error(`"${label}" is disabled`)
      return run(found[0][1].replaceAll('&quot;', '"').replaceAll('&amp;', '&').replaceAll('&lt;', '<'))
    },
    async until(what, ok, seconds = 60) {
      for (const end = Date.now() + seconds * 1000; Date.now() < end; await new Promise(r => setTimeout(r, 25))) if (await ok()) return
      throw new Error(`Waited ${seconds} s for ${what}. On screen: ${text('app').slice(0, 600)}`)
    },
    close() { closed = true; child.stdin.end(); child.kill() },
  }
}

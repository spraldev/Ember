// map picture of the current place from openstreetmap and elevation data
// positions are metres from the north-west corner of the area
'use strict'
const INK = {
  land: '#e4e3cf',
  town: '#e6e1d6',
  farm: '#e4dfbf',
  park: '#cfdab9',
  grass: '#d8ddb8',
  scrub: '#cdd3a8',
  wood: '#bccaa0',
  bare: '#ddd3bd',
  water: '#a9c4cf',
  river: '#a9c4cf',
  stream: '#b4cbd3',
  coast: '#8fb0bd',
  rail: '#a8a294',
  house: '#cbbfac',
  houseEdge: '#b3a58f',
  street: '#fffefa',
  casing: '#c4b9a4',
  artery: '#fbe9bd',
  arteryCasing: '#cfae6e',
  motorway: '#f3c98b',
  motorwayCasing: '#c08a4a'
}
// width in metres then least width in pixels
// last comes the smallest scale at which the class is drawn
const ROADS = {
  residential: [8, 0.7, 0],
  living_street: [7, 0.6, 0],
  unclassified: [8, 0.8, 0],
  tertiary: [11, 1.5, 0],
  secondary: [14, 2, 0],
  primary: [17, 2.4, 0],
  trunk: [19, 2.8, 0],
  motorway: [24, 3.2, 0]
}
const ORDER = ['living_street', 'residential', 'unclassified', 'tertiary', 'secondary', 'primary', 'trunk', 'motorway']
let MAP = null // paths ready to draw

const poly = (path, a, k = 1) => {
  for (let i = 0; i < a.length; i += 2) i ? path.lineTo(a[i] * k, a[i + 1] * k) : path.moveTo(a[0] * k, a[1] * k)
}
function readMap(pic) {
  const m = {
    w: pic.w,
    h: pic.h,
    areas: [],
    ways: {},
    houses: new Path2D(),
    roads: {},
    names: [],
    labels: pic.labels,
    buildings: pic.houses.length
  }
  for (const [kind, rings] of pic.areas) {
    let last = m.areas.at(-1)
    if (last?.kind !== kind) m.areas.push((last = {kind, path: new Path2D()}))
    // holes only work inside one path
    // neighbours of one kind may overlap so each gets its own
    const one = new Path2D()
    for (const r of rings) {
      poly(one, r)
      one.closePath()
    }
    ;(last.parts ||= []).push(one)
  }
  for (const [kind, l] of pic.ways) poly((m.ways[kind] ||= new Path2D()), l)
  for (const h of pic.houses) {
    poly(m.houses, h, 0.1)
    m.houses.closePath()
  }

  const longest = new Map()
  for (const [cls, name, l] of pic.roads) {
    const c = cls.replace('_link', '')
    poly((m.roads[c] ||= new Path2D()), l)
    if (cls !== c || /^Unnamed/.test(name)) continue
    // one label per street in each 1.8 km square
    // it goes on the longest stretch that is nearly straight
    for (let i = 0; i + 3 < l.length; i += 2) {
      const turn = k => Math.atan2(l[k + 3] - l[k + 1], l[k + 2] - l[k]),
        a = turn(i)
      let j = i
      while (j + 5 < l.length && Math.abs(Math.sin(turn(j + 2) - a)) < 0.13) j += 2
      const bx = l[j + 2],
        by = l[j + 3],
        d = Math.hypot(bx - l[i], by - l[i + 1]),
        x = (l[i] + bx) / 2,
        y = (l[i + 1] + by) / 2
      const key = name + ((x / 1800) | 0) + ':' + ((y / 1800) | 0),
        old = longest.get(key)
      if (d > (old?.d || 40))
        longest.set(key, {d, x, y, a: Math.atan2(by - l[i + 1], bx - l[i]), name, rank: ORDER.indexOf(c)})
      i = j
    }
  }

  m.names = [...longest.values()].sort((a, b) => b.rank - a.rank || b.d - a.d)
  m.relief = relief(pic)
  m.contours = contours(pic)
  m.sea = sea(pic)
  return m
}

/** hill shading with light from the north-west as a see-through picture over the land */
function relief(pic) {
  const W = pic.reliefCols,
    H = pic.relief.length / W,
    e = pic.relief,
    c = new OffscreenCanvas(W, H),
    g = c.getContext('2d'),
    img = g.createImageData(W, H)
  const at = (x, y) => e[Math.max(0, Math.min(H - 1, y)) * W + Math.max(0, Math.min(W - 1, x))] / 10
  for (let y = 0; y < H; y++)
    for (let x = 0; x < W; x++) {
      const sx = (at(x + 1, y) - at(x - 1, y)) / (2 * pic.reliefM),
        sy = (at(x, y + 1) - at(x, y - 1)) / (2 * pic.reliefM)
      const n = Math.hypot(sx, sy, 1),
        light = (0.5 * sx + 0.5 * sy + 0.707) / n / 0.707 - 1,
        i = (y * W + x) * 4,
        v = light < 0 ? 62 : 255
      img.data[i] = v
      img.data[i + 1] = v
      img.data[i + 2] = light < 0 ? 48 : 245
      img.data[i + 3] = 105 * (1 - Math.exp(-Math.abs(light) * 1.7))
    }
  g.putImageData(img, 0, 0)
  return {c, size: pic.reliefM}
}
/** lines of equal height every 40 metres and every fifth of them apart
 *  straight across each cell of the elevation grid */
const CONTOUR = 40
function contours(pic) {
  const W = pic.reliefCols,
    H = pic.relief.length / W,
    e = pic.relief,
    k = pic.reliefM,
    out = {fine: new Path2D(), index: new Path2D()}
  for (let y = 0; y + 1 < H; y++)
    for (let x = 0; x + 1 < W; x++) {
      const i = y * W + x,
        c = [e[i] / 10, e[i + 1] / 10, e[i + W + 1] / 10, e[i + W] / 10],
        lo = Math.min(...c),
        hi = Math.max(...c)
      for (let h = Math.ceil((lo + 0.01) / CONTOUR) * CONTOUR; h < hi; h += CONTOUR) {
        const cut = []
        for (let q = 0; q < 4; q++) {
          const a = c[q],
            b = c[(q + 1) % 4]
          if (a < h === b < h) continue
          const u = (h - a) / (b - a)
          cut.push(
            [
              [x + u, y],
              [x + 1, y + u],
              [x + 1 - u, y + 1],
              [x, y + 1 - u]
            ][q]
          )
        }
        const path = h % (CONTOUR * 5) ? out.fine : out.index
        for (let q = 0; q + 1 < cut.length; q += 2) {
          path.moveTo(cut[q][0] * k, cut[q][1] * k)
          path.lineTo(cut[q + 1][0] * k, cut[q + 1][1] * k)
        }
      }
    }
  return out
}
function sea(pic) {
  if (pic.sea.length < 2) return null
  const W = pic.seaCols,
    n = pic.sea.reduce((a, b) => a + b, 0),
    c = new OffscreenCanvas(W, n / W),
    g = c.getContext('2d'),
    d = g.createImageData(W, n / W)
  let i = 0,
    wet = false
  for (const run of pic.sea) {
    if (wet) for (let k = i; k < i + run; k++) d.data.set([169, 196, 207, 255], k * 4)
    i += run
    wet = !wet
  }
  g.putImageData(d, 0, 0)
  return {c, size: pic.seaM}
}

/** draw the area with map metre (v.x, v.y) at the top left
 *  one metre takes v.s pixels */
const EVERYTHING = {cover: true, terrain: true, buildings: true, names: true}
function drawMap(g, W, H, v, dpr, show = EVERYTHING, avoid = []) {
  const m = MAP,
    s = v.s,
    px = n => n / s
  g.setTransform(dpr, 0, 0, dpr, 0, 0)
  g.fillStyle = INK.land
  g.fillRect(0, 0, W, H)
  if (!m) return
  g.setTransform(dpr * s, 0, 0, dpr * s, -v.x * s * dpr, -v.y * s * dpr)
  g.lineJoin = g.lineCap = 'round'
  if (show.cover)
    for (const a of m.areas)
      if (a.kind !== 'water') {
        g.fillStyle = INK[a.kind]
        for (const p of a.parts) g.fill(p, 'evenodd')
      }
  g.imageSmoothingQuality = 'high'
  if (show.terrain)
    g.drawImage(
      m.relief.c,
      -m.relief.size / 2,
      -m.relief.size / 2,
      m.relief.c.width * m.relief.size,
      m.relief.c.height * m.relief.size
    )
  if (m.sea) g.drawImage(m.sea.c, 0, 0, m.sea.c.width * m.sea.size, m.sea.c.height * m.sea.size)
  for (const a of m.areas)
    if (a.kind === 'water') {
      g.fillStyle = INK.water
      for (const p of a.parts) g.fill(p, 'evenodd')
    }

  const stroke = (path, color, width) => {
    if (path) {
      g.strokeStyle = color
      g.lineWidth = width
      g.stroke(path)
    }
  }
  if (show.terrain) {
    stroke(m.contours.fine, '#8b7f5f2b', px(0.7))
    stroke(m.contours.index, '#8b7f5f52', px(0.9))
  }
  stroke(m.ways.stream, INK.stream, Math.max(4, px(0.8)))
  stroke(m.ways.river, INK.river, Math.max(14, px(1.6)))
  stroke(m.ways.coast, INK.coast, px(1.2))
  g.fillStyle = INK.house
  if (show.buildings) g.fill(m.houses)
  if (show.buildings && s > 0.35) stroke(m.houses, INK.houseEdge, px(0.5))
  stroke(m.ways.rail, INK.rail, px(1.3))
  const wide = c => Math.max(ROADS[c][0], px(ROADS[c][1])),
    edge = px(s > 0.3 ? 1.6 : 1)
  for (const c of ORDER)
    stroke(
      m.roads[c],
      c === 'motorway' ? INK.motorwayCasing : /trunk|primary/.test(c) ? INK.arteryCasing : INK.casing,
      wide(c) + edge
    )
  for (const c of ORDER)
    stroke(m.roads[c], c === 'motorway' ? INK.motorway : /trunk|primary/.test(c) ? INK.artery : INK.street, wide(c))

  g.fillStyle = '#efece3d9'
  const far = 1e5
  g.beginPath()
  g.rect(-far, -far, far * 2, far * 2)
  g.rect(0, 0, m.w, m.h)
  g.fill('evenodd')
  g.beginPath()
  g.rect(0, 0, m.w, m.h)
  g.strokeStyle = '#a49c8a'
  g.lineWidth = px(1)
  g.setLineDash([px(6), px(5)])
  g.stroke()
  g.setLineDash([])
  g.setTransform(dpr, 0, 0, dpr, 0, 0)
  if (show.names) writeNames(g, W, H, v, avoid)
}

function writeNames(g, W, H, v, avoid) {
  const taken = avoid.map(([x, y]) => [
    (x - v.x) * v.s - 13,
    (y - v.y) * v.s - 13,
    (x - v.x) * v.s + 13,
    (y - v.y) * v.s + 13
  ])
  const free = (x, y, w, h) => {
    const b = [x - w / 2 - 4, y - h / 2 - 3, x + w / 2 + 4, y + h / 2 + 3]
    if (
      b[0] < 4 ||
      b[1] < 4 ||
      b[2] > W - 4 ||
      b[3] > H - 4 ||
      taken.some(t => t[0] < b[2] && b[0] < t[2] && t[1] < b[3] && b[1] < t[3])
    )
      return false
    taken.push(b)
    return true
  }
  const write = (text, x, y, a = 0) => {
    g.save()
    g.translate(x, y)
    g.rotate(a)
    g.strokeText(text, 0, 0)
    g.fillText(text, 0, 0)
    g.restore()
  }
  g.textAlign = 'center'
  g.textBaseline = 'middle'
  g.lineJoin = 'round'
  const size = {city: 17, town: 16, suburb: 13, village: 14, quarter: 12, neighbourhood: 11.5, hamlet: 12, locality: 11}
  for (const [kind, name, [x, y]] of [...MAP.labels].sort((a, b) => size[b[0]] - size[a[0]])) {
    if (v.s < 0.12 && !/city|town|village/.test(kind)) continue
    const f = size[kind] || 11,
      text = name.toUpperCase()
    g.font = `600 ${f}px Arial, sans-serif`
    g.letterSpacing = f * 0.16 + 'px'
    // inside the area even where the place itself lies at its edge
    const w = g.measureText(text).width,
      X = Math.max(w / 2 + 10 - v.x * v.s, Math.min((MAP.w - v.x) * v.s - w / 2 - 10, (x - v.x) * v.s)),
      at = (y - v.y) * v.s,
      Y = [0, -26, 26].map(d => at + d).find(Y => free(X, Y, w, f))
    if (Y == null) continue
    g.strokeStyle = '#ffffffc4'
    g.lineWidth = 4
    g.fillStyle = '#37352e'
    write(text, X, Y)
  }

  g.letterSpacing = '0px'
  for (const n of MAP.names) {
    if (v.s < [0.7, 0.6, 0.5, 0.2, 0.11, 0.1, 0.08, 0.08][n.rank]) continue
    const X = (n.x - v.x) * v.s,
      Y = (n.y - v.y) * v.s
    if (X < 0 || Y < 0 || X > W || Y > H) continue
    g.font = `${n.rank > 3 ? 600 : 500} ${n.rank > 3 ? 11 : 10}px Arial, sans-serif`
    const w = g.measureText(n.name).width
    if (w > n.d * v.s * (n.rank > 3 ? 4 : 1.7)) continue
    const a = n.a > Math.PI / 2 ? n.a - Math.PI : n.a < -Math.PI / 2 ? n.a + Math.PI : n.a,
      c = Math.abs(Math.cos(a)),
      t = Math.abs(Math.sin(a))
    if (!free(X, Y, w * c + 11 * t, w * t + 11 * c)) continue
    g.strokeStyle = '#ffffffd8'
    g.lineWidth = 3
    g.fillStyle = '#5b564a'
    write(n.name, X, Y, a)
  }
}

const minis = new Map()
/**
 * a still map with pins
 * box is [x, y, w, h] in metres and a pin is [x, y, label, action]
 */
function mini(box, pins, more = '') {
  return `<div class=mini style="aspect-ratio:${box[2]}/${box[3]};height:auto" ${more}><canvas data-box="${box}"></canvas>${join(
    pins.map(([x, y, label, action]) => {
      const l = ((x - box[0]) / box[2]) * 100,
        t = ((y - box[1]) / box[3]) * 100
      return `<button class=pin style="left:${Math.max(8, Math.min(92, l))}%;top:${Math.max(6, Math.min(94, t))}%" onclick="${action}">${label}</button>`
    })
  )}</div>`
}
const wholeBox = () => [0, 0, PLACE.size[0], PLACE.size[1]]
/** the smallest box of this shape around some points with room to spare */
function boxAround(points, shape, least = 2600) {
  const x = points.map(p => p[0]),
    y = points.map(p => p[1]),
    l = Math.min(...x),
    r = Math.max(...x),
    t = Math.min(...y),
    b = Math.max(...y)
  // no wider than the study area unless the points need it
  const all = Math.min(PLACE.size[0], PLACE.size[1] * shape),
    w = Math.max(r - l, (b - t) * shape, Math.min(all, Math.max(least, (r - l) * 1.35, (b - t) * 1.5 * shape))),
    h = w / shape
  const inside = (from, size, all) => (size <= all ? Math.max(0, Math.min(all - size, from)) : from)
  return [inside((l + r) / 2 - w / 2, w, PLACE.size[0]), inside((t + b) / 2 - h / 2, h, PLACE.size[1]), w, h].map(
    Math.round
  )
}

function paintMinis(root = document) {
  for (const c of root.querySelectorAll('canvas[data-box]')) {
    const W = c.offsetWidth,
      H = c.offsetHeight,
      dpr = devicePixelRatio || 1,
      box = c.dataset.box.split(',').map(Number),
      key = PLACE.id + c.dataset.box + W + 'x' + H
    if (!W || !MAP) continue
    if (!minis.has(key)) {
      const o = new OffscreenCanvas(W * dpr, H * dpr)
      drawMap(o.getContext('2d'), W, H, {s: W / box[2], x: box[0], y: box[1]}, dpr)
      minis.set(key, o)
      if (minis.size > 12) minis.delete(minis.keys().next().value)
    }
    c.width = W * dpr
    c.height = H * dpr
    c.getContext('2d').drawImage(minis.get(key), 0, 0)
  }
}

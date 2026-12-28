#!/usr/bin/env python3
# measures the real window and fails on anything cut off or covered
"""Measures every screen of the real application at the supported window sizes.

    layout.py [--no-build] [--size 1440x900 ...] [--shots DIR]

Fails on: sideways scrolling, text cut off or outside the window, a map narrower than 70% of the window, a
primary action out of reach, a field behind the side panel's footer, map controls or labels on top of
each other, or an empty map picture. Results of the engine are computed once and kept while the size changes.
"""
import argparse, pathlib, sys
from app import App, build

SIZES = ["1280x800", "1440x900", "1536x864", "1920x1080", "2560x1440", "2880x1620"]
CHECK = r"""
const bad = [], vis = e => e.getClientRects().length && getComputedStyle(e).visibility !== 'hidden', R = e => e.getBoundingClientRect()
const name = e => e.tagName + '.' + (e.className.baseVal ?? e.className) + ' "' + (e.innerText || e.value || '').slice(0, 40) + '"'
if (document.documentElement.scrollWidth > innerWidth) bad.push('scrolls sideways by ' + (document.documentElement.scrollWidth - innerWidth))
if (document.getElementById('legal')) bad.push('a permanent footer is back')
for (const e of document.querySelectorAll('button,output,strong,h1,h2,h3,th,td,small,select,input,.field>span,.line>span')) {
  if (!vis(e) || e.closest('#marks,dialog,.mini')) continue
  const r = R(e)
  if (r.right > innerWidth + 1 || r.left < -1) bad.push('outside the window: ' + name(e))
  if (e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).display !== 'inline' && !/SELECT|INPUT/.test(e.tagName) && !e.querySelector('button')) bad.push('cut off: ' + name(e))
  if (e.tagName === 'SELECT') { const c = document.createElement('canvas').getContext('2d'), s = getComputedStyle(e); c.font = s.font; const need = c.measureText(e.options[e.selectedIndex]?.text || '').width + parseFloat(s.paddingLeft) + parseFloat(s.paddingRight); if (need > r.width + 1) bad.push('cut off: ' + name(e) + ' ' + Math.round(need - r.width)) }
}
const over = (a, b) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1
const apart = (list, what) => list.forEach((a, i) => list.slice(i + 1).forEach(b => over(R(a), R(b)) && bad.push(what + ': ' + name(a) + ' and ' + name(b))))
apart([...document.querySelectorAll('nav button,.brand,.mode')].filter(vis), 'header')
for (const row of document.querySelectorAll('.line,.field,.strip,.player,.top')) apart([...row.children].filter(vis), 'row')
if (app.className === 'map') {
  const map = R($('viewport')), foot = document.querySelector('.sidefoot'), main = [...foot.querySelectorAll('button')].at(-1), side = $('sidebody')
  if (map.width / innerWidth < .7) bad.push('map is ' + Math.round(map.width / innerWidth * 100) + '% of the width')
  if (R(main).bottom > innerHeight || R(main).top < 0) bad.push('primary action is out of reach')
  if (Math.abs(R(document.querySelector('.dock')).bottom - innerHeight) > 1) bad.push('the workspace does not reach the bottom')
  side.scrollTop = 1e6
  const last = side.lastElementChild; if (vis(last) && R(last).bottom > R(foot).top + 1) bad.push('fields behind the footer')
  side.scrollTop = 0
  if (!small()) {
    apart([...document.querySelectorAll('.mapbar,.maptools,.mapfoot>*,#marks .way')].filter(vis), 'on the map')
    for (const e of document.querySelectorAll('#marks .way')) { const r = R(e); if (r.left < map.left || r.right > map.right || r.bottom > map.bottom) bad.push('label leaves the map: ' + name(e)) }
    const c = $('base'), d = c.getContext('2d').getImageData(c.width / 2 - 200, c.height / 2 - 200, 400, 400).data, colors = new Set(); for (let i = 0; i < d.length; i += 4) colors.add(d[i] << 16 | d[i + 1] << 8 | d[i + 2])
    if (colors.size < 50) bad.push('map picture has ' + colors.size + ' colors')
  }
}
return [innerWidth, innerHeight, bad]"""
STATES = [  # name then how to get there and what has to be there
    ("scenario", "tool='';layersOpen=false;more=false;go(0)", "true"), ("scenario-settings", "more=true;go(0)", "true"),
    ("simulation", "more=false;go(1);if(sim?.state!=='done'&&sim?.state!=='running')simulate()", "sim?.state==='done'"), ("household", "ht=C.horizonS;go(2)", "slots.get('pair')?.state==='done'"),
    ("transportation", "tab=0;go(3)", "!!fleetKnown()&&slots.get('fleet-more')?.state!=='running'"), ("vehicle-schedule", "tab=1;go(3)", "!!fleetKnown()"), ("staging", "tab=2;go(3)", "!!fleetKnown()"), ("capacity-conflicts", "tab=3;go(3)", "!!fleetKnown()"),
    ("stress-test", "tab=0;go(4)", "['curve','failures'].every(k=>slots.get(k)?.state==='done')"), ("improve-plan", "go(5)", "['projects','picked'].every(k=>slots.get(k)?.state==='done')"), ("reports", "go(6)", "true"),
    ("example-neighborhood", "chooseExercise(0);go(0)", "!!factsOf()"), ("example-neighborhood-simulation", "go(1);E.t=430;render()", "!!known('ride',rideKey())"), ("example-neighborhood-residents", "go(2)", "true"), ("example-neighborhood-requests", "go(3)", "true"), ("example-neighborhood-comparison", "go(5)", "true"), ("example-neighborhood-report", "go(6)", "true"),
    ("example-fleet", "chooseExercise(1);go(0)", "!!factsOf()"), ("example-fleet-assessment", "go(3)", "!!known('fleet-small',smallKey())"), ("example-fleet-alternatives", "go(5)", "!!known('ladder',smallKey())"), ("example-fleet-report", "go(6)", "true"),
]


def main():
    o = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    o.add_argument("--no-build", action="store_true"); o.add_argument("--size", action="append"); o.add_argument("--shots", type=pathlib.Path)
    o = o.parse_args()
    if not o.no_build: build()
    app, failed = App(1440, 900), 0
    try:
        for size in o.size or SIZES:
            app.size(*map(int, size.split("x")))
            for name, start, ready in STATES:
                if name == "scenario": app.js("if(small())chooseExercise(2)")
                app.js(start); app.wait(ready)
                if name == "simulation": app.js("seek(2700)"); app.wait("Array.isArray(peek(t))"); app.js("paint()")
                w, h, bad = app.js(CHECK)
                if f"{w}x{h}" != size: bad.append(f"the window is {w}x{h}")
                failed += len(bad)
                for b in bad: print(f"FAIL {size} {name}: {b}", flush=True)
                if o.shots: o.shots.mkdir(parents=True, exist_ok=True); app.shot(o.shots / f"{size}-{name}.png")
            print(f"{size}: {len(STATES)} screens measured", flush=True)
    finally: app.quit()
    print("no problems" if not failed else f"{failed} problems")
    sys.exit(bool(failed))


if __name__ == "__main__": main()

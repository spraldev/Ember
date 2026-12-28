#!/usr/bin/env python3
# one picture per main screen for before and after comparisons
"""Pictures of every main screen of the real application, as lossless PNG files.

    gallery.py --out DIR [--size 1440x900] [--no-build]
"""
import argparse, pathlib
from app import App, build

DONE = "['{}'].every(k=>slots.get(k)?.state==='done')".format
SCREENS = [
    ("02-neighborhood-evacuation", "chooseExercise(0);go(0)", "!!factsOf()"), ("03-shared-fleet-assessment", "chooseExercise(1);go(0)", "!!factsOf()"),
    ("04-simulation", "chooseExercise(2);go(1);simulate()", "page===1&&sim?.state==='done'"), ("05-household", "ht=C.horizonS;go(2)", DONE("pair")),
    ("06-transportation", "go(3)", "!!fleetKnown()&&slots.get('fleet-more')?.state!=='running'"), ("07-stress-test", "go(4)", DONE("curve','failures")),
    ("08-improve-plan", "go(5)", DONE("projects','picked")), ("09-reports", "go(6)", "true"),
    ("10-model-information", "go(0);help()", "modal.open"), ("11-neighborhood-simulation", "modal.close();chooseExercise(0);go(1);E.t=430;render()", "!!known('ride',rideKey())"),
    ("12-shared-fleet-result", "chooseExercise(1);go(3)", "!!known('fleet-small',smallKey())")]


def main():
    o = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    o.add_argument("--out", type=pathlib.Path, required=True); o.add_argument("--size", default="1440x900"); o.add_argument("--no-build", action="store_true")
    o = o.parse_args()
    if not o.no_build: build()
    o.out.mkdir(parents=True, exist_ok=True)
    app = App(*map(int, o.size.split("x")))
    try:
        app.shot(o.out / "01-scenario-altadena.png")
        for name, start, ready in SCREENS:
            app.js(start); app.wait(ready)
            if name == "04-simulation": app.js("stop();seek(2700)"); app.wait("Array.isArray(peek(t))"); app.js("paint()")
            app.shot(o.out / f"{name}.png"); print(o.out / f"{name}.png", flush=True)
    finally: app.quit()


if __name__ == "__main__": main()

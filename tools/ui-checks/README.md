# UI checks

These open the real Ember app (its own pages and engine) in a borderless window with an empty home folder. Nothing under `desktop/` or `crates/` is changed.

```sh
python3 tools/ui-checks/layout.py                      # measures every screen at six window sizes
python3 tools/ui-checks/layout.py --size 1440x900      # one size only
python3 tools/ui-checks/gallery.py --out DIR           # one PNG of every main screen
```

`layout.py` fails if anything is cut off, covered or out of reach. `--no-build` uses the app as it was last built; the pages are built into it.

| File | What it does |
|---|---|
| `layout.py` | Measures every screen |
| `gallery.py` | Photographs every main screen, for before-and-after comparisons |
| `app.py` | Starts the app and talks to its page; used by both |
| `harness/` | Small Rust program that opens the app and answers those requests |

You need macOS, Rust, Python 3 and the Xcode command line tools. Pictures (`gallery.py` and `layout.py --shots`) also need Screen Recording permission for the program that starts them. The window appears on screen during a check but takes neither the mouse nor the keyboard.

# the real app behind a pipe so the checks can read its page and photograph its window
# it starts with an empty home folder so nothing saved earlier changes a picture
import json, os, pathlib, subprocess, tempfile, time

HARNESS = pathlib.Path(__file__).resolve().parent / "harness"


def build():
    env = {**os.environ, "PATH": f"{pathlib.Path.home() / '.cargo/bin'}{os.pathsep}{os.environ['PATH']}"}
    subprocess.run(["cargo", "build", "--release", "--locked", "--quiet"], cwd=HARNESS, env=env, check=True)


class App:
    """the desktop app behind a pipe that reads and sets its page"""
    def __init__(self, w, h):
        self.home = tempfile.TemporaryDirectory(prefix="ember-")
        env = {**os.environ, "HOME": self.home.name, "CFFIXED_USER_HOME": self.home.name}
        self.p = subprocess.Popen([HARNESS / "target/release/ember-ui-host"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env, bufsize=1)
        end = time.time() + 30
        while "window" not in self.send(c="win"):
            if time.time() > end: raise TimeoutError("the window did not open")
            time.sleep(.1)
        self.size(w, h)
        self.wait("typeof pv!=='undefined'&&pv&&!asking&&page===0&&!!spotted", 60)

    def send(self, **c):
        self.p.stdin.write(json.dumps(c) + "\n"); self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())
    def size(self, w, h):
        self.send(c="prepare", w=w, h=h); time.sleep(.5)
        self.info = self.send(c="win")
    def js(self, body):
        r = self.send(c="js", js=body)
        if "error" in r: raise RuntimeError(r["error"])
        return r.get("v")
    def wait(self, cond, limit=120):
        end = time.time() + limit
        while not self.js(f"return !!({cond})"):
            if time.time() > end: raise TimeoutError(cond)
            time.sleep(.05)
    def shot(self, path):
        time.sleep(.4)
        subprocess.run(["screencapture", "-x", "-o", "-l", str(self.info["window"]), str(path)], check=True)
    def quit(self):
        self.p.stdin.write('{"c":"quit"}\n'); self.p.stdin.flush()
        try: self.p.wait(5)
        except subprocess.TimeoutExpired: self.p.kill()
        self.home.cleanup()

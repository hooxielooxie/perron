"""Runs a debug build of Perron in a made-up world, outside the screen, and plays a script in it.

    python tools/look.py --theme light "loaded" "wait 900" "shot out.png" "press Settings" "shot menu.png"

Steps are described in src/ui/script.rs. The run ends by itself after the last step, with Perron's
own exit code, or with 3 if the time was over first. The person's own Perron, Claude windows, mouse
and settings are not touched: every folder and the registry key Perron uses are replaced.
"""
import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import demo

args = argparse.ArgumentParser()
args.add_argument("steps", nargs="*", default=["loaded", "wait 900", "shot look.png"])
built = Path(__file__).parent.parent / "target" / "debug" / ("perron.exe" if os.name == "nt" else "perron")
args.add_argument("--exe", default=str(built))
args.add_argument("--home", help="keep and reuse this world instead of a fresh one")
args.add_argument("--lang", default="en")
args.add_argument("--theme", default="dark")
args.add_argument("--profiles", type=int, default=3)
args.add_argument("--fresh", action="store_true", help="as before the first start: one profile, no guide seen yet")
args.add_argument("--running", default="personal,studio", help="profiles that look open")
args.add_argument("--links", default="1", help="0: links don't come to Perron yet")
args.add_argument("--claude", default="1", help="0: Claude Desktop is not installed")
args.add_argument("--size", default="", help="800x760")
args.add_argument("--scale", default="", help="2: every point becomes two pixels, for sharp pictures; the size stays in pixels")
args.add_argument("--args", default="", help="arguments for Perron itself, split at spaces")
args.add_argument("--env", action="append", default=[], help="NAME=VALUE")
args.add_argument("--timeout", type=float, default=40)
got = args.parse_args()

home = Path(got.home or tempfile.mkdtemp(prefix="perron-look-")).resolve()
if not (home / ".perron").exists():
    demo.make(home, got.lang, got.theme, got.profiles, got.fresh)
elif not (home / demo.MARK).exists():
    sys.exit(f"{home} is not a made-up world, so Perron is not started in it")


def full(step: str) -> str:
    verb, _, path = step.partition(" ")
    return f"shot {Path(path).resolve().as_posix()}" if verb == "shot" else step


script = home / "script.txt"
script.with_suffix(".log").unlink(missing_ok=True)
script.write_text("\n".join([*map(full, got.steps), "quit"]), encoding="utf-8")
env = {name: value for name, value in os.environ.items() if not name.upper().startswith(("CLAUDE", "ANTHROPIC", "PERRON"))}
env |= {
    "USERPROFILE": str(home), "HOME": str(home), "LOCALAPPDATA": str(home / "AppData" / "Local"),
    "APPDATA": str(home / "AppData" / "Roaming"), "XDG_CONFIG_HOME": str(home / ".config"),
    "XDG_DATA_HOME": str(home / ".local" / "share"),
    "PERRON_HOME": str(home / ".perron"), "PERRON_SCRIPT": str(script), "PERRON_RUNNING": got.running,
    "PERRON_HANDLES_LINKS": got.links, "PERRON_HAS_CLAUDE": got.claude, "PERRON_REGISTRY": r"Software\PerronTest", "PERRON_SHORTCUTS": str(home / "Shortcuts"),
}
if got.size:
    env["PERRON_SIZE"] = got.size
if got.scale:
    env["PERRON_SCALE"] = got.scale
env |= dict(pair.split("=", 1) for pair in got.env)
code = None
run = subprocess.Popen([got.exe, *got.args.split()], env=env, cwd=home, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                       text=True, encoding="utf-8")
try:
    said, errors = run.communicate(timeout=got.timeout)
except subprocess.TimeoutExpired:
    run.kill()
    said, errors = run.communicate()
    errors += f"stopped after {got.timeout:.0f} s: the script did not reach its end\n"
    code = 3
log = script.with_suffix(".log")
print(said + (log.read_text(encoding="utf-8") if log.exists() else ""), end="")
print(errors, end="", file=sys.stderr)
sys.exit(run.returncode if code is None else code)

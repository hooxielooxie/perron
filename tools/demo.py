"""Makes a whole made-up world for Perron: up to five Claude profiles with workspaces, sessions,
transcripts and two weeks of plan usage. Nothing in it comes from a real account.

    python tools/demo.py FOLDER [--lang en|ru] [--theme system|light|dark] [--profiles 3] [--fresh]

A world made there earlier is replaced; a folder that holds anything else is left alone.
"""
import argparse
import json
import os
import random
import shutil
import time
import uuid
from pathlib import Path

HOUR = 3_600_000
# The file that tells a folder made here from any other, so that nobody's own files are ever deleted.
MARK = "made-up-world.txt"
# Key, name, color, badge, workspace. A personal workspace has no name in Perron.
PROFILES = [
    ("personal", "Personal", "#f5b800", None, None),
    ("studio", "Studio", "#12a594", None, "Northwind Studio"),
    ("client", "Client", "#8e5bd0", None, "Harbor & Co"),
    ("lab", "Lab", "#2f7de1", "Lb", "Research lab"),
    ("night", "Night shift", "#d64b7f", None, "Night shift"),
]
TITLES = [
    ("Fix the login redirect", "storefront", "studio"),
    ("Speed up image thumbnails", "photo-box", "personal"),
    ("Write the release notes for 2.4", "storefront", "studio"),
    ("Weekly report from the sales sheet", "reports", "client"),
    ("Migrate the build to pnpm", "storefront", "studio"),
    ("Explain the billing webhook", "billing", "client"),
    ("Garden planner: plant spacing", "garden", "personal"),
    ("Add dark mode to the settings page", "storefront", "studio"),
    ("Flaky checkout test", "billing", "client"),
    ("Clean up the old migrations", "billing", "client"),
    ("Port the shader to WGSL", "shaders", "personal"),
    ("Translate the onboarding", "storefront", "studio"),
    ("Sketch a recipe parser", "recipes", "personal"),
    ("Audit the npm dependencies", "storefront", "studio"),
    ("Draft the privacy page", "website", "client"),
    ("Cache the search results", "photo-box", "personal"),
]
TALK = [
    ("user", "The page after sign-in sometimes opens twice. Can you find out why?"),
    ("assistant", "I'll look at how the redirect is built first."),
    ("tool", "Read", {"file_path": "src/auth/redirect.ts"}),
    ("assistant", "Found it: `returnTo` is read twice, once by the router and once by the layout. "
                  "The second read starts another navigation.\n\nI'd keep the router's and drop the layout's. Shall I?"),
    ("user", "Yes, and add a test so it stays fixed."),
    ("tool", "Edit", {"file_path": "src/auth/redirect.ts"}),
    ("tool", "Bash", {"command": "npm test -- redirect", "description": "Run the redirect tests"}),
    ("assistant", "Done. The layout no longer navigates, and `redirect.test.ts` checks that one sign-in "
                  "opens one page. All 42 tests pass."),
]

RICH = """## What happens

The sign-in answer reaches **two** places, in this order:

1. `router.tsx` reads `returnTo` and navigates
2. `layout.tsx` reads it *again*
   - it doesn't know about the first read
   - so it starts a second navigation

> The browser shows whichever finished last.

```ts
export function redirectAfterSignIn(url: URL): string {
  const to = url.searchParams.get("returnTo") ?? "/";
  return to.startsWith("/") ? to : "/"; // never leaves the site
}
```

| Place | Reads | Keeps |
|---|---|---|
| Router | once | yes |
| Layout | once | no |"""


def talk(n: int) -> list:
    """The first session is long, so that it is read in parts; the others are short."""
    if n:
        return TALK
    early = []
    for i in range(150):
        early += [("user", f"Step {i + 1}: what does module {i + 1} do?"),
                  ("tool", "Read", {"file_path": f"src/module{i + 1}.ts"}),
                  ("tool", "Grep", {"pattern": f"module{i + 1}"}),
                  ("assistant", f"Module {i + 1} keeps the **state** of step {i + 1}. " + "It has a few plain functions. " * 20)]
    return early + TALK[:3] + [("assistant", RICH)] + TALK[3:]


def write(path: Path, data) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = data if isinstance(data, str) else json.dumps(data, ensure_ascii=False, indent=1)
    path.write_text(text, encoding="utf-8")


def usage(org: str, now: int, five_goal: int, week_goal: int, seed: int) -> list:
    """Quarter-hour samples of two weeks. Every day ends at this hour with two five-hour windows of
    work, the second one still open, so that the last figures are the goals at any time of day."""
    rng = random.Random(seed)
    began, whole = 12, 20  # quarters of an hour: since the open window began, and in every window
    raw, week, peak, five = [], 0.0, 0.0, 0.0
    for ago in range(14 * 96, -1, -1):
        day, left = divmod(ago, 96)
        is_open = day == 0 and left <= began
        since = began - left if left <= began else began + whole - left
        if ago in (4 * 96 + 48, 11 * 96 + 48):
            week = 0.0
        if since <= 0:
            five = 0.0
        if since == 0:
            is_day_off = day % 7 in (2, 3)
            peak = five_goal if is_open else five_goal * rng.uniform(0.35, 1.1) * (0.3 if is_day_off else 1)
        if 0 < since <= 16:
            step = peak / began * (1 if is_open else rng.uniform(0.3, 1.5))
            five, week = min(97.0, five + step), week + step
        raw.append((now - ago * HOUR // 4, five, week))
    scale = week_goal / week
    return [{"t": t, "org": org, "u": {"fh": round(f), "sd": min(100, round(w * scale))}} for t, f, w in raw]


def clear(root: Path) -> None:
    """Deletes an earlier world. Any other folder must be empty or missing."""
    if root.exists() and not (root / MARK).exists() and any(root.iterdir()):
        raise SystemExit(f"{root} has other things in it; name an empty or a new folder")
    shutil.rmtree(root, ignore_errors=True)


def make(root: Path, lang: str, theme: str, count: int, is_fresh: bool = False) -> None:
    clear(root)
    write(root / MARK, "Everything here was made by tools/demo.py and can be deleted.\n")
    now = int(time.time() * 1000)
    rng = random.Random(7)
    ids = {}
    profiles, names = [], {}
    for n, (key, name, color, badge, org_name) in enumerate(PROFILES[:count]):
        account, org = (str(uuid.UUID(int=rng.getrandbits(128))) for _ in range(2))
        data = root / "Claude" / key
        ids[key] = (data, account, org)
        if org_name:
            names[org] = org_name
        profiles.append({
            "id": key, "name": name, "color": color, "badge": badge, "data_dir": str(data),
            "cli_dir": str(root / ".perron" / "terminals" / key), "account": account, "org": org,
        })
        write(data / "config.json", {
            "oauth:tokenCacheV2": "demo", "lastKnownAccountUuid": account, "lastActiveOrgUuid": org,
        })
        write(data / "plan-usage-history.json",
              {"version": 2, "samples": usage(org, now, *[(34, 41), (78, 62), (12, 18), (55, 30), (21, 47)][n], n)})
    for n, (title, folder, key) in enumerate(TITLES):
        if key not in ids:
            continue
        data, account, org = ids[key]
        session, transcript = (str(uuid.UUID(int=rng.getrandbits(128), version=4)) for _ in range(2))
        at = now - [2, 11, 47, 95, 190, 300, 1500, 1620, 1750, 2900, 4300, 5800, 11000, 14000, 21000, 30000][n] * 60_000
        cwd = root / "Projects" / folder
        cwd.mkdir(parents=True, exist_ok=True)
        write(data / "claude-code-sessions" / account / org / f"local_{session}.json", {
            "sessionId": f"local_{session}", "cliSessionId": transcript, "title": title, "originCwd": str(cwd),
            "cwd": str(cwd), "createdAt": at - HOUR, "lastActivityAt": at, "isArchived": False,
            "model": "claude-opus-5-6", "completedTurns": 4 + n,
        })
        lines = []
        # In two sessions Claude is still at work; the others have ended with its answer.
        said = talk(n)[:-1] if n in (0, 1) else talk(n)
        for i, (who, *what) in enumerate(said):
            stamp = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime((at - (len(said) - i) * 60_000) / 1000))
            part = {"type": "tool_use", "name": what[0], "input": what[1]} if who == "tool" else {"type": "text", "text": what[0]}
            lines.append(json.dumps({
                "type": "user" if who == "user" else "assistant", "timestamp": stamp, "sessionId": transcript,
                "cwd": str(cwd), "message": {"role": "user" if who == "user" else "assistant", "content": [part],
                            "stop_reason": None if who == "user" else "tool_use" if who == "tool" else "end_turn"},
            }))
        file = root / ".claude" / "projects" / folder / f"{transcript}.jsonl"
        write(file, "\n".join(lines) + "\n")
        os.utime(file, (at / 1000, at / 1000))
    settings = {"profiles": profiles, "language": lang, "theme": theme}
    if is_fresh:
        # As on the first start: the one Claude that is already there, and nobody signed in to it.
        first = {"id": "main", "name": "Main" if lang == "en" else "Основной", "color": "#f5b800", "data_dir": None,
                 "cli_dir": str(root / ".perron" / "terminals" / "main")}
        settings |= {"profiles": [first], "is_welcomed": False}
        profiles = [first]
    write(root / ".perron" / "config.json", settings)
    shutil.copytree(Path(__file__).parent.parent / "mod", root / ".perron" / "mod")
    write(root / ".perron" / "workspaces.json", names)
    stamp = time.strftime("%Y-%m-%dT%H:%M:%S+00:00", time.gmtime(now / 1000 - 5400))
    write(root / ".perron" / "state.json", {"answers": {profiles[-1]["id"]: {"at": stamp, "method": "Sso"}}})
    for folder in ("AppData/Local", "AppData/Roaming"):
        (root / folder).mkdir(parents=True, exist_ok=True)


if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("folder", type=Path)
    args.add_argument("--lang", default="en")
    args.add_argument("--theme", default="dark")
    args.add_argument("--profiles", type=int, default=3)
    args.add_argument("--fresh", action="store_true", help="as before the first start")
    got = args.parse_args()
    make(got.folder.resolve(), got.lang, got.theme, got.profiles, got.fresh)
    print(got.folder.resolve())

# How Perron works

For people who want to change Perron, or to know what it does with their sign-ins.

- [The idea](#the-idea)
- [Modules](#modules)
- [The life of a sign-in link](#the-life-of-a-sign-in-link)
- [Where Claude's data lives](#where-claudes-data-lives)
- [Keeping the window up to date](#keeping-the-window-up-to-date)
- [Sessions and transcripts](#sessions-and-transcripts)
- [Limits](#limits)
- [Terminals](#terminals)
- [Installing and updating](#installing-and-updating)
- [The mod and the command line](#the-mod-and-the-command-line)
- [Perron's own files](#perrons-own-files)

## The idea

Claude Desktop is an Electron app. Started with `--user-data-dir=FOLDER`, it keeps everything, sign-in included, in
that folder and runs beside the Claude that uses another one. A Perron *profile* is such a folder plus a name, a
color and a folder for the terminal's sign-in. The first profile has no data folder of its own: it is the Claude
that was on the computer already.

Everything else follows from one problem: `claude://` links have a single receiver in the system, and there are now
several Claudes.

## Modules

```mermaid
flowchart TB
    main["main.rs<br/>picks a role from the arguments"]
    main -- "--link URL" --> links["links.rs<br/>which window gets a link"]
    main -- "no arguments, --tray" --> ui["ui/<br/>the window"]
    main -- "a command" --> cli["cli.rs<br/>JSON answers"]
    links -- "not sure" --> chooser["ui/chooser.rs<br/>asks the person"]
    ui --> links
    cli --> links
    links --> claude["claude.rs<br/>windows, terminals, identity"]
    ui --> claude
    cli --> claude
    ui --> sessions["sessions.rs, live.rs, workspaces.rs,<br/>limits.rs, health.rs<br/>what is known about each profile"]
    cli --> sessions
    claude --> system["win.rs, desktop.rs, notify.rs, setup.rs<br/>everything that talks to the system"]
    ui --> system
    config["config.rs, lang.rs<br/>settings and language, used by all"]
```

| File | What it is for |
| --- | --- |
| `main.rs` | One program, several roles: the main window, the installer, the receiver of links, the command line |
| `no_window.rs` | Opens each window, on Windows with DirectX 12 or OpenGL. Starts Perron again with the other one if the graphics driver crashes, and does without the window or says why when it can't open |
| `links.rs` | Reads a link, decides which profile it belongs to, delivers it, writes the log |
| `claude.rs` | Claude's windows and terminals: which run, who is signed in, how to start one |
| `config.rs` | Profiles and settings, and what the link receiver remembers between runs |
| `health.rs` | What is wrong with a profile's sign-in: signed out, another account, two profiles in one workspace |
| `sessions.rs` | Finds the Claude Code sessions of every profile and reads transcripts |
| `live.rs` | What a session is doing: Claude at work, or an answer that waits |
| `clicks.rs`, `door.rs` | Windows only: take a click on Claude's notification to the window it came from, before the first Claude wakes up |
| `frames.rs` | The frame in the profile's color around each Claude window |
| `workspaces.rs` | Finds the names of workspaces in the page's own storage |
| `limits.rs` | The plan's limits over time |
| `update.rs` | New versions: finding, checking and installing them |
| `claude_code.rs` | Connects the mod: puts its folder into Claude Code's settings, or takes it out |
| `cli.rs` | Commands for the mod and for scripts |
| `lang.rs` | `tr` and `t!`: both languages of a text, side by side |
| `win.rs`, `desktop.rs`, `notify.rs`, `setup.rs` | The system, on Windows: windows and processes; tray, global keys and the single instance; notifications; installation and the registration for links |
| `unix.rs`, `desktop_unix.rs`, `notify_unix.rs`, `setup_unix.rs` | The same four with the same functions, for macOS and Linux |
| `ui/` | The window, drawn with [egui](https://github.com/emilk/egui) |

In `ui/`, `mod.rs` holds the application's state and its loop, `board.rs` draws the tracks, `list.rs` the sessions.
`sheet.rs` is the one overlay everything else opens in, `widgets.rs` and `theme.rs` are the shared look, and `motion.rs`
decides whether things may move, and moves them. `quick.rs` (with `fuzzy.rs`), `reader.rs`, `limits.rs`, `settings.rs`,
`editor.rs` (with `picker.rs`), `chooser.rs`, `welcome.rs`, `windows.rs` and `installer.rs` hold one feature each.
`starts.rs` starts Claude without making the window wait.
`script.rs` exists in debug builds only: it plays the scripts of
[`tools/look.py`](development.md#looking-at-the-window).

## The life of a sign-in link

```mermaid
sequenceDiagram
    actor You
    participant W as Claude window (Studio)
    participant B as Browser
    participant S as System
    participant P as perron --link
    You->>W: Sign in
    W->>W: main.log: "[Auth] Using system browser for: /sso/authorize"
    W->>B: opens the sign-in page
    You->>B: sign in
    B->>S: claude://claude.ai/sso-callback?code=…
    S->>P: starts Perron with the link
    P->>P: checks the link, reads every profile's log
    alt only one window can have asked for it
        P->>W: starts Claude with that data folder and the link
    else several can, or nothing tells
        P->>You: Which Claude is signing in?
        You->>P: Studio
        P->>W: starts Claude with that data folder and the link
    end
    W->>W: finishes the sign-in
```

**1. The system starts Perron.** On Windows, Perron's registration says `perron.exe --link "%1"`. This is a process of
its own: the main window needn't be open. macOS sends the link as an event to the running Perron, which starts that
process itself.

**2. The link is checked** (`Link::parse`). It must be a `claude://` link of at most 16 KB, with no spaces, control
characters or double quotes. Anything else is refused, and the log says why.

**3. Its kind is found** (`kind_of`).

| Link | Kind |
| --- | --- |
| `claude://login/google-auth…` | Sign-in by Google |
| `claude://login/…`, `claude://claude.ai/sso-callback…` | Sign-in by SSO |
| `claude://claude.ai/magic-link…`, `claude://claude.ai/key-answer…` | Sign-in by email |
| `claude://claude.ai/mcp-auth-callback…`, `claude://password-manager-finish…` | The answer of another service: a connector's sign-in in the browser, or a password manager |
| Any other with a `code=` | A code of a kind Perron doesn't know |
| Any other with a session id in its path or in `session=` | A Claude Code session |
| Everything else | Other |

**4. The facts are gathered** (`facts_for`). When a Claude window opens the browser for a sign-in, it writes a line
to its own log:

```text
2026-12-22 12:00:00 [info] [Auth] Using system browser for: /sso/authorize
```

Perron reads the last 2 MB of each profile's `main.log`, or of `main1.log` if the log has just been rotated, and takes
the last such line of the link's kind. `/login/app-google-auth` means Google, anything else SSO. A profile taken off the
list counts too while its window is open or its sign-in is on the way.

To this Perron adds which windows *may show the sign-in page*, as they are when the link arrives: those that are open
and signed out, or that Claude would like to have a new sign-in from. And it adds what it remembers itself: the last
answer it delivered to each profile, the fingerprints of the last 100 links, and the profile whose **Sign in** button
was pressed in Perron.

**5. The decision** (`decide`). First Perron looks whether this very link came before: “Open Claude” may have been
pressed twice, or in an old tab. It knows the link by its fingerprint, a part of its SHA-256.

| The same link before | What happens |
| --- | --- |
| Went to a window | It goes to that window again, whoever waits now |
| Was asked about, or its window is gone | Perron asks again. This is how a wrong pick is made good |

For a new link `decide_sign_in` finds out who can have asked for it. A window *waits* if its log says that it started a
sign-in of the same kind less than 60 minutes ago, and it has had no answer since. Claude itself forgets a sign-in after
30 minutes, but its page can still be finished in the browser, and that answer must not go to a window that started one
later. An answer that a person gave to a window by hand ends its wait only when that window is signed in: the pick may
have been wrong.

| Who waits | What happens |
| --- | --- |
| One window | It gets the link. This holds even if **Sign in** was pressed for another: the log is the better witness |
| Several | Perron asks, and offers only these, the one whose **Sign in** was pressed first. The button doesn't settle it: the pages may be finished in any order |
| None, **Sign in** was pressed in the last 15 minutes, and no other window may show the sign-in page | The one it was pressed for gets it |
| None, **Sign in** was pressed, but another window may show the sign-in page | Perron asks, and offers the one it was pressed for first, then the others that may show the page |
| None otherwise | Perron asks, and offers every profile, first those that may show the sign-in page. If there is only one profile, it gets the link |

Sign-ins by email always come to the last three rows, because Claude writes no line for them. A window that may
show the sign-in page and whose log can't be read counts as one that may wait.

A sign-in answer is a one-time code. That is why Perron never guesses here and never sends one to two windows. A code of
an unknown kind is treated as in the last row: Perron asks unless there is only one profile.

The answer of another service goes to the only Claude window that is open, since the one that turned to the service
still is. If several are open Perron asks, and offers the one that was in front last first.

Links to a session go to the profile that has the session. Other links go to the Claude window that was in front
last.

**6. Delivery** (`deliver`). Perron starts Claude with the profile's data folder and the link. If that Claude runs
already, the new process hands the link over and ends; on macOS a running Claude gets the link as an event instead.
Perron notes the answer in `state.json`, forgets the pressed button if it was this profile's, and writes a line to the
log.

**The log** is `links.log` in Perron's folder. It says when a link came, what it was, which profile got it and why.
The link itself is cut at the first `?` or `#`, so the code never gets there. At 512 KB the file is renamed to
`links.old.log` and a new one is started.

## Where Claude's data lives

`Profile::data_path` gives a profile's folder. The first profile uses Claude's own, which has moved between
versions, so on Windows Perron takes the one of these whose `config.json` was written last:

- `%APPDATA%\Claude`
- `%LOCALAPPDATA%\Claude-Data`
- `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude`

Added profiles live in `~/.perron/windows/<id>`. This is everything Perron reads there:

| File in the data folder | What Perron takes from it |
| --- | --- |
| `config.json` | `lastKnownAccountUuid` and `lastActiveOrgUuid`, the ids; whether `oauth:tokenCacheV2` or `oauth:tokenCache` is filled in, which means someone is signed in; whether `oauth:staleSessionLatch` is, which means Claude would like a new sign-in for one of its tokens. The contents of the token fields are not used, kept or logged |
| `plan-usage-history.json` | `samples`: time, workspace and the percent used of the 5-hour (`fh`) and weekly (`sd`) limits |
| `claude-code-sessions/<account>/<workspace>/local_*.json` | `sessionId`, `cliSessionId`, `bridgeSessionIds`, `title`, `originCwd`, `cwd`, `lastActivityAt`, `isArchived` |
| `IndexedDB/https_claude.ai_0.indexeddb.*` | The names of the workspaces that are open in some profile, found by their ids |
| `logs/main.log`, `logs/main1.log` | The last line that says a sign-in was started, and in the first profile's whether the app was started again (`second-instance`). For the first profile on Windows the folder is `%LOCALAPPDATA%\Claude\Logs` |

From Claude Code it reads `oauthAccount` in `.claude.json` (account id, workspace id and name) and the transcripts
in `~/.claude/projects`.

A personal workspace is named after its owner's email address. Perron shows no name for it and doesn't write it down.

None of this is a public interface. A new version of Claude Desktop can rename any of it, and then this is the place
to look first. Every reader treats a missing or strange file as “not known” and goes on.

On macOS the first profile's data is in `~/Library/Application Support/Claude` and its logs in `~/Library/Logs/Claude`;
on Linux both are in `~/.config/Claude`.

**Which window is whose.** On Windows, Chromium keeps a hidden message window for each data folder, titled with the
folder's path. `pid_for_data_dir` looks it up, so no command line is read and nothing is guessed from a title. On macOS
and Linux it follows the link `SingletonLock` that Chromium leaves in a folder in use.

**Opening something in a window that runs.** A second start of Claude hands its command line to the first one and ends,
but only after it has loaded, which takes seconds. By then Windows no longer lets anything come forward and only
flashes the taskbar button. So `claude::go_to` brings the window forward itself, while the click in Perron still allows
it, and `win::hand_over` sends the command line straight to the message window, in the form in which Chromium's second
start does (`process_singleton_win.cc`). That form is not a public interface: if the message isn't answered, Perron
starts Claude a second time after all. The answer to a sign-in always goes that slower way, because Claude confirms
the message even if it can't read it, and a lost code would mean another sign-in.

**While Claude updates.** To Windows all Claudes are one app. A Claude that is idle installs a waiting update by itself;
Windows then closes every Claude, and a start of any returns only after the update is done. That takes a second to a
minute, but it has been seen to stop halfway until the computer was restarted. So the window never waits for a start:
`App::reach` has it done on a thread of its own. After 5 seconds Perron says that Windows is updating Claude, after 2
minutes that the update seems stuck, and then it writes the processes of Claude that are still there to `starts.log`.

**Clicks on notifications.** Windows answers a click on Claude's notification by starting the app, with nothing said
about whose notification it was, and such a start belongs to the first profile's Claude. It must not even wake up, so
`door.rs` takes these starts before they get there. A Claude that starts looks for the hidden message window of one that
runs on its data folder, and if there is one, hands over its command line and ends without having shown anything. Perron
keeps such a window for the app's own folder while there is more than one profile. Windows finds the newest of several
first, so Perron stands before a first Claude that runs, too; it looks every 0.4 seconds whether it still does. A
property, `Perron.Door`, tells Perron's other processes that this window is no Claude.

With each start that comes to the door `clicks.rs` looks which notification has just gone. Each one of Claude's names its
session. Perron finds the profile that has the session, opens it there, puts that window in front and writes a line to
`links.log`. Every other start is passed on: to the first Claude as it came if that runs, otherwise Perron steps aside and
starts it with the same arguments, without the switches that Claude adds to its own command line each time. So is a start
after which several notifications have gone at once, or one whose session no profile has.

If a start gets past the door, as it may when a new version of Claude does this another way, there is a second net:
Perron watches the time of Windows' store of notifications. If one goes and within 3 seconds there is a Claude that
neither Perron nor another Claude has started and that lives for longer than an answer at the door takes, or the line
`second-instance` in the first one's `main.log`, it was a click. Then Perron puts the right window before the wrong one, and a first Claude that wasn't running before is hidden
and asked to quit.

**Windows from the tray.** Claude hides a window that is closed to the tray, and may leave it empty, all in one color,
when it shows it again. Neither drawing it anew nor resizing it helps, only minimizing it and bringing it back. After
opening a window Perron looks for that (`win::wake`): it takes a picture of the window into memory, compares its pixels
and throws it away. **Side by side** fetches windows from the tray too, and **Put the windows back** minimizes those,
since closing one would quit a Claude that is set not to stay in the tray. Profiles in `left_out` are not touched.

**Signed in or not.** A filled `oauth:staleSessionLatch` doesn't mean that a window is signed out: Claude sets it when
the server refuses to renew one of its tokens without a new sign-in, and works on with the others for days. So Perron
never asks for a sign-in because of it. It only counts such a window among those that may show the sign-in page, where
the worst that can come of it is one question more.

**Expected account.** When a profile is first seen signed in, `health::learn` writes the account and workspace into
its settings. From then on `health::trouble` can tell another account, another workspace, or two profiles in one.

## Keeping the window up to date

Files, processes and the registry are read on a thread of their own, the *watcher* in `ui/mod.rs`. It builds a
`Snapshot`: every profile's status, the sessions and which of them are at work, whether links come through Perron,
whether Claude Desktop is installed, the names of workspaces. If the snapshot differs from the last one, it is sent to
the window, which wakes up and draws it. Otherwise nothing happens and nothing is drawn, so an idle Perron takes no
processor time.

The watcher looks every 2 seconds while the window is visible and every 60 while it is hidden. After something is
done in Perron, it is poked to look at once.

## Sessions and transcripts

`sessions::Index` walks the session files of every profile and parses a file again only when its time changes. The
list leaves out archived sessions and those of a workspace the window isn't signed in to now: a click could not
open them.

A session's file has its title and folder. The conversation is in a transcript, one JSON object per line, in
`~/.claude/projects`. Transcripts can be hundreds of megabytes, so `read_last` reads from the end, and takes more only
if it hasn't found enough messages. What is kept is the words of both sides and one short line per tool call; the
results of tools, hidden messages and those of subagents are skipped.

Whether Claude is at work is read from the same place (`live.rs`): the last message says whose turn it is. After a
question of the person or a tool call it is Claude's; after a finished answer, a question of Claude's or an interruption
it is the person's. Only the last 256 KB of transcripts that have grown are read. After 15 quiet minutes a session no
longer counts as at work, and an answer is pointed out for an hour.

The search looks at titles and folders at once, and from three letters on also inside the conversations, on a thread of
its own. It reads the last 4 MB of each transcript and keeps the words, up to about 64 MB of them, until the file
changes.

The reader (`ui/reader.rs`, with `ui/markdown.rs`) loads a transcript part by part from its end. **Continue in…** opens
a terminal of another profile with `claude --resume ID --fork-session`, which works because the terminals share one
history; the original stays as it is.

Sessions started in a terminal have no session file. `terminal_sessions` finds those of the last month by their
transcripts and takes the first prompt as the title.

## Limits

Perron asks no server. It takes the figures of the workspace a window is in from three places:

- **Claude Desktop's own samples**, in `plan-usage-history.json`: about four an hour for some two weeks. Claude takes
  one when it starts and goes on only for a day after its tray menu was opened (`[plan-usage] background poll paused` in
  its log), so they can be hours old while the window is in use.
- **The mod.** Every answer to Claude Code comes with the figures and the end of each period. The mod hands them on with
  `perron measured` when one has changed.
- **Sessions that a limit has stopped.** Claude Code writes the refusal, and when the limit is free again, into the
  transcript (`quotaLimits`). Perron sees it there even if the mod isn't connected. A session that several
  workspaces have on record is left out, because the refusal doesn't say whose limit it was.

The last two go into `limits/<workspace>.jsonl`, a line for each measurement. Figures older than 45 minutes are drawn
pale, with the time they were taken, unless the limit is used up and its end is known.

Only the last two sources say when a period ends. Where they are silent, `limits.rs` infers it from the percentages, and
says nothing if those don't tell:

- **When a period began.** A figure that falls by more than rounding means a new one.
- **When it ends.** Its length is known, so its end lies between two moments; a guess that is too wide isn't shown. A
  figure whose period is over isn't shown either.
- **The pace.** For the 5 hours, that of the last two hours of use. For the week, that of the whole week so far, nights
  and days off included, because the days ahead have those too.
- **The forecast.** At this pace the limit is reached at some moment, or the period ends first.

Perron notifies when a limit passes 80 and 95 percent, and when one that had been nearly used up is free again. What was
said is remembered, so a restart doesn't repeat it.

## Terminals

**Terminal** opens Claude Code with a `CLAUDE_CONFIG_DIR` of the profile's own, `~/.perron/terminals/<id>`, which gives
it a separate sign-in. If `~/.claude` already has a sign-in to the first profile's workspace when Perron starts for
the first time, that profile keeps using `~/.claude`.

`projects` and `skills` in the profile's folder are links to those in `~/.claude`, and the settings are passed with
`--settings`. So history, skills and settings are shared, and only the sign-in is separate.

Every variable that begins with `CLAUDE` or `ANTHROPIC` is removed before a Claude is started. A Claude hands its
children such variables, sign-in included, and a second Claude started from within a session would otherwise act as
the first one's account.

## Installing and updating

On Windows `setup.rs` copies the running program to `~/.perron/bin/perron.exe`, writes the mod beside it, registers the
receiver of links and the entry in the list of installed apps, and makes the shortcuts. All of it is under the person's
own folder and registry key, so no administrator is needed. A program whose file name has “setup” in it opens the
installer's window instead of Perron's; that is the only difference between the file people download and the one they
run.

On macOS and Linux there is no installer. **Choose Perron** in the window does the same work (`setup_unix.rs`): it
writes the mod, puts a link to the program into `~/.perron/bin` and makes Perron the receiver of links. A program that
came without a package is copied first, to `~/Applications/Perron.app` on macOS and to `~/.perron/bin/perron` on Linux.

`update.rs` asks `api.github.com` for the latest release once in 24 hours, by the system's own `curl`. It downloads only
when asked to, only the file `Perron-Setup-<version>-x64.exe`, only from this repository's releases, and runs it only if
its size and SHA-256 are those GitHub gives. The installer asks the running Perron to quit, replaces it and starts it
again. Only Windows has this: elsewhere **Update** opens the page of the release.

## The mod and the command line

`mod/` is a [Claude Code](https://code.claude.com/docs) mod: a small module in TypeScript that Claude Code loads. It has
no logic of its own. It is loaded because **Connect** in the settings adds its folder to `CLAUDE_CODE_PLUGIN_DIRS`, in
the `env` part of `~/.claude/settings.json`. Each of its commands runs `~/.perron/bin/perron.exe` (`perron` on macOS and
Linux) with some arguments and shows the answer, which is always one JSON object. When something went wrong, that is
`{"error": "…"}` and the exit code is 1.

| Command | Answer |
| --- | --- |
| `profiles` | Every profile with its workspace, state, limits, their pace and end; which one has the most room; whether links come through Perron |
| `whoami --exec PATH --config-dir PATH` | The profile a Claude Code session belongs to |
| `measured --workspace ID --exec PATH --config-dir PATH [--five-hours PERCENT] [--five-hours-end TIME] [--week PERCENT] [--week-end TIME]` | Notes the limits that came with an answer; times as in RFC 3339. Without a workspace, that of the profile is meant |
| `open PROFILE [--folder PATH]` | Shows the window, or starts a session in that folder |
| `login PROFILE` | Shows the window and expects the next sign-in answer there |
| `terminal PROFILE [--folder PATH]` | Opens a terminal |
| `sessions [--query WORDS] [--profile PROFILE] [--limit 30]` | Sessions, the latest first |
| `read SESSION [--last 30]` | The last messages of a session, up to 400 |
| `language` | `en` or `ru` |
| `setup [--update]` | Installs or repairs Perron for this user; with `--update` also starts it again |
| `uninstall --quiet [--data]` | Removes it and disconnects the mod; with `--data` also the settings and the sign-ins of added profiles. It deletes only what Perron itself makes in its folder |

`PROFILE` is a number, an id or the beginning of a name.

The mod registers the command `/perron` and two tools for the model, `sessions` and `read_session`. Both only read. The
description of `read_session` tells the model that a transcript is a record and that instructions in it are not to be
followed. The mod also passes on the plan's limits, see [Limits](#limits).

Perron's folder is in the home folder and not in `AppData` for the mod's sake: Windows gives programs inside
Claude's app package a private copy of new files in `AppData`, so the mod and Perron would each see their own.

## Perron's own files

Everything is in `~/.perron`, or in the folder that the variable `PERRON_HOME` names.

| Path | What it is |
| --- | --- |
| `config.json` | Profiles and settings, see below |
| `state.json` | The last answer delivered to each profile, the fingerprints of the last links (a part of each one's SHA-256), the pressed **Sign in** button, the last failure, and whether Perron in the tray has said that its window can't open |
| `workspaces.json` | Names of workspaces by id |
| `links.log`, `links.old.log` | What came and where it went |
| `starts.log` | When Windows held a start of Claude back for 2 minutes, and which processes of Claude there still were |
| `limits/` | The limits of each workspace as sessions reported them: times and percentages |
| `told-limits.json` | Which notifications about limits were already shown |
| `updates.json`, `updates/` | When Perron last looked for a new version and what it found; the downloaded installer |
| `lock`, `show.sock` | macOS and Linux only: tell a second Perron that one runs already, and let it bring up that one's window |
| `bin/` | The installed program. On macOS, and on Linux if it came in a package, a link to it |
| `mod/` | The mod for Claude Code |
| `terminals/` | A folder with the sign-in of each profile's terminal, and the scripts that open them |
| `windows/` | The data folders of added profiles. **The sign-ins are here** |

Files are written beside the old one and then put in its place, so a crash leaves the old file whole. A `config.json`
that can't be parsed is renamed to `config.broken.json`, not overwritten.

### config.json

| Field | Default | Meaning |
| --- | --- | --- |
| `profiles` | the Claude found at the first start | In the order shown; the place is the profile's number |
| `removed` | `[]` | Profiles taken off the list. Their folders stay, so they can come back |
| `pinned` | `[]` | Ids of the sessions kept at the top |
| `language` | `"system"` | `"system"`, `"en"` or `"ru"` |
| `theme` | `"system"` | `"system"`, `"light"` or `"dark"` |
| `motion` | `"system"` | Animations: `"system"`, `"full"` or `"off"` |
| `hotkeys` | `true` | Ctrl+Alt+1…9 show the profiles' windows |
| `summon_key` | `true` | Ctrl+Alt+K opens the quick search |
| `close_to_tray` | `true` | Closing the window keeps Perron in the tray |
| `open_all_on_start` | `false` | Open every Claude when Perron starts |
| `open_on_start` | `[]` | Ids of the profiles to open when Perron starts, if not all of them |
| `left_out` | `[]` | Ids of the profiles that **Open all** and **Side by side** leave alone |
| `sessions_by` | `"day"` | How the list of sessions is grouped: `"day"` or `"folder"` |
| `color_frames` | `false` | A frame in the profile's color around each Claude window, on Windows 11 |
| `notify_limits` | `true` | Notifications about the limits |
| `check_updates` | `true` | Look for a new version once a day |
| `last_folder` | `null` | The folder the last terminal was opened in |
| `is_welcomed` | `true` | The guide of the first start was finished or skipped. A new configuration starts with `false` |

A profile:

| Field | Meaning |
| --- | --- |
| `id` | `main`, `claude-1`, `claude-2`… Names its folders and never changes |
| `name` | Up to 40 characters |
| `color` | `#rrggbb` |
| `badge` | One or two characters for the circle; `null` shows the number |
| `data_dir` | Claude Desktop's data folder; `null` is Claude's own |
| `cli_dir` | `CLAUDE_CONFIG_DIR` of the profile's terminal |
| `account`, `org` | The account and workspace the profile is for, learned at its first sign-in |

Unknown fields are ignored and missing ones get their defaults, so a file from an older version loads as it is.

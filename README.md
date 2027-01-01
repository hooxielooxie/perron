<div align="center">

# Perron

**Several Claudes on one computer, each with its own sign-in.**

[![CI][ci-badge]][ci] [![Release][release-badge]][release] [![License: MIT][license-badge]](LICENSE)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/hero-light.png">
  <img src="docs/images/hero.png" width="800"
       alt="Perron's window: three profiles drawn as railway tracks, with state and limits, above the recent sessions">
</picture>

[Install](#install) · [First steps](#first-steps) · [Privacy](#privacy) · [Troubleshooting](docs/troubleshooting.md)

</div>

Perron is a small program for people with more than one Claude account or workspace. It opens a Claude Desktop window
for each of them and brings every sign-in answer back to the window that asked for it. The plan limits and the Claude
Code sessions of all of them are in one place.

It runs on Windows 10 and 11, and as a preview on macOS and Linux. It is free and open source, and has no account and no
telemetry. Your sign-ins stay where Claude keeps them, on your computer.

Perron is not affiliated with Anthropic. Claude is a trademark of Anthropic.

## Why it exists

You can start Claude Desktop twice, with a separate data folder for a second account. Signing in is where that breaks:
the browser sends the answer back as a `claude://` link, and the system hands every such link to one program, whichever
window started the sign-in. The answer reaches the wrong window, and the right one keeps waiting.

Perron stands in between. It takes the link, finds out which window started that sign-in, and passes the link to that
window alone. When it can't tell for sure, it asks you. It never guesses a sign-in.

The name is the German word for a railway platform: the main window draws your Claudes as tracks, and a sign-in turns
off to the one that waits for it.

## What it does

- **Profiles.** One row for each Claude: its window, workspace, plan limits, and what is wrong with its sign-in, if
  anything. Name, color and badge are yours to choose.
- **Sign-ins that arrive.** By Google, SSO or a link from an email, also when two windows sign in at once.
- **Sessions of every window.** The Claude Code sessions of all profiles in one list, by day or by folder, with pins.
  It shows where Claude is working now and where it has answered. The search also looks inside the conversations.
- **Quick search.** <kbd>Ctrl</kbd>+<kbd>K</kbd> finds profiles, sessions, folders and commands; <kbd>Tab</kbd> shows
  what else can be done with one.
- **Limits.** How the 5-hour and weekly limits were used, when they will run out at this pace, which profile has the
  most room, and a notification when a limit is nearly used up.
- **Reader.** Read a conversation without opening its window, find words in it, save it as Markdown, or continue a copy
  of it under another profile.
- **Windows.** Put them side by side and back again, also those closed to the tray. Close them for good, leave out
  one you don't use now, see how much memory each takes, and drop a folder on a profile to start a session there. On
  Windows 11 each can have a thin frame in its profile's color.
- **Terminals.** Opens Claude Code in a folder with that profile's own sign-in. History and skills stay shared.
- **`/perron` in Claude Code.** Switch windows from a session, and let Claude read what another session did.

<table>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="docs/images/quick-light.png">
        <img src="docs/images/quick.png"
             alt="The quick search: two letters typed, and matching profiles, folders, commands and sessions below">
      </picture>
      <br>Quick search
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="docs/images/limits-light.png">
        <img src="docs/images/limits.png"
             alt="The limits of one profile: how much is used, when each runs out or starts anew, and a chart of a day">
      </picture>
      <br>Limits
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="docs/images/reader-light.png">
        <img src="docs/images/reader.png"
             alt="A conversation in the reader, with buttons to continue it elsewhere or to open it in Claude">
      </picture>
      <br>Reader
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="docs/images/settings-light.png">
        <img src="docs/images/settings.png"
             alt="The settings, open at Appearance: theme, what moves, and frames for Claude's windows">
      </picture>
      <br>Settings
    </td>
  </tr>
</table>

Perron speaks English and Russian, follows the system's light or dark theme, and does nothing while nothing changes.

## Install

Perron works with [Claude Desktop](https://claude.ai/download), which has to be installed first.

### Windows 10 and 11

Download `Perron-Setup-<version>-x64.exe` from the [latest release][release], start it and press **Install**. It is a
single file and needs no administrator rights: everything goes into `.perron` in your user folder. The same file
updates or repairs an installed Perron.

The file is not signed with a paid certificate, so SmartScreen may say that Windows protected your PC. Choose
**More info**, then **Run anyway**. To check the file first, compare it with `SHA256SUMS` in the release, or ask
GitHub whether its own build made it. This needs [GitHub's command line](https://cli.github.com):

```console
gh attestation verify Perron-Setup-<version>-x64.exe --repo hooxielooxie/perron
```

### macOS and Linux (preview)

These builds are new and have been tried far less than the one for Windows. Expect rough edges, and please
[report them](https://github.com/hooxielooxie/perron/issues).

- **macOS 11 or later:** open the `.dmg` and drag Perron to Applications. The app is not notarized; if macOS refuses to
  open it, allow it in System Settings, Privacy & Security.
- **Linux, x86-64:** a `.deb` for Debian and Ubuntu, an AppImage and a `.tar.gz` for the rest. Perron starts Claude by
  the command `claude-desktop`. Under Wayland, the keys that work from any program are not available.

Only Windows lets Perron put Claude's windows side by side and frame them. Only there does it install its updates
itself; elsewhere it opens the page of the new release.

## First steps

A guide opens with Perron the first time and leads through three steps:

1. **Your Claudes.** The one you have is there already. Add a line for every other account or workspace and name it.
2. **Links.** Press **Open Windows’ settings** and pick Perron for `CLAUDE` links. Windows lets only you make this
   choice, and once is enough. On macOS and Linux the button is **Choose Perron**.
3. **Sign-ins.** Press **Sign in** next to each profile. A new Claude window opens; sign in there as usual.

If you skip the guide, **Add a profile**, **Choose Perron** and **Sign in** in the main window do the same.

The first time a profile is signed in, Perron remembers which account and workspace it is for, and tells you if the
window later turns up in another one.

## Keys

| Key | What it does |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>1</kbd>…<kbd>9</kbd> | Show that profile's window, from any program |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>K</kbd> | Quick search, from any program |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Quick search |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search the list of sessions |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | Add a profile |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |
| <kbd>Esc</kbd> | Close what is open, or clear the search |

The keys that work from any program can be turned off in the settings.

## Perron inside Claude Code

The mod adds the command `/perron` to Claude Code and shows the current profile in its status line. To turn it on, press
**Connect** in Perron's settings, under **Claude**. It changes one line in Claude Code's `settings.json`, and
**Disconnect** takes that back. Sessions that are already open notice it after a restart. On macOS and Linux, press
**Choose Perron** first: that puts the mod's files in place.

| Command | What it does |
| --- | --- |
| `/perron` | Every Claude, its state and limits |
| `/perron 2` | Go to a window by its number or name |
| `/perron 2 here` | Open the current folder in that Claude |
| `/perron 2 terminal` | Open that Claude's terminal in the current folder |
| `/perron 2 login` | Sign in to that Claude |
| `/perron sessions report` | Find a session in every Claude |
| `/perron ?` | This list |

It also gives Claude two tools that only read: one lists sessions, the other reads one. So you can say “look at what I
did about the login yesterday in the other window”.

## How sign-ins stay apart

- Every added profile has its own data folder, so its Claude is a separate program with a separate sign-in.
- Every window writes a line to its own log when it starts a sign-in in the browser. An answer goes to the only window
  that is waiting for one of that kind. If several wait, Perron asks.
- For a sign-in by a link from an email there is no such line. The answer goes where you pressed **Sign in** in Perron,
  if no other open window may be asking for a sign-in too. Otherwise Perron asks.
- When a connector signs in through the browser, its answer goes to the only Claude window that is open. If several are,
  Perron asks.
- An answer goes to one window, never to several.
- Terminals get a `CLAUDE_CONFIG_DIR` of their own, and a Claude started by Perron inherits no `CLAUDE*` or
  `ANTHROPIC*` variables from the program around it.

[How Perron works](docs/architecture.md) has the whole story, and [Security](SECURITY.md) says how to report a problem.

## Privacy

There is no account, no telemetry and no server of ours.

**Perron reads** from Claude's folders: the ids of the account and workspace, whether a sign-in is stored and whether
Claude would like a new one, the history of plan usage, the log lines that say a sign-in was started, the titles,
folders and conversations of Claude Code sessions, and the names of your workspaces. It looks at whether a token is
there and never at what it contains. On Windows it also sees which sessions Claude's notifications are about, so that a
click leads to the right window; it doesn't read their text.

**Perron writes** to `.perron` in your user folder: settings, workspace names, how much of the limits is used, a log of
delivered links, and the folders of added profiles. The log has the address of a link without its sign-in code. To the
system it makes itself known as a program that opens `claude://` links, and it starts with the computer if you ask for
that. On Windows it also makes shortcuts, an entry in the list of installed apps and one for its notifications. If you
connect the mod, it adds the mod's folder to Claude Code's `settings.json`, and removing Perron takes that back.

**Perron uses the network** for one thing: once a day it asks GitHub whether there is a new release. The request says
nothing about you, and you can turn it off in the settings. A new version is downloaded only when you press **Update**.

## Build it yourself

You need [Rust](https://rustup.rs). On Windows, use the `x86_64-pc-windows-gnu` toolchain with MinGW-w64 on the path.

```console
git clone https://github.com/hooxielooxie/perron
cd perron
cargo build --release
```

[Developing Perron](docs/development.md) covers the rest, and [Contributing](CONTRIBUTING.md) says how to send a change.

## License

[MIT](LICENSE). The libraries, fonts and icons inside Perron belong to their authors and have licenses of their own:
[THIRD-PARTY.txt](THIRD-PARTY.txt) lists them all.

Perron is not affiliated with Anthropic. Claude is a trademark of Anthropic.

[ci-badge]: https://github.com/hooxielooxie/perron/actions/workflows/ci.yml/badge.svg
[ci]: https://github.com/hooxielooxie/perron/actions/workflows/ci.yml
[release-badge]: https://img.shields.io/github/v/release/hooxielooxie/perron
[release]: https://github.com/hooxielooxie/perron/releases/latest
[license-badge]: https://img.shields.io/badge/license-MIT-blue

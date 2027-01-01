# Changelog

What changed in Perron, for the people who use it. The format is that of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.4] - 2027-01-01

### Fixed

- **A click on Claude's notification no longer wakes the first Claude.** In 0.3.3 its window still flashed up for a moment
  before the right one came, and if it was open already the click was often missed. Now Perron takes the click before
  that Claude hears of it, and only the right window appears.

## [0.3.3] - 2027-01-01

### Fixed

- **Perron no longer freezes while Claude updates.** When one Claude installs an update, Windows closes them all and
  starts none until it is done. Perron waited for that and didn't answer. Now it says what is going on and opens the
  window afterwards, and if the update is stuck it says that restarting the computer helps.
- **A click on Claude's notification leads to the right window.** Windows always took it to the first Claude, and even
  started that one if it was closed. Perron now brings up the window and the session the notification was about, and
  closes a Claude that was started only by the click.

## [0.3.2] - 2026-12-26

### Fixed

- **Claude can read the sessions of other windows.** Claude Code refused every answer of the mod's two tools, so
  asking about a session in another window ended in an error.

## [0.3.1] - 2026-12-23

### Fixed

- **The limits stay fresh.** Claude Desktop stops measuring them after a while. Now the mod passes on the figures that
  come with every answer in Claude Code, with the exact time a limit frees up, and Perron notices when a limit has
  stopped a session. Older figures are pale and say when they were measured. Sessions that are open while you update
  begin to do this once they are opened again.

## [0.3.0] - 2026-12-22

The first public version.

### Added

- **Quick search.** Ctrl+K in Perron, or Ctrl+Alt+K from any program, finds profiles, sessions, folders and
  commands.
- **Limits over time.** The history of the 5-hour and weekly limits, when each will run out at the present pace, which
  profile has the most room, and notifications at 80 and 95 percent.
- **Reader.** Read a session without opening its window, find words in it, copy or save it as Markdown, and continue a
  copy of it under another profile.
- **Search inside conversations,** and the list of sessions by folder as well as by day.
- **Sessions at work.** The list and the profiles show where Claude is working now and where it has answered.
- **Windows side by side,** also those closed to the tray, and back where they were. Close a Claude for good, see how
  much memory it takes, choose which ones open with Perron, and which don't open with the others.
- **Colored frames** around the Claude windows on Windows 11, each in its profile's color, for those who turn them on.
- **The mod connects with one button** in the settings.
- **Drag and drop.** Drag a profile to another place in the list, or a folder onto a profile to work in it.
- **Settings** in a view of their own, with animations, notifications and updates to switch on or off.
- **A guide for the first start** that leads to the first working sign-in. It keeps the profiles you have named even if
  you leave it early, and tells you where to get Claude Desktop if it is not installed yet.
- **Updates.** Perron looks for a new release once a day and installs it when you say so.
- **An installer for Windows** in one file, with no administrator rights, and an entry in the list of installed apps.
- **Animations,** which follow the system's setting and can be turned off.
- **DirectX 12 on Windows.** Perron no longer depends on OpenGL there, where some versions of NVIDIA's driver crash. If
  the driver fails all the same, Perron starts again and draws the other way.
- **A message when the window can't open,** for example without a graphics driver, instead of nothing at all. Perron can
  be uninstalled then too, and still asks which Claude a sign-in is for.
- **macOS and Linux** as a preview.
- Documentation in English.

## [0.2.0] - 2026-12-22

### Added

- As many profiles as you like: add, rename, reorder and remove them, and give them a color and a badge. A removed
  profile can come back.
- English, beside Russian.
- Pinned sessions, and a filter for the sessions of one profile.
- The plan's limits in the menu of the tray icon.
- A new icon.

## [0.1.0] - 2026-12-22

### Added

- Three Claude windows side by side, each with its own sign-in.
- Every `claude://` sign-in answer goes to the window that started it; when that isn't clear, Perron asks.
- The workspace, the plan's limits and trouble with the sign-in in each profile's row.
- Sessions of every window in one list, with search.
- A terminal for each profile, with its own sign-in and shared history and skills.
- The tray icon, Ctrl+Alt+1…3, light and dark themes.
- The Claude Code mod: `/perron`, and tools to list and read the sessions of the other windows.

[Unreleased]: https://github.com/hooxielooxie/perron/compare/v0.3.4...HEAD
[0.3.4]: https://github.com/hooxielooxie/perron/releases/tag/v0.3.4
[0.3.3]: https://github.com/hooxielooxie/perron/releases/tag/v0.3.3
[0.3.2]: https://github.com/hooxielooxie/perron/releases/tag/v0.3.2
[0.3.1]: https://github.com/hooxielooxie/perron/releases/tag/v0.3.1
[0.3.0]: https://github.com/hooxielooxie/perron/releases/tag/v0.3.0

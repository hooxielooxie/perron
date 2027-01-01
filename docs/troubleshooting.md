# Troubleshooting

Two places say what happened: the main window, which names the trouble in the profile's row, and the log of delivered
links, `links.log` in the `.perron` folder of your user folder. The log never has a sign-in code, so you can quote it in
an issue.

- [Sign-ins go past Perron](#sign-ins-go-past-perron)
- [Perron asks which Claude is signing in](#perron-asks-which-claude-is-signing-in)
- [Perron gave the sign-in to the wrong window](#perron-gave-the-sign-in-to-the-wrong-window)
- [Two profiles are in one workspace](#two-profiles-are-in-one-workspace)
- [A session is missing from the list](#a-session-is-missing-from-the-list)
- [A Claude I closed comes back](#a-claude-i-closed-comes-back)
- [Every Claude has closed and none opens](#every-claude-has-closed-and-none-opens)
- [The limits are not shown, or are old](#the-limits-are-not-shown-or-are-old)
- [The keys do nothing](#the-keys-do-nothing)
- [Windows shows the old icon](#windows-shows-the-old-icon)
- [“Claude Desktop is not installed”](#claude-desktop-is-not-installed)
- [“Perron can’t open its window”](#perron-cant-open-its-window)
- [“Perron did not answer” in Claude Code](#perron-did-not-answer-in-claude-code)
- [Perron forgot its profiles](#perron-forgot-its-profiles)
- [Remove everything](#remove-everything)

## Sign-ins go past Perron

The main window says this when the system gives `claude://` links to another program, usually Claude itself.

Press **Choose Perron**. On Windows the settings open; pick Perron there for the link type `CLAUDE`, because Windows
lets no program do this for you. macOS asks whether you agree, and on Linux the button is enough.

It can come undone after Claude Desktop is installed again or updated. The main window notices and says so.

If Perron is chosen and the browser still opens the wrong window, look into `links.log`. A link that came through Perron
has a line there. No line means that the browser has given it to something else: some browsers ask which program to open
and remember the answer, and that can be reset in the browser's settings for `claude.ai`.

## Perron asks which Claude is signing in

It does so when more than one window can have asked for the answer, or nothing tells which one did:

- **Several windows started a sign-in** of the same kind in the last hour. Pick the one you have just been signing in
  to. Finishing one sign-in before starting the next avoids the question.
- **You sign in by a link from an email.** Claude writes nothing about these, so press **Sign in** in Perron before you
  begin. For the next 15 minutes Perron knows where the answer belongs, unless another Claude window is open and may
  be asking for a sign-in too: that one could have asked for the email as well. Quit it or sign in to it first, and
  there is no question.
- **You connect a connector** or use a password manager while several Claude windows are open. Claude doesn't write down
  which window began it. Pick the one you did it in; the one you used last is at the top.
- **The same link came again** after you had picked a window for it. If that pick was wrong, choose the right one now.

If you don't know, choose **Give it to none** and start the sign-in again. Nothing is lost: a code that nobody used
expires.

## Perron gave the sign-in to the wrong window

This should not happen. Please [open an issue](https://github.com/hooxielooxie/perron/issues) with the last lines of
`links.log` and how you signed in (Google, SSO or email). The reason for each choice is in brackets in the log.

## Two profiles are in one workspace

The row says “Same workspace as” and names the other profile. It happens when a sign-in ends in the workspace the
browser was in, not in the one you meant.

Switch the workspace in that Claude window. If the browser keeps signing you in to the same account, sign out of
`claude.ai` in the browser first, or do this sign-in in a private window.

If the workspace is right and the profile is meant for it from now on, choose **Keep this workspace here** in the
profile's **More** menu. The same helps when the row says “Another workspace is open now” or “Signed in to another
account” and you did that on purpose.

## A session is missing from the list

The list has the sessions of the workspace each window is signed in to *now*. After a switch to another workspace,
sessions of the former one leave the list until you switch back. Archived sessions are not listed either.

Sessions started in a terminal are not in the window's list, but `/perron sessions` in Claude Code finds those of the
last month.

## A Claude I closed comes back

The cross of a Claude window only hides it in the tray; that Claude goes on running, and its row says “Running in the
tray”. **Open all** shows it again, and so does **Side by side**.

To close it for good, choose **Close this Claude** in the profile's **More** menu. Its sign-in and history stay. If you
don't need this Claude for a while, turn on **Don’t open with the others** in the same menu: **Open all** and **Side by
side** then leave it alone, and it opens only with its own button, its keys or one of its sessions.

## Every Claude has closed and none opens

To Windows all your Claudes are one app, so when one of them installs an update, Windows closes them all. A Claude does
that by itself when it has been idle for about ten minutes and an update is waiting. Until the update is done Windows
starts none of them, and Perron says **Windows is updating Claude…** under the profile you have opened. It opens by
itself afterwards, usually within a minute.

If nothing has happened after two minutes, the update is stuck. Restart the computer: Windows then finishes it.
`starts.log` in the `.perron` folder says which processes of Claude were still there.

## The limits are not shown, or are old

If a profile has not been used for more than 5 hours, its 5-hour figure is out of date and disappears; the weekly one
goes after 7 days. Use it and they come back. A plan without such limits has none to show.

**The figures are pale, with a time under them.** That is when they were measured, and they may have changed since.
Claude Desktop measures the limits when it starts, and goes on only for a day after its menu in the tray was opened. So
right-click Claude's icon in the tray to have them measured now. Or connect the mod in **Settings**, **Claude**: then
every answer in Claude Code brings the figures along. Sessions that were already open when you connected or updated the
mod do it after they are opened again.

## The keys do nothing

Only one program can hold a key combination. If **Settings, Keys** says that another program holds some of these keys,
find it (screen recorders, graphics drivers and window managers are the usual ones), change its keys, then turn Perron's
keys off and on again.

On keyboards where <kbd>AltGr</kbd> types symbols, <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>digit</kbd> is the same as
<kbd>AltGr</kbd>+<kbd>digit</kbd>. If you need those symbols, turn the keys off in the settings.

## Windows shows the old icon

Windows keeps copies of icons. Perron asks it to read them again when it is installed, but the taskbar and pinned
shortcuts sometimes hold on longer. Unpin Perron and pin it again. If that doesn't help, sign out of Windows and back
in.

## “Claude Desktop is not installed”

On Windows, Perron starts Claude by the command that the Claude Desktop app registers,
`%LOCALAPPDATA%\Microsoft\WindowsApps\claude-desktop.exe`. If Claude is installed and this message still appears, open
**Settings, Apps, Advanced app settings, App execution aliases** and turn Claude on, or install the current version from
[claude.ai/download](https://claude.ai/download).

On macOS, Perron looks for `Claude.app` in `Applications`, the system's folder or your own. On Linux it needs the
command `claude-desktop`, in the `PATH`, in `~/.local/bin` or in one of the usual folders for programs.

## “Perron can’t open its window”

On Windows, Perron draws with DirectX 12 and, where that doesn't work, with OpenGL 2.0 or later. On macOS and Linux it
needs OpenGL. The message means that there is neither. Install the driver from the maker of the graphics card. If you
came over a remote desktop, start Perron at the computer itself.

If the message says that **the driver has failed several times in a row**, the graphics driver ended Perron each time it
drew its first picture. Perron starts itself again after such a crash, and changes between DirectX and OpenGL. If neither
works, try again in a few minutes, restart the computer or install a newer driver. `links.log` has a line for each crash.

Meanwhile sign-in links still reach the window that waits for them. When several do, Perron asks with plain messages of
the system. **Uninstall** in the settings of Windows works without the window too.

## “Perron did not answer” in Claude Code

The mod runs `.perron\bin\perron.exe` in your user folder. On Windows, install Perron, or start `Perron-Setup` again and
choose **Repair** if that file is gone: an antivirus may have put an unsigned program in quarantine. On macOS and Linux
the file is `.perron/bin/perron`, and **Settings**, **Claude**, **Choose Perron** (or **Change**) puts it back.

## Perron forgot its profiles

If `config.json` could not be read, Perron renamed it to `config.broken.json` and started with new settings. The
profiles' sign-ins are untouched, in `.perron\windows`. Close Perron, mend the file (it is JSON), and give it its old
name back.

## Remove everything

**A profile.** **More**, **Remove from Perron…** takes it off the list and leaves its folder, so it can come back:
**Settings**, **Profiles**, **Bring back**. To delete its sign-in for good, close its window, remove the profile, then
delete `.perron\windows\<id>` and `.perron\terminals\<id>`.

**Perron on Windows.**

1. Close the Claude windows of the added profiles if you want their data deleted too.
2. In Windows Settings, open **Apps, Installed apps**, find Perron and choose **Uninstall**. This removes the program,
   its shortcuts and its registration for links, and disconnects the mod from Claude Code.
3. To delete everything, turn on **Also delete Perron’s settings and data** in the window that opens. **The added
   profiles lose their sign-ins and local data.** If you leave it off, they wait in the `.perron` folder in case you
   come back.
4. In the system's settings, choose Claude for `claude://` links again.

**Perron on macOS and Linux.** Run this in a terminal, then remove the app or the package:

```console
~/.perron/bin/perron uninstall
```

With `--data` at the end it also deletes the settings and the added profiles with their sign-ins. Close the Claude
windows of these profiles first.

The first profile is the Claude you had before. Its data is not in `.perron`, and nothing here touches it.

# Developing Perron

- [Building](#building)
- [Tests](#tests)
- [Looking at the window](#looking-at-the-window)
- [Texts and languages](#texts-and-languages)
- [The icon](#the-icon)
- [The mod](#the-mod)
- [Releasing](#releasing)

[Architecture](architecture.md) says how the parts fit together.

## Building

You need a stable [Rust](https://rustup.rs) that knows the 2024 edition.

**Windows.** Releases are built with the GNU toolchain, and `windres` puts the icon and the version into the program, so
MinGW-w64 has to be on the path:

```console
winget install BrechtSanders.WinLibs.POSIX.UCRT
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
cargo build
```

The MSVC toolchain with the Windows SDK should work as well, but nothing here checks it.

**macOS.** The Xcode command line tools are enough: `xcode-select --install`.

**Linux.** On Debian and Ubuntu:

```console
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev
```

Don't start a debug build by hand if you use Perron yourself: it would work with your real profiles. Use
[`tools/look.py`](#looking-at-the-window), or give it a folder of its own in `PERRON_HOME`.

## Tests

```console
cargo test
cargo clippy --all-targets
```

On GitHub, a warning of clippy on Windows is an error. The runs on macOS and Linux also take pictures of the window,
which are kept with the run for a week. The same tour can be made here after `cargo build`; it fails only if Perron
crashes:

```console
bash tools/tour.sh pictures
```

Tests stand beside the code they test. Their names are sentences: `the_answer_goes_to_the_window_that_started`. The
rules for sign-in links in `links.rs` are covered by such tests, and a change to them needs one.

## Looking at the window

`tools/look.py` runs a debug build in a made-up world and plays a script in it. It needs Python 3.9 or later and nothing
else. Home folder, settings, sessions and, on Windows, the registry key are replaced, and the window is placed outside
the screen, so your own Perron, Claude and mouse are left alone.

```console
cargo build
python tools/look.py loaded "wait 900" "shot out.png" "press Settings" "wait 300" "shot settings.png"
```

| Option | Meaning |
| --- | --- |
| `--lang en`, `--lang ru` | Perron's language |
| `--theme dark`, `--theme light` | Its theme |
| `--profiles 5` | How many made-up profiles there are, 1 to 5 |
| `--running personal,studio` | Which of them look open |
| `--links 0` | Links don't come through Perron yet |
| `--claude 0` | Claude Desktop is not installed |
| `--size 680x480` | The window's size; this is the smallest a person can make it |
| `--fresh` | As before the first start: one profile, and the guide opens |
| `--exe PROGRAM` | Another debug build than the one in `target` |
| `--args "uninstall"` | Arguments for Perron itself |
| `--scale 2` | Two pixels for every point. `--size` stays in pixels |
| `--home FOLDER` | Keep the made-up world and use it again |
| `--env NAME=VALUE` | Another environment variable |
| `--timeout 40` | How many seconds a run may take before it is stopped |
| `--env PERRON_NO_WINDOW=1` | No window can open, as without DirectX 12 and OpenGL 2.0. The message that would appear is printed |

The steps, played in order. Places are in points from the top left corner; names are those a screen reader says.

| Step | What it does |
| --- | --- |
| `loaded` | Waits until the profiles have been read |
| `wait 300` | Waits, in milliseconds |
| `names` | Prints every name on the screen and where it is |
| `press Settings`, `press More#1` | Clicks the thing with this name; `#1` is the second one from the top |
| `right-press NAME`, `hover NAME` | The right button, or only the pointer |
| `click 10,20`, `right 10,20`, `move 10,20` | The same by place |
| `drag 10,20 30,40` | Drags |
| `hold 10,20`, `up` | Presses the button and keeps it down; lets it go |
| `drag-file C:/folder 10,20`, `drop C:/folder 10,20` | Holds a file or folder over the window, or drops it |
| `restless` | Says who asks for frames when nothing should move |
| `scroll -120` | Turns the wheel |
| `type WORDS`, `key Ctrl+K` | The keyboard |
| `shot FILE.png` | Takes a picture |

`press` waits up to 3 seconds for the name to appear. If a name isn't found, the run says so. To check an animation,
take several pictures 60 ms apart.

Before you send a change to the window, look at it in both themes, both languages and the smallest size.

**Pictures.** The ones in the readme are taken the same way, from a debug build:

```console
python tools/pictures.py
```

It writes `hero`, `quick`, `limits`, `reader` and `settings` to `docs/images`, each in the dark and the light theme. It
needs Windows and Pillow, and takes `--exe` too.

`tools/demo.py FOLDER` makes the same made-up world without running anything. Nothing in it comes from a real account;
keep it so.

## Texts and languages

Every text stands in the code in English and Russian, side by side:

```rust
tr("Open all", "Открыть все")
t!("Used {percent}%", "Израсходовано {percent}%")
```

`tr` is for fixed texts, `t!` for those with values in them. `setup.rs` and the mod follow the same idea.

To add a third language:

1. Add it to `Language` in `src/lang.rs` and let `apply` recognise the system's locale. The present language is one
   flag, `IS_RUSSIAN`; it has to become the language itself.
2. Give `tr` and `t!` one more argument. The compiler then points at every text that lacks a translation.
3. Add it to the choice in the settings, to `language` in `src/cli.rs`, and to `tr` in `mod/hooks/register.tsx`.

With more than three languages, move the texts out of the code first.

## The icon

`assets/make_icon.py` draws the icon and writes every size the program uses. It needs Pillow and NumPy.

```console
pip install pillow numpy
python assets/make_icon.py
```

It writes `perron.ico` (the program on Windows), `perron.png` (the window), `tray.png` and `perron-1024.png` (macOS).
Small sizes have a simpler drawing of their own.

The signs on the buttons come from Windows' own icon font. macOS and Linux don't have it, so `assets/icons.ttf` holds
the same signs from [Lucide](https://lucide.dev). A new sign in `icons` in `src/ui/widgets.rs` needs its line in
`assets/make_icon_font.py`, which says how to run it.

## The mod

The mod is in `mod/`, and its three files are also compiled into the program, which writes them to `~/.perron/mod` when
it is installed. To check it with Claude Code installed:

```console
claude plugin validate mod
claude plugin test mod
claude --plugin-dir mod
```

The last one starts a session with the mod from your working copy. The checks don't run on GitHub.

## Releasing

1. Set the version in `Cargo.toml` and in `mod/.claude-plugin/plugin.json`, and run `cargo test`: it also updates
   `Cargo.lock`, and fails if the two differ.
2. Run `python tools/notices.py`. It writes `THIRD-PARTY.txt` anew if the crates have changed.
3. In `CHANGELOG.md`, give the version its date. The notes of the release are made from its section.
4. Commit, then tag and push:

   ```console
   git tag v0.3.0
   git push origin main v0.3.0
   ```

5. The [Release](../.github/workflows/release.yml) workflow stops if the tag, `Cargo.toml` and the changelog disagree.
   Otherwise it builds and tests on all three systems, tries every package on a clean machine and leaves a **draft**
   release.
6. Install from the draft on a real computer, then publish it. Perron offers updates only from published releases.

To try the packages without a release, start the workflow by hand from the Actions page. They are kept with the run.

If GitHub has no Mac free for hours, set the repository's variable `MACOS_RUNNER` to another kind, such as
`macos-15-intel`. The app is built for both processors on either.

The trials install a package, ask Perron for its profiles, open its window, send it a made-up link and remove it again.
Their pictures, answers and logs are kept with the run as `tried-windows`, `tried-macos` and `tried-linux`, also when
something was wrong.

| Trial | What else it checks |
| --- | --- |
| `packaging/windows/try.ps1` | The registry, the shortcuts, the list of apps, the mod's files, an update over a running Perron. The machines there have no graphics card, so DirectX draws the windows in software |
| `packaging/macos/try.sh` | The signature, both processors, the oldest macOS, `claude://` links as the system delivers them |
| `packaging/linux/try.sh` | All three packages one after another, on a virtual screen |

They can be run by hand, but only on a machine to be thrown away: they end with `uninstall --data`.

| File | Made by |
| --- | --- |
| `Perron-Setup-<version>-x64.exe` | The program itself. “Setup” in its name makes it open as an installer, and the updater looks for exactly this name |
| `Perron-<version>-x64-portable.zip` | The same program without the installer's window. It gets `claude://` links only after `perron.exe setup` |
| `Perron-<version>-macos-universal.dmg` | `packaging/macos/build.sh` |
| `perron_<version>_amd64.deb`, `Perron-<version>-x86_64.AppImage`, `perron-<version>-linux-x86_64.tar.gz` | `packaging/linux/build.sh` |
| `SHA256SUMS` | The workflow. Every file also has an [attestation](https://docs.github.com/actions/security-for-github-actions/using-artifact-attestations) of where it was built |

The Linux build runs on Ubuntu 22.04, so the program needs glibc 2.35 or later.

**Other people's work.** The licenses of the crates, fonts and icons inside Perron ask for their notices to go along
with every copy, so `THIRD-PARTY.txt` has them all. `tools/notices.py` asks cargo what ends up in the program on each
system and copies the license texts from the sources. It needs no other packages, gives the same file on every computer,
and stops if a crate has a license that isn't known to be permissive. A new font or icon needs a line in the script.

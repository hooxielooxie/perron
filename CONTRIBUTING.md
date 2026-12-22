# Contributing

Thank you for helping. Bugs, ideas and pull requests are all welcome in English or Russian.

**Found a bug?** Look into [Troubleshooting](docs/troubleshooting.md) first, then [open an
issue](https://github.com/hooxielooxie/perron/issues/new/choose). If it is about a sign-in going to the wrong place, the
last lines of `links.log` are what helps most. If it could let someone else use a sign-in, follow
[SECURITY.md](SECURITY.md) instead.

**Want to change something?** For anything bigger than a small fix, open an issue before you write the code, so
that we agree on the idea first.

1. Read [Architecture](docs/architecture.md) and [Developing Perron](docs/development.md).
2. Make the change, with a test if there is logic in it.
3. Run `cargo test` and look at the window with `tools/look.py`: dark and light, English and Russian, large and at
   680x480.
4. If you add or update a crate, run `python tools/notices.py`, which keeps its license notice in `THIRD-PARTY.txt`.
5. Add a line to `CHANGELOG.md` under *Unreleased* if people will notice the change.

**What we keep to**

- A sign-in answer goes to one window, and is never guessed. Its code is never shown, stored or logged.
- An idle Perron uses no processor time. Files, processes and the network are read off the window's thread.
- Color only names a profile, warns, or says that something is fine.
- Everything works from the keyboard and has a name for screen readers.
- Code is plain: small functions, clear names, comments that say why. The formatting is by hand, so please don't run
  `cargo fmt` over existing files.
- Nothing from a real account in code, tests or pictures.

By contributing you agree that your work is published under the [MIT License](LICENSE).

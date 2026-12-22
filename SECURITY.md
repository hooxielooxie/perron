# Security

## Reporting a problem

Please don't open a public issue. Use [**Report a
vulnerability**](https://github.com/hooxielooxie/perron/security/advisories/new) on GitHub: only the maintainers see it.
Say what happens, how to repeat it, and which version and system you use. Never include a real sign-in link or token.

Fixes are made for the latest release.

## What matters here

Perron is trusted with one delicate thing: **sign-in links**. A `claude://` answer carries a one-time code that signs in
whoever gets it first. We consider it a vulnerability if

- a sign-in answer can reach a window other than the one that started it, without the person choosing so;
- a code, token or other secret ends up in the log, in Perron's files, in an error message or on the network;
- a crafted `claude://` link can make Perron run something or pass Claude an argument that the link should not control;
- text from a session, a workspace's name or an update can do the same;
- an update that didn't come from this repository's releases would be installed.

## What Perron does about it

- Links are checked before use: scheme, length, and no spaces, double quotes or control characters. They are passed to
  Claude as a single argument after `--`, with no shell in between.
- The log keeps a link only up to the first `?` or `#`.
- To recognise a sign-in link that comes twice, Perron keeps a part of its SHA-256 in `state.json`, never the link
  itself. The code can't be read back from that.
- Variables that begin with `CLAUDE` or `ANTHROPIC` are not passed on to a Claude that Perron starts.
- An update is downloaded only from this repository's releases, over HTTPS, and started only if its size and SHA-256 are
  those GitHub gives.
- Perron needs no administrator rights and opens no network port.

[The life of a sign-in link](docs/architecture.md#the-life-of-a-sign-in-link) describes every step.

## What it can't protect from

Programs that run as you can read Claude's folders, and Perron's, just as Perron does. The files of releases are not
signed with a paid certificate; `SHA256SUMS` and GitHub's attestations let you check where they come from:

```console
gh attestation verify FILE --repo hooxielooxie/perron
```

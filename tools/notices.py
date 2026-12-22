"""Writes THIRD-PARTY.txt: the work of other people that is inside Perron, with its licenses.

    python tools/notices.py

Needs cargo, and the network if some crates have not been downloaded yet. What it writes depends only on
Cargo.lock, the sources named there and the texts in this repository, so every computer gets the same file.
It stops, and writes nothing, if a crate has no license that is known to be permissive.
"""
import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY.txt"

# What releases are built for.
TARGETS = {
    "x86_64-pc-windows-gnu": "Windows",
    "aarch64-apple-darwin": "macOS",
    "x86_64-apple-darwin": "macOS",
    "x86_64-unknown-linux-gnu": "Linux",
}
SYSTEMS = ["Windows", "macOS", "Linux"]

PERMISSIVE = {
    "0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "ISC", "MIT",
    "OFL-1.1", "Ubuntu-font-1.0", "Unicode-3.0", "Unlicense", "Zlib",
}

NOTICES = re.compile(r"(un)?licen[cs]e|copying|copyright|notice|third.?party|authors", re.IGNORECASE)
# A machine-readable summary, and the license Perron does not take where a crate offers a choice.
NOT_NOTICES = re.compile(r"\.spdx$|gpl", re.IGNORECASE)

APACHE_ENDS = "END OF TERMS AND CONDITIONS"

FONTS_CRATE = "epaint_default_fonts"
# The feature of the crate that brings the font, if it needs one; its name, license file, license and makers.
FONTS = [
    ("", "Hack", "Hack-Regular.txt", "MIT AND Bitstream-Vera",
     "Copyright 2018 Source Foundry Authors; Copyright 2003 Bitstream, Inc."),
    ("", "Ubuntu Light", "UFL.txt", "Ubuntu-font-1.0", "Copyright 2011 Canonical Ltd."),
    ("", "emoji-icon-font, five of its icons", "emoji-icon-font-mit-license.txt", "MIT", "Copyright 2014 John Slegers"),
    ("monochrome_emoji_fonts", "Noto Emoji", "OFL.txt", "OFL-1.1", "Copyright 2013 Google Inc."),
]
ICONS = ("Lucide, a subset (macOS and Linux)", ROOT / "assets" / "icons-LICENSE.txt", "ISC AND MIT",
         "Copyright 2026 Lucide Icons and Contributors; Copyright 2013-present Cole Bemis")

ABOUT = """\
The work of other people in Perron

Perron itself is under the MIT License, see LICENSE. The program also contains the libraries, fonts and icons
listed here. They belong to their authors and come under their own licenses. Where a license is a choice ("OR"),
Perron uses the work under a permissive one of them.

The numbers in brackets lead to the license texts further down. A text that is the same for several works
stands there once. This file is written by tools/notices.py.
"""

RUNTIMES = """\
The Rust standard library
    MIT OR Apache-2.0. Copyright (c) The Rust Project Developers {library}
    Its parts and their authors: https://github.com/rust-lang/rust/blob/HEAD/COPYRIGHT
The runtime library of MinGW-w64 (Windows)
    Its authors and their licenses:
    https://github.com/mingw-w64/mingw-w64/blob/HEAD/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt
The runtime library of GCC (Windows)
    GPL-3.0-or-later WITH GCC-exception-3.1. The exception lets any program contain it:
    https://www.gnu.org/licenses/gcc-exception-3.1.html"""


def cargo(*args: str) -> str:
    done = subprocess.run(["cargo", *args], cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if done.returncode:
        sys.exit(done.stderr.strip())
    return done.stdout


def crates_inside() -> dict[tuple[str, str], set[str]]:
    """The crates that end up in the program, and the systems each is for. `cargo metadata` can't tell: it also
    names crates of features that are off, and those that only run in the compiler."""
    inside: dict[tuple[str, str], set[str]] = {}
    only = ["--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}"]
    for target, system in TARGETS.items():
        tree = cargo("tree", "--locked", "--target", target, *only)
        for line in filter(None, tree.splitlines()):
            name, version = line.split()[:2]
            inside.setdefault((name, version.removeprefix("v")), set()).add(system)
    return {crate: systems for crate, systems in inside.items() if crate[0] != "perron"}


def is_permissive(license: str) -> bool:
    """Whether every part of it is permissive, or offers a permissive choice."""
    parts = re.sub(r"\s*/\s*", " OR ", license).split(" AND ")
    return all(any(one.strip("() ") in PERMISSIVE for one in part.split(" OR ")) for part in parts)


def read(file: Path) -> str:
    lines = file.read_text(encoding="utf-8-sig", errors="replace").replace("\f", "").splitlines()
    return "\n".join(line.rstrip() for line in lines).strip("\n")


def texts_of(package: dict) -> list[str]:
    folder = Path(package["manifest_path"]).parent
    files = [f for f in folder.iterdir() if f.is_file() and NOTICES.match(f.name) and not NOT_NOTICES.search(f.name)]
    texts = [read(file) for file in sorted(files, key=lambda file: (file.name.lower(), file.name))]
    # A line that only names the licenses is not a text of one.
    return [part for text in texts if "copyright" in text.lower() for part in without_appendix(text)]


def without_appendix(text: str) -> list[str]:
    """The Apache License ends with advice on how to use it, and each crate copies it a little differently.
    What counts there is the copyright line, if the crate has filled it in."""
    if not text.lstrip().startswith("Apache License") or APACHE_ENDS not in text:
        return [text]
    terms, appendix = text.split(APACHE_ENDS, 1)
    if "exception" in appendix.lower():
        return [text]
    names = [line.strip() for line in appendix.splitlines() if re.match(r"\s*Copyright (\(c\) )?[\dA-Z]", line)]
    notice = ["\n".join([*names, "Licensed under the Apache License, Version 2.0."])] if names else []
    return [terms + APACHE_ENDS, *notice]


def mit(holders: str) -> str:
    """The standard text; its terms are those of Perron's own license."""
    return f"MIT License\n\nCopyright (c) {holders}\n\n" + read(ROOT / "LICENSE").split("\n\n", 2)[2]


def holders_of(package: dict) -> str:
    names = [re.sub(r"\s*<.*?>", "", author) for author in package["authors"]]
    return ", ".join(names) or f"the contributors to {package['repository']}"


class Texts:
    """The license texts, each once, in the order they are first needed."""

    def __init__(self) -> None:
        self.numbers: dict[str, int] = {}
        self.texts: list[str] = []
        self.works: list[list[str]] = []

    def number(self, text: str, work: str) -> int:
        # Texts that differ only in their line ends, marks and capitals are the same.
        key = " ".join(re.findall(r"\w+", text.lower().replace("https:", "http:")))
        if key not in self.numbers:
            self.numbers[key] = len(self.texts) + 1
            self.texts.append(text)
            self.works.append([])
        works = self.works[self.numbers[key] - 1]
        if work not in works:
            works.append(work)
        return self.numbers[key]


def references(numbers: list[int]) -> str:
    return " ".join(f"[{number}]" for number in dict.fromkeys(numbers))


def heading(title: str) -> str:
    return f"\n\n{title}\n{'=' * len(title)}\n\n"


def folded(words: list[str], width: int = 110) -> str:
    lines = [""]
    for word in words:
        if lines[-1] and len(lines[-1]) + len(word) + 2 > width:
            lines.append("")
        lines[-1] += (", " if lines[-1] else "") + word
    return ",\n".join(lines)


def main() -> None:
    metadata = json.loads(cargo("metadata", "--locked", "--format-version", "1"))
    packages = {(package["name"], package["version"]): package for package in metadata["packages"]}
    inside = sorted(crates_inside().items())
    strange = [f"{name} {version}: {packages[name, version]['license']}" for (name, version), _ in inside
               if not is_permissive(packages[name, version]["license"] or "none")]
    if strange:
        sys.exit("Not known to be permissive:\n  " + "\n  ".join(strange))

    found = {crate: texts_of(packages[crate]) for crate, _ in inside}
    apache = Counter(text for texts in found.values() for text in texts if text.lstrip().startswith("Apache License"))
    texts, rows, bare = Texts(), [], []
    for crate, systems in inside:
        package, work = packages[crate], " ".join(crate)
        own = found[crate]
        if not own:
            bare.append(work)
            own = [mit(holders_of(package)) if "MIT" in package["license"] else apache.most_common(1)[0][0]]
        where = "" if len(systems) == len(SYSTEMS) else ", ".join(system for system in SYSTEMS if system in systems)
        license = re.sub(r"\s*/\s*", " OR ", package["license"])
        rows.append(f"{work:<38} {license:<52} {where:<15} {references([texts.number(text, work) for text in own])}")
    library = references([texts.number(mit("The Rust Project Developers"), "the Rust standard library")])

    fonts = next(package for package in metadata["packages"] if package["name"] == FONTS_CRATE)
    features = next(node["features"] for node in metadata["resolve"]["nodes"] if node["id"] == fonts["id"])
    folder = Path(fonts["manifest_path"]).parent / "fonts"
    art = [(name, folder / file, *about) for feature, name, file, *about in FONTS if not feature or feature in features] + [ICONS]
    drawn = [f"{name}\n    {license}. {holders} {references([texts.number(read(file), name)])}"
             for name, file, license, holders in art]

    parts = [ABOUT, heading("Fonts and icons"), "\n".join(drawn)]
    parts += [heading("What the tools add"), RUNTIMES.format(library=library)]
    parts += [heading("Rust crates"), "Each is at https://crates.io/crates/NAME. ",
              "A crate that isn't in the program on every system says where it is.\n\n",
              "\n".join(row.rstrip() for row in rows)]
    parts += ["\n\nThe sources of these come without a license text, so the standard one is given, with the authors they name:\n",
              folded(bare)]
    parts.append(heading("License texts"))
    line = "-" * 110
    parts.append("\n\n".join(f"{line}\n[{number}] {folded(works)}\n{line}\n\n{text}"
                             for number, (text, works) in enumerate(zip(texts.texts, texts.works), 1)))
    OUT.write_text("".join(parts) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(inside)} crates, {len(texts.texts)} license texts: {OUT.name}")


main()

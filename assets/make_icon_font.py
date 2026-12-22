"""Makes icons.ttf, the icons where Windows' own icon font is missing.

Takes the few Lucide icons Perron draws and gives them the codes that the same symbols have in Segoe
Fluent Icons, so the program names an icon once for every system.

    npm pack lucide-static        (then unpack it)
    python assets/make_icon_font.py path/to/package/font

An icon added to `widgets::icons` needs its line here; the script says when one is missing.
"""
import json
import re
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

ICONS = {
    0xE70D: "chevron-down", 0xE70E: "chevron-up", 0xE70F: "pencil", 0xE710: "plus", 0xE711: "x",
    0xE712: "ellipsis", 0xE713: "settings", 0xE716: "users", 0xE718: "pin", 0xE71A: "square", 0xE71B: "link",
    0xE71C: "funnel", 0xE71D: "layout-grid", 0xE721: "search", 0xE72A: "arrow-right", 0xE72B: "arrow-left",
    0xE72C: "refresh-cw", 0xE72D: "share-2", 0xE72E: "lock", 0xE734: "star", 0xE735: "star", 0xE736: "book-open",
    0xE737: "app-window", 0xE738: "minus", 0xE73A: "square-check", 0xE73E: "check", 0xE740: "maximize-2",
    0xE74A: "arrow-up", 0xE74B: "arrow-down", 0xE74D: "trash-2", 0xE74E: "save", 0xE756: "square-terminal",
    0xE765: "keyboard", 0xE768: "play", 0xE769: "pause", 0xE76B: "chevron-left", 0xE76C: "chevron-right",
    0xE774: "globe", 0xE77A: "pin-off", 0xE77B: "user", 0xE783: "circle-alert", 0xE785: "lock-open", 0xE787: "calendar", 0xE78B: "app-window",
    0xE790: "palette", 0xE793: "sun-moon", 0xE7A7: "undo-2", 0xE7BA: "triangle-alert", 0xE7C3: "file", 0xE7C4: "layers",
    0xE7E8: "power", 0xE7F4: "monitor", 0xE80F: "house", 0xE823: "clock", 0xE838: "folder-open",
    0xE895: "refresh-cw", 0xE896: "download", 0xE89A: "columns-2", 0xE8A5: "file-text", 0xE8A7: "external-link",
    0xE8A9: "grid-2x2", 0xE8B7: "folder", 0xE8BB: "x", 0xE8BD: "message-square", 0xE8C8: "copy",
    0xE8CB: "arrow-up-down", 0xE8D7: "key-round", 0xE8EC: "tag", 0xE8F2: "messages-square", 0xE8F4: "folder-plus",
    0xE8FB: "check", 0xE8FD: "list", 0xE90A: "message-square-text", 0xE916: "timer", 0xE930: "circle-check",
    0xE946: "info", 0xE950: "memory-stick", 0xE964: "memory-stick", 0xE9D2: "chart-area", 0xE9D9: "activity",
    0xE9F5: "loader", 0xEA8F: "bell", 0xE7ED: "bell-off", 0xE706: "sun", 0xE708: "moon", 0xF0E2: "grid-2x2",
}

assets = Path(__file__).parent
source = Path(sys.argv[1])
used = re.findall(r'"\\u\{([0-9a-f]+)\}"', (assets.parent / "src/ui/widgets.rs").read_text(encoding="utf-8"))
missing = [code for code in used if int(code, 16) not in ICONS]
if missing:
    sys.exit(f"no Lucide icon is chosen for {', '.join(missing)}")

codes = json.loads((source / "codepoints.json").read_text(encoding="utf-8"))
font = TTFont(source / "lucide.ttf")
known = font.getBestCmap()
glyphs = {code: known[codes[name]] for code, name in ICONS.items()}
for unused in "GSUB", "GPOS", "GDEF":
    if unused in font:
        del font[unused]
table = next(t for t in font["cmap"].tables if t.isUnicode())
table.cmap = glyphs
font["cmap"].tables = [table]
options = subset.Options()
options.layout_features = []
options.name_IDs = [0, 1, 2, 13, 14]
cut = subset.Subsetter(options)
cut.populate(unicodes=glyphs)
cut.subset(font)
font.save(assets / "icons.ttf")
print(len(glyphs), "icons,", (assets / "icons.ttf").stat().st_size, "bytes")

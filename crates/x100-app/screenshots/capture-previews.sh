#!/usr/bin/env bash
# File links in chat and a preview for every file kind, in the real window, on an X display the
# caller names and owns, such as a private Xvfb: x100d on the fake clock playing previews.toml,
# beside this script, and x100-app, captured with xwd. The project lead posts a message linking
# code at line 8, Markdown, CSV, PDF, HTML, an unknown binary and two PNGs. The shots: the chat
# with file links and image thumbnails (previews-chat), code at a line (previews-code), rendered
# Markdown (previews-markdown), CSV table (previews-csv), PDF page (previews-pdf), HTML fallback
# (previews-html), unknown binary card (previews-other), and the image lightbox fitted and zoomed
# in (previews-lightbox-fit, previews-lightbox-zoom).
# Builds nothing: run `cargo build -p x100d -p x100-app -p x100-tui --bins` first.
# Coordinates assume the app's 1400x900 window at the screen's top left, with no window manager.
# Where llvmpipe's Vulkan draws nothing on Xvfb (an agent's sandbox), set
# VK_ICD_FILENAMES=/nonexistent.json so the app draws with OpenGL instead.
#
# Usage: capture-previews.sh DISPLAY [OUT_DIR]   (e.g. :94; OUT_DIR defaults to this directory)
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
[[ ${1:-} == :* ]] || { echo "usage: capture-previews.sh DISPLAY [OUT_DIR]" >&2; exit 2; }
export DISPLAY=$1
out=${2:-$here}
work=$(mktemp -d /tmp/x100-previews.XXXXXX)
daemon= app=

stop() {
  [[ -n $app ]] && kill "$app" 2>/dev/null || true
  [[ -n $daemon ]] && kill "$daemon" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop EXIT

mkdir -p "$work/scripts" "$work/fernleaf/src" "$work/fernleaf/docs" "$work/fernleaf/data" "$work/fernleaf/web"
cp "$here/previews.toml" "$work/scripts/fake.toml"

cat >"$work/fernleaf/src/main.rs" <<'EOF'
use std::collections::BTreeMap;

pub struct Plant {
    pub name: String,
    pub light: &'static str,
}

pub fn catalogue() -> BTreeMap<&'static str, Plant> {
    let mut items = BTreeMap::new();
    items.insert("fern", Plant { name: "Boston Fern".into(), light: "indirect" });
    items.insert("monstera", Plant { name: "Monstera".into(), light: "bright" });
    items
}

fn main() {
    for (slug, plant) in catalogue() {
        println!("{slug}: {} ({})", plant.name, plant.light);
    }
}
EOF

cat >"$work/fernleaf/docs/guide.md" <<'EOF'
# Fernleaf Guide

Welcome to **Fernleaf**, the neighborhood plant shop.

## Care Notes

- Water `Boston Fern` twice a week.
- Place `Monstera` in bright, indirect sun.
- Repot seedlings once roots reach the rim.
EOF

cat >"$work/fernleaf/data/rows.csv" <<'EOF'
plant,notes,stock,price
"Boston Fern","Mist leaves twice weekly, keep soil damp",14,$18.00
"Monstera Deliciosa","Bright indirect light
wipe dust from leaves",6,$42.50
"Snake Plant","Low light tolerant, water monthly",23,$24.00
EOF

cp "$here/../tests/data/sample.pdf" "$work/fernleaf/docs/manual.pdf"

cat >"$work/fernleaf/web/index.html" <<'EOF'
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Fernleaf Plant Shop</title>
</head>
<body>
  <h1>Fernleaf</h1>
  <p>Open Saturdays from 9am to 4pm.</p>
</body>
</html>
EOF

python3 -I - "$work/fernleaf" <<'PY'
import os, struct, sys, zlib

root = sys.argv[1]

def write_png(path, w, h, rgb_fn):
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            r, g, b = rgb_fn(x, y, w, h)
            raw.extend((r, g, b, 255))
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)

write_png(
    os.path.join(root, "docs/hero.png"), 640, 400,
    lambda x, y, w, h: (245, 248, 245) if (x < 16 or y < 16 or x >= w - 16 or y >= h - 16)
    else ((42, 128, 92) if (x - 320) ** 2 + (y - 200) ** 2 < 110 ** 2 else (24, 62, 78))
)
write_png(
    os.path.join(root, "docs/chart.png"), 640, 400,
    lambda x, y, w, h: (250, 246, 240) if (x < 16 or y < 16 or x >= w - 16 or y >= h - 16)
    else ((210, 105, 52) if (120 < x < 220 and y > 160) or (280 < x < 380 and y > 110) or (440 < x < 540 and y > 210) else (44, 52, 68))
)
with open(os.path.join(root, "blob.bin"), "wb") as f:
    f.write(bytes([0, 1, 2, 3, 255, 254, 128, 64] * 128))
PY

"$bin/x100d" --data-dir "$work/data" --projects-root "$work/projects" --scripts-dir "$work/scripts" \
  --fake-harness "$bin/x100d-fake-harness" --fake-clock 1794387600000 >"$work/daemon.log" 2>&1 &
daemon=$!
sock=$work/data/x100d.sock
within 120 "the daemon's socket" test -S "$sock"
x100() { "$bin/x100" --socket "$sock" "$@"; }
python3 -I "$here/run-uncontained.py" "$sock"

shop=$(x100 new --dir "$work/fernleaf")
git -C "$work/fernleaf" add -A
git -C "$work/fernleaf" diff --cached --quiet || \
  git -C "$work/fernleaf" -c user.name=Builder -c user.email=b@example.invalid commit -qm "Sample files"
x100 send --project "$shop" "Show the project files" >/dev/null
x100 log --project "$shop" --all -f --until "Here are the project files" --timeout 120 >/dev/null

RUST_LOG=info "$bin/x100-app" --socket "$sock" >"$work/app.log" 2>&1 &
app=$!
app_shown
sleep 1
settled
shot previews-chat

click 285 499
sleep 0.5
shot previews-code

click 292 528
sleep 0.5
shot previews-markdown

click 284 557
sleep 0.5
shot previews-csv

click 303 586
sleep 1.0
shot previews-pdf
drive key Escape sleep 0.2

click 295 615
sleep 0.5
shot previews-html

click 271 644
sleep 0.5
shot previews-other

click 241 723
sleep 0.5
shot previews-lightbox-fit

drive scroll 700 450 -6 sleep 0.4
shot previews-lightbox-zoom

drive key Escape sleep 0.2

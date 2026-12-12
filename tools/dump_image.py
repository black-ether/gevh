#!/usr/bin/env python3
"""Render a DUMP_COLORS buffer dump to a PNG, so the wall can be eyeballed without a terminal."""
import sys
from PIL import Image, ImageDraw, ImageFont

CELL_W, CELL_H = 10, 20
# Emoji get drawn smaller so they stay inside their cell, the way a terminal draws them, instead of
# overflowing into the neighbour. Wide glyphs in narrow cells are exactly what this prototype hunts.
FONT = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 13)

def parse(c):
    if c.startswith("#"):
        return tuple(int(c[i:i+2], 16) for i in (1, 3, 5))
    return (0, 0, 0)

def main(path, out):
    rows = [ln.rstrip("\n").split("\x01") for ln in open(path, encoding="utf8") if ln.strip("\n")]
    h, w = len(rows), len(rows[0])
    img = Image.new("RGB", (w * CELL_W, h * CELL_H), (24, 26, 34))
    d = ImageDraw.Draw(img)
    for y, row in enumerate(rows):
        for x, cell in enumerate(row):
            parts = cell.split("\t")
            sym, fg, bg = parts[0], parts[1], parts[2]
            mods = parts[3] if len(parts) > 3 else ""
            px, py = x * CELL_W, y * CELL_H
            d.rectangle([px, py, px + CELL_W - 1, py + CELL_H - 1], fill=parse(bg))
            if "UNDERLINED" in mods:
                d.line([px, py + CELL_H - 3, px + CELL_W - 1, py + CELL_H - 3], fill=parse(fg), width=2)
            if "BLINK" in mods:
                d.rectangle([px, py, px + CELL_W - 1, py + CELL_H - 1], outline=parse(fg))
            if sym.strip():
                wide = any(ord(ch) > 0x2000 for ch in sym) and len(sym) == 1
                f = FONT if not wide else ImageFont.truetype(
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", 9)
                d.text((px, py + 1), sym, font=f, fill=parse(fg))
    img.save(out)
    print(f"wrote {out} ({w}x{h} cells)")

main(sys.argv[1], sys.argv[2])

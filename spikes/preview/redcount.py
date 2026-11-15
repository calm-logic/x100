"""Counts pixels of the panel's red (0x8b0000) inside the panel's largest rectangle in each frame.
Red there means the web view did not cover its panel when the frame was taken."""
import sys
from PIL import Image

x0, y0, x1, y1 = (int(v) for v in sys.argv[1].split(","))
for path in sys.argv[2:]:
    im = Image.open(path).convert("RGB").crop((x0, y0, x1, y1))
    red = sum(1 for p in im.getdata() if abs(p[0] - 139) < 6 and p[1] < 6 and p[2] < 6)
    print(f"{path.rsplit('/', 1)[-1]} red_pixels={red}")

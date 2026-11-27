"""While the left edge is dragged, the window's right edge stays put, so the
close button (x) should stay put too. Its drift is how far the UI's layout
trails the window: drawn too far left = empty strip on the right (growing),
too far right = cut off (shrinking).

usage: python measure_right.py video.mp4
"""
import subprocess
import sys

FFMPEG = r"C:\Users\Yoink\AppData\Local\Microsoft\WinGet\Packages\Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe\ffmpeg-8.1.2-full_build\bin\ffmpeg.exe"
W = 1600


def rows(video, y):
    raw = subprocess.run(
        [FFMPEG, "-v", "error", "-i", video, "-vf", f"crop={W}:2:0:{y}", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
        capture_output=True, check=True,
    ).stdout
    n = W * 3
    return [raw[i : i + n] for i in range(0, len(raw) - 2 * n + 1, 2 * n)]


def last_bright(row, lo, hi):
    for x in range(hi - 1, lo - 1, -1):
        r, g, b = row[3 * x], row[3 * x + 1], row[3 * x + 2]
        if r > 150 and g > 150 and b > 150:
            return x
    return None


def first_white(row, lo, hi):
    for x in range(lo, hi):
        r, g, b = row[3 * x], row[3 * x + 1], row[3 * x + 2]
        if r > 235 and g > 235 and b > 235:
            return x
    return None


video = sys.argv[1]
bands = [rows(video, y) for y in (54, 56, 58, 60, 62, 64, 66)]
cursor = rows(video, 361)
# The visible window ends at x=1543 in the recording; the close glyph sits just inside it.
xs = []
for i in range(len(cursor)):
    found = [last_bright(b[i], 1440, 1532) for b in bands if i < len(b)]
    found = [f for f in found if f is not None]
    xs.append(max(found) if found else None)

prev = None
moving = []
for i, row in enumerate(cursor):
    c = first_white(row, 0, 900)
    moving.append(c is not None and prev is not None and abs(c - prev) >= 4)
    if c is not None:
        prev = c

still = [x for x, m in zip(xs, moving) if x is not None and not m]
rest = max(set(still), key=still.count)
drift = [x - rest for x, m in zip(xs, moving) if m and x is not None]
missing = sum(1 for x, m in zip(xs, moving) if m and x is None)
print(f"close glyph at rest: x={rest}")
print(f"frames while dragging: {sum(moving)} | glyph missing (cut off): {missing} | off by >2px: {sum(abs(d) > 2 for d in drift)} | worst {max(map(abs, drift)) if drift else 0}px | average {sum(map(abs, drift)) / max(1, len(drift)):.1f}px")

"""Per frame of a resize recording: where the cursor is (= the window's left
edge while dragging) and where the UI's left edge is (the blue Add project
button), and the gap between them. In sync, the gap stays constant.

usage: python measure.py video.mp4 button_row cursor_row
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
    n = W * 3  # one row; frames come as two rows (4:2:0 video needs an even height)
    return [raw[i : i + n] for i in range(0, len(raw) - 2 * n + 1, 2 * n)]


def first(row, test, lo=0, hi=W):
    for x in range(lo, hi):
        r, g, b = row[3 * x], row[3 * x + 1], row[3 * x + 2]
        if test(r, g, b):
            return x
    return None


video, by, cy = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
buttons, cursors = rows(video, by), rows(video, cy)
blue = lambda r, g, b: b > 190 and r < 120 and 80 < g < 190
white = lambda r, g, b: r > 235 and g > 235 and b > 235

prev_cursor = None
gaps = []
for i, (brow, crow) in enumerate(zip(buttons, cursors)):
    c = first(crow, white, 0, 900)
    bx = first(brow, blue, 0, 1000)
    if c is None or bx is None:
        continue
    moving = prev_cursor is not None and abs(c - prev_cursor) >= 4
    prev_cursor = c
    gaps.append((i, c, bx, bx - c, moving))

still = [g for (_, _, _, g, m) in gaps if not m]
rest = max(set(still), key=still.count) if still else None
print(f"frames: {len(buttons)}, measured: {len(gaps)}, resting gap: {rest}px")
moving = [(i, c, b, g) for (i, c, b, g, m) in gaps if m]
off = [abs(g - rest) for (_, _, _, g) in moving] if rest is not None else []
if off:
    print(f"frames while dragging: {len(off)} | UI off by >2px in {sum(o > 2 for o in off)} | worst {max(off)}px | average {sum(off) / len(off):.1f}px")

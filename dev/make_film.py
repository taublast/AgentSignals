"""The short film of the Agent map for posts, 1920x1080 at 60 frames a second, from the scenes of src/film.rs:

    python dev/make_film.py <folder with map/ and looks/> <film.mp4>

Adds the camera's moves, the mouse pointer, the captions and the last card. With --still <second> it saves
that one picture as a JPG instead."""
import math
import subprocess
import sys
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO = Path(__file__).resolve().parent.parent
FOLDER, OUT = Path(sys.argv[1]), sys.argv[2]
STILLS = [float(s) for s in sys.argv[4:]] if "--still" in sys.argv else None
W, H, FPS = 1920, 1080, 60
POINTS = 1280  # the window's width in points
FADE = 16
CARD = 170
# What the camera sees: left, top and width in points, always 16:9.
ALL, CLOSE = (0, 0, 1280), (370, 84, 910)


def ease(t):
    t = min(max(t, 0), 1)
    return t * t * t * (t * (t * 6 - 15) + 10)


def font(name, size):
    return ImageFont.truetype(rf"C:\Windows\Fonts\{name}", size)


class Scene:
    def __init__(self, name):
        self.files = sorted((FOLDER / name).glob("*.png"))
        self.mouse = [[float(x) for x in l.split()] for l in (FOLDER / name / "mouse.txt").read_text().splitlines()]
        self.marks = {l.split()[1]: int(l.split()[0]) for l in (FOLDER / name / "marks.txt").read_text().splitlines()}
        assert len(self.files) == len(self.mouse), (name, len(self.files), len(self.mouse))
        self.camera = [(0, ALL)]
        # A picture that opens is loaded in the frame after the click: that one empty frame would flash.
        up = [i for i in range(1, len(self.mouse)) if self.mouse[i - 1][2] and not self.mouse[i][2]]
        for i in sorted({j for u in up for j in range(max(u - 8, 1), min(u + 8, len(self.mouse) - 1))}):
            before, now, after = (cv2.resize(cv2.imread(str(self.files[j])), (160, 90), interpolation=cv2.INTER_AREA).astype(int) for j in (i - 1, i, i + 1))
            if min(np.abs(now - before).mean(), np.abs(now - after).mean()) > 15:
                print(name, "empty frame", i)
                self.files[i] = self.files[i - 1]


def pointer():
    """The arrow, four times its size, then small: smooth edges."""
    k, shape = 8, [(0, 0), (0, 17), (4, 13.2), (6.8, 19.4), (9.4, 18.2), (6.7, 12.2), (12.2, 12.2)]
    pts = [((x + 4) * k, (y + 4) * k) for x, y in shape]
    img = Image.new("RGBA", (24 * k, 30 * k))
    shade = Image.new("L", img.size, 0)
    ImageDraw.Draw(shade).polygon([(x + 5, y + 12) for x, y in pts], fill=150)
    img.putalpha(shade.filter(ImageFilter.GaussianBlur(9)))
    d = ImageDraw.Draw(img)
    d.line(pts + pts[:2], fill=(12, 14, 20, 255), width=13, joint="curve")
    d.polygon(pts, fill=(255, 255, 255, 255))
    return img


POINTER = pointer()


def draw_pointer(img, x, y, pressed, zoom):
    size = 2.35 * zoom * (0.88 if pressed else 1)
    arrow = POINTER.resize((round(24 * size), round(30 * size)), Image.LANCZOS)
    img.paste(arrow, (round(x - 4 * size), round(y - 4 * size)), arrow)


def caption(text):
    f = font("seguisb.ttf", 50)
    w = round(f.getlength(text))
    img = Image.new("RGBA", (w + 88, 98))
    big = Image.new("L", (img.width * 3, img.height * 3), 0)
    ImageDraw.Draw(big).rounded_rectangle([0, 0, big.width - 1, big.height - 1], radius=72, fill=236)
    img.paste((8, 10, 18, 255), (0, 0, *img.size))
    img.putalpha(big.resize(img.size, Image.LANCZOS))
    ImageDraw.Draw(img).text((44, 48), text, font=f, fill=(255, 255, 255, 255), anchor="lm")
    return img


def picture(scene, i):
    raw = cv2.imread(str(scene.files[i]))
    # Where the camera is: each of its moves takes a second.
    x, y, w = scene.camera[0][1]
    for start, to in scene.camera[1:]:
        k = ease((i - start) / 66)
        x, y, w = (a + (b - a) * k for a, b in zip((x, y, w), to))
    k = W / (w / POINTS * raw.shape[1])
    s = raw.shape[1] / POINTS
    move = np.float32([[k, 0, -x * s * k], [0, k, -y * s * k]])
    if k < 0.99:
        # Smaller than it was drawn: blur a little first, or thin lines flicker.
        raw = cv2.GaussianBlur(raw, (0, 0), 0.42 * (1 / k - 0.35))
    img = cv2.warpAffine(raw, move, (W, H), flags=cv2.INTER_CUBIC, borderMode=cv2.BORDER_REPLICATE)
    img = Image.fromarray(cv2.cvtColor(img, cv2.COLOR_BGR2RGB))
    mx, my, down = scene.mouse[i]
    draw_pointer(img, (mx * POINTS - x) / w * W, (my * POINTS * 9 / 16 - y) / w * W, down > 0, POINTS / w)
    return img


def last_card():
    gas = Image.open(REPO / "assets" / "map" / "nebula.jpg").convert("RGB")
    k = max(W / gas.width, H / gas.height) * 1.08
    gas = gas.resize((math.ceil(gas.width * k), math.ceil(gas.height * k)), Image.LANCZOS)
    img = Image.blend(Image.new("RGB", (W, H), (8, 10, 20)), gas.crop((0, 0, W, H)), 0.62)
    icon = Image.open(REPO / "icon.ico")
    icon.size = max(icon.info["sizes"])
    icon = icon.convert("RGBA").resize((210, 210), Image.LANCZOS)
    img.paste(icon, ((W - 210) // 2, 236), icon)
    d = ImageDraw.Draw(img)
    d.text((W / 2, 556), "Agent Signals", font=font("segoeuib.ttf", 124), fill="white", anchor="mm")
    d.text((W / 2, 668), "All your Claude Code and Codex agents in one window", font=font("segoeui.ttf", 48), fill=(214, 220, 234), anchor="mm")
    d.text((W / 2, 792), "github.com/taublast/AgentSignals", font=font("seguisb.ttf", 54), fill=(240, 150, 116), anchor="mm")
    d.text((W / 2, 872), "Free and open source, for Windows and Mac", font=font("segoeui.ttf", 42), fill=(190, 198, 214), anchor="mm")
    return img


a, b = Scene("map"), Scene("looks")
m = a.marks
a.camera += [(m["chosen"] + 12, CLOSE), (m["picture"] - 20, ALL), (m["back"] - 4, CLOSE)]
b.camera = [(0, (370, 0, 910))]
cut = len(a.files) - FADE
end = cut + len(b.files) - FADE
total = end + CARD
CAPTIONS = [
    (14, m["chosen"] - 6, "Your AI agents, talking to each other"),
    (m["chosen"] + 20, m["picture"] - 10, "Click one: its messages and files"),
    (m["picture"] + 12, m["back"] - 12, "See what it made"),
    (m["back"] + 26, cut - 8, "Answer it from here"),
    (cut + 20, end - 6, "Pick your look"),
]
CAPTIONS = [(s, e, caption(t)) for s, e, t in CAPTIONS]
CARD_PICTURE = last_card()


def film(i):
    layers = []
    if i < cut + FADE:
        layers.append((1, picture(a, i)))
    if cut <= i < end + FADE:
        layers.append((ease((i - cut + 1) / FADE), picture(b, i - cut)))
    if i >= end:
        layers.append((ease((i - end + 1) / FADE), CARD_PICTURE))
    img = layers[0][1]
    for k, over in layers[1:]:
        img = Image.blend(img, over, k)
    for start, stop, text in CAPTIONS:
        k = min(ease((i - start) / 14), ease((stop - i) / 10))
        if k > 0:
            soft = text.copy()
            soft.putalpha(text.getchannel("A").point(lambda v: round(v * k)))
            img = img.copy()
            img.paste(soft, ((W - text.width) // 2, 962 + round((1 - k) * 14)), soft)
    return img


if STILLS:
    for s in STILLS:
        film(min(int(s * FPS), total - 1)).save(f"{OUT}-{s:g}.jpg", quality=90)
    sys.exit(f"{total / FPS:.1f} s, {m}")

out = subprocess.Popen(["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-", "-an",
                        "-vf", "scale=out_color_matrix=bt709:out_range=tv", "-c:v", "libx264", "-preset", "slow", "-crf", "17", "-pix_fmt", "yuv420p",
                        "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-movflags", "+faststart", OUT], stdin=subprocess.PIPE)
from concurrent.futures import ThreadPoolExecutor
with ThreadPoolExecutor(8) as pool:
    for at in range(0, total, 64):
        for img in pool.map(film, range(at, min(at + 64, total))):
            out.stdin.write(img.tobytes())
out.stdin.close()
sys.exit(out.wait())

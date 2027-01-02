"""The pictures of README, repo and release notes, into docs/: banner.jpg (1280x640, also the GitHub
social preview), map.jpg, agent.jpg, looks.jpg, sessions.jpg, chat.jpg, prompts.jpg and groups.jpg. All show the
demo's invented agents.

    REPO_PICTURES=<folder> cargo test repo_pictures -- --ignored
    CHAT_PNG=<folder>/chat cargo test asks_and_goes_on
    PROMPTS_PNG=<folder>/prompts cargo test clicks_through_my_prompts
    GROUPS_PNG=<folder>/groups cargo test clicks_through_the_tabs
    python dev/make_banner.py <folder>

Uses icon.ico, assets/map/nebula.jpg and Windows' Segoe UI."""
import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO = Path(__file__).resolve().parent.parent
SHOTS = Path(sys.argv[1])
S = 2
W, H = 1280 * S, 640 * S
BG = (10, 12, 22)
TEXT, MUTED = (255, 255, 255), (190, 198, 214)
ACCENT = (232, 137, 104)  # Claude's orange, a little lighter on the gas
LINE = (74, 84, 112)


def font(name, size):
    return ImageFont.truetype(rf"C:\Windows\Fonts\{name}", int(size * S))


def shot(name):
    return Image.open(SHOTS / f"{name}.png").convert("RGB")


def save(img, name, width):
    """As a JPG of this width, no larger than it is."""
    if img.width > width:
        img = img.resize((width, round(img.height * width / img.width)), Image.LANCZOS)
    img.save(REPO / "docs" / name, quality=90, optimize=True, progressive=True, subsampling=0)
    print(name, img.size, (REPO / "docs" / name).stat().st_size // 1024, "KB")


def banner():
    # Behind it all the gas of the Space look, dark under the words.
    gas = Image.open(REPO / "assets" / "map" / "nebula.jpg").convert("RGB")
    k = max(W / gas.width, H / gas.height)
    gas = gas.resize((math.ceil(gas.width * k), math.ceil(gas.height * k)), Image.LANCZOS)
    img = Image.blend(Image.new("RGB", (W, H), BG), gas.crop((0, gas.height - H, W, gas.height)).filter(ImageFilter.GaussianBlur(6 * S)), 0.8)
    shade = Image.linear_gradient("L").rotate(90).resize((W, H)).point(lambda v: 60 + int(v * 0.55))
    img = Image.composite(Image.new("RGB", (W, H), BG), img, shade)

    # Right: the window, off the right and the bottom edge.
    window = shot("banner")
    k = 0.835 * S / 2
    window = window.resize((round(window.width * k), round(window.height * k)), Image.LANCZOS)
    x, y = 516 * S, 56 * S
    box = [x, y, x + window.width, y + window.height]
    shadow = Image.new("L", (W, H), 0)
    ImageDraw.Draw(shadow).rounded_rectangle([box[0] - 4 * S, box[1] + 10 * S, box[2], box[3]], radius=18 * S, fill=210)
    img.paste((0, 0, 0), (0, 0), shadow.filter(ImageFilter.GaussianBlur(24 * S)))
    mask = Image.new("L", window.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, window.width - 1, window.height - 1], radius=12 * S, fill=255)
    img.paste(window, (x, y), mask)
    d = ImageDraw.Draw(img)
    d.rounded_rectangle(box, radius=12 * S, outline=LINE, width=round(1.5 * S))

    # Left: icon, name, for whom, what it does.
    left = 56 * S
    icon = Image.open(REPO / "icon.ico")
    icon.size = (256, 256)
    icon = icon.convert("RGBA").resize((92 * S, 92 * S), Image.LANCZOS)
    img.paste(icon, (left, 84 * S), icon)
    d.text((left - 3 * S, 188 * S), "Agent Signals", font=font("segoeuib.ttf", 60), fill=TEXT)
    f = font("segoeuib.ttf", 27)
    x, y = left, 274 * S
    middle, r = y + 20 * S, 8.5 * S
    for a in (90, 30, 150):  # the mark of Claude Code sessions: three strokes
        dx, dy = r * math.cos(math.radians(a)), r * math.sin(math.radians(a))
        d.line([(x + r - dx, middle - dy), (x + r + dx, middle + dy)], fill=ACCENT, width=round(3.4 * S))
    x += 2 * r + 8 * S
    d.text((x, y), "Claude Code", font=f, fill=ACCENT)
    x += d.textlength("Claude Code", font=f)
    d.text((x, y), " and ", font=f, fill=TEXT)
    x += d.textlength(" and ", font=f)
    b = 19 * S  # Codex: a prompt
    d.rounded_rectangle([x, middle - b / 2, x + b, middle + b / 2], radius=4 * S, fill=TEXT)
    d.line([(x + 5 * S, middle - 4.5 * S), (x + 9 * S, middle), (x + 5 * S, middle + 4.5 * S)], fill=BG, width=round(2.6 * S), joint="curve")
    d.line([(x + 11 * S, middle + 4 * S), (x + 15 * S, middle + 4 * S)], fill=BG, width=round(2.6 * S))
    d.text((x + b + 7 * S, y), "Codex", font=f, fill=TEXT)
    for n, (words, size, color) in enumerate([
        ("All your agents in one window.", 25, TEXT),
        ("See who works, who waits for you", 21, MUTED),
        ("and who talks to whom, live.", 21, MUTED),
        ("Group them by project, answer them here.", 21, MUTED),
    ]):
        d.text((left, (342 + [0, 46, 75, 104][n]) * S), words, font=font("segoeui.ttf", size), fill=color)
    d.text((left, 530 * S), "Windows and macOS", font=font("seguisb.ttf", 18), fill=MUTED)
    img.resize((W // S, H // S), Image.LANCZOS).save(REPO / "docs" / "banner.jpg", quality=92, optimize=True, progressive=True, subsampling=0)
    print("banner.jpg", (REPO / "docs" / "banner.jpg").stat().st_size // 1024, "KB")


def looks():
    """One map, cut through its five looks, their names under it."""
    names = ["Classic", "Space", "Pond", "Nature", "Circuit"]
    x0, y0, x1, y1 = 744, 146, 2160, 852
    cuts = [0, 262, 567, 850, 1130, x1 - x0]  # between the agents
    img = Image.new("RGB", (x1 - x0, y1 - y0 + 64), (18, 20, 28))
    d = ImageDraw.Draw(img)
    f = font("seguisb.ttf", 13)
    for name, a, b in zip(names, cuts, cuts[1:]):
        img.paste(shot(f"look-{name.lower()}").crop((x0 + a, y0, x0 + b, y1)), (a, 0))
        d.text(((a + b) / 2, y1 - y0 + 31), name, font=f, fill=TEXT, anchor="mm")
    for a in cuts[1:-1]:
        d.rectangle([a - 1, 0, a + 1, y1 - y0], fill=(235, 238, 245))
    save(img, "looks.jpg", 1416)


banner()
looks()
save(shot("map"), "map.jpg", 1860)
save(shot("agent"), "agent.jpg", 1860)
save(shot("list"), "sessions.jpg", 800)
save(shot("chat/chat-ask"), "chat.jpg", 1740)
save(shot("prompts/opened"), "prompts.jpg", 1680)
save(shot("groups/drag-session").crop((0, 0, 600, 480)), "groups.jpg", 600)

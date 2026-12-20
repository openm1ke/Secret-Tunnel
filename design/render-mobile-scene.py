"""Render the shared phone scene. Run with Python 3 and librsvg after artwork edits.

The sky joins the heading at the top. Only the transparent light layer and the
two native traffic strokes move, so a frame never has to redraw the landscape.
"""
from pathlib import Path
from subprocess import run

OUT = Path(__file__).parent / "mobile" / "drawable-nodpi"
OUT.mkdir(parents=True, exist_ok=True)


def render(name, layers):
    doc = f'<svg xmlns="http://www.w3.org/2000/svg" width="400" height="164">{layers}</svg>'
    run(["rsvg-convert", "--zoom", "4", "-o", OUT / f"tunnel_{name}.png"], input=doc.encode(), check=True)


def path(d, color, extra=""):
    return f'<path d="{d}" fill="{color}" {extra}/>'


def gradient(name, start, end, diagonal=False):
    return f'''<linearGradient id="{name}" x2="{int(diagonal)}" y2="1">
        <stop stop-color="#{start}"/><stop offset="1" stop-color="#{end}"/>
    </linearGradient>'''


def arch(radius, spring, color, floor=124):
    return path(f"M{200-radius} {floor}V{spring}a{radius} {radius} 0 0 1 {2*radius} 0V{floor}Z", color)


def pines(trees, color):
    # Repeating this small silhouette at varied heights keeps a clear outer ridge.
    pine = "M0 0 -3 13 -1 12 -6 21 -3 20 -9 31 -4 30 -11 43H11L4 30 9 31 3 20 6 21 1 12 3 13Z"
    return "".join(path(pine, color, f'transform="translate({x} {y}) scale({height/43:.3f})"')
                   for x, y, height in trees)


def landscape(dark):
    def tone(day, night):
        return "#" + (night if dark else day)
    sky = gradient("sky", "22314a" if dark else "e5effb", "5a7090" if dark else "fff4e2")
    stone = gradient("stone", "99b1cb" if dark else "c3d6e8", "374964" if dark else "597490", True)
    road = gradient("road", "122036", "344665" if dark else "71869e")
    scene = f'<defs>{sky}{stone}{road}</defs><rect width="400" height="164" fill="url(#sky)"/>'
    if dark:
        for x, y, r in [(32, 21, .85), (60, 12, .5), (109, 29, .8), (133, 16, .6), (259, 11, 1),
                        (303, 28, .5), (330, 9, .8), (370, 23, .6), (241, 26, .6)]:
            scene += f'<circle cx="{x}" cy="{y}" r="{r}" fill="#9bb0d1"/>'
    scene += f'<circle cx="87" cy="39" r="18" fill="{tone("fffaf0","c8daf6")}"/>'
    scene += path("M0 41 36 56 60 43 90 64 136 44 185 72 227 48 244 52 298 17 314 21 324 16 377 52 400 43V164H0Z", tone("c7d9ed", "415878"))
    scene += path("M244 52 298 17 282 37 272 40 256 50ZM309 27 324 16 377 52 344 40 333 39 320 25 316 30Z", tone("f6f9ff", "91a6c1"))
    scene += path("M0 48 50 66 64 62 105 81 140 66 184 78 248 69 296 48 317 61 354 41 378 50 400 33V164H0Z", tone("adc5df", "324762"))
    scene += path("M0 79 21 65 47 78 68 75 110 91 120 86 166 81 258 80 310 67 329 74 365 55 400 61V164H0Z", tone("89a6c5", "293d5c"))
    forest = tone("597998", "1c304e")
    scene += path("M0 81 41 91 67 91 90 104 141 87 264 90 291 84 316 91 355 71 400 67V164H0Z", forest)
    scene += pines([
        (0, 60, 23), (14, 54, 35), (24, 67, 29), (32, 74, 20), (37, 61, 38), (49, 73, 24),
        (57, 81, 15), (65, 69, 28), (74, 80, 20), (81, 76, 25), (88, 85, 20), (94, 92, 12),
        (103, 76, 30), (111, 84, 18), (119, 72, 26), (128, 69, 30), (136, 81, 20),
        (265, 65, 30), (275, 68, 23), (284, 59, 29), (293, 72, 20), (302, 65, 25),
        (309, 73, 22), (314, 75, 18), (321, 56, 35), (332, 61, 25), (341, 66, 20),
        (351, 53, 23), (358, 44, 32), (367, 57, 22), (373, 42, 33), (388, 31, 48), (399, 41, 32)
    ], forest)
    front = tone("304a69", "13243b")
    scene += path("M0 77 25 92 62 101 74 109 115 106 137 95 275 89 302 100 327 94 360 92 400 63V164H0Z", front)
    scene += pines([
        (1, 21, 65), (15, 49, 46), (27, 73, 25), (35, 67, 32), (48, 77, 29), (55, 87, 22),
        (68, 92, 20), (104, 92, 19), (113, 81, 31), (124, 66, 42), (133, 86, 21),
        (268, 74, 30), (278, 82, 25), (319, 81, 21), (325, 71, 29), (335, 83, 20),
        (345, 68, 29), (356, 56, 41), (368, 68, 27), (377, 46, 37), (392, 29, 52), (400, 40, 35)
    ], front)
    scene += arch(68, 92, "url(#stone)") + arch(57, 93, "#192b42")
    scene += arch(49, 96, tone("69839f", "435d7c")) + arch(42, 98, "#132339")
    scene += arch(31, 106, tone("4a637e", "324864")) + arch(26, 107, "#0f1d30")
    scene += arch(9, 109, "#50657e", 116)
    scene += path("M0 159 132 124 191 116H209L268 124 400 159V164H0Z", "url(#road)")
    scene += path("M0 159 132 124 191 116M209 116 268 124 400 159", "none", 'stroke="#829bb7" opacity=".8"')
    scene += path("M195 116 86 164M205 116 314 164", "none", 'stroke="#9db3cb" opacity=".42"')
    return scene


render("day", landscape(False))
render("night", landscape(True))
render("light", '''
    <defs>
      <radialGradient id="glow">
        <stop stop-color="#ffdc99"/><stop offset=".46" stop-color="#f8b776" stop-opacity=".46"/>
        <stop offset="1" stop-color="#f5b269" stop-opacity="0"/>
      </radialGradient>
      <linearGradient id="beam" x2="0" y2="1">
        <stop stop-color="#fff5ce"/><stop offset=".46" stop-color="#ffd18c" stop-opacity=".44"/>
        <stop offset="1" stop-color="#ffd18c" stop-opacity="0"/>
      </linearGradient>
    </defs>
    <circle cx="200" cy="112" r="44" fill="url(#glow)"/>
    <path d="M81 164 191 116H209L319 164Z" fill="url(#beam)"/>
''' + arch(9, 109, "#fff5d8", 116))

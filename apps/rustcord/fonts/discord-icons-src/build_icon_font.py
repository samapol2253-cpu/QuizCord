"""Discord's 24x24 SVG icons -> a TrueType icon font for RustCord.

Glyphs fill the em box like Segoe Fluent Icons (UPM 2048, ascent 2048,
descent 0), so they drop in at the same code points and sizes.
Usage (needs fontTools):
  python build_icon_font.py discord_icons.json ../discord-icons.ttf ../discord-icons-fallback.ttf
The SVG paths are Discord's own, read from its web client (NameIcon.web.tsx modules).
"""
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), 'fontenv', 'Lib', 'site-packages'))

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.recordingPen import RecordingPen
from fontTools.pens.reverseContourPen import ReverseContourPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path

UPM = 2048
S = UPM / 24.0

# Segoe code points RustCord already uses -> Discord icon (rotation in degrees).
SEGOE = {
    0xE713: 'settings', 0xE720: 'mic', 0xF781: 'mic_off', 0xE7F6: 'headphones',
    0xE710: 'add', 0xE711: 'close', 0xE712: 'more', 0xE718: 'pin', 0xE70F: 'edit',
    0xE7A7: 'reply', 0xE7A6: 'forward', 0xE76E: 'reaction', 0xE716: 'members',
    0xE721: 'search', 0xE715: 'inbox', 0xE897: 'help', 0xE70D: 'chevron_down',
    0xE76C: ('chevron_down', -90), 0xE70E: ('chevron_down', 180),
    0xE778: 'hang_up', 0xE8FA: 'invite', 0xE8C8: 'copy', 0xE71B: 'link',
    0xE74D: 'trash', 0xE8EC: 'id', 0xEA8F: 'bell', 0xE767: 'speaker',
    0xE995: 'soundboard', 0xF61F: 'waveform', 0xEC3B: 'signal', 0xE714: 'video',
    0xE73E: 'check', 0xE735: 'star', 0xE72E: 'lock', 0xE7F4: 'screen',
    0xEA18: 'shield', 0xE945: 'nitro', 0xE7BF: 'shop', 0xE787: 'calendar',
    0xE8B9: 'image', 0xE8A5: 'file', 0xE7E8: 'door_exit',
}
# New private-use code points (Supplementary PUA-A) for icons with no Segoe slot.
EXTRA = {
    0xF1001: 'hash', 0xF1002: 'announcement', 0xF1003: 'forum', 0xF1004: 'stage',
    0xF1005: 'thread', 0xF1006: 'mail', 0xF1007: 'quests', 0xF1008: 'gift',
    0xF1009: 'gif', 0xF100A: 'sticker', 0xF100B: 'boost', 0xF100C: 'friends',
    0xF100D: 'eye', 0xF100E: 'user_plus', 0xF100F: 'headphones_off',
    0xF1010: 'speaker', 0xF1011: 'text_lock', 0xF1012: 'voice_lock',
    0xF1013: 'announcement_lock', 0xF1014: 'forum_lock', 0xE7ED: 'bell_slash',
    0xF1015: 'phone_call', 0xF1016: 'group_plus', 0xF1017: 'user_circle', 0xF1018: 'threads',
    0xF1019: 'badge', 0xF101A: 'orbs', 0xF101B: 'user_circle_filled', 0xF101C: 'chevron_small_right',
    0xF101D: 'circle_info', 0xF101E: 'arrow_left', 0xF101F: 'arrow_right', 0xF1020: 'eye_slash',
    0xF1021: 'game_controller', 0xF1022: 'bolt', 0xF1023: 'flame', 0xF1024: 'sprout',
    0xF1025: 'music', 0xF1026: 'tv', 0xF1027: 'apps', 0xF1028: 'sticker_small',
    0xF1029: 'crown', 0xF102A: 'chat', 0xF102B: 'dpad', 0xF102C: 'user_play', 0xF102D: 'mobile', 0xF102E: 'roblox',
    0xF102F: 'xbox', 0xF1030: 'playstation', 0xF1031: 'apple', 0xF1032: 'vr_headset', 0xF1033: 'android',
    0xF1034: 'arrows_up_down', 0xF1035: 'chevron_small_left', 0xF1036: 'filters_horizontal',
    0xF1037: 'embed', 0xF1038: 'polls', 0xF1039: 'robot', 0xF103A: 'webhook', 0xF103B: 'user', 0xF103C: 'speaker_low', 0xF103D: 'deny', 0xF103E: 'chat_x', 0xF103F: 'timer', 0xF1040: 'zoom_in', 0xF1041: 'zoom_out', 0xF1042: 'window_launch', 0xF1043: 'download',
    0xF1044: 'bold', 0xF1045: 'italic', 0xF1046: 'underline', 0xF1047: 'strikethrough', 0xF1048: 'quote', 0xF1049: 'code', 0xF104A: 'hourglass', 0xF104B: 'list_view', 0xF104C: 'x_small_bold', 0xF104D: 'x_small', 0xF104E: 'language',
}
# Segoe code points RustCord still draws with Windows' own icon font. Other
# systems have no Segoe, so Discord's nearest icons stand in for these, in a
# separate font that RustCord loads only there (Windows looks the same).
FALLBACK = {
    0xE72B: 'arrow_left', 0xE72A: 'arrow_right', 0xE77A: 'pin_slash', 0xE896: 'download',
    0xE8A7: 'window_launch', 0xEA86: 'puzzle_piece', 0xE8BD: 'chat', 0xE8D6: 'music',
    0xE8B7: 'folder', 0xE7FC: 'game_controller', 0xE77B: 'user_circle', 0xE768: 'play',
    0xE769: 'pause', 0xE74F: 'speaker_x',
    0xE707: 'pin', 0xE71D: 'apps', 0xE734: 'star', 0xE76B: ('chevron_down', 90),
    0xE7B3: 'eye',
}


def contours_of(d):
    """Split a path into contours: lists of recorded pen operations."""
    rec = RecordingPen()
    parse_path(d, rec)
    out, cur = [], []
    for op, args in rec.value:
        if op == 'moveTo' and cur:
            out.append(cur)
            cur = []
        cur.append((op, args))
        if op in ('closePath', 'endPath'):
            out.append(cur)
            cur = []
    if cur:
        out.append(cur)
    return [c for c in out if any(op != 'moveTo' and op not in ('closePath', 'endPath') for op, _ in c)]


def flatten(contour):
    pts, last = [], None
    for op, args in contour:
        if op == 'moveTo':
            last = args[0]
            pts.append(last)
        elif op == 'lineTo':
            last = args[0]
            pts.append(last)
        elif op == 'curveTo':
            p0, (p1, p2, p3) = last, args
            for i in range(1, 13):
                t = i / 12
                u = 1 - t
                pts.append((u**3 * p0[0] + 3 * u * u * t * p1[0] + 3 * u * t * t * p2[0] + t**3 * p3[0],
                            u**3 * p0[1] + 3 * u * u * t * p1[1] + 3 * u * t * t * p2[1] + t**3 * p3[1]))
            last = p3
        elif op == 'qCurveTo':
            for p in args:
                pts.append(p)
            last = args[-1]
    return pts


def area(pts):
    return 0.5 * sum(pts[i][0] * pts[(i + 1) % len(pts)][1] - pts[(i + 1) % len(pts)][0] * pts[i][1] for i in range(len(pts)))


def inside(pt, poly):
    x, y = pt
    c = False
    n = len(poly)
    for i in range(n):
        x1, y1 = poly[i]
        x2, y2 = poly[(i + 1) % n]
        if (y1 > y) != (y2 > y) and x < (x2 - x1) * (y - y1) / (y2 - y1) + x1:
            c = not c
    return c


def contains(outer, inner):
    """Majority vote over a few of `inner`'s points (contours may touch)."""
    step = max(1, len(inner) // 7)
    votes = [inside(p, outer) for p in inner[::step]]
    return sum(votes) * 2 > len(votes)


def oriented_contours(parts):
    """Every contour, oriented so filled areas wind +1 (SVG coords: positive
    shoelace area = filled outline), per each part's fill rule."""
    out = []
    for part in parts:
        rule, d = part[0], part[1:]
        cs = contours_of(d)
        polys = [flatten(c) for c in cs]
        areas = [area(p) for p in polys]
        for i, c in enumerate(cs):
            if abs(areas[i]) < 1e-3:
                continue
            within = [j for j in range(len(cs)) if j != i and abs(areas[j]) >= 1e-3 and abs(areas[j]) > abs(areas[i]) and contains(polys[j], polys[i])]
            if rule == 'E':
                want = 1 if len(within) % 2 == 0 else -1
            else:
                outside_w = sum(1 if areas[j] > 0 else -1 for j in within)
                inside_w = outside_w + (1 if areas[i] > 0 else -1)
                if inside_w != 0 and outside_w == 0:
                    want = 1
                elif inside_w == 0 and outside_w != 0:
                    want = -1
                else:
                    continue  # redundant: inside an already-filled area
            out.append((c, (areas[i] > 0) != (want > 0)))
    return out


def draw_glyph(parts, rotate=0):
    import math
    pen = TTGlyphPen(None)
    a = math.radians(rotate)
    ca, sa = math.cos(a), math.sin(a)
    # Rotate about the icon's centre (12, 12), then scale and flip y.
    # x' = S*(ca*(x-12) - sa*(y-12) + 12), y' = UPM - S*(sa*(x-12) + ca*(y-12) + 12)
    xx, xy = S * ca, -S * sa
    yx, yy = -S * sa, -S * ca
    dx = S * (12 - 12 * ca + 12 * sa)
    dy = UPM - S * (12 - 12 * sa - 12 * ca)
    tp = TransformPen(Cu2QuPen(pen, max_err=1.0, reverse_direction=False), (xx, yx, xy, yy, dx, dy))
    for contour, flip in oriented_contours(parts):
        target = ReverseContourPen(tp) if flip else tp
        for op, args in contour:
            getattr(target, op)(*args)
    return pen.glyph()


def build(icons, specs, path, family):
    """A font with `specs` ({code point: name or (name, rotation)}) at `path`."""
    mapping = {}
    for cp, spec in specs.items():
        name, rot = (spec, 0) if isinstance(spec, str) else spec
        mapping[cp] = (name, rot)

    order = ['.notdef', 'space']
    glyphs = {'.notdef': TTGlyphPen(None).glyph(), 'space': TTGlyphPen(None).glyph()}
    cmap = {0x20: 'space'}
    made = {}
    for cp, (name, rot) in sorted(mapping.items()):
        key = f'{name}_r{rot % 360}' if rot else name
        if key not in made:
            glyphs[key] = draw_glyph(icons[name], rot)
            order.append(key)
            made[key] = key
        cmap[cp] = key

    fb = FontBuilder(UPM, isTTF=True)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(cmap)
    fb.setupGlyf(glyphs)
    glyf = fb.font['glyf']
    metrics = {}
    for g in order:
        gl = glyf[g]
        if gl.numberOfContours:
            gl.recalcBounds(glyf)
            metrics[g] = (UPM, gl.xMin)
        else:
            metrics[g] = (UPM, 0)
    # A space as wide as Segoe Fluent Icons' (600 units), not a whole em:
    # "<icon>  Label" text set in this family keeps normal word gaps.
    metrics['space'] = (600, 0)
    fb.setupHorizontalMetrics(metrics)
    fb.setupHorizontalHeader(ascent=UPM, descent=0)
    fb.setupNameTable({'familyName': family, 'styleName': 'Regular'})
    fb.setupOS2(sTypoAscender=UPM, sTypoDescender=0, sTypoLineGap=0, usWinAscent=UPM, usWinDescent=0, fsSelection=0x40)
    fb.setupPost()
    fb.save(path)
    print('glyphs', len(order), 'code points', len(cmap), '->', path, os.path.getsize(path), 'bytes')


def main():
    icons = json.load(open(sys.argv[1], encoding='utf-8'))
    build(icons, {**SEGOE, **EXTRA}, sys.argv[2], 'RustCord Discord Icons')
    if len(sys.argv) > 3:
        build(icons, FALLBACK, sys.argv[3], 'RustCord Discord Icons Fallback')


if __name__ == '__main__':
    main()

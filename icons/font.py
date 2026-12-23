"""Build the "Hey Computer Icons" font: python3 icons/font.py <icons dir> <out.otf>"""

import sys
import xml.etree.ElementTree as ET
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.transform import Transform
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.recordingPen import RecordingPen
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.transformPen import TransformPen
from fontTools.svgLib.path import parse_path

NAME = "Hey Computer Icons"
FIRST = 0xF5000
FILES = ["menubar.svg", "glyphs/working-left.svg", "glyphs/working-down.svg", "glyphs/working-right.svg"]
EM = 1000
# Wider than an em, because the glyphs stand next to 11 px text and are drawn for 18 pt.
INK_WIDTH = 1450
BEARING = 50
# Half the cap height of the text fonts, so that the ink is centred on the text.
MIDDLE = 355
ASCENT, DESCENT = 950, -250


def outline(path):
    recording = RecordingPen()
    parse_path(ET.parse(path).getroot().find("{http://www.w3.org/2000/svg}path").get("d"), recording)
    return recording


def main(icons, out):
    outlines = [outline(Path(icons) / file) for file in FILES]
    bounds = BoundsPen(None)
    outlines[0].replay(bounds)
    left, top, right, bottom = bounds.bounds
    scale = INK_WIDTH / (right - left)
    # The same placement for every glyph, so that only the pupils move. SVG's y axis points down.
    place = Transform(scale, 0, 0, -scale, BEARING - left * scale, MIDDLE + (top + bottom) / 2 * scale)

    advance = INK_WIDTH + 2 * BEARING
    names = ["hc.idle", "hc.left", "hc.down", "hc.right"]
    glyphs = {".notdef": T2CharStringPen(EM, None).getCharString()}
    for name, recording in zip(names, outlines, strict=True):
        pen = T2CharStringPen(advance, None)
        recording.replay(TransformPen(pen, place))
        glyphs[name] = pen.getCharString()

    font = FontBuilder(EM, isTTF=False)
    font.setupGlyphOrder(list(glyphs))
    font.setupCharacterMap({FIRST + i: name for i, name in enumerate(names)})
    ps_name = NAME.replace(" ", "")
    font.setupCFF(ps_name, {"FullName": NAME, "FamilyName": NAME}, glyphs, {})
    font.setupHorizontalMetrics({name: (EM if name == ".notdef" else advance, BEARING) for name in glyphs})
    font.setupHorizontalHeader(ascent=ASCENT, descent=DESCENT)
    font.setupNameTable({"familyName": NAME, "styleName": "Regular", "fullName": NAME, "psName": ps_name})
    font.setupOS2(sTypoAscender=ASCENT, sTypoDescender=DESCENT, usWinAscent=ASCENT, usWinDescent=-DESCENT)
    font.setupPost()
    # Fixed timestamps, so that the build is reproducible.
    font.updateHead(created=0, modified=0)
    font.font.recalcTimestamp = False
    font.save(out)


if __name__ == "__main__":
    main(*sys.argv[1:])

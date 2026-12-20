"""Rebuild Archivo with Russian glyphs from Roboto (both SIL OFL 1.1).

With fonttools[woff] 4.66.0, run in this directory:
    npm pack @fontsource-variable/roboto@5.3.1
    python make-fonts.py fontsource-variable-roboto-5.3.1.tgz
"""

import hashlib
import io
import sys
import tarfile

from pathlib import Path

from fontTools import subset
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.reorderGlyphs import reorderGlyphs
from fontTools.ttLib.tables._k_e_r_n import KernTable_format_0
from fontTools.varLib.instancer import instantiateVariableFont

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[2] / "launcher/src/fonts"
FACES = [
    ("Regular", 500, 100),
    ("SemiBold", 600, 100),
    ("Bold", 700, 100),
    ("Heading", 800, 108),
    ("ItalicBold", 800, 112),
    ("ItalicBlack", 900, 118),
]
CHARS = [*range(32, 127), *range(160, 256), *map(ord, "…‘’“”–↑↓−")]


def lookups(font, table, feature):
    layout = font[table].table
    record = next(item for item in layout.FeatureList.FeatureRecord if item.FeatureTag == feature)
    return [layout.LookupList.Lookup[index] for index in record.Feature.LookupListIndex]


def tabular_digits(font):
    # ab_glyph reads the cmap directly, without applying GSUB.
    [lookup] = lookups(font, "GSUB", "tnum")
    [table] = lookup.SubTable
    digits = {d: table.mapping[font.getBestCmap()[d]] for d in range(ord("0"), ord("9") + 1)}
    for cmap in font["cmap"].tables:
        if cmap.isUnicode():
            cmap.cmap.update(digits)
    assert len({font["hmtx"][g][0] for g in table.mapping.values()}) == 1


def legacy_kern(font):
    # Archivo has one PairPos lookup. Explicit pairs (even zeroes) take
    # precedence over the class pairs in the following subtable.
    [lookup] = lookups(font, "GPOS", "kern")
    assert lookup.LookupType == 2
    pairs = {}
    for table in lookup.SubTable:
        assert table.ValueFormat1 == 4 and table.ValueFormat2 == 0
        for i, left in enumerate(table.Coverage.glyphs):
            if table.Format == 1:
                for pair in table.PairSet[i].PairValueRecord:
                    pairs.setdefault((left, pair.SecondGlyph), pair.Value1.XAdvance)
            else:
                assert table.Format == 2
                row = table.Class1Record[table.ClassDef1.classDefs.get(left, 0)]
                for right in font.getBestCmap().values():
                    value = row.Class2Record[table.ClassDef2.classDefs.get(right, 0)].Value1
                    pairs.setdefault((left, right), value.XAdvance)
    kern = KernTable_format_0()
    kern.version = 0
    kern.coverage = 1
    kern.kernTable = {pair: amount for pair, amount in pairs.items() if amount}
    font["kern"] = newTable("kern")
    font["kern"].version = 0
    font["kern"].kernTables = [kern]


def add_russian(font, archive, face, weight, width):
    style = "italic" if face.startswith("Italic") else "normal"
    data = archive.extractfile(f"package/files/roboto-cyrillic-wght-{style}.woff2").read()
    source = TTFont(io.BytesIO(data))
    instantiateVariableFont(source, {"wght": weight}, inplace=True)
    glyphs = source.getGlyphSet()
    cmap = source.getBestCmap()
    # Match Archivo's cap height and each face's width. Flatten composites
    # (e.g. Ё) so no other Roboto glyphs need to be shipped.
    sy = font["OS/2"].sCapHeight / source["OS/2"].sCapHeight
    sx = sy * width / 100
    for code in [0x401, *range(0x410, 0x450), 0x451]:
        glyph = glyphs[cmap[code]]
        outline = DecomposingRecordingPen(glyphs)
        glyph.draw(outline)
        pen = TTGlyphPen(None)
        outline.replay(TransformPen(pen, (sx, 0, 0, sy, 0, 0)))
        name = f"uni{code:04X}"
        shape = pen.glyph()
        shape.recalcBounds(font["glyf"])
        font["glyf"][name] = shape
        font["hmtx"][name] = (round(glyph.width * sx), shape.xMin)
        for table in font["cmap"].tables:
            if table.isUnicode():
                table.cmap[code] = name
    font["name"].setName(font["name"].getDebugName(0) + "; " + source["name"].getDebugName(0), 0, 3, 1, 0x409)


def make_face(archive, face, weight, width):
    source = "archivo-italic-latin.woff2" if face.startswith("Italic") else "archivo-latin.woff2"
    font = TTFont(SOURCE / source, recalcTimestamp=False)
    font.flavor = None
    instantiateVariableFont(font, {"wght": weight, "wdth": width}, inplace=True)
    tabular_digits(font)
    options = subset.Options(hinting=False, layout_features=["kern"], name_IDs=[0, 13, 14])
    options.drop_tables += ["STAT", "gasp"]
    keep = subset.Subsetter(options=options)
    keep.populate(unicodes=CHARS)
    keep.subset(font)
    legacy_kern(font)
    for tag in ("GPOS", "GDEF", "GSUB"):
        del font[tag]

    add_russian(font, archive, face, weight, width)

    # Give each static instance its own name instead of the variable font's default.
    family = f"Overlay {face}"
    for key, value in [(1, family), (2, "Regular"), (4, family), (6, f"Overlay-{face}")]:
        font["name"].setName(value, key, 3, 1, 0x409)
    # Consecutive glyph IDs let the cmap encode whole ranges at once.
    order = [".notdef", *font.getBestCmap().values(), *font.getGlyphOrder()]
    reorderGlyphs(font, list(dict.fromkeys(order)))
    assert font["head"].unitsPerEm == 1000 and font["OS/2"].sCapHeight == 686
    font.save(HERE / f"{face}.ttf")


if __name__ == "__main__":
    lines = (SOURCE / "OFL.txt").read_text(encoding="utf-8").splitlines()
    lines.insert(1, "Copyright 2011 The Roboto Project Authors (https://github.com/googlefonts/roboto-classic)")
    (HERE / "OFL.txt").write_text("".join(line.rstrip() + "\n" for line in lines), encoding="utf-8", newline="\n")
    data = Path(sys.argv[1]).read_bytes()
    if hashlib.sha256(data).hexdigest() != "10690e8480dba12f4b8c5380d47388b0e5757937cd1c4aad23c76742c15a08b7":
        raise ValueError("Expected @fontsource-variable/roboto 5.3.1")
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for face in FACES:
            make_face(archive, *face)

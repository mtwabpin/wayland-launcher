# Makes the site's fonts from the launcher's own: only the letters that a page needs, as woff2.
#   nix shell --impure --expr 'with import <nixpkgs> {}; python3.withPackages (p: [ p.fonttools p.brotli ])' -c python3 site/scripts/fonts.py
# “Fira” is a reserved name of the SIL Open Font License, so the changed fonts have another one inside.
import pathlib
from fontTools import subset
from fontTools.ttLib import TTFont

here = pathlib.Path(__file__).resolve().parent
source, target = here.parents[1] / "crates/ui/fonts", here.parent / "public/fonts"
# The site must not depend on the working title, so the fonts are called Site Sans and Site Mono.
letters = [*range(0x20, 0x7F), *range(0xA0, 0x180), 0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x203A, 0x2190, 0x2191, 0x2192,
           0x2193, 0x2212, 0x00D7, 0x20AC, 0x276F]
for name in ["FiraSans-Regular", "FiraSans-Medium", "FiraSans-SemiBold", "FiraMono-Regular", "FiraMono-Medium"]:
    font = TTFont(source / f"{name}.otf")
    options = subset.Options(layout_features=["kern", "liga", "mark", "mkmk", "ccmp", "tnum"], name_IDs=[0, 1, 2, 4, 5, 6, 13, 14, 16, 17], notdef_outline=True)
    s = subset.Subsetter(options)
    s.populate(unicodes=letters)
    s.subset(font)
    for record in font["name"].names:
        if record.nameID in (1, 4, 6, 16):
            text = record.toUnicode().replace("Fira", "Site" if record.nameID == 6 else "Site ").replace("  ", " ")
            record.string = text
    if "CFF " in font:
        cff = font["CFF "].cff
        cff.fontNames[0] = cff.fontNames[0].replace("Fira", "Site")
        top = cff.topDictIndex[0]
        for key in ("FullName", "FamilyName"):
            if hasattr(top, key):
                setattr(top, key, getattr(top, key).replace("Fira", "Site"))
    font.flavor = "woff2"
    font.save(target / f"{name.replace('Fira', 'Site')}.woff2")

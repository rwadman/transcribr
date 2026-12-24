#!/usr/bin/env python3
"""Pick scores from PDMX for the corpus (docs/corpus-sources.md).

    python3 -I scripts/pdmx.py PDMX.csv mxl.tar.gz OUT [--corpus corpus] [--count 400]

Takes jazz and modern scores out of the archive, looks at what they contain,
and writes the best ones as OUT/<Title>.mxl, which is how `cargo xtask corpus`
wants them. OUT/index.tsv says where each came from and under what license.
One arrangement is kept per tune, and none of a tune that the corpus has from
another source, so that no tune ends up on both sides of the dev/test split.

The archive holds files uploaded by strangers. Nothing in it chooses a path to
write to, and XML that declares entities is left out.
"""

import argparse
import csv
import io
import json
import math
import re
import sys
import tarfile
import unicodedata
import zipfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
from xml.etree import ElementTree

GENRES = {"jazz", "rock", "pop", "rbfunksoul", "blues", "hiphop", "disco", "reggaeska", "country"}
JAZZ_TAGS = {
    "jazz", "swing", "bebop", "bigband", "jazzband", "bossa", "bossanova", "latin", "blues",
    "funk", "leadsheet", "standard", "jazzstandard",
}  # fmt: skip
MAX_XML = 40_000_000
# Shorter than anything in a band's music: a MIDI file nobody cleaned up.
TOO_SHORT = {"64th", "128th", "256th", "512th", "1024th"}


def norm(s):
    s = unicodedata.normalize("NFKD", s.lower())
    return "".join(c for c in s if c.isascii() and c.isalnum())


def tune(title):
    """The tune's name, without "(for sax quartet)", " - Artist", "arr. …"."""
    s = re.sub(r"[(\[{].*?[)\]}]", " ", title)
    s = re.split(r"\s[-–—|:]\s|\barr\b\.?|\barranged\b", s, flags=re.I)[0]
    s = re.sub(r"[\x00-\x1f/\\:*?\"<>|]", " ", s)
    s = re.sub(r"\s+", " ", s).strip(" .-_")
    return s[:80]


def candidates(path):
    csv.field_size_limit(10**9)
    wanted = {}
    with open(path, newline="", encoding="utf-8") as f:
        for r in csv.DictReader(f):
            if any(
                r[c] != "True"
                for c in ("subset:no_license_conflict", "subset:deduplicated", "subset:all_valid")
            ):
                continue
            genres, tags = set(r["genres"].split("-")), set(r["tags"].split("-"))
            if not (genres & GENRES or tags & JAZZ_TAGS):
                continue
            title = r["song_name"] if r["song_name"] != "NA" else r["title"]
            name = tune(title)
            if len(norm(name)) < 3 or not 12 <= int(float(r["song_length.bars"] or 0)) <= 250:
                continue
            wanted[r["mxl"].removeprefix("./")] = {
                "title": name,
                "full_title": title,
                "jazz": "jazz" in genres or bool(tags & JAZZ_TAGS),
                "rating": float(r["rating"] or 0),
                "views": int(float(r["n_views"] or 0)),
                "draft": r["is_draft"] == "True",
                "license": r["license"],
                "path": r["mxl"],
            }
    return wanted


def look(data):
    """What a score contains, or None if it can't be used."""
    try:
        return contents(data)
    except (zipfile.BadZipFile, ElementTree.ParseError, ValueError, KeyError):
        return None


def contents(data):
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        infos = [i for i in z.infolist() if not i.filename.startswith("META-INF")]
        infos = [i for i in infos if i.filename.endswith((".xml", ".musicxml"))]
        if len(infos) != 1 or infos[0].file_size > MAX_XML:
            return None
        xml = z.read(infos[0])
    if b"<!ENTITY" in xml:
        return None
    root = ElementTree.fromstring(xml)
    if root.tag != "score-partwise":
        return None
    parts = root.findall("part")
    c = Counter(parts=len(parts), staves=0, bars=0, notes=0, written=0, tuplets=0, chords=0, short=0)
    types = set()
    for part in parts:
        c["staves"] += int(part.findtext("measure/attributes/staves") or 1)
        for m in part.iter("measure"):
            c["bars"] += 1
            played = 0
            for n in m.iter("note"):
                c["short"] += n.findtext("type") in TOO_SHORT
                if n.find("rest") is None:
                    played += 1
                    types.add(n.findtext("type"))
                if n.find("notations/tuplet[@type='start']") is not None:
                    c["tuplets"] += 1
            c["notes"] += played
            c["written"] += played > 0
            c["chords"] += len(m.findall("harmony"))
    c["types"] = len(types - {None})
    return c


def usable(c):
    return (
        1 <= c["parts"] <= 20
        and c["notes"] >= 60
        and c["types"] >= 3
        and c["short"] <= 0.01 * c["notes"]
        and c["written"] >= 0.35 * c["bars"]
        and not (c["parts"] == 1 and c["staves"] > 2)
    )


def pages(c):
    """Roughly how many pages the score and its parts take."""
    systems = c["staves"] * (c["bars"] / max(c["parts"], 1)) / 4
    score = max(1, systems / 10)
    parts = 0 if c["parts"] == 1 else c["parts"] * max(1, c["bars"] / c["parts"] / 45)
    return score + parts


def worth(s):
    """How much a score adds: what is rare in the corpus, per page."""
    c = s["content"]
    bars = max(c["bars"], 1)
    v = 1.0
    v += 3.0 * min(1.0, c["tuplets"] / bars / 0.15)
    v += 1.0 * min(1.0, c["chords"] / bars / 0.5)
    v += 1.0 * s["jazz"]
    v += 0.5 * (s["rating"] >= 4) + 0.1 * min(5.0, math.log10(s["views"] + 1))
    v -= 1.0 * s["draft"]
    # One player on two staves is rare in a band's music.
    v -= 1.5 * (c["staves"] > c["parts"])
    return v - 0.02 * pages(c)


def known_tunes(corpus):
    f = corpus / "manifest.json"
    if not f.exists():
        return set()
    m = json.loads(f.read_text())
    entries = m["units"] + m["inputs"]
    return {
        norm(tune(e["title"]))
        for e in entries
        if any(s["source"] != "pdmx" for s in e["sources"])
    } - {""}


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    a.add_argument("csv", type=Path)
    a.add_argument("archive", type=Path)
    a.add_argument("out", type=Path)
    a.add_argument("--corpus", type=Path, default=Path("corpus"))
    a.add_argument("--count", type=int, default=400)
    a.add_argument("--pages", type=float, default=5000, help="stop at about this many pages")
    args = a.parse_args()
    if args.out.exists() and any(args.out.iterdir()):
        sys.exit(f"{args.out} is not empty")

    known = known_tunes(args.corpus)
    if not known:
        sys.exit(f"No tunes found in {args.corpus}/manifest.json; pass --corpus")
    wanted = candidates(args.csv)
    print(f"{len(wanted)} jazz and modern scores in the list")

    def in_corpus(name):
        n = norm(name)
        return any(n == k or (min(len(n), len(k)) >= 6 and (k in n or n in k)) for k in known)

    kept, why = [], Counter()
    with ProcessPoolExecutor(max_workers=4) as pool, tarfile.open(args.archive, "r|gz") as tar:
        read = []
        for member in tar:
            s = wanted.pop(member.name.removeprefix("./"), None)
            if s is None or not member.isfile():
                continue
            if in_corpus(s["title"]) or in_corpus(s["full_title"]):
                why["already in the corpus"] += 1
                continue
            data = tar.extractfile(member).read()
            read.append((s, data, pool.submit(look, data)))
        for s, data, looked in read:
            content = looked.result()
            if content is None:
                why["unreadable"] += 1
            elif not usable(content):
                why["too little in it, or too large"] += 1
            else:
                kept.append(s | {"content": content, "data": data})
    why["not in the archive"] = len(wanted)
    print(f"{len(kept)} usable; left out: {dict(why)}")

    kept.sort(key=lambda s: (-worth(s), s["path"]))
    chosen, tunes, total = [], [], 0.0
    for s in kept:
        n = norm(s["title"])
        if any(n == t or (min(len(n), len(t)) >= 6 and (n in t or t in n)) for t in tunes):
            continue
        p = pages(s["content"])
        if len(chosen) >= args.count or total + p > args.pages:
            break
        chosen.append(s)
        tunes.append(n)
        total += p

    args.out.mkdir(parents=True, exist_ok=True)
    columns = ["parts", "staves", "bars", "notes", "tuplets", "chords"]
    with open(args.out / "index.tsv", "w", encoding="utf-8") as f:
        print("title", "full title", "pdmx path", "license", "jazz", *columns, sep="\t", file=f)
        for s in chosen:
            (args.out / f"{s['title']}.mxl").write_bytes(s["data"])
            full = re.sub(r"\s+", " ", s["full_title"])
            counts = [s["content"][c] for c in columns]
            print(s["title"], full, s["path"], s["license"], int(s["jazz"]), *counts, sep="\t", file=f)
    sums = {c: sum(s["content"][c] for s in chosen) for c in columns}
    print(f"wrote {len(chosen)} scores, about {total:.0f} pages: {sums}")


if __name__ == "__main__":
    main()

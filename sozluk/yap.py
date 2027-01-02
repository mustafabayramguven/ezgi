#!/usr/bin/env python3
"""Packs the readings of IPADIC into ja.bin, which src/romaji.rs opens when a song is Japanese.

    curl -LO https://lindera.dev/mecab-ipadic-2.7.0-20250920.tar.gz && tar xf mecab-ipadic-*.tar.gz
    python3 yap.py mecab-ipadic-2.7.0-20250920 ja.bin      # needs numpy
"""
import csv, fnmatch, glob, os, struct, sys, zlib
import numpy as np

UNIT = 32  # costs are kept this coarse; it changes next to nothing and halves the table
# Names of people, firms and places are a third of the dictionary and hardly ever sung.
LEFT_OUT = {"Noun.name.csv", "Noun.org.csv", "Noun.place.csv", "Symbol.csv"}
APART, GLUED, FIRST, PARTICLE, HELPER, COPULA = range(6)
# What singers say where the dictionary has another reading or nothing: (written, read, like this
# word and that much cheaper). Without a model all readings of the word are replaced.
SUNG = [
    ("二人", "フタリ", "私", 9000), ("一人", "ヒトリ", "私", 9000), ("独り", "ヒトリ", "私", 0), ("側", "ソバ", "隣", 0), ("貴女", "アナタ", "貴方", 0),
    ("一番星", "イチバンボシ", "流れ星", 0), ("女子力", "ジョシリョク", "魅力", 0), ("愛し方", "アイシカタ", "仕方", 0), ("相も変わらず", "アイモカワラズ", "相変わらず", 0),
    ("何の", "ナンノ", "その", 0), ("鳴呼", "アア", "嗚呼", 0), ("一回", "イッカイ", "今日", 4000), ("一個", "イッコ", "今日", 4000), ("何回", "ナンカイ", "今日", 4000),
    ("何百", "ナンビャク", "今日", 9000), ("何千", "ナンゼン", "今日", 9000), ("一丁前", "イッチョウマエ", "一人前", 0),
    ("罰", "バツ", None, 0), ("屍", "シカバネ", None, 0), ("水面", "ミナモ", None, 0), ("水面下", "スイメンカ", "地下", 0), ("宝物", "タカラモノ", None, 0), ("良い", "イイ", None, 0),
]
# A little cheaper than the other reading: what comes next decides.
EVEN = [("降り", "フリ")]
# Readings and words that only get in the way; "*" stands for any ending.
GONE = [("日", "ビ"), ("君", "クン"), ("間", "マ"), ("尊*", "タット"), ("被*", "コウム"), ("本当に", ""), ("本当は", ""), ("はもう", ""), ("の無*", ""), ("のない", "")]
# Signs that poets like, and plain ones whose endings they take; with other sounds, both are given.
POETS = {"昏": "暗", "嗤": "笑", "碧": "青", "翔け": "駆け", "翔": "飛", "彷徨": "さまよ", "啼": "鳴", "哭": "泣", "赦": "許", "見惚れ": "見とれ", "失く": "無く", "揺蕩": ("漂", "タダヨ", "タユタ")}


def kind(pos):
    """How a word of this class is joined to the one before it."""
    a, b, _, _, form, *_ = pos + ["*"] * 6
    word = pos[6] if len(pos) > 6 else "*"
    if a == "助動詞":
        return COPULA if form in ("特殊・ダ", "特殊・デス", "特殊・ジャ") or word == "らしい" else GLUED
    if a == "助詞":
        joined = b == "接続助詞" and word in ("て", "で", "ば", "ちゃ", "じゃ", "つつ", "ながら", "ても", "でも") or b == "並立助詞" and word in ("たり", "だり")
        return GLUED if joined else PARTICLE
    if a == "接頭詞":
        return FIRST
    if b == "接尾":
        return GLUED
    return HELPER if b == "非自立" and a in ("動詞", "形容詞") else APART


def planes(v):
    """The low bytes and then the high ones: they pack far better apart."""
    v = np.asarray(v).astype("<i2").view("<u2")
    return (v & 255).astype(np.uint8).tobytes() + (v >> 8).astype(np.uint8).tobytes()


def main(src, out):
    words = {}
    for name in sorted(glob.glob(os.path.join(src, "*.csv"))):
        if os.path.basename(name) in LEFT_OUT:
            continue
        for r in csv.reader(open(name, encoding="utf-8-sig")):
            text, ident, cost, read = r[0], int(r[1]), int(r[3]), list(r[11])
            if not all("\u3041" <= c <= "\u30fc" or "\u3400" <= c <= "\u9fff" or c in "々〆" for c in text) or not all("\u30a1" <= c <= "\u30fc" for c in read):
                continue
            # は and へ as they are spoken.
            if len(r[12]) == len(read):
                read = [{"ハワ": "ワ", "ヘエ": "エ"}.get(c + s, c) for c, s in zip(read, r[12])]
            words[text, ident] = min(words.get((text, ident), (9**9, "")), (cost, "".join(read)))
    for poet, usual in POETS.items():
        usual, sound, own = usual if isinstance(usual, tuple) else (usual, "", "")
        for (text, ident), v in list(words.items()):
            rest = text[len(usual):]
            if text.startswith(usual) and rest and all("\u3041" <= c <= "\u3096" for c in rest):
                words.setdefault((poet + rest, ident), (v[0], v[1].replace(sound, own, 1) if sound else v[1]))
    for text, read in EVEN:
        cost = min(c for (t, _), (c, _) in words.items() if t == text) - 1500
        words.update({k: (cost, r) for k, (_, r) in words.items() if k[0] == text and r == read})
    for text, read in GONE:
        for key in [k for k, v in words.items() if fnmatch.fnmatchcase(k[0], text) and v[1].startswith(read)]:
            del words[key]
    for text, read, like, less in SUNG:
        if like:
            cost, ident = min((c, i) for (t, i), (c, _) in words.items() if t == like)
            words[text, ident] = (cost - less, read)
        words.update({k: (c, read) for k, (c, _) in words.items() if k[0] == text})

    texts = {}
    for (text, ident), (cost, read) in sorted(words.items()):
        texts.setdefault(text, []).append((round(cost / UNIT), ident, read))
    order = sorted(texts, key=lambda t: t.encode())
    shared, added, tails, many, reads, costs, idents = bytearray(), bytearray(), bytearray(), bytearray(), bytearray(), [], []
    last = b""
    for text in order:
        b = text.encode()
        n = len(os.path.commonprefix([b, last]))
        shared.append(n), added.append(len(b) - n), many.append(len(texts[text]))
        tails += b[n:]
        last = b
        plain = "".join(chr(ord(c) + 96) if "\u3041" <= c <= "\u3096" else c for c in text)
        for cost, ident, read in texts[text]:
            costs.append(cost), idents.append(ident)
            # Nothing where it is read as it is written.
            reads += (b"" if read == plain else bytes(ord(c) - 0x30A0 for c in read)) + b"\0"

    rows = open(os.path.join(src, "matrix.def")).read().split("\n", 1)
    n = int(rows[0].split()[0])
    m = np.fromstring(rows[1], dtype=np.int32, sep=" ").reshape(-1, 3)
    table = np.zeros((n, n), np.int32)
    table[m[:, 0], m[:, 1]] = np.round(m[:, 2] / UNIT)
    kinds = bytearray(n)
    for row in open(os.path.join(src, "left-id.def"), encoding="utf-8-sig"):
        i, pos = row.strip().split(" ", 1)
        kinds[int(i)] = kind(pos.split(","))

    head = struct.pack("<5I", len(order), len(costs), len(tails), len(reads), n)
    raw = head + shared + added + many + tails + planes(costs) + planes(idents) + reads + kinds + planes(np.diff(table, axis=0, prepend=0))
    z = zlib.compressobj(9, zlib.DEFLATED, -15)
    packed = struct.pack("<I", len(raw)) + z.compress(raw) + z.flush()
    open(out, "wb").write(packed)
    print(f"{len(order)} words, {len(costs)} readings, {len(raw)} bytes packed into {len(packed)}")


main(*sys.argv[1:])

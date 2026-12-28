#!/usr/bin/env python3
"""把 ocr_bench 的逐条原始读数汇总成表。用法：analyze.py <BENCH_OUT> <结果目录>（只用标准库）。"""
import collections, glob, pathlib, re, sys

root = pathlib.Path(__file__).resolve().parents[2]
NATURES = "Hardy Lonely Brave Adamant Naughty Bold Docile Relaxed Impish Lax Timid Hasty Serious Jolly Naive Modest Mild Quiet Bashful Rash Calm Gentle Sassy Careful Quirky".upper().split()
SPECIES = [s.strip().upper() for s in open(root / "crates/frlg_rng/resources/data/species_en.txt", encoding="utf-8") if s.strip()][:386]
SPECIES = [s for s in SPECIES if re.fullmatch(r"[A-Z]+[♀♂]?", s)]
THRESHOLDS = [0, .5, .6, .7, .8, .85, .9, .95, .98, .99, .995, .999]
STATS = ["HP", "ATK", "DEF", "SPA", "SPD", "SPE"]


def similarity(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        last, row[0] = row[0], i
        for j, y in enumerate(b, 1):
            last, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, last + (x != y))
    return 1 - row[-1] / max(len(a), len(b), 1)


cache = {}
def fuzzy(text, words):
    """同 `DictionaryFuzzy`：相似度不低于 0.6 且唯一最高。"""
    key = (text, words is NATURES)
    if key not in cache:
        got = sorted(((similarity(text, w), w) for w in words), reverse=True)
        cache[key] = got[0][1] if got[0][0] >= .6 and got[0][0] > got[1][0] else ""
    return cache[key]


def parse(field, text, rule):
    """rule：产品＝现有约束原样套用；去空格＝先删掉字间空白；精确＝词表只认完全相同。"""
    text = text.strip()
    if field in STATS or field == "LV":
        if rule != "产品":
            text = re.sub(r"\s", "", text)
        good = re.fullmatch(r"[0-9]{1,3}", text) and text[0] != "0" and (field != "LV" or int(text) <= 100)
        return text if good else ""
    text = re.sub(r"\s", "", text).upper()
    words = NATURES if field == "性格" else SPECIES
    return (text if text in words else "") if rule == "精确" else fuzzy(text, words)


def rows(name):
    return [l.rstrip("\n").split("\t") for f in sorted(glob.glob(str(out / f"{name}-*.tsv"))) for l in open(f, encoding="utf-8")]


def tally(pairs):
    c = collections.Counter("对" if r == t else "空" if not r else "错" for t, r in pairs)
    return c["对"], c["空"], c["错"]


def kind(f):
    return "能力值" if f in STATS else {"LV": "等级"}.get(f, f)


def table(name, head, body):
    with open(dest / f"{name}.tsv", "w", encoding="utf-8") as f:
        for r in [head] + body:
            f.write("\t".join(map(str, r)) + "\n")
    print(f"\n## {name}\n|" + "|".join(head) + "|\n|" + "---|" * len(head))
    for r in body:
        print("|" + "|".join(map(str, r)) + "|")


def rules(k):
    return ["产品", "去空格"] if k in ("能力值", "等级") else ["产品", "精确"]


def same(t):
    return t if t.isdigit() else t.upper()


def main():
    ex = rows("exhaustive")
    body, sweep = [], []
    for s in ["拼图", "重绘"]:
        for k in ["能力值", "等级", "性格", "名称"]:
            g = [r for r in ex if r[0] == s and kind(r[2]) == k and not r[3]]
            if not g: continue
            body.append([s, k, len(g), "模板", "-"] + list(tally((same(r[4]), same(r[5])) for r in g)))
            for m in range(3):
                for rule in rules(k):
                    body.append([s, k, len(g), f"OCR {rule}", [0, 8, 16][m]] + list(tally((same(r[4]), parse(r[2], r[6 + 2 * m], rule)) for r in g)))
    table("无噪声穷举_门槛0", ["画面", "项目", "条数", "读法", "外扩像素", "读对", "读不出", "读错"], body)

    body = []
    for e, name in [("slash", "HP 前有斜杠"), ("nature", "性格后有 nature,")]:
        g = [r for r in ex if r[3] == e]
        if not g: continue
        body.append([name, len(g), "模板", "-"] + list(tally((same(r[4]), same(r[5])) for r in g)) + [""])
        for m in range(3):
            read = [(same(r[4]), parse(r[2], re.split(r"[Nn]ature|NATURE|nature", r[6 + 2 * m])[0] if e == "nature" else r[6 + 2 * m], "去空格")) for r in g]
            bad = [f"{r[4]}→{r[6 + 2 * m]}({r[7 + 2 * m]})" for r, (t, v) in zip(g, read) if v and v != t]
            body.append([name, len(g), "OCR", [0, 8, 16][m]] + list(tally(read)) + ["；".join(bad[:6])])
            if e == "slash":
                read = [(r[4], parse("HP", r[6 + 2 * m].rsplit("/", 1)[-1], "去空格") if "/" in r[6 + 2 * m] else "") for r in g]
                body.append([name, len(g), "OCR 必须读到斜杠，只取其后", [0, 8, 16][m]] + list(tally(read)) + [""])
    table("同框的其他文字", ["情形", "条数", "读法", "外扩像素", "读对", "读不出", "读错", "读错样例"], body)

    de = rows("degraded")
    for s in ["拼图", "重绘"]:
        body = []
        levels = list(dict.fromkeys(r[1] for r in de))
        for l in levels:
            line = [l]
            for k in ["能力值", "等级", "性格", "名称"]:
                g = [r for r in de if r[0] == s and r[1] == l and kind(r[2]) == k]
                line.append(len(g))
                line.append("/".join(map(str, tally((same(r[4]), same(r[5])) for r in g))))
                for t in ([0, .9] if k in ("能力值", "等级") else [0, .9]):
                    rule = "去空格" if k in ("能力值", "等级") else "精确"
                    line.append("/".join(map(str, tally((same(r[4]), parse(r[2], r[6], rule) if float(r[7]) >= t else "") for r in g))))
            body.append(line)
        table(f"抗干扰_{s}", ["档位"] + [f"{k}{x}" for k in ["能力值", "等级", "性格", "名称"] for x in ["条数", " 模板", " OCR≥0", " OCR≥0.9"]], body)

    for s in ["拼图", "重绘"]:
        for scope, keep in [("基线", lambda l: l == "基线:0"), ("全部档位", lambda l: True)]:
            body = []
            for k in ["能力值", "等级", "性格", "名称"]:
                g = [r for r in de if r[0] == s and keep(r[1]) and kind(r[2]) == k]
                if not g: continue
                ok, none, bad = tally((same(r[4]), same(r[5])) for r in g)
                body.append([k, "模板", len(g), 85, ok, none, bad, f"{100 * none / len(g):.1f}%"])
                for rule in rules(k):
                    for t in THRESHOLDS:
                        ok, none, bad = tally((same(r[4]), parse(r[2], r[6], rule) if float(r[7]) >= t else "") for r in g)
                        body.append([k, f"OCR {rule}", len(g), t, ok, none, bad, f"{100 * none / len(g):.1f}%"])
            table(f"门槛扫描_{s}_{scope}", ["项目", "读法", "条数", "门槛", "读对", "读不出", "读错", "读不出比例"], body)

    body = []
    for s in ["拼图", "重绘"]:
        for scope, keep in [("基线", lambda l: l == "基线:0"), ("全部档位", lambda l: True)]:
            for name, pick in [(f"能力值 {n} 位", lambda r, n=n: r[2] in STATS and len(r[4]) == n) for n in (1, 2, 3)] + [(f"等级 {n} 位", lambda r, n=n: r[2] == "LV" and len(r[4]) == n) for n in (1, 2)] + [("名称 尼多兰♀♂", lambda r: r[4][-1] in "♀♂"), ("名称 其余", lambda r: r[2] == "名称" and r[4][-1] not in "♀♂")]:
                g = [r for r in de if r[0] == s and keep(r[1]) and pick(r)]
                if not g: continue
                line = [s, scope, name, len(g), "/".join(map(str, tally((same(r[4]), same(r[5])) for r in g)))]
                for t in (0, .9):
                    line.append("/".join(map(str, tally((same(r[4]), parse(r[2], r[6], "去空格" if len(r[2]) < 4 and r[2] not in ("性格", "名称") else "精确") if float(r[7]) >= t else "") for r in g))))
                body.append(line)
    table("按位数和名称细分", ["画面", "范围", "项目", "条数", "模板 对/空/错", "OCR≥0", "OCR≥0.9"], body)

    body = []
    pg = rows("pages")
    for s in ["拼图", "重绘"]:
        for l in dict.fromkeys(r[1] for r in pg):
            g = [r for r in pg if r[0] == s and r[1] == l]
            ok = sum(r[4] == r[5] for r in g); none = sum(not r[5] for r in g)
            body.append([s, l, len(g), "模板 Reader::stats", 85, ok, none, len(g) - ok - none])
            for t in [0, .8, .9, .95, .99]:
                c = collections.Counter()
                for r in g:
                    truth = re.findall(r"\d+", r[4])
                    cells = [x.rsplit("|", 2) for x in r[6:12]]
                    vals = [parse("HP", x[0], "去空格") for x in cells]
                    if not all(vals) or min(float(x[1]) for x in cells) < t or any(x[2] == "0" and v == x[0] for x, v in zip(cells, vals)):
                        c["空"] += 1
                    else:
                        c["对" if vals == truth else "错"] += 1
                body.append([s, l, len(g), "OCR＋取值范围校验", t, c["对"], c["空"], c["错"]])
    table("整页六项", ["画面", "档位", "页数", "读法", "门槛", "六项全对", "作废", "给出错误的一组"], body)

    nm = rows("names")
    table("名称核对", ["画面", "名称数", "认可本名", "同时认可其他名称的画面数", "例"], [[s, len(g), sum(r[2] == "1" for r in g), sum(bool(r[3:] and r[3]) for r in g), "；".join(f"{r[1]}→{r[3]}" for r in g if r[3:] and r[3])[:300]] for s in ["拼图", "重绘"] for g in [[r for r in nm if r[0] == s]]])

    conf = collections.Counter()
    top = collections.defaultdict(float)
    for r in de:
        if r[0] == "重绘":
            v = parse(r[2], r[6], "去空格" if kind(r[2]) in ("能力值", "等级") else "精确")
            if v and v != same(r[4]):
                key = (kind(r[2]), same(r[4]) + "→" + v)
                conf[key] += 1; top[key] = max(top[key], float(r[7]))
    table("OCR读错样例_重绘", ["项目", "正确→读数", "次数", "最高置信度"], [[k[0], k[1], n, f"{top[k]:.3f}"] for k, n in sorted(conf.items(), key=lambda x: (-top[x[0]]))[:40]])


if __name__ == "__main__":
    out, dest = map(pathlib.Path, sys.argv[1:3])
    dest.mkdir(parents=True, exist_ok=True)
    main()

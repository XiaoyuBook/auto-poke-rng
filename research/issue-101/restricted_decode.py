#!/usr/bin/env python3
"""限定字符集的解码：同一份 rec.onnx，在解码前把无关字符屏蔽，或对 25 个性格词逐个算 CTC 概率。
产品引擎只能在识别之后过滤文字，做不到这一步，这里用官方 onnxruntime 的 Python 包估计它的价值。
用法：restricted_decode.py <crops 目录> <模型目录> <结果目录>。依赖 numpy、pillow、onnxruntime。"""
import collections, pathlib, sys
import numpy as np, onnxruntime as ort
from PIL import Image
from analyze import NATURES, SPECIES, STATS, kind, parse, same, similarity, tally

crops, models, dest = map(pathlib.Path, sys.argv[1:4])
opt = ort.SessionOptions(); opt.intra_op_num_threads = 2
net = ort.InferenceSession(str(models / "rec.onnx"), opt, providers=["CPUExecutionProvider"])
chars = [""] + open(models / "dict.txt", encoding="utf-8").read().split("\n") + [" "]
assert len(chars) == 18710
digits = [0] + [chars.index(c) for c in "0123456789"]
upper = [0] + [chars.index(c) for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ♀♂"]


def white_text(im):
    """等级是浅紫底、白字、深灰阴影。取三通道最小值，以中位数为底色、最亮处为字，转成白底黑字并抹掉阴影。"""
    v = np.asarray(im, np.float32).min(2)
    back, ink = np.median(v), np.percentile(v, 99)
    t = np.clip((v - back) / max(ink - back, 1), 0, 1)
    return Image.fromarray((255 * (1 - t)).astype(np.uint8)).convert("RGB")


def infer(path, change=None):
    # 与 oar-ocr 一致：高 48，等比缩放，右侧补黑到 320，BGR，(v/255-0.5)/0.5。
    im = Image.open(path).convert("RGB")
    im = change(im) if change else im
    w = min(320, int(np.ceil(48 * im.width / im.height)))
    a = np.zeros((48, max(320, w), 3), np.float32)
    a[:, :w] = np.asarray(im.resize((w, 48), Image.BILINEAR))
    x = ((a[:, :, ::-1] / 255 - .5) / .5).transpose(2, 0, 1)[None]
    return net.run(None, {"x": x.copy()})[0][0]


def greedy(p, allowed=None):
    if allowed is not None:
        q = p[:, allowed]; q = q / np.maximum(q.sum(1, keepdims=True), 1e-9)
        best, score = [allowed[i] for i in q.argmax(1)], q.max(1)
    else:
        best, score = p.argmax(1), p.max(1)
    keep = [i for i, c in enumerate(best) if c and (i == 0 or best[i - 1] != c)]
    return "".join(chars[best[i]] for i in keep), float(np.mean([score[i] for i in keep])) if keep else 0.


def ctc(logp, word):
    s = [0]
    for c in word: s += [chars.index(c), 0]
    a = np.full(len(s), -np.inf); a[0], a[1] = logp[0, 0], logp[0, s[1]]
    for t in range(1, len(logp)):
        b = np.logaddexp(a, np.r_[-np.inf, a[:-1]])
        skip = np.r_[-np.inf, -np.inf, a[:-2]]
        ok = np.array([i >= 2 and s[i] != 0 and s[i] != s[i - 2] for i in range(len(s))])
        a = np.where(ok, np.logaddexp(b, skip), b) + logp[t, s]
    return np.logaddexp(a[-1], a[-2])


def closed(p, words):
    logp = np.log(np.maximum(p, 1e-12))
    v = np.array([ctc(logp, w) for w in words]); q = np.exp(v - np.logaddexp.reduce(v))
    return words[int(q.argmax())], float(q.max())


got, agree, total = collections.defaultdict(list), 0, 0
for line in open(crops / "index.tsv", encoding="utf-8"):
    n, level, field, truth, text, conf, tmpl = line.rstrip("\n").split("\t")
    p, k, t = infer(crops / f"{n}.png"), kind(field), same(truth)
    plain, c = greedy(p); total += 1; agree += plain == text
    rule = "去空格" if k in ("能力值", "等级") else "精确"
    got[level, k, "模板（85 分）"].append((t, same(tmpl), 1.))
    got[level, k, "产品引擎"].append((t, parse(field, text, rule), float(conf)))
    if k in ("能力值", "等级"):
        r, c = greedy(p, digits); got[level, k, "解码只认数字"].append((t, parse(field, r, rule), c))
        if k == "等级":
            q = infer(crops / f"{n}.png", white_text)
            r, c = greedy(q); got[level, k, "转白底黑字"].append((t, parse(field, r, rule), c))
            r, c = greedy(q, digits); got[level, k, "转白底黑字＋只认数字"].append((t, parse(field, r, rule), c))
    else:
        r, c = greedy(p, upper); got[level, k, "解码只认大写字母"].append((t, parse(field, r, rule), c))
        words = NATURES if k == "性格" else SPECIES
        if k == "性格":
            r, c = closed(p, words); got[level, k, "25 词逐个算概率"].append((t, r, c))
note = f"Python 复现与产品引擎原文一致 {agree}/{total}"
print(note)
rows = [["档位", "项目", "读法", "条数"] + [f"门槛 {t}" for t in (0, .9, .99)]]
for (level, k, how), v in got.items():
    rows.append([level, k, how, len(v)] + ["/".join(map(str, tally((t, r if c >= g else "") for t, r, c in v))) for g in (0, .9, .99)])
with open(dest / "限定字符集.tsv", "w", encoding="utf-8") as f:
    f.write(f"# {note}\n" + "".join("\t".join(map(str, r)) + "\n" for r in rows))
for r in rows: print("|" + "|".join(map(str, r)) + "|")

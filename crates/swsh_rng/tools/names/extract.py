"""从 owoow（固定提交）与 PKHeX 26.05.05 源文件提取全部英文键。

用法: python -I -X utf8 extract.py <owoow目录> <PKHeX文件目录> <输出keys.json>
"""
import collections, glob, json, os, re, sys


def read(path):
    with open(path, encoding='utf-8-sig') as f:
        return f.read()


def load_json(path):
    def hook(pairs):
        dup = [k for k, n in collections.Counter(k for k, _ in pairs).items() if n > 1]
        if dup:
            raise ValueError(f'duplicate JSON key in {path}: {dup}')
        return dict(pairs)
    return json.loads(read(path), object_pairs_hook=hook)


def block(text, start, end):
    i = text.index(start)
    return text[i:text.index(end, i)]


def extract(owoow, pkhex):
    res = os.path.join(owoow, 'owoow.Core', 'Resources')
    areas, weather, species = set(), set(), set()
    files = sorted(glob.glob(os.path.join(res, 'S*', '*.json')))
    assert len(files) == 8, files
    for f in files:
        for area, by_weather in load_json(f).items():
            areas.add(area)
            for name, table in by_weather.items():
                weather.add(name)
                species.update(e['Species'] for e in table['Encounters'].values())

    abilities, held, moves = set(), set(), set()
    personal = load_json(os.path.join(res, 'Personal', 'personal.json'))
    species.update(personal)  # 图鉴推荐可填当前遭遇表以外的宝可梦
    for data in personal.values():
        abilities.update(re.sub(r' \((1|2|H)\)$', '', a) for a in data['Abilities'])
        held.update(data['Items'])
        moves.update(data['EggMoves'])
    held.discard('None')  # 持有物占位值

    util = read(os.path.join(owoow, 'owoow.Core', 'RNG', 'Util', 'Util.cs'))
    loto = set(re.findall(r'=> "([^"]+)"', block(util, 'GetLotoIDPrizeName', '};'))) - {'None'}
    cram_src = read(os.path.join(owoow, 'owoow.Core', 'RNG', 'Generators', 'Item', 'Cramomatic.cs'))
    cram = set(re.findall(r'"([^"]+)"', cram_src[cram_src.index('string GetItemName'):]))
    assert len(loto) == 5 and len(cram) == 25, (loto, cram)

    enum = re.findall(r'^\s*(\w+),', read(os.path.join(pkhex, 'RibbonIndex.cs')), re.M)
    gen8 = enum[enum.index('MarkLunchtime'):enum.index('MarkSlump') + 1]
    enum_marks = [m[len('Mark'):] for m in gen8]
    merged = re.findall(r'=> "([^"]+)"', block(util, 'GetRibbonName', '};'))
    merged = [m for m in merged if m != 'None']
    designer = read(os.path.join(owoow, 'owoow.WinForms', 'MainWindow.Designer.cs'))
    ui = re.findall(r'"([^"]+)"', block(designer, 'CBCB_Filter_Mark.CheckItems', '};'))
    ui = [m for m in ui if m != 'No Mark']
    marks = set(enum_marks) | set(merged) | set(ui)

    natures = [n for n in read(os.path.join(pkhex, 'text_Natures_en.txt')).splitlines() if n]
    assert len(natures) == 25 and len(enum_marks) == 45, (len(natures), len(enum_marks))

    return {
        'species': sorted(species), 'areas': sorted(areas), 'weather': sorted(weather),
        'abilities': sorted(abilities), 'items': sorted(held | loto | cram), 'moves': sorted(moves),
        'natures': sorted(natures), 'marks': sorted(marks),
    }


if __name__ == '__main__':
    data = extract(sys.argv[1], sys.argv[2])
    with open(sys.argv[3], 'w', encoding='utf-8') as f:
        json.dump(data, f, ensure_ascii=False, indent=1)
    print({k: len(v) for k, v in data.items()})

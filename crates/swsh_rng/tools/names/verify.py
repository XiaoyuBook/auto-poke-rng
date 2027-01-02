"""核对 names_zh.json。失败时退出码 1。

用法: python -I -X utf8 verify.py <owoow目录> <PKHeX文件目录> <names_zh.json所在目录>
键从源文件重新提取；来源行回到 PKHeX 原文件比对。
"""
import collections, json, os, re, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # -I 下需显式加入自己的脚本目录
from extract import extract  # noqa: E402

owoow, pkhex, out = sys.argv[1:4]
failures = []


def check(ok, msg):
    if not ok:
        failures.append(msg)


def no_dup(pairs):
    dup = [k for k, n in collections.Counter(k for k, _ in pairs).items() if n > 1]
    check(not dup, f'JSON 重复键: {dup}')
    return dict(pairs)


names = json.load(open(os.path.join(out, 'names_zh.json'), encoding='utf-8'), object_pairs_hook=no_dup)
expected = extract(owoow, pkhex)

# 1. 键不缺不多
check(set(names) == set(expected), f'类别不一致: {set(names) ^ set(expected)}')
for cat, keys in expected.items():
    got = set(names.get(cat, {}))
    check(not (set(keys) - got), f'{cat} 缺: {sorted(set(keys) - got)}')
    check(not (got - set(keys)), f'{cat} 多: {sorted(got - set(keys))}')

# 2. 空名、首尾空白、状态值、繁体字
# GB2312 只收简体字形；超出它的汉字视为可疑，经人工确认是简体的才加入 ALLOWED。
ALLOWED = {'瞭', '·'}  # “瞭望”的“瞭”(liào)是规范简体字；“·”是间隔号
outside = collections.defaultdict(list)
for cat, table in names.items():
    for key, e in table.items():
        n = e.get('name', '')
        check(n and n == n.strip(), f'{cat}/{key} 空名或首尾空白: {n!r}')
        check(e.get('status') in ('pkhex', 'composed', 'uncertain'), f'{cat}/{key} 状态非法')
        check(e.get('source'), f'{cat}/{key} 缺 source')
        check(not re.search(r'[A-Za-z]', n), f'{cat}/{key} 中文名含半角拉丁字母: {n}')
        for ch in n:
            try:
                ch.encode('gb2312')
            except UnicodeEncodeError:
                if ch not in ALLOWED:
                    outside[ch].append(f'{cat}/{key}={n}')
for ch, where in outside.items():
    failures.append(f'GB2312 之外的字 {ch!r} U+{ord(ch):04X}: {where[:5]}')

# 3. 来源行回查
cache = {}


def lines(f):
    if f not in cache:
        cache[f] = open(os.path.join(pkhex, f), encoding='utf-8-sig').read().splitlines()
    return cache[f]


def refs(source):
    if source == 'none':
        return []
    result = []
    for part in source.split('; '):
        f, n = part.rsplit(':', 1)
        result.append((f, int(n)))
    return result


def norm(s):
    return s.replace('’', "'").casefold()


for cat, table in names.items():
    for key, e in table.items():
        rs = refs(e['source'])
        for f, n in rs:
            check(1 <= n <= len(lines(f)), f'{cat}/{key} 行号越界 {f}:{n}')
        if e['status'] != 'pkhex':
            continue
        if cat == 'marks':
            (f, n), = rs
            rid, zh = lines(f)[n - 1].split('\t', 1)
            en_rid, en = lines(f.replace('zh-Hans', 'en'))[n - 1].split('\t', 1)
            check(rid == en_rid and zh == e['name'], f'{cat}/{key} 与 {f}:{n} 不符')
            check(rid == f'RibbonMark{key}' or en == f'{key} Mark', f'{cat}/{key} 英文行是 {en}')
            continue
        # 区域可能同时引用多行（两个地区共表时状态是 composed），pkhex 状态只应引用一行
        check(len(rs) == 1, f'{cat}/{key} pkhex 状态应只有一个来源')
        f, n = rs[0]
        en = lines(f.replace('zh-Hans', 'en'))[n - 1]
        check(norm(en) == norm(key), f'{cat}/{key} 英文行是 {en!r}')
        check(lines(f)[n - 1] == e['name'], f'{cat}/{key} 中文与 {f}:{n} 不符')

# 4. 形态序号：用 personal.json 的属性、特性、性别复核
personal = json.load(open(os.path.join(owoow, 'owoow.Core', 'Resources', 'Personal', 'personal.json'), encoding='utf-8-sig'))


def sig(k):
    d = personal[k]
    return (tuple(d['Types']), tuple(re.sub(r' \(.\)$', '', a) for a in d['Abilities']), d['Gender'])


# 键 -> (应有属性, 应有的某个特性, 应有性别或 None)
EVIDENCE = {
    'Articuno-1': ('Psychic Flying', 'Competitive', None), 'Basculin-1': ('Water', 'Rock Head', None),
    'Corsola-1': ('Ghost', 'Cursed Body', None), 'Darmanitan-2': ('Ice', 'Gorilla Tactics', None),
    'Darumaka-1': ('Ice', 'Inner Focus', None), 'Farfetch’d-1': ('Fighting', 'Scrappy', None),
    'Indeedee-1': ('Psychic Normal', 'Own Tempo', 254), 'Linoone-1': ('Dark Normal', 'Quick Feet', None),
    'Lycanroc-1': ('Rock', 'No Guard', None), 'Meowstic-1': ('Psychic', 'Competitive', 254),
    'Meowth-2': ('Steel', 'Tough Claws', None), 'Moltres-1': ('Dark Flying', 'Berserk', None),
    'Mr. Mime-1': ('Ice Psychic', 'Screen Cleaner', None), 'Ponyta-1': ('Psychic', 'Pastel Veil', None),
    'Rapidash-1': ('Psychic Fairy', 'Pastel Veil', None), 'Rotom-1': ('Electric Fire', 'Levitate', None),
    'Rotom-2': ('Electric Water', 'Levitate', None), 'Rotom-3': ('Electric Ice', 'Levitate', None),
    'Rotom-4': ('Electric Flying', 'Levitate', None), 'Rotom-5': ('Electric Grass', 'Levitate', None),
    'Slowpoke-1': ('Psychic', 'Gluttony', None), 'Stunfisk-1': ('Ground Steel', 'Mimicry', None),
    'Weezing-1': ('Poison Fairy', 'Misty Surge', None), 'Yamask-1': ('Ground Ghost', 'Wandering Spirit', None),
    'Zapdos-1': ('Fighting Flying', 'Defiant', None), 'Zigzagoon-1': ('Dark Normal', 'Quick Feet', None),
    'Raichu-1': ('Electric Psychic', 'Surge Surfer', None), 'Sandshrew-1': ('Ice Steel', 'Slush Rush', None),
    'Sandslash-1': ('Ice Steel', 'Slush Rush', None), 'Vulpix-1': ('Ice', 'Snow Warning', None),
    'Ninetales-1': ('Ice Fairy', 'Snow Warning', None), 'Diglett-1': ('Ground Steel', 'Tangling Hair', None),
    'Dugtrio-1': ('Ground Steel', 'Tangling Hair', None), 'Meowth-1': ('Dark', 'Rattled', None),
    'Persian-1': ('Dark', 'Fur Coat', None), 'Slowbro-2': ('Poison Psychic', 'Quick Draw', None),
    'Slowking-1': ('Poison Psychic', 'Curious Medicine', None), 'Exeggutor-1': ('Grass Dragon', 'Frisk', None),
    'Marowak-1': ('Fire Ghost', 'Cursed Body', None), 'Cherrim-1': ('Grass', 'Flower Gift', None),
    'Giratina-1': ('Ghost Dragon', 'Levitate', None), 'Darmanitan-1': ('Fire Psychic', 'Zen Mode', None),
    'Darmanitan-3': ('Ice Fire', 'Zen Mode', None), 'Tornadus-1': ('Flying', 'Regenerator', None),
    'Thundurus-1': ('Electric Flying', 'Volt Absorb', None), 'Landorus-1': ('Ground Flying', 'Intimidate', None),
    'Kyurem-1': ('Dragon Ice', 'Turboblaze', None), 'Kyurem-2': ('Dragon Ice', 'Teravolt', None),
    'Aegislash-1': ('Steel Ghost', 'Stance Change', None), 'Xerneas-1': ('Fairy', 'Fairy Aura', None),
    'Zygarde-1': ('Dragon Ground', 'Aura Break', None), 'Zygarde-2': ('Dragon Ground', 'Power Construct', None),
    'Zygarde-3': ('Dragon Ground', 'Power Construct', None), 'Zygarde-4': ('Dragon Ground', 'Power Construct', None),
    'Rockruff-1': ('Rock', 'Own Tempo', None), 'Lycanroc-2': ('Rock', 'Tough Claws', None),
    'Wishiwashi-1': ('Water', 'Schooling', None), 'Mimikyu-1': ('Ghost Fairy', 'Disguise', None),
    'Necrozma-1': ('Psychic Steel', 'Prism Armor', None), 'Necrozma-2': ('Psychic Ghost', 'Prism Armor', None),
    'Magearna-1': ('Steel Fairy', 'Soul-Heart', None), 'Toxtricity-1': ('Electric Poison', 'Minus', None),
    'Polteageist-1': ('Ghost', 'Cursed Body', None), 'Eiscue-1': ('Ice', 'Ice Face', None),
    'Morpeko-1': ('Electric Dark', 'Hunger Switch', None), 'Zacian-1': ('Fairy Steel', 'Intrepid Sword', None),
    'Zamazenta-1': ('Fighting Steel', 'Dauntless Shield', None), 'Eternatus-1': ('Poison Dragon', 'Pressure', None),
    'Urshifu-1': ('Fighting Water', 'Unseen Fist', None), 'Zarude-1': ('Dark Grass', 'Leaf Guard', None),
    'Calyrex-1': ('Psychic Ice', 'As One', None),
    'Gastrodon-1': ('Water Ground', 'Storm Drain', None), 'Shellos-1': ('Water', 'Storm Drain', None),
    'Keldeo-1': ('Water Fighting', 'Justified', None), 'Sinistea-1': ('Ghost', 'Cursed Body', None),
}
for n in (1, 2, 3):
    EVIDENCE[f'Pumpkaboo-{n}'] = ('Ghost Grass', 'Frisk', None)
    EVIDENCE[f'Gourgeist-{n}'] = ('Ghost Grass', 'Frisk', None)
for n in (1, 2, 3, 4, 5, 6, 7, 9):  # 帽子皮卡丘只有雄性
    EVIDENCE[f'Pikachu-{n}'] = ('Electric', 'Static', 0)
for n, t in enumerate('Fighting Flying Poison Ground Rock Bug Ghost Steel Fire Water Grass Electric '
                      'Psychic Ice Dragon Dark Fairy'.split(), 1):
    EVIDENCE[f'Silvally-{n}'] = (t, 'RKS System', None)
for n in (1, 2, 3, 4):
    EVIDENCE[f'Genesect-{n}'] = ('Bug Steel', 'Download', None)
for n in range(1, 9):
    EVIDENCE[f'Alcremie-{n}'] = ('Fairy', 'Sweet Veil', None)
for n in (1, 2):
    EVIDENCE[f'Cramorant-{n}'] = ('Flying Water', 'Gulp Missile', None)
form_keys = {k for k in expected['species'] if re.search(r'-\d+$', k)}
check(form_keys == set(EVIDENCE), f'形态键未覆盖: {form_keys ^ set(EVIDENCE)}')
for k, (types, ability, gender) in EVIDENCE.items():
    t, a, g = sig(k)
    check(t == tuple(types.split()) and ability in a and (gender is None or g == gender), f'形态数据不符 {k}: {sig(k)}')
# 与同一物种的其他形态数据相同的键，序号只能依据 PKHeX FormConverter 的形态顺序；这里列出来供人知悉。
same_species = collections.defaultdict(list)
for k in personal:
    same_species[re.sub(r'-\d+$', '', k)].append(k)
order_only = sorted(k for k in form_keys if any(o != k and sig(o) == sig(k) for o in same_species[re.sub(r'-\d+$', '', k)]))
check(personal['Pumpkaboo-3']['Items'].count('Miracle Seed') == 2, 'Pumpkaboo-3 应携带奇迹种子（特大尺寸）')

# 原形态键：personal.json 的 DevId 应等于 PKHeX 物种下标（全国图鉴编号）
species_en = lines('text_Species_en.txt')
for k in expected['species']:
    if k not in form_keys:
        n = personal[k]['DevId']
        check(0 < n < len(species_en) and species_en[n] == k, f'{k} 的 DevId {n} 与 PKHeX 物种下标不符')

# 5. 中文名在类别内不重复（证章的两套拼法除外）
PAIRS = [('Absent-Minded', 'AbsentMinded'), ('Zoned-Out', 'ZonedOut'), ('Pumped-Up', 'PumpedUp'), ('Zero Energy', 'ZeroEnergy')]
for a, b in PAIRS:
    check(names['marks'][a]['name'] == names['marks'][b]['name'], f'证章两套拼法译名不一致 {a}/{b}')
for cat, table in names.items():
    by_name = collections.defaultdict(list)
    for key, e in table.items():
        by_name[e['name']].append(key)
    for n, ks in by_name.items():
        if len(ks) > 1 and not (cat == 'marks' and tuple(sorted(ks)) in {tuple(sorted(p)) for p in PAIRS}):
            failures.append(f'{cat} 重名 {n}: {ks}')

print('键数:', {c: len(v) for c, v in expected.items()}, '合计', sum(map(len, expected.values())))
print(f'形态键 {len(form_keys)} 个，其中仅能按形态顺序判断 {len(order_only)} 个')
for f in failures:
    print('FAIL', f)
print('结果:', '通过' if not failures else f'失败 {len(failures)} 项')
sys.exit(1 if failures else 0)

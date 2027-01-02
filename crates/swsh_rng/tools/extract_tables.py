"""从钉住提交号的 owoow 源码取出两张跳步表和 128 次观测的反解表，写成对照夹具。

用法（在仓库根目录）:
  python -I -X utf8 crates/swsh_rng/tools/extract_tables.py <owoow 检出目录> crates/swsh_rng/tests/fixtures/owoow-tables.json

只离线运行，不进 CI。夹具只供测试对照，生产代码里的矩阵都是现算的。
"""
import json, os, re, sys

COMMIT = 'dad88243af75c28301bea4920e789f399d23f3ce'


def block(text, name):
    start = text.index(f' {name} = ')
    return text[start:text.index(';', start)]


def read(owoow, *parts):
    with open(os.path.join(owoow, 'owoow.Core', 'RNG', *parts), encoding='utf-8-sig') as f:
        return f.read()


def main(owoow, output):
    util = read(owoow, 'Util', 'Util.cs')
    finder = read(owoow, 'Generators', 'Misc', 'SeedFinder.cs')
    # 每项写成 [高 64 位, 低 64 位]，第 i 项是 x^(2^i) 对特征多项式取模。
    tables = {
        name: re.findall(r'new\(0x([0-9a-f]{16}), 0x([0-9a-f]{16})\)', block(util, field))
        for name, field in (('jump', 'XoroshiroJumpTable'), ('jump_back', 'XoroshiroJumpTableBack'))
    }
    # 每项写成 [s0, s1]：只有第 i 次观测为 1 时，第 128 次观测之后的状态。
    tables['observations_to_state'] = [
        [a.lower(), b.lower()]
        for a, b in re.findall(r'\{ 0x([0-9A-F]{16}), 0x([0-9A-F]{16}) \}', block(finder, 'ObservationsToState'))
    ]
    assert all(len(rows) == 128 for rows in tables.values()), {k: len(v) for k, v in tables.items()}
    with open(output, 'w', encoding='utf-8', newline='\n') as f:
        json.dump({'source': f'https://github.com/LegoFigure11/owoow/tree/{COMMIT}', **tables}, f, indent=1)
        f.write('\n')


if __name__ == '__main__':
    main(*sys.argv[1:])

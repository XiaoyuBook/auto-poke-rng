"""Export frozen vocabulary and Python 3.12 Unicode classification as data.

No generic Unicode engine is reimplemented. Windows handles UTF encodings;
these ranges preserve the old regex's exact versioned alphanumeric vocabulary.
"""
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unicodedata
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
assert unicodedata.unidata_version == '15.0.0'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python/auto_bdsp_rng'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='ocr-text-data-') as directory:
    with zipfile.ZipFile(io.BytesIO(archive)) as source:
        source.extractall(directory)
    sys.path.insert(0, str(Path(directory) / 'runtime/python'))
    from auto_bdsp_rng.automation.auto_rng import pokemon_info_ocr as info
    ranges, digits = [], []
    for codepoint in range(0x110000):
        char = chr(codepoint)
        if char.isalnum():
            if ranges and ranges[-1][1] == codepoint - 1:
                ranges[-1][1] = codepoint
            else:
                ranges.append([codepoint, codepoint])
        if char.isdecimal() and int(char) == 0:
            digits.append(codepoint)
    literal = lambda text: 'U' + json.dumps(text, ensure_ascii=False)
    lines = ['// Generated from ' + REVISION + '; Unicode 15.0.0. Do not hand edit.',
             '#pragma once', '#include <array>', '#include <string_view>', '#include <utility>', 'namespace poke::ocr_data {',
             'inline constexpr std::pair<char32_t,char32_t> alphanumeric[] = {',
             *[f'    {{0x{a:X},0x{b:X}}},' for a,b in ranges], '};',
             'inline constexpr char32_t decimal_zero[] = {' + ','.join(hex(n) for n in digits) + '};',
             'inline constexpr std::pair<char32_t,char32_t> simplified[] = {',
             *[f'    {{0x{a:X},0x{ord(b):X}}},' for a,b in info._OCR_TRADITIONAL_TO_SIMPLIFIED.items()], '};',
             'inline constexpr std::u32string_view natures[] = {' + ','.join(literal(n) for n in info._NATURES_ZH) + '};',
             'inline constexpr std::u32string_view characteristics[] = {' + ','.join(literal(n) for n in info._legal_characteristics()) + '};', '}']
    destination = ROOT / 'runtime/generated/ocr_text_data.hpp'
    destination.write_text('\n'.join(lines) + '\n', encoding='utf8')
    print(f'Exported {len(ranges)} Unicode ranges and frozen OCR vocabulary')

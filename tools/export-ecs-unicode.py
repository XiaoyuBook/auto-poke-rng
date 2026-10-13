"""Freeze Unicode 15 data needed for the old ECS regex and case rules (development only)."""
import json
from pathlib import Path
import unicodedata

assert unicodedata.unidata_version == '15.0.0'
ROOT = Path(__file__).resolve().parents[1]
tables = {}
for name, predicate in [('digit', str.isdigit), ('printable', str.isprintable)]:
    ranges = []
    for cp in range(0x110000):
        if predicate(chr(cp)):
            if ranges and ranges[-1][1] == cp - 1:
                ranges[-1][1] = cp
            else:
                ranges.append([cp, cp])
    tables[name] = ranges
lines = ['// Generated from Python 3.12 / Unicode 15.0.0. Development exporter: tools/export-ecs-unicode.py.',
         '#pragma once', '#include <string_view>', '#include <utility>', 'namespace poke::ecs::unicode_data {']
for name, ranges in tables.items():
    lines.extend([f'inline constexpr std::pair<char32_t,char32_t> {name}[] = {{',
                  *[f'    {{0x{a:X},0x{b:X}}},' for a,b in ranges], '};'])
for name, transform in [('upper', str.upper), ('lower', str.lower), ('casefold', str.casefold)]:
    rows = [(cp, transform(chr(cp))) for cp in range(0x110000) if transform(chr(cp)) != chr(cp)]
    def literal(value):
        # ASCII escapes keep control/non-BMP data independent of editor encodings.
        return 'U"' + ''.join(f'\\U{ord(char):08x}' for char in value) + '"'
    lines.extend([f'inline constexpr std::pair<char32_t,std::u32string_view> {name}[] = {{',
                  *[f'    {{0x{cp:X},{literal(value)}}},' for cp,value in rows], '};'])
lines.append('}')
destination = ROOT / 'runtime/generated/ecs_unicode_data.hpp'
text = '\n'.join(lines) + '\n'
if destination.exists():
    assert destination.read_text(encoding='utf8') == text, 'Refusing changed Unicode version'
destination.write_text(text, encoding='utf8', newline='\n')
print('Exported frozen Unicode 15.0.0 ECS classification and case data')

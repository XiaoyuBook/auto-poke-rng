"""Freeze round evidence and GUI log routing before changing the native host."""
import ast
import hashlib
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REVISION = '3f2916c806a031de94b1380cac6dbbd9747fb6c1'
DESTINATION = ROOT / 'tests/fixtures/frlg-script-logs-reference.json'
archive = subprocess.check_output(['git', 'archive', '--format=zip', REVISION, 'runtime/python', 'tests/frlg-log-policy.py'], cwd=ROOT)
with tempfile.TemporaryDirectory(prefix='frlg-logs-oracle-') as temporary:
    directory = Path(temporary)
    with zipfile.ZipFile(io.BytesIO(archive)) as files:
        files.extractall(directory)
    sys.path.insert(0, str(directory / 'runtime/python'))
    import script_host
    messages = ['', ' ', '\n', '普通用户输出\n', '第0轮会按当前流程自动检查并切换快捷登记', '第 1 轮开始',
        '本轮请求: Seed 1200 ms，F1 10，TV 314，F2 20，菜单 0', '下轮请求: Seed -1 ms,F1 -2,TV -3,F2 -4,菜单 -5 后缀',
        '本轮结果: Seed aBCD（偏差 -1），消耗帧 25295（偏差 -1）', '命中Seed: 0000', '与目标Seed差: -2个seed',
        '命中消耗帧: 123', '真实消耗帧误差: -9 帧', '误差: 5 ms', '误差: -3 帧', 'SeedMS误差: 7 ms',
        '候选数: 0', '候选命中数量: 3', '下轮Seed请求: -4', '下轮Seed等待: 5', 'F1等待帧: -1', 'TV等待帧: 2', 'F2等待帧: -3',
        '孵蛋同Seed实战第 3 轮', '本轮请求: Seed 400 ms，Held 100，Pickup 200，生成菜单 0，领取菜单 0',
        '本轮没有找到匹配个体', 'Seed容差内没有找到候选', '本轮停止反查因为超时', '多候选跨组筛选: 本轮候选3',
        '跨组候选尚未由共同区消歧，请等待', '跨组共同候选重新计算未通过识图校验',
        '目标获取未完成', '孵蛋Seed预校准反查失败', '本轮时间轴截止已错过',
        '已命中目标，脚本停止', '孵蛋目标Seed、Held帧和Pickup帧全部命中，流程完成',
        '已识别到闪光个体', '已识别到出闪，脚本停止', '时差检测到出闪', '狩猎区闪光已确认，继续投球；仅在抓获成功后停止',
        '已在孵化蛋能力页识别到闪光，目标命中并结束反查', '本轮离群跳过：不更新',
        'FRLG_STAGE|BEGIN|ocr.name|大量匹配信息', 'FRLG_STAGE|END|ocr.name', 'FRLG_STAGE|FAIL|ocr.name|',
        'FRLG_STAGE|FAIL|ocr.name|模型不可用', 'FRLG_STAGE|PROGRESS|ocr.name', 'FRLG_STAGE|FAIL',
        'SIDREV|META|x', 'SIDREV|ERROR|x', 'SIDREV|DONE|x', 'SIDREV|ATTEMPT_ERROR|x', 'SIDREV|DATA|闪光',
        '【BINGO】开始', 'Seed结果: 完成', '－＠开始', '＋ｏ完成', ' ?①', '匹配度=99，闪光', 'HOME_BUFFER失败', 'HOME_BUFFER准备']
    for prefix in ('原因:', 'Seed结果:', '蛋帧结果:', '无蛋结果:', '下轮帧修正:', '观测差:', '修正模式:',
                   'BINGO稳定校准', '条件:', 'Seed距离:', '消耗帧偏移:', '累计命中:'):
        messages.append(prefix + 'x')
    for values in (script_host._COMPACT_ECS_QUIET_PREFIXES, script_host._COMPACT_ECS_QUIET_CONTAINS,
                   script_host._COMPACT_ECS_ERROR_WORDS, script_host._COMPACT_ECS_KEEP_CONTAINS):
        messages.extend(value + '普通文字开始失败' for value in values)
    for node in ast.walk(ast.parse((directory / 'tests/frlg-log-policy.py').read_text(encoding='utf-8'))):
        if isinstance(node, ast.Constant) and isinstance(node.value, str) and any(ord(c) > 127 for c in node.value):
            messages.append(node.value)
    for dex in ('0', '1', '25', '386', '387', '２５', '٢٥', '-1', '1_0', '９' * 30):
        messages.append(f'FRLG_TARGET_CONFIRMED|V=1|DEX={dex}|KIND=TARGET_SHINY')
        messages.append(f'遇到非目标闪光：图鉴{dex}，目标25；按配置停止脚本')
    for value in ('0', '-1', ' １_２ ', 'bad', '', '5.0', '999999999999999999999999'):
        for status in ('refining', 'resolved', 'unresolved', 'bad'):
            messages.append(f'FRLG_REFINEMENT|V=1|CANDIDATES={value}|POINTS=2|LEVEL=7|CANDIES=2|NEXT_LEVEL=9|STATUS={status}|REASON=升级能力值无法区分剩余落点，等待跨轮证据')
    for fields in ('TARGET_DEX=25|OBSERVED_DEX=25|SEED_INDEX=-2|FRAME_PRE=3',
                   'TARGET_DEX=25|OBSERVED_DEX=19|SEED_INDEX=-2|FRAME_PRE=3',
                   'TARGET_DEX=２５|OBSERVED_DEX=25|SEED_INDEX=１_２|FRAME_PRE=-3',
                   'TARGET_DEX=25|OBSERVED_DEX=25|SEED_INDEX=bad|FRAME_PRE=3',
                   'TARGET_DEX=25|OBSERVED_DEX=25', 'TARGET_DEX=25|TARGET_DEX=0|OBSERVED_DEX=0|SEED_INDEX=0|FRAME_PRE=0'):
        messages.append('PRECALIBRATION_UPDATE|V=1|EVIDENCE=TARGET_SHINY|' + fields)
    for separator in ('\n', '\r', '\r\n', '\v', '\f', '\x1c', '\x1d', '\x1e', '\x85', '\u2028', '\u2029'):
        messages.append(separator.join(('第　１２\u00a0轮开始', '命中Seed: ２a', '已识别到闪光个体', '')))
    randomizer = random.Random(731)
    for _ in range(100):
        number = randomizer.choice((0, 1, 2147483647, 2147483648, 4294967296))
        messages.extend((f'第 {number} 轮', f'候选数: {randomizer.randrange(1000)}', f'与目标Seed差: {randomizer.randrange(-10000, 10001)}'))
    messages = list(dict.fromkeys(messages))
    cases = []
    def normalize(events):
        return [{key: '<UTC_MS>' if key == 'hostTimestamp' else '<MONOTONIC_NS>' if key == 'monotonicNs' else value
                 for key, value in event.items()} for event in events]
    def record(identifier, config, inputs):
        events = []
        script_host.emit = events.append
        logger = script_host.make_script_log_emitter(config)
        for message in inputs:
            logger(message)
        cases.append({'id': identifier, 'config': config, 'messages': inputs, 'events': normalize(events)})
    for mode in ('plain', 'compact', 'full'):
        for diagnostics in (False, True):
            config = {'text': '' if mode == 'plain' else '# GUI_ECS_LOG_POLICY_V1 mode=' + mode, 'diagnostics': diagnostics}
            record(f'{mode}/{diagnostics}', config, messages)
    for index, text in enumerate(('# GUI_ECS_LOG_POLICY_V1 mode=COMPACT', ' # GUI_ECS_LOG_POLICY_V1 mode=compact',
                                 '# GUI_ECS_LOG_POLICY_V1 mode=compact　', '# GUI_ECS_LOG_POLICY_V1 mode=full\n# GUI_ECS_LOG_POLICY_V1 mode=compact',
                                 '# GUI_ECS_LOG_POLICY_V1 mode=compact\r\nPRINT 1', '# GUI_ECS_LOG_POLICY_V1 mode=compact trailing')):
        record(f'marker/{index}', {'text': text, 'diagnostics': 1}, ['第 9 轮\nOCR原文:bad\n已识别到闪光个体\n'])
    scripts = []
    for mode in ('plain', 'compact', 'full'):
        events = []
        script_host.emit = events.append
        text = ('' if mode == 'plain' else '# GUI_ECS_LOG_POLICY_V1 mode=' + mode + '\n') + '\n'.join([
            'PRINT "第 2 轮开始"', 'PRINT "本轮请求: Seed 1200 ms，F1 10，TV 314，F2 20，菜单 0"',
            'PRINT "OCR原文:HAGNEHITE"', 'PRINT "已识别到闪光个体"',
            'PRINT "FRLG_TARGET_CONFIRMED|V=1|DEX=25|KIND=TARGET_SHINY"', 'ALERT "流程完成"'])
        config = {'text': text, 'diagnostics': True}
        program = script_host.EasyConScriptEngine().compile(text, source='日志.ecs')
        program.run(output=script_host.make_script_log_emitter(config))
        scripts.append({'id': mode, 'config': config, 'events': normalize(events)})
    payload = {'reference_revision': REVISION, 'source_sha256': {name: hashlib.sha256((directory / 'runtime/python' / name).read_bytes()).hexdigest()
               for name in ('script_host.py', 'frlg_round_records.py')},
               'comparison': 'Exact ordered events; only hostTimestamp and monotonicNs normalized; no score or observation tolerance',
               'message_count': len(messages), 'cases': cases, 'scripts': scripts}
data = (json.dumps(payload, ensure_ascii=False, indent=2) + '\n').encode()
if DESTINATION.exists():
    assert DESTINATION.read_bytes() == data, 'Refusing changed log expectations'
else:
    DESTINATION.write_bytes(data)
print(f'Frozen {len(cases)} log streams ({len(messages)} distinct inputs), {len(scripts)} actual ECS scripts')

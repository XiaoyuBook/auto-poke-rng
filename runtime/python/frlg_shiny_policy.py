"""Keep generated wild encounter stops consistent with the GUI shiny options."""
import hashlib
import json
import re


POLICY = 'GUI_NON_TARGET_SHINY_POLICY_V2'


def _replace(text, old, new, count, description):
    if text.count(old) != count:
        raise ValueError('火叶闪光策略缺少已审计的' + description)
    return text.replace(old, new)


def configure_shiny_policy(main, plan):
    # Static/egg validation routes retain their own shiny stopping rules.
    if 'wild' not in (plan.request.method or plan.target.method).lower():
        return
    paths = [main, *(main.parent / 'lib' / name for name in (
        '17_获取_野生目标.ecs', '18_获取_抓捕流程.ecs', '20_识图_抓捕对象名称识别.ecs'))]
    summary, wild, capture, detector = (path.read_text(encoding='utf-8-sig') for path in paths)

    # lib20 owns the configured target and stop flag. Main/lib17 globals are
    # separate, and main later replaces its target with the observed species.
    detector += '''

FUNC 普通闪光继续抓捕($dex: INT, $原继续抓捕: INT): INT
    IF $普通闪光目标图鉴编号 > 0 and $dex != $普通闪光目标图鉴编号 and $普通非目标闪光停止 == 0
        RETURN 1
    ENDIF
    RETURN $原继续抓捕
ENDFUNC

FUNC 普通闪光抓捕球种($dex: INT, $时差出闪: INT, $精灵出闪: INT): INT
    IF $普通闪光目标图鉴编号 > 0 and $dex != $普通闪光目标图鉴编号 and $普通非目标闪光停止 == 0
        RETURN 0
    ENDIF
    IF $时差出闪 == 1 or $精灵出闪 == 1
        RETURN 1
    ENDIF
    RETURN 0
ENDFUNC
'''
    encounter = '    $出闪检测结果 = CheckCaptureShiny($当前全国图鉴编号, $识图阈值)\n'
    wild = _replace(wild, encounter, encounter +
        '    $出闪后继续抓捕 = 普通闪光继续抓捕($当前全国图鉴编号, $出闪后继续抓捕)\n',
        4, '野生出闪检测入口')
    wild = _replace(wild,
        '        IF $出闪检测结果 == 1\n            PRINT 狩猎区闪光抓获成功，脚本停止',
        '        IF $出闪检测结果 == 1 and $当前全国图鉴编号 == $目标全国图鉴编号\n'
        '            PRINT 狩猎区闪光抓获成功，脚本停止', 1, '狩猎区抓获后分支')
    wild = _replace(wild,
        '        PRINT 狩猎区闪光已确认，继续投球；仅在抓获成功后停止',
        '        IF $当前全国图鉴编号 == $目标全国图鉴编号\n'
        '            PRINT 狩猎区闪光已确认，继续投球；仅在抓获成功后停止\n'
        '        ELSE\n            PRINT 非目标闪光，按配置继续投球和后续流程\n        ENDIF',
        1, '狩猎区闪光提示')

    # Timing detection can find a shiny missed by the sprite comparison, even
    # during paralysis/False Swipe. Apply both options to the actual caught dex.
    timing = re.compile(r'(?m)^( +)\$记录出闪检测结果 = 记录最近出闪检测\(\$目标全国图鉴编号\)$')
    def timing_policy(match):
        indent = match[1]
        return match[0] + '\n' + '\n'.join(indent + line for line in (
            'IF 应用普通闪光策略($目标全国图鉴编号) == 2',
            '    RETURN -1', 'ENDIF',
            '$出闪后继续抓捕 = 普通闪光继续抓捕($目标全国图鉴编号, $出闪后继续抓捕)'))
    capture, count = timing.subn(timing_policy, capture)
    if count != 3:
        raise ValueError('火叶闪光策略缺少已审计的抓捕时差检测入口')
    # These sibling functions communicate the timing outcome through battle
    # state; the native interpreter needs an explicit shared declaration.
    if not re.search(r'(?m)^\$对面状态\s*=', capture):
        capture = '$对面状态 = 1\n' + capture

    # Ball pocket slot 0 is Master Ball; slot 1 is the configured target-shiny
    # ball. An ignored non-target shiny remains a calibration capture. Compute
    # one desired slot for both sprite and timing evidence: the old two tests
    # moved DOWN and immediately UP when only timing detected the shiny.
    capture = _replace(capture,
        '                IF $移动到抓捕球种 == 0 and ($时差出闪 == 1 or $出闪检测结果 == 1)',
        '                $本次抓捕球种 = 普通闪光抓捕球种($目标全国图鉴编号, $时差出闪, $出闪检测结果)\n'
        '                IF $移动到抓捕球种 == 0 and $本次抓捕球种 == 1', 1, '抓捕选球入口')
    capture = _replace(capture,
        '                IF $移动到抓捕球种 == 1 and $出闪检测结果 == 0',
        '                IF $移动到抓捕球种 == 1 and $本次抓捕球种 == 0', 1, '抓捕选球恢复入口')

    # A non-target shiny captured for calibration must also pass the summary
    # page's generic shiny stop. The original target hit flag survives dex sync.
    summary = _replace(summary,
        '    IF $道具乱数模式 == 0 and @出闪 >= $识图阈值\n'
        '        CALL 处理能力页出闪\n'
        '        PRINT ""\n        PRINT 已识别到出闪，脚本停止\n        RETURN 0\n    ENDIF',
        '    IF $道具乱数模式 == 0 and @出闪 >= $识图阈值\n'
        '        CALL 处理能力页出闪\n'
        '        IF $遭遇类型 == 2 and $本轮物种命中 == 0 and $非目标闪光停止 == 0\n'
        '            PRINT 非目标闪光能力页，按配置继续反查校准\n'
        '        ELSE\n            PRINT ""\n            PRINT 已识别到出闪，脚本停止\n'
        '            RETURN 0\n        ENDIF\n    ENDIF', 1, '能力页出闪分支')

    # Bad observations previously returned -1 and stopped even after correctly
    # bypassing the non-target shiny stop. Re-read the same caught Pokémon at
    # most twice, before intersecting IVs or scanning/calibrating. If still
    # invalid, use a distinct round exit and retain the existing wait values.
    summary = _replace(summary,
        '        $反查准备成功 = 准备反查参数与输出()\n'
        '        IF $反查准备成功 == 0\n            RETURN -1\n        ENDIF',
        '        $反查准备成功 = 准备反查并重读非目标闪光()\n'
        '        IF $反查准备成功 == 4\n            RETURN 4\n        ENDIF\n'
        '        IF $反查准备成功 == 0\n            RETURN -1\n        ENDIF', 1, '非目标闪光反查准备入口')
    summary = _replace(summary, '        IF $反查细分成功 == -1\n',
        '        IF $反查细分成功 == 4\n'
        '            PRINT 非目标闪光能力值仍不合法，本轮不校准，继续下一轮\n'
        '            $循环计数 += 1\n            BREAK\n        ENDIF\n'
        '        IF $反查细分成功 == -1\n', 1, '非目标闪光异常轮次出口')
    summary += '''

FUNC 非目标闪光允许重读(): INT
    IF $遭遇类型 == 2 and $本轮物种命中 == 0 and $非目标闪光停止 == 0 and 读取最近出闪检测结果() == 1 and 读取最近出闪检测图鉴编号() == $目标全国图鉴编号
        RETURN 1
    ENDIF
    RETURN 0
ENDFUNC

FUNC 准备反查并重读非目标闪光(): INT
    $重读准备结果 = 准备反查参数与输出()
    IF $重读准备结果 != 0 or $范围有效 != 0 or 非目标闪光允许重读() == 0
        RETURN $重读准备结果
    ENDIF
    $重读前等级 = $等级
    FOR $能力重读次数 = 1 TO 2
        PRINT 非目标闪光能力值不合法，重新读取第 & $能力重读次数 & " 次"
        LEFT
        1000
        $能力重读结果 = 读取并输出识图结果()
        IF $能力重读结果 == 0 or $等级 != $重读前等级
            RETURN 4
        ENDIF
        $重读准备结果 = 准备反查参数与输出()
        IF $重读准备结果 != 0
            RETURN $重读准备结果
        ENDIF
    NEXT
    RETURN 4
ENDFUNC
'''

    updated = (summary, wild, capture, detector)
    manifest = main.with_name('plan.json')
    data = json.loads(manifest.read_text(encoding='utf-8'))
    data.setdefault('runtime_overrides', {})['non_target_shiny'] = {
        'policy': POLICY, 'origin': 'application_authored',
        'files': {str(path.relative_to(main.parent)).replace('\\', '/'):
                  hashlib.sha256(text.encode('utf-8')).hexdigest()
                  for path, text in zip(paths, updated)},
    }
    for path, text in zip(paths, updated):
        path.write_text(text, encoding='utf-8', newline='\n')
    manifest.write_text(json.dumps(data, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')

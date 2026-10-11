"""Install display-only BINGO observations without changing calibration samples."""

MARKER = "# GUI_BINGO_OBSERVATIONS_V1"


def _replace_once(source, old, new):
    if source.count(old) != 1:
        raise ValueError("BINGO 展示策略缺少唯一接入点: " + old.splitlines()[0].strip())
    return source.replace(old, new, 1)


def install_bingo_policy(source):
    if MARKER in source:
        return source
    start = source.index("FUNC 执行自动校准与等待更新(): INT")
    end = source.index("ENDFUNC", start) + len("ENDFUNC")
    block = source[start:end]
    block = _replace_once(block,
        "IF $进入TV == 1 and $消耗帧本轮可信 == 1\n        CALL 记录BINGOTV帧命中",
        "IF $进入TV == 1 and $TV帧本轮可信 == 1\n        CALL 记录BINGOTV帧命中")
    block = _replace_once(block, "    CALL 输出自动校准结果\n",
        "    CALL 记录BINGO本轮观察(0)\n    CALL 输出自动校准结果\n")
    block = _replace_once(block,
        "            $循环计数 += 1\n            RETURN 1",
        "            CALL 记录BINGO本轮观察(1)\n            $循环计数 += 1\n            RETURN 1")
    source = source[:start] + block + source[end:]
    source = _replace_once(source,
        "            PRINT 自适应细分未消歧：保留最终候选，本轮不校准\n",
        "            PRINT 自适应细分未消歧：保留最终候选，本轮不校准\n"
        "            $BINGO设置结果 = PythonBINGO记录未消歧($循环计数)\n")
    source = _replace_once(source,
        '        PRINT TV帧表计入: & $TV帧本轮可信 & "（TV整圈独立于小幅剩余帧门控）"',
        '        $BINGO设置结果 = PythonBINGOTV观察计入()\n'
        '        PRINT TV帧表计入: & $BINGO设置结果 & "（已确认落点且周期在±4内）"')
    source = _replace_once(source,
        "原因: Seed与消耗帧各轴命中均在可信窗内，BINGO表内命中会计入",
        "原因: Seed与消耗帧各轴可信，允许校准；BINGO分布独立记录已确认落点")
    declarations = f'''{MARKER}
# 观察计数与原校准票表、稳定簇计数分开；原参数修正门控继续生效。
EXTERN FUNC PythonBINGO记录观察($轮次: INT, $Seed差: INT, $帧差: INT, $进入TV: INT, $周期: INT, $已确认: INT, $Seed可信: INT, $帧可信: INT, $TV可信: INT, $帧冻结: INT, $跳过: INT): INT FROM "python:frlg_bingo"
EXTERN FUNC PythonBINGO记录未消歧($轮次: INT): INT FROM "python:frlg_bingo"
EXTERN FUNC PythonBINGOTV观察计入(): INT FROM "python:frlg_bingo"
'''
    helper = '''
FUNC 记录BINGO本轮观察($跳过: INT)
    $BINGO观察已确认 = 0
    IF $本轮候选命中计数 == 1 or ($自适应细分启用 == 1 and $本轮真值解 == 1) or ($候选全部同一Seed == 1 and $候选全部同一消耗帧 == 1)
        $BINGO观察已确认 = 1
    ENDIF
    IF ($御三家严格筛选 == 1 or $跨组筛选回退启用 == 1 or $自适应细分启用 == 1) and $御三家共同证据可信 == 1
        $BINGO观察已确认 = 1
    ENDIF
    $BINGO帧冻结 = 0
    IF $本轮剩余帧校准允许 == 0
        $BINGO帧冻结 = 1
    ENDIF
    $BINGO设置结果 = PythonBINGO记录观察($循环计数, $命中差索引, $本轮消耗帧误差, $进入TV, $TV单次消耗帧, $BINGO观察已确认, $Seed本轮可信, $消耗帧本轮可信, $TV帧本轮可信, $BINGO帧冻结, $跳过)
ENDFUNC
'''
    return declarations + source + helper

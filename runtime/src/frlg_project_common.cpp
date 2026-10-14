#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"

namespace poke::frlg::project::detail {
const Json& project_resources() {
    static const auto value = Json::parse(read_bytes(Path(wide(data().path())) / L"generator-project.json"));
    return value;
}
namespace {
std::string snippet(const std::string& module, const std::string& prefix) {
    std::string result; size_t found = 0;
    for (const auto& text : project_resources().at("strings").at(module)) {
        const auto value = text.get<std::string>();
        if (value.starts_with(prefix)) { ++found; result = value; }
    }
    require(found == 1, "Frozen project text fragment is not unique: " + prefix);
    return result;
}
std::string block(const std::string& text, const std::string& name) {
    return function_block(text, name, "共同区升级缺少函数：");
}
std::string starter_replace(std::string text, const std::string& old, const std::string& replacement, size_t expected = 1) {
    require(count(text, old) == expected, "御三家校准升级入口不匹配: " + ecs::encode_utf8(std::u32string_view(ecs::codepoints(old)).substr(0, 90)));
    return replace(std::move(text), old, replacement);
}
std::string normal_menu(std::string text) {
    const auto marker = constant("MENU_ADVANCE_MARKER", "starter_calibration");
    if (text.find(marker) != std::string::npos || text.find("FUNC 重新计算等待参数") == std::string::npos ||
        boost::regex_search(text, pattern("^\\$普通帧轴菜单额外推进帧 = \\d+$"))) return text;
    boost::smatch found;
    require(boost::regex_search(text, found, pattern("^\\$帧奇偶修正方案 = [01]$")), "无法写入普通帧轴菜单128帧补偿");
    text.insert(found.position() + found.length(), "\n$普通帧轴菜单额外推进帧 = 128");
    text = starter_replace(std::move(text), snippet("starter_calibration", "        # 菜单方案沿用孵蛋生成帧模型"),
        snippet("starter_calibration", "        # 普通目标实测开关菜单额外推进128帧"));
    text = replace(std::move(text), "    # 与孵蛋生成帧一致，只保留菜单动作，不预扣未经本位置A/B验证的固定推进量。",
        "    # 普通目标已在等待参数中预扣128帧；御三家保留独立计时，不使用该推进补偿。");
    text = replace(std::move(text), "PRINT 普通帧轴奇偶修正: 开关菜单一次（F1/F2数值保持原请求）",
        "PRINT 普通帧轴奇偶修正: 开关菜单一次（普通目标预扣128帧；御三家不预扣）");
    return marker + '\n' + text;
}
std::string starter(std::string text) {
    if (text.find("FUNC 执行RNG启动与目标获取") == std::string::npos) return text;
    text = normal_menu(std::move(text));
    const auto marker = constant("MARKER", "starter_calibration");
    if (text.find(marker) != std::string::npos) return text;
    const auto resource = asset("ASSET", "starter_calibration");
    const std::string separator = "# STARTER_CALIBRATION_FUNCTIONS_BEGIN";
    const auto boundary = resource.find(separator);
    boost::smatch found;
    require(boost::regex_search(text, found, pattern("^FUNC ")), "No function in starter template");
    text.insert(found.position(), resource.substr(0, boundary) + '\n');
    text += '\n' + resource.substr(boundary);
    const auto part = [](const std::string& prefix) { return snippet("starter_calibration", prefix); };
    text = starter_replace(std::move(text), "        $反查细分成功 = 执行识图反查直到候选唯一()\n",
        "        CALL 御三家准备共同筛选\n        $反查细分成功 = 执行识图反查直到候选唯一()\n");
    const std::string success = "        IF $反查细分成功 == 1 and $调试日志输出 == 1\n";
    text = starter_replace(std::move(text), success, part("        IF $御三家严格筛选 == 1 or $跨组筛选回退启用 == 1\n") + success);
    text = starter_replace(std::move(text), "\nCALL 投票重置Seed校准\n", "\nCALL 投票重置Seed校准\nCALL 共同区重置\n");
    auto original = block(text, "执行识图反查直到候选唯一");
    auto current = starter_replace(original, "        $有效最大消耗帧 = $最大消耗帧\n", "        $有效最大消耗帧 = $最大消耗帧\n        CALL 御三家准备反查窗口\n");
    const std::string expansion = "            IF $扩窗层数上限 <= 0 or $当前扩窗层 >= $扩窗层数上限\n";
    current = starter_replace(std::move(current), expansion, part("            IF $御三家严格筛选 == 1\n") + expansion);
    current = starter_replace(std::move(current), "        IF $反查扫描成功 == 0\n            RETURN 0\n        ENDIF\n",
        part("        IF $反查扫描成功 == 0\n            IF $御三家严格筛选 == 1\n"));
    text = replace(std::move(text), original, current, 1);
    const std::string truth = "    $投票忽略 = 投票记真值解($本轮真值解, $消耗帧本轮偏离中心)\n";
    text = starter_replace(std::move(text), truth, part("    IF ($御三家严格筛选 == 1 or $跨组筛选回退启用 == 1) and $御三家共同证据可信 == 1\n") + truth);
    original = block(text, "执行RNG启动与目标获取"); current = original;
    if (current.find("$F2时间轴截止") == std::string::npos) {
        const std::string anchor = "    # 普通帧轴菜单奇偶方案：";
        current = starter_replace(std::move(current), anchor, part("    $御三家F2执行等待MS = $F2等待MS\n") + anchor);
        const std::string menu = "        X\n        WAIT 500\n        B\n        WAIT 500\n";
        current = starter_replace(std::move(current), menu, "        $御三家菜单起始MS = TIME()\n" + menu + part("        IF $循环计数 > 0 and"));
        current = starter_replace(std::move(current), "$遭遇地点, $F2等待MS, $TV等待MS, $钓鱼最长时间",
            "$遭遇地点, $御三家F2执行等待MS, $TV等待MS, $钓鱼最长时间", 2);
    }
    text = replace(std::move(text), original, current, 1);
    const auto start = text.find("    # 路径一致性选择：", text.find("FUNC 处理匹配候选"));
    const auto end = text.find("    IF $最佳候选有效 == 0", start);
    require(start != std::string::npos && end != std::string::npos, "substring not found");
    text += part("\nFUNC 御三家刷新候选距离\n") + text.substr(start, end - start) + "ENDFUNC\n";
    return marker + '\n' + text;
}
std::string entry_hook(std::string text, const std::string& old, const std::string& value, const std::string& error) {
    if (text.find(value) != std::string::npos) return text;
    return once(std::move(text), old, value, error);
}
std::string legacy_entry(std::string text) {
    if (text.find("FUNC 处理匹配候选") == std::string::npos) return text;
    const auto marker = constant("ENTRY_MARKER", "seed_common_regions"), legacy = constant("LEGACY_ENTRY_MARKER", "seed_common_regions");
    if (text.find(marker) != std::string::npos) return text;
    const auto part = [](const std::string& prefix) { return snippet("seed_common_regions", prefix); };
    if (text.find(legacy) != std::string::npos) {
        for (const auto& [name, old, value, message] : std::vector<std::array<std::string, 4>>{
            {"重置本轮候选状态", "    CALL 共同区开始扫描\n", "    IF $跨组筛选收集启用 == 1\n        CALL 共同区开始扫描\n    ENDIF\n", "无法隔离共同区扫描入口"},
            {"处理匹配候选", part("    $投票忽略 = 共同区收集("), part("    IF $跨组筛选收集启用 == 1\n        $投票忽略"), "无法隔离共同区候选收集入口"},
            {"处理匹配候选", part("    $当前候选MSE ="), part("    IF $御三家严格筛选 == 1\n        $当前候选MSE"), "无法隔离共同区候选排序入口"}}) {
            const auto old_block = block(text, name), new_block = entry_hook(old_block, old, value, message);
            text = replace(std::move(text), old_block, new_block);
        }
        text = entry_hook(std::move(text), part("        IF $反查细分成功 == 1\n"),
            part("        IF ($御三家严格筛选 == 1 or $跨组筛选回退启用 == 1) and $反查细分成功 == 1\n            "), "无法隔离共同区候选提交入口");
        return replace(std::move(text), legacy, marker, 1);
    }
    text = substitute(text, "^\\s*\\$投票忽略 = 投票(?:重置本轮Seed范围|提交本轮Seed范围)\\(\\)\\n", "").first;
    text = boost::regex_replace(text, pattern("^(    \\$投票忽略 = 投票投候选\\([^\\n]*), \\$当前MS, \\$当前消耗帧\\)$"), "$1)");
    text = substitute(text, "^    \\$当前候选交叉Seed绝对 = [\\s\\S]*?^    ENDIF\\n", "").first;
    auto old = block(text, "重置本轮候选状态");
    text = replace(std::move(text), old, replace(old, "\n", "\n    IF $跨组筛选收集启用 == 1\n        CALL 共同区开始扫描\n    ENDIF\n", 1));
    old = block(text, "处理匹配候选");
    const std::string anchor = "    $当前候选帧原始 = $当前消耗帧 - $目标消耗帧\n";
    auto next = once(old, anchor, anchor + part("    IF $跨组筛选收集启用 == 1\n        $投票忽略"), "无法定位候选收集入口");
    const auto position = next.find("    # NPC离群过滤："); require(position != std::string::npos, "substring not found");
    next.insert(position, part("    IF $御三家严格筛选 == 1\n        $当前候选MSE"));
    text = replace(std::move(text), old, next);
    const std::string final = "        $反查细分成功 = 执行识图反查直到候选唯一()\n";
    text = once(std::move(text), final, final + part("        IF ($御三家严格筛选 == 1 or $跨组筛选回退启用 == 1) and $反查细分成功 == 1\n            "), "无法定位最终候选提交点");
    return marker + '\n' + text;
}
}
std::string upgrade_common_entry(std::string text) { return starter(legacy_entry(std::move(text))); }
std::string upgrade_common_library(std::string text) {
    std::map<std::string, std::string> settings;
    const auto expression = pattern("^\\$(共同区Seed总跨度|共同区ADV总跨度|共同区参与排序|共同区输出配对) = (\\d+)$");
    for (auto it = boost::sregex_iterator(text.begin(), text.end(), expression); it != boost::sregex_iterator(); ++it) settings[(*it)[1]] = (*it)[2];
    text = substitute(text, "^# SEED_COMMON_REGION_V1_BEGIN\\n[\\s\\S]*?^# SEED_COMMON_REGION_V1_END\\n*", "").first;
    if (text.find("FUNC 投票提交Seed交叉区间") != std::string::npos) {
        auto [updated, total] = substitute(text, "^\\$V_交叉最大轮数 = 12\\n[\\s\\S]*?(?=^# 注入配置)", "");
        require(total == 1, "旧跨轮全局区无法安全定位"); text = std::move(updated);
        for (const std::string name : {"投票重置本轮Seed范围", "投票提交Seed交叉区间", "投票重排Seed交叉簇", "投票提交本轮Seed范围", "投票取Seed交叉候选距离", "投票取Seed交叉覆盖", "投票打印Seed交叉"})
            text = replace(text, block(text, name), "");
        auto old = block(text, "投票重置");
        auto [next, matches] = substitute(old, "^    # 跨轮范围属于当前目标/路径[\\s\\S]*?(?=^    \\$V_上次帧最优槽)", "");
        require(matches == 1, "旧跨轮重置区无法安全定位"); text = replace(std::move(text), old, next);
        old = block(text, "投票投候选");
        const auto header = replace(old.substr(0, old.find('\n')), ", $SeedMS输入: INT, $消耗帧输入: INT", "");
        text = replace(std::move(text), old, header + '\n' + old.substr(old.find("    $V_帧绝对 =")));
        text = replace(std::move(text), "    $V_打印交叉结果 = 投票打印Seed交叉()\n", "");
        require(text.find("$V_交叉") == std::string::npos && text.find("投票取Seed交叉候选距离(") == std::string::npos, "仍有未识别的旧跨轮代码，未覆盖原文件");
    }
    if (text.find("FUNC 投票重置\n") != std::string::npos) {
        auto old = block(text, "投票重置");
        if (old.find("CALL 共同区重置") == std::string::npos)
            text = replace(std::move(text), old, replace(old, "ENDFUNC", "    CALL 共同区重置\nENDFUNC"));
        old = block(text, "投票重置");
        if (old.find("IF $C_严格 == 0") == std::string::npos)
            text = replace(std::move(text), old, replace(old, "    CALL 共同区重置\n", "    IF $C_严格 == 0\n        CALL 共同区重置\n    ENDIF\n"));
    }
    auto resource = rstrip(asset("ASSET", "seed_common_regions"));
    for (const auto& [name, value] : settings) resource = substitute(resource, "^\\$" + quoted_regex(name) + " = \\d+$", "$" + name + " = " + value).first;
    boost::smatch first; require(boost::regex_search(text, first, pattern("^FUNC ")), "No function in common-region library");
    text.insert(first.position(), resource + "\n\n"); return text;
}
}

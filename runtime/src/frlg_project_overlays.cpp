// The ECS fragments remain frozen resources; only their project-specific
// insertion, state declarations and compatibility metadata are implemented here.
#include "frlg_project.hpp"
#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"
#include "ecs_text.hpp"
#include <algorithm>
#include <map>
#include <set>

namespace poke::frlg::project {
namespace {
[[noreturn]] void invalid(const std::string& message) { throw Error("INVALID_ARGUMENT", message); }
void require(bool condition, const std::string& message) { if (!condition) invalid(message); }
size_t occurrences(const std::string& text, const std::string& needle) {
    size_t result = 0, position = 0;
    while ((position = text.find(needle, position)) != std::string::npos) { ++result; position += needle.size(); }
    return result;
}
const Json& literals(const std::string& module) { return resources().at("modules").at(module).at("literals"); }
std::string piece(const std::string& name) {
    static const auto data = Json::parse(read_bytes(Path(wide(frlg::data().path())) / L"generator-overlays.json"));
    return data.at("pieces").at(name).get<std::string>();
}
std::pair<std::string, size_t> variable(const std::string& code, size_t dollar) {
    const auto text = ecs::codepoints(code.substr(dollar + 1));
    size_t length = 0; while (length < text.size() && ecs::word(text[length])) ++length;
    const auto name = ecs::encode_utf8(std::u32string_view(text).substr(0, length));
    return {name, dollar + name.size() + 1};
}
std::set<std::string> variables(const std::string& code) {
    std::set<std::string> result;
    const auto points = ecs::codepoints(code);
    for (size_t cursor = 0; (cursor = points.find(U'$', cursor)) != std::u32string::npos;) {
        const auto start = ++cursor;
        while (cursor < points.size() && ecs::word(points[cursor])) ++cursor;
        if (cursor != start) result.insert(ecs::encode_utf8(std::u32string_view(points).substr(start, cursor - start)));
    }
    return result;
}
std::string unique_block(const std::string& source, const std::string& name) {
    const auto prefix = "FUNC " + name; std::string result; size_t count = 0, position = 0;
    while ((position = source.find(prefix, position)) != std::string::npos) {
        if (position == 0 || source[position - 1] == '\n') {
            const auto end = source.find("\nENDFUNC", position + prefix.size());
            if (end != std::string::npos) { result = source.substr(position, end + 8 - position); ++count; }
        }
        position += prefix.size();
    }
    require(count == 1, "主脚本反查缺少唯一函数: " + name); return result;
}
std::string checked_replace(std::string text, const std::string& old, const std::string& replacement, const std::string& message) {
    require(occurrences(text, old) == 1, message); return replace(std::move(text), old, replacement, 1);
}
std::string refinement(std::string source, const std::set<std::string>& outputs, const Json& types) {
    const auto& text = literals("frlg_candidate_refinement");
    const auto literal = [&](const std::string& name) { return text.at("install_refinement/" + name).get<std::string>(); };
    const auto marker = constants("frlg_candidate_refinement").at("MARKER").get<std::string>();
    if (source.find(marker) != std::string::npos) return source;
    auto block = function_block(source, "执行识图反查直到候选唯一"); const auto original = block;
    const auto patch = [&](const std::string& old, const std::string& updated) {
        const auto points = ecs::codepoints(old);
        block = checked_replace(std::move(block), old, updated, "自适应细分入口变化，需重新审计: " + ecs::encode_utf8(std::u32string_view(points).substr(0, 70)));
    };
    patch("    $候选细分累计范围有效 = 0\n", piece("refinement_start"));
    const auto anchor = literal("anchor"), candy = literal("candy");
    require(occurrences(block, anchor) == 1, "自适应细分缺少唯一候选分支");
    const auto pos = block.find(anchor);
    auto args = text.at("install_refinement/args").get<std::vector<std::string>>();
    for (const std::string prefix : {"$种族", "$努力"}) for (const std::string stat : {"HP", "ATK", "DEF", "SPA", "SPD", "SPE"}) args.push_back(prefix + stat);
    const auto adaptive = piece("refinement_prefix") + join(args, ", ") + piece("refinement_suffix");
    require(occurrences(block, candy) == 2, "自适应细分糖果导航入口变化");
    const auto candy_pos = block.find(candy);
    block = block.substr(0, pos) + adaptive + block.substr(pos, candy_pos - pos) + "        ENDIF\n\n" + block.substr(candy_pos);
    patch("        IF $神奇糖果结果 == 0\n", piece("refinement_candy"));
    source = replace(std::move(source), original, block, 1);
    const auto outer = literal("outer"), trusted = literal("trusted");
    source = checked_replace(std::move(source), outer, piece("refinement_outer") + outer, "自适应细分缺少唯一轮次出口");
    source = checked_replace(std::move(source), trusted, piece("refinement_trusted"), "自适应细分缺少唯一共同证据校准门控");
    auto declarations = literal("declarations");
    std::vector<std::string> names;
    for (const std::string name : {"等级", "糖果", "糖果预算", "耗时", "时间预算", "性格", "HP", "ATK", "DEF", "SPA", "SPD", "SPE", "努力HP", "努力ATK", "努力DEF", "努力SPA", "努力SPD", "努力SPE"}) names.push_back('$' + name + ": INT");
    declarations += "EXTERN FUNC Python细分决策(" + join(names, ", ") + "): INT FROM \"python:frlg_main_reverse\"\n";
    auto helper = literal("helper");
    for (const auto& key : outputs) helper += "    $" + key + " = Python反查读" + types.at(key).get<std::string>() + "(\"" + key + "\")\n";
    return declarations + source + helper + piece("refinement_helper_tail");
}
std::string ocr_block(const std::string& text, const std::string& name) { return function_block(text, name, "OCR 迁移缺少函数: "); }
std::string encounter_scope(const std::string& text) {
    const auto original = ocr_block(text, "加载野生遇敌槽数据");
    const auto anchor = literals("frlg_ocr_names").at("_encounter_context_hook/anchor").get<std::string>();
    const auto declaration = literals("frlg_ocr_names").at("_encounter_context_hook/declaration").get<std::string>();
    const auto replacement = checked_replace(original, anchor, piece("ocr_encounter") + anchor, "OCR 地点筛选缺少唯一遇敌表加载入口，需重新审计");
    return declaration + replace(text, original, replacement, 1);
}
}
Json materialize_main_reverse(const Path& root) {
    const auto main = root / L"main.ecs";
    auto source = read_text(main);
    const auto& definition = constants("frlg_main_reverse_migration");
    const auto marker = definition.at("MARKER").get<std::string>();
    require(source.find(marker) == std::string::npos, "主脚本反查已迁移，拒绝覆盖原始审计副本");
    const auto functions = definition.at("FUNCTIONS"); std::map<std::string, std::string> blocks;
    std::string code;
    for (auto it = functions.begin(); it != functions.end(); ++it) { blocks[it.key()] = unique_block(source, it.key()); code += blocks[it.key()] + '\n'; }
    blocks["IV是否在范围"] = unique_block(source, "IV是否在范围");
    std::string clean;
    for (const auto& line : lines(code)) clean += line.substr(0, line.find('#')) + '\n';
    auto names = variables(clean); std::set<std::string> writes;
    for (const auto& line : lines(clean)) {
        const auto stripped = trim(line);
        if (stripped.starts_with('$')) {
            const auto [name, end] = variable(stripped, 0); const auto tail = trim(stripped.substr(end));
            if (!name.empty() && (!tail.empty() && (tail.starts_with('=') || (tail.size() > 1 && std::string("+-*/%").find(tail[0]) != std::string::npos && tail[1] == '=')))) writes.insert(name);
        }
        for (size_t pos = 0; (pos = line.find("FOR $", pos)) != std::string::npos;) {
            const auto [name, end] = variable(line, pos + 4);
            if (!name.empty() && line.substr(end).starts_with(" =")) writes.insert(name); pos = end;
        }
    }
    std::map<std::string, std::string> initial;
    for (const auto& line : lines(source.substr(0, source.find("FUNC ")))) if (line.starts_with('$')) {
        const auto [name, end] = variable(line, 0); if (!name.empty() && line.substr(end).starts_with(" = ")) initial[name] = line.substr(end + 3);
    }
    for (const std::string name : {"当前候选帧原始", "当前候选离群", "投票忽略"}) { names.erase(name); writes.erase(name); }
    std::vector<std::string> unknown;
    for (const auto& name : names) if (!initial.contains(name)) unknown.push_back(name);
    require(unknown.empty(), "反查状态不是已声明主脚本全局变量: " + join(unknown, ", "));
    Json types = Json::object();
    for (const auto& name : names) types[name] = initial[name].starts_with('"') ? "文本" : initial[name].starts_with('[') ? "数组" : "整数";
    for (const auto& name : writes) require(types.at(name) != "数组", "反查源代码新增数组写操作，需审计后扩展 Python 迁移");
    std::vector<std::string> prefix{marker, "# 主脚本纯反查计算→frlg_main_reverse_runtime.py；原文在 python_backup/main.ecs。", "# 以下 EXTERN 只同步当前状态；Seed/ADV/PID 循环和候选处理在 Python 内完成。"};
    for (const auto& [kind, type] : std::vector<std::pair<std::string, std::string>>{{"整数", "INT"}, {"文本", "STRING"}, {"数组", "INT[]"}}) {
        prefix.push_back("EXTERN FUNC Python反查写" + kind + "($键: STRING, $值: " + type + "): INT FROM \"python:frlg_main_reverse\"");
        if (kind != "数组") prefix.push_back("EXTERN FUNC Python反查读" + kind + "($键: STRING): " + type + " FROM \"python:frlg_main_reverse\"");
    }
    prefix.push_back("EXTERN FUNC Python反查执行入口($入口: STRING): INT FROM \"python:frlg_main_reverse\"");
    for (auto it = functions.begin(); it != functions.end(); ++it) {
        const auto name = it.key(), method = it.value().get<std::string>();
        const auto& block = blocks[name];
        std::vector<std::string> wrapper{block.substr(0, block.find('\n')), "    # 原 " + name + " → MainReverseSession." + method + "；ECS 只负责输入/输出同步。"};
        for (const auto& key : names) wrapper.push_back("    CALL Python反查写" + types.at(key).get<std::string>() + "(\"" + key + "\", $" + key + ')');
        wrapper.push_back("    $Python反查返回值 = Python反查执行入口(\"" + name + "\")");
        for (const auto& key : writes) wrapper.push_back("    $" + key + " = Python反查读" + types.at(key).get<std::string>() + "(\"" + key + "\")");
        if (name == "执行反查扫描") wrapper.push_back("    RETURN $Python反查返回值");
        wrapper.push_back("ENDFUNC"); source = replace(std::move(source), block, join(wrapper, "\n"));
    }
    const auto iv_block = blocks.at("IV是否在范围");
    source = replace(std::move(source), iv_block, "EXTERN " + iv_block.substr(0, iv_block.find('\n')) + " FROM \"python:frlg_main_reverse\"");
    const auto original_bytes = read_bytes(main); write_bytes(root / L"python_backup/main.ecs", original_bytes);
    source = refinement(std::move(source), writes, types);
    source = detail::bingo_policy(std::move(source));
    write_text(main, join(prefix, "\n") + '\n' + source);
    Json fingerprints = Json::object();
    for (const auto& [name, block] : blocks) fingerprints[name] = {{"python", functions.value(name, std::string("IV是否在范围"))}, {"sha256", sha256(block)}};
    const Json result = {{"migration_version", 1}, {"runtime", "runtime/python/frlg_planner/automation/frlg_main_reverse_runtime.py"}, {"backup", "python_backup/main.ecs"}, {"sha256", sha256(original_bytes)},
        {"inputs", types}, {"outputs", writes}, {"application_policy", "GUI_ADAPTIVE_REFINEMENT_V1"}, {"bingo_policy", "GUI_BINGO_OBSERVATIONS_V1"}, {"functions", fingerprints}};
    write_json(root / L"python_main_reverse.json", result); return result;
}
Json materialize_ocr_names(const Path& root) {
    const auto library = root / L"lib" / wide("19_OCR_GEN3战斗场景名称.ecs"), name_library = root / L"lib" / wide("20_识图_抓捕对象名称识别.ecs");
    const auto text = read_text(library); const auto& data = literals("frlg_ocr_names");
    const auto expected = data.at("materialize_ocr_names/expected");
    for (auto it = expected.begin(); it != expected.end(); ++it)
        require(sha256(ocr_block(text, it.key())) == it.value().get<std::string>(), "上游 OCR 纠错规则已变化，需要审核 Python 迁移: " + it.key());
    const auto original = ocr_block(text, "OCR名称V2后处理");
    const std::string prefix = "$OCR候选词表 = ";
    auto rules = original; std::vector<std::string> arrays;
    for (size_t cursor = 0; (cursor = rules.find(prefix + '[', cursor)) != std::string::npos;) {
        const auto line_end = rules.find('\n', cursor), end = rules.rfind(']', line_end);
        if (end == std::string::npos || end <= cursor + prefix.size() + 1) { cursor += prefix.size(); continue; }
        arrays.push_back(rules.substr(cursor + prefix.size(), end + 1 - cursor - prefix.size()));
        rules.replace(cursor, end + 1 - cursor, prefix + "DATABASE"); cursor += prefix.size() + 8;
    }
    require(sha256(rules) == "7566fff6a7e1f891bd199a57cacf3ec2a3b77449108bd4f28cb8fb2206477de3", "上游 OCR 候选/别名规则已变化，需要审核 Python 迁移");
    require(!arrays.empty(), "OCR 迁移缺少名称数据库");
    const auto names = Json::parse(arrays.front());
    require(names.is_array() && !names.empty() && names.size() <= 1000 && std::all_of(names.begin(), names.end(), [](const Json& name) {
        if (!name.is_string()) return false; const auto length = ecs::codepoints(name.get<std::string>()).size(); return length >= 1 && length <= 31;
    }), "OCR 名称数据库无效");
    const auto name_text = read_text(name_library), original_name = ocr_block(name_text, "识别抓捕对象名称优先OCR");
    require(sha256(original_name) == "c526a0b3a463a195e1f36e9b4d44536afc770db2038c8f8a1a0478d0aa8f0b52", "上游 OCR 图像验证流程已变化，需要审核 Python 迁移");
    const auto main = root / L"main.ecs"; const bool has_main = std::filesystem::is_regular_file(main);
    const auto main_text = has_main ? encounter_scope(read_text(main)) : std::string();
    const auto backup = root / L"lib/ocr_backup";
    const auto original_bytes = read_bytes(library), original_name_bytes = read_bytes(name_library);
    write_bytes(backup / library.filename(), original_bytes);
    write_text(library, replace(text, original, piece("ocr_name_declarations")));
    write_bytes(backup / name_library.filename(), original_name_bytes);
    write_text(name_library, replace(name_text, original_name, data.at("materialize_ocr_names/replacement").get<std::string>()));
    Json files = Json::object();
    for (const auto& [file, bytes] : std::vector<std::pair<Path, std::string>>{{library, original_bytes}, {name_library, original_name_bytes}}) {
        const auto name = utf8(file.filename().wstring()); files[name] = {{"sha256", sha256(bytes)}, {"backup", "lib/ocr_backup/" + name}};
    }
    if (has_main) {
        const auto bytes = read_bytes(main); write_bytes(backup / L"main.ecs", bytes); write_text(main, main_text);
        files["main.ecs"] = {{"sha256", sha256(bytes)}, {"backup", "lib/ocr_backup/main.ecs"}};
    }
    const auto policy = constants("frlg_ocr_names").at("ENCOUNTER_POLICY");
    write_json(root / L"python_ocr_names.json", {{"migration_version", 1}, {"names", names}, {"application_policy", policy}, {"files", files}});
    return {{"snapshot", "python_ocr_names.json"}, {"migration_version", 1}, {"database_count", names.size()}, {"application_policy", policy}, {"files", files}};
}
}

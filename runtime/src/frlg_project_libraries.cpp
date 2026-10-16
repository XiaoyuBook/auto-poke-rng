#include "frlg_project.hpp"
#include "ecs_value.hpp"
#include <algorithm>
#include <regex>
#include <set>
#include <sstream>

namespace poke::frlg::project {
namespace {
[[noreturn]] void invalid(const std::string& message) { throw Error("INVALID_ARGUMENT", message); }
void require(bool value, const std::string& message) { if (!value) invalid(message); }
std::string runtime(const std::string& module) { return "runtime/python/frlg_planner/automation/" + module + ".py"; }
std::vector<std::string> filenames(const std::string& group) { return constants().at("PYTHON_" + group + "_FILES").get<std::vector<std::string>>(); }
Json scalar(const std::string& token) {
    const auto text = trim(token);
    try {
        if (text.starts_with('"')) return Json::parse(text);
        return ecs::integer_value(ecs::parse_integer(ecs::codepoints(text)));
    } catch (...) { invalid(std::string("FRLG 数据") + (text.starts_with('"') ? "字符串" : "返回值") + "无法解析: " + text); }
}
Json array(const std::string& text, const std::string& variable, bool strings = false) {
    const auto prefix = "$" + variable;
    // Find the declaration before decoding its line. Seed tables contain many
    // long arrays; splitting and trimming every earlier array for each lookup
    // repeatedly copied and decoded the same data.
    if (!text.empty() && !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data(), int(text.size()), nullptr, 0))
        throw Error("INVALID_ARGUMENT", "Invalid UTF-8");
    for (size_t cursor = 0; (cursor = text.find(prefix, cursor)) != std::string::npos;) {
        const auto start = cursor;
        cursor += prefix.size();
        const auto previous = start ? text.rfind('\n', start - 1) : std::string::npos;
        const auto line_start = previous == std::string::npos ? 0 : previous + 1;
        if (!trim(text.substr(line_start, start - line_start)).empty()) continue;
        const auto end = text.find('\n', cursor);
        auto rest = trim(text.substr(cursor, end == std::string::npos ? end : end - cursor));
        if (!rest.starts_with('=')) continue;
        rest = trim(rest.substr(1));
        if (!rest.starts_with('[') || !rest.ends_with(']')) continue;
        Json result;
        try { result = Json::parse(rest); } catch (...) { invalid("ECS 数组无法解析: $" + variable); }
        require(result.is_array() && std::all_of(result.begin(), result.end(), [&](const Json& item) {
            return strings ? item.is_string() : item.is_number_integer() || item.is_boolean();
        }), "ECS 数组类型无效: $" + variable);
        return result;
    }
    invalid("ECS 数据缺少数组: $" + variable);
}
Json function_names(const std::string& declarations) {
    Json result = Json::array();
    for (const auto& line : lines(declarations)) if (line.starts_with("EXTERN FUNC "))
        result.push_back(line.substr(12, line.find('(', 12) - 12));
    return result;
}
void check_files(const Path& root, const std::vector<std::string>& names, const std::string& label) {
    std::vector<std::string> missing;
    for (const auto& name : names) if (!std::filesystem::is_regular_file(root / L"lib" / wide(name))) missing.push_back(name);
    if (!missing.empty()) throw Error("FILE_NOT_FOUND", "Python " + label + "迁移缺少文件: " + join(missing, ", "));
}
Json file_info(const std::string& bytes, const std::string& name, const std::string& directory = "lib/python_backup") {
    return {{"sha256", sha256(bytes)}, {"bytes", bytes.size()}, {"backup", directory + '/' + name}};
}
Json static_shims(const Path& root, const std::vector<std::string>& names, bool seed = false) {
    Json files = Json::object();
    const auto directory = seed ? "lib/seed_backup" : "lib/python_backup";
    for (const auto& name : names) {
        const auto path = root / L"lib" / wide(name), backup = root / wide(directory) / wide(name);
        const auto bytes = read_bytes(path), shim = resources().at("shims").at(name).get<std::string>();
        write_bytes(backup, bytes); write_text(path, shim);
        files[name] = file_info(bytes, name, directory);
        if (!seed) files[name]["functions"] = function_names(shim);
    }
    return files;
}
Json summary(const std::string& name, const Json& files) {
    return {{"migration_version", 1}, {"snapshot", name + ".json"}, {"backup_directory", "lib/python_backup"}, {"files", files}};
}
Json seed_table(const Path& path, const std::string& game) {
    const auto text = read_text(path);
    const auto signature = "FUNC 取Seed最大索引_" + game + "(): INT";
    const auto rows = lines(text);
    Json maximum;
    for (size_t index = 0; index + 2 < rows.size(); ++index) if (trim(rows[index]) == signature && rows[index].starts_with("FUNC ")) {
        const auto line = trim(rows[index + 1]);
        if (line.starts_with("RETURN ") && trim(rows[index + 2]) == "ENDFUNC") maximum = scalar(line.substr(7));
        break;
    }
    require(maximum.is_number_integer(), "Seed 表缺少最大索引函数: " + utf8(path.filename().wstring()));
    auto ms = array(text, "Seed_MS_" + game), raw = array(text, "Seed_Raw_" + game), modes = Json::array();
    for (int mode = 0; mode < 11; ++mode) modes.push_back(array(text, "Seed_HEX_" + game + "_m" + std::to_string(mode), true));
    const auto count = maximum.get<int64_t>() + 1;
    const auto expected = count > 0 ? static_cast<uint64_t>(count) : 0;
    require(count > 0 && ms.size() == expected && raw.size() == expected && std::all_of(modes.begin(), modes.end(), [&](const Json& mode) { return mode.size() == expected; }),
        "Seed 表数组长度与最大索引不一致: " + utf8(path.filename().wstring()));
    return {{"max_index", maximum}, {"ms", ms}, {"raw_time", raw}, {"modes", modes}};
}
Json seeds(const Path& root) {
    const auto names = filenames("SEED_TABLE"); check_files(root, names, "Seed 表");
    const Json games = {{"fr", seed_table(root / L"lib" / wide(names[2]), "火红")}, {"lg", seed_table(root / L"lib" / wide(names[3]), "叶绿")}};
    const auto files = static_shims(root, names, true);
    write_json(root / L"seed_tables.json", {{"migration_version", 1}, {"source", "generated from the copied 00/01/02/03 ECS files"}, {"files", files}, {"games", games}});
    Json counts = Json::object();
    for (auto it = games.begin(); it != games.end(); ++it) counts[it.key()] = {{"max_index", it.value()["max_index"]}, {"count", it.value()["max_index"].get<int>() + 1}};
    return {{"migration_version", 1}, {"snapshot", "seed_tables.json"}, {"backup_directory", "lib/seed_backup"}, {"files", files}, {"games", counts}};
}
Json compute(const Path& root) {
    const auto names = filenames("COMPUTE"); check_files(root, names, "计算");
    const Json result = {{"migration_version", 1}, {"runtime", runtime("frlg_compute_runtime")}, {"files", static_shims(root, names)}};
    write_json(root / L"python_compute.json", result); return result;
}
Json id_records(const std::string& block) {
    static const std::regex start(R"(^(?:IF|ELIF) \$目标全国图鉴编号 == (\d+)$)"), version(R"(^(?:IF|ELIF) \$游戏版本 == (\d+)$)");
    const auto rows = lines(block); std::vector<std::pair<size_t, std::string>> indices;
    for (size_t i = 0; i < rows.size(); ++i) { std::smatch match; auto line = trim(rows[i]); if (std::regex_match(line, match, start)) indices.emplace_back(i, match[1]); }
    Json result = Json::object();
    for (size_t index = 0; index < indices.size(); ++index) {
        const auto first = indices[index].first, last = index + 1 < indices.size() ? indices[index + 1].first : rows.size() - 1;
        Json games = Json::object(), returns = Json::array(), branch;
        for (size_t i = first; i < last; ++i) {
            auto line = trim(rows[i]); std::smatch match;
            if (line.starts_with("RETURN ")) returns.push_back(scalar(line.substr(7)));
            if (i + 1 < last) {
                const auto next = trim(rows[i + 1]);
                if (next.starts_with("RETURN ")) {
                    if (std::regex_match(line, match, version)) games[match[1]] = scalar(next.substr(7));
                    if (line == "ENDIF" && branch.is_null()) branch = scalar(next.substr(7));
                }
            }
        }
        const auto& id = indices[index].second;
        require(!returns.empty(), "FRLG 数据图鉴 " + id + " 缺少 RETURN");
        result[id] = {{"default", games.empty() ? returns.front() : branch.is_null() ? returns.back() : branch}};
        if (!games.empty()) result[id]["games"] = games;
    }
    require(!result.empty(), "FRLG 数据函数没有图鉴记录: 目标全国图鉴编号"); return result;
}
Json plain_values(const Json& records) {
    Json result = Json::object(); for (auto it = records.begin(); it != records.end(); ++it) result[it.key()] = it.value()["default"]; return result;
}
Json name_aliases(const std::string& block) {
    static const std::regex pattern(R"(^(?:IF|ELIF) \$抓捕对象名称结果 == ("(?:\\.|[^"])*")$)");
    const auto rows = lines(block); Json result = Json::object();
    for (size_t i = 0; i + 1 < rows.size(); ++i) {
        const auto line = trim(rows[i]), next = trim(rows[i + 1]); std::smatch match;
        if (std::regex_match(line, match, pattern) && next.starts_with("RETURN ")) result[scalar(match[1]).get<std::string>()] = scalar(next.substr(7));
    }
    return result;
}
Json input_aliases(const std::string& text) {
    const auto ids = array(text, "宝可梦名称图鉴表"), chinese = array(text, "宝可梦中文名称表", true), english = array(text, "宝可梦英文名称表", true), slugs = array(text, "宝可梦英文Slug表", true);
    require(ids.size() == chinese.size() && ids.size() == english.size() && ids.size() == slugs.size(), "FRLG 名称输入数组长度不一致");
    Json result = {{"尼多兰♀", 29}, {"尼多兰♂", 32}};
    for (size_t i = 0; i < ids.size(); ++i) for (const auto& key : {chinese[i].get<std::string>(), english[i].get<std::string>(), slugs[i].get<std::string>(), chinese[i].get<std::string>() + " / " + english[i].get<std::string>()})
        if (!result.contains(key)) result[key] = ids[i];
    return result;
}
Json species_data(const Path& root) {
    const auto names = filenames("DATA"); check_files(root, names, "数据");
    const auto text = read_text(root / L"lib" / wide(names[0])), stats_text = read_text(root / L"lib" / wide(names[1])), gender_text = read_text(root / L"lib" / wide(names[2]));
    const Json targets = id_records(function_block(text, "目标名称")), chinese = id_records(function_block(text, "目标中文名称")), english = plain_values(id_records(function_block(text, "目标英文名称")));
    Json stats = Json::object();
    for (const std::string stat : {"HP", "ATK", "DEF", "SPA", "SPD", "SPE"}) stats["取种族" + stat] = {{"default", -1}, {"values", id_records(function_block(stats_text, "取种族" + stat))}};
    const Json gender = {{"default", -1}, {"values", plain_values(id_records(function_block(gender_text, "取性别阈值")))}};
    const Json named = {{"target", targets}, {"zh", chinese}, {"en", english}, {"english_to_id", name_aliases(function_block(text, "英文名称查图鉴编号"))}, {"input_to_id", input_aliases(function_block(text, "目标宝可梦名称查图鉴编号"))}};
    const auto files = static_shims(root, names);
    write_json(root / L"python_data.json", {{"migration_version", 1}, {"runtime", runtime("frlg_data_runtime")}, {"files", files}, {"names", named}, {"stats", stats}, {"gender", gender}});
    auto result = summary("python_data", files); result["counts"] = {{"species", targets.size()}, {"stats", stats.size()}, {"gender", gender["values"].size()}}; return result;
}
Json string_int_map(const std::string& block, const std::string& variable) {
    const std::regex condition("^(?:IF|ELIF) \\$" + variable + R"(\s*==\s*(.+)$)"), quoted(R"("(?:\\.|[^"])*")");
    const auto rows = lines(block); Json result = Json::object();
    for (size_t i = 0; i + 1 < rows.size(); ++i) {
        const auto line = trim(rows[i]), next = trim(rows[i + 1]); std::smatch match;
        if (!next.starts_with("RETURN ") || !std::regex_match(line, match, condition)) continue;
        const std::string tests = match[1];
        for (std::sregex_iterator it(tests.begin(), tests.end(), quoted), end; it != end; ++it) {
            const auto key = scalar(it->str()).get<std::string>(); if (!result.contains(key)) result[key] = scalar(next.substr(7));
        }
    }
    return result;
}
Json int_string_map(const std::string& block, const std::string& variable) {
    const std::regex condition("^(?:IF|ELIF) \\$" + variable + R"(\s*==\s*(-?\d+)$)");
    const auto rows = lines(block); Json result = Json::object();
    for (size_t i = 0; i + 1 < rows.size(); ++i) {
        const auto line = trim(rows[i]), next = trim(rows[i + 1]); std::smatch match;
        if (next.starts_with("RETURN \"") && std::regex_match(line, match, condition) && !result.contains(match[1])) result[match[1]] = scalar(next.substr(7));
    }
    return result;
}
Json catalog(const Path& root) {
    const auto names = filenames("CATALOG"); check_files(root, names, "catalog ");
    const auto target = read_text(root / L"lib" / wide(names[0]));
    const std::vector<std::string> variables{"目标组合键表", "目标组合默认等级表", "目标组合最低等级表", "目标组合最高等级表", "目标组合出现率表", "目标组合计算方法表"};
    const std::vector<std::string> keys{"keys", "default_level", "min_level", "max_level", "rate", "method"};
    Json targets = Json::object(), source_variables = Json::object();
    for (size_t i = 0; i < variables.size(); ++i) { targets[keys[i]] = array(target, variables[i]); require(targets[keys[i]].size() == 2000, "FRLG 目标组合数组必须与 ECS 的 0..1999 查询范围一致"); source_variables[keys[i]] = variables[i]; }
    Json levels = Json::object();
    const auto rows = lines(function_block(target, "游戏角目标等级"));
    static const std::regex condition(R"(^(?:IF|ELIF) \$游戏版本 == (\d+) and \$目标全国图鉴编号 == (\d+)$)");
    for (size_t i = 0; i + 1 < rows.size(); ++i) { const auto line = trim(rows[i]), next = trim(rows[i + 1]); std::smatch match;
        if (next.starts_with("RETURN ") && std::regex_match(line, match, condition)) levels[match[1].str() + ':' + match[2].str()] = scalar(next.substr(7)); }
    targets["game_corner_levels"] = levels; targets["source_variables"] = source_variables;
    Json sections = Json::object();
    const std::vector<std::vector<std::string>> specs{{"versions", "规范化游戏版本", "游戏版本文本", "游戏版本名称", "游戏版本"},
        {"methods", "规范化遭遇方法", "宝可梦遭遇方法", "目标遭遇方法名称", "遭遇方法"}, {"locations", "规范化遭遇地点", "宝可梦遭遇地点", "目标遭遇地点名称", "遭遇地点"}};
    for (size_t i = 0; i < specs.size(); ++i) { const auto text = read_text(root / L"lib" / wide(names[i + 1])); const auto& spec = specs[i];
        sections[spec[0]] = {{"normalize", string_int_map(function_block(text, spec[1]), spec[2])}, {"names", int_string_map(function_block(text, spec[3]), spec[4])}}; }
    const auto files = static_shims(root, names); auto payload = sections;
    payload.update(Json{{"migration_version", 1}, {"runtime", runtime("frlg_catalog_runtime")}, {"files", files}, {"targets", targets}});
    write_json(root / L"python_catalog.json", payload);
    auto result = summary("python_catalog", files); result["counts"] = {{"target_combinations", 2000}, {"methods", sections["methods"]["normalize"].size()}, {"locations", sections["locations"]["normalize"].size()}}; return result;
}
Json text_tables(const Path& root) {
    const auto names = filenames("TEXT"); check_files(root, names, "文本");
    const auto text = read_text(root / L"lib" / wide(names[0])); Json tables = Json::object();
    for (const std::string name : {"性别文本", "性格文本", "反查算法文本", "雌性比例文本"}) {
        const auto block = function_block(text, name); const auto head = block.substr(0, block.find('\n'));
        const auto start = head.find('$') + 1, end = head.find(':', start);
        auto table = int_string_map(block, trim(head.substr(start, end - start)));
        require(!table.empty(), "FRLG 文本函数没有分支: " + name); tables[name] = table;
    }
    const auto files = static_shims(root, names);
    write_json(root / L"python_text.json", {{"migration_version", 1}, {"runtime", runtime("frlg_text_runtime")}, {"files", files}, {"tables", tables}});
    return summary("python_text", files);
}
Json wild_tables(const Path& root) {
    const auto names = filenames("WILD"); check_files(root, names, "野生遇敌");
    const auto text = read_text(root / L"lib" / wide(names[0])); const auto keys = array(text, "野生遇敌表键"); auto tables = Json::array();
    for (int i = 0; i < 9; ++i) tables.push_back(array(text, "野生遇敌槽打包表" + std::to_string(i)));
    require(keys.size() == 630, "FRLG 野生遇敌表数组尺寸与 ECS 查询边界不一致");
    for (size_t i = 0; i < tables.size(); ++i) require(tables[i].size() == (i < 8 ? 900 : 360), "FRLG 野生遇敌表数组尺寸与 ECS 查询边界不一致");
    const auto files = static_shims(root, names);
    write_json(root / L"python_wild_data.json", {{"migration_version", 1}, {"runtime", runtime("frlg_wild_data_runtime")}, {"files", files}, {"keys", keys}, {"packed_tables", tables}});
    auto result = summary("python_wild_data", files); result["counts"] = {{"keys", keys.size()}, {"tables", tables.size()}}; return result;
}
std::string stateful_declarations(const std::string& source) {
    std::vector<std::string> declarations;
    static const std::regex pattern(R"(^FUNC\s+([^\s(]+)(?:\(([^)]*)\))?)");
    for (const auto& line : lines(source)) { std::smatch match; if (!std::regex_search(line, match, pattern)) continue;
        std::vector<std::string> parameters; std::istringstream input(match[2]); std::string token;
        while (std::getline(input, token, ',')) if (!trim(token).empty()) parameters.push_back(trim(token));
        declarations.push_back("EXTERN FUNC " + match[1].str() + '(' + join(parameters, ", ") + "): INT FROM \"python:frlg_stateful\""); }
    return join(declarations, "\n");
}
std::string backup_original(const Path& root, const std::string& name) {
    const auto backup = root / L"lib/python_backup" / wide(name);
    if (std::filesystem::is_regular_file(backup)) return read_bytes(backup);
    const auto bytes = read_bytes(root / L"lib" / wide(name)); write_bytes(backup, bytes); return bytes;
}
Json stateful(const Path& root, bool bingo) {
    const auto names = filenames(bingo ? "BINGO" : "STATEFUL"); Json files = Json::object();
    for (const auto& name : names) {
        check_files(root, {name}, bingo ? "BINGO " : "状态计算");
        const auto bytes = backup_original(root, name), declarations = stateful_declarations(text_from_bytes(bytes));
        require(!declarations.empty(), bingo ? "BINGO 库没有可迁移函数" : "状态计算库没有可迁移函数: " + name);
        const auto module = bingo ? "frlg_bingo_runtime" : name.starts_with("25_") ? "frlg_vote_runtime" : "frlg_egg_reverse_runtime";
        const auto note = bingo ? std::string("# PYTHON_BINGO_MIGRATION_V1\n# 24_显示_BINGO.ecs 的计数、死区、稳定簇与文本输出已迁移到\n# runtime/python/frlg_planner/automation/frlg_bingo_runtime.py。\n# 原始 ECS 保存在 lib/python_backup/，用于逐函数差分。\n") :
            "# PYTHON_STATEFUL_MIGRATION_V1\n# 原 " + name + " 的跨函数状态与计算已迁移到 " + runtime(module) + "。\n# 本文件只保留同名 EXTERN 接口；原始 ECS 在 lib/python_backup/，用于逐函数差分。\n# 设备、识图、OCR、按键和等待仍由 ECS 流程调用。\n";
        write_text(root / L"lib" / wide(name), note + declarations + '\n');
        files[name] = file_info(bytes, name); files[name]["runtime"] = runtime(module); files[name]["functions"] = function_names(declarations);
    }
    if (bingo) {
        write_json(root / L"python_bingo.json", {{"migration_version", 1}, {"runtime", runtime("frlg_bingo_runtime")}, {"files", files}});
        return summary("python_bingo", files);
    }
    write_json(root / L"python_vote.json", {{"migration_version", 1}, {"files", {{names[0], files[names[0]]}}}});
    write_json(root / L"python_egg_reverse.json", {{"migration_version", 1}, {"files", {{names[1], files[names[1]]}}}});
    return {{"migration_version", 1}, {"files", files}, {"runtime", {{"25", runtime("frlg_vote_runtime")}, {"28", runtime("frlg_egg_reverse_runtime")}}}};
}
Json flow(const Path& root) {
    Json files = Json::object(); const auto specs = constants().at("PYTHON_FLOW_FILES");
    for (auto it = specs.begin(); it != specs.end(); ++it) {
        const auto name = it.key(); check_files(root, {name}, "混合流程");
        const auto bytes = backup_original(root, name), source = text_from_bytes(bytes); auto current = read_text(root / L"lib" / wide(name));
        std::vector<std::string> declarations;
        for (const auto& value : it.value()) {
            const auto function = value.get<std::string>();
            const auto block = function_block(source, function, "混合流程库缺少函数: " + name + '/');
            auto header = block.substr(0, block.find('\n')); header = "EXTERN " + header;
            header = std::regex_replace(header, std::regex(R"(\)\s*:\s*(INT|STRING)\s*$)"), "):$1 FROM \"python:frlg_flow\"");
            declarations.push_back(header);
            const auto existing = function_block(current, function, "混合流程函数替换失败: " + name + '/');
            current = replace(current, existing, header, 1);
        }
        write_text(root / L"lib" / wide(name), "# PYTHON_FLOW_MIGRATION_V1\n# 仅纯计算入口迁移到 runtime/python/frlg_planner/automation/frlg_flow_runtime.py。\n# 同文件中的按键、等待、OCR、识图和流程状态仍由 ECS 执行。\n" + current);
        files[name] = file_info(bytes, name); files[name]["runtime"] = runtime("frlg_flow_runtime"); files[name]["functions"] = function_names(join(declarations, "\n"));
    }
    write_json(root / L"python_flow.json", {{"migration_version", 1}, {"runtime", runtime("frlg_flow_runtime")}, {"files", files}});
    return summary("python_flow", files);
}
}
Json materialize_libraries(const Path& root, const std::vector<std::string>& stages) {
    Json result = Json::object();
    for (const auto& stage : stages) {
        if (stage == "seed_tables") result[stage] = seeds(root);
        else if (stage == "compute") result[stage] = compute(root);
        else if (stage == "data") result[stage] = species_data(root);
        else if (stage == "catalog") result[stage] = catalog(root);
        else if (stage == "text") result[stage] = text_tables(root);
        else if (stage == "wild_data") result[stage] = wild_tables(root);
        else if (stage == "stateful") result[stage] = stateful(root, false);
        else if (stage == "bingo") result[stage] = stateful(root, true);
        else if (stage == "flow") result[stage] = flow(root);
        else if (stage == "main_reverse") result[stage] = materialize_main_reverse(root);
        else if (stage == "ocr_names") result[stage] = materialize_ocr_names(root);
        else invalid("未知 FRLG 库转换阶段: " + stage);
    }
    return result;
}
Json materialize_libraries(const Json& params) {
    return materialize_libraries(Path(wide(params.at("directory").get<std::string>())), params.at("stages").get<std::vector<std::string>>());
}
}

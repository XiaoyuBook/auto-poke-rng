// Preserve the NX table's blank and repeated rows when generating ECS. The
// planner's deduplicated Seed index intentionally cannot represent these rows.
#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"
#include <optional>

namespace poke::frlg::project::detail {
namespace {
struct RawTable {
    std::vector<uint32_t> times;
    std::map<std::string, std::vector<std::optional<uint32_t>>> modes;
};
RawTable decode(const std::string& bytes) {
    size_t cursor = 0;
    const auto number = [&](size_t width) {
        uint32_t value = 0;
        for (size_t i = 0; i < width; ++i) value |= uint32_t(static_cast<unsigned char>(bytes[cursor++])) << (8 * i);
        return value;
    };
    require(bytes.size() >= 4, "Ten Lines NX Seed 二进制过短");
    const auto total = number(4);
    require(total > 0 && total <= 100000, "Ten Lines NX Seed 记录数异常：" + std::to_string(total));
    require(cursor + size_t(total) * 2 <= bytes.size(), "Ten Lines NX Seed raw time 区域不完整");
    RawTable result;
    for (uint32_t index = 0; index < total; ++index) result.times.push_back(number(2));
    while (cursor < bytes.size()) {
        const auto end = bytes.find('\0', cursor);
        require(end != std::string::npos, "Ten Lines NX Seed 模式名称未终止");
        const auto key = bytes.substr(cursor, end - cursor); cursor = end + 1;
        require(std::all_of(key.begin(), key.end(), [](unsigned char c) { return c < 128; }), "Ten Lines NX Seed 模式名称不是 ASCII");
        require(!key.empty() && !result.modes.contains(key), "Ten Lines NX Seed 模式名称无效或重复：" + ecs::repr(key));
        require(cursor + 4 <= bytes.size(), "Ten Lines NX Seed 模式 " + key + " 缺少记录数");
        const auto entries = number(4);
        require(entries == total, "Ten Lines NX Seed 模式 " + key + " 有 " + std::to_string(entries) + " 条，预期 " + std::to_string(total) + " 条");
        require(cursor + size_t(entries) * 3 <= bytes.size(), "Ten Lines NX Seed 模式 " + key + " 数据不完整");
        auto& values = result.modes[key];
        for (uint32_t index = 0; index < entries; ++index) {
            const auto seed = number(2), blank = number(1);
            require(blank <= 1, "Ten Lines NX Seed 模式 " + key + " 含未知无效标志 " + std::to_string(blank));
            values.push_back(blank ? std::nullopt : std::optional<uint32_t>(seed));
        }
    }
    require(!result.modes.empty(), "Ten Lines NX Seed 二进制不含任何模式"); return result;
}
const Json& seed_constants() { return project_resources().at("constants").at("tenlines_seed_updater"); }
void base_modes(const std::string& game, const RawTable& table) {
    std::vector<std::string> missing;
    for (const auto& mode : seed_constants().at("REQUIRED_BASE_MODES").at(game))
        if (!table.modes.contains(mode.get<std::string>())) missing.push_back(mode.get<std::string>());
    require(missing.empty(), "Ten Lines " + (game == "fr" ? std::string("FR") : std::string("LG")) + " NX 表缺少模式：" + join(missing, ", "));
}
std::wstring environment(const wchar_t* name) {
    auto size = GetEnvironmentVariableW(name, nullptr, 0);
    if (!size) return {};
    std::wstring result(size, L'\0'); size = GetEnvironmentVariableW(name, result.data(), size); result.resize(size); return result;
}
Path active_directory() {
    auto configured = environment(L"AUTO_POKE_FRLG_DATA");
    Path root;
    if (!configured.empty()) root = std::filesystem::absolute(Path(configured)).lexically_normal();
    else {
        configured = environment(L"LOCALAPPDATA");
        if (!configured.empty()) root = Path(configured) / L"auto-poke-rng/frlg";
        else root = Path(environment(L"USERPROFILE")) / L"AppData/Local/auto-poke-rng/frlg";
    }
    const auto active = (root / L"seed_tables" / L"current").lexically_normal();
    return std::filesystem::exists(active) ? active : Path();
}
Json verify_active(const Path& root) {
    const auto path = root / L"manifest.json";
    require(std::filesystem::is_regular_file(path), "Seed 表目录缺少 manifest.json：" + utf8(root.wstring()));
    Json manifest;
    try { manifest = Json::parse(read_text(path, false)); }
    catch (const std::exception& error) { throw Error("INVALID_ARGUMENT", "Seed 表清单无法读取：" + std::string(error.what())); }
    require(manifest.value("format_version", Json()) == 1, "Seed 表清单格式版本不受支持");
    const auto files = manifest.value("files", Json());
    require(files.is_object(), "Seed 表清单缺少文件指纹");
    for (const std::string key : {"FR_BINARY_NAME", "LG_BINARY_NAME", "FR_ECS_NAME", "LG_ECS_NAME"}) {
        const auto name = seed_constants().at(key).get<std::string>();
        const auto metadata = files.value(name, Json());
        require(metadata.is_object() && std::filesystem::is_regular_file(root / wide(name)), "Seed 表清单或目录缺少 " + name);
        const auto bytes = read_bytes(root / wide(name));
        require(metadata.value("sha256", Json()) == sha256(bytes) && metadata.value("size", Json()) == bytes.size(), "Seed 表文件校验失败：" + name);
    }
    const auto fr = decode(read_bytes(root / L"fr_eng_nx.bin")), lg = decode(read_bytes(root / L"lg_eng_nx.bin"));
    base_modes("fr", fr); base_modes("lg", lg);
    const auto games = manifest.value("games", Json());
    require(games.is_object(), "Seed 表清单缺少游戏记录数");
    require(games.value("fr", Json()).is_object() && games.value("lg", Json()).is_object(), "Seed 表清单游戏记录格式无效");
    require(games.at("fr").value("record_count", Json()) == fr.times.size(), "火红 Seed 表记录数与清单不一致");
    require(games.at("lg").value("record_count", Json()) == lg.times.size(), "叶绿 Seed 表记录数与清单不一致");
    return manifest;
}
std::string legacy_mode3(std::string text, const std::string& chinese) {
    if (!boost::regex_search(text, pattern("^#\\s+3\\s*=\\s*stereo_r_a\\s*$"))) return text;
    const auto variable = "$Seed_HEX_" + chinese + "_m3";
    boost::smatch match;
    require(boost::regex_search(text, match, pattern("^" + quoted_regex(variable) + " = \\[([^\\r\\n]*)\\]")), chinese + "旧模式3缺少Seed数组，不能安全转换");
    const auto values = Json::parse("[" + match[1].str() + "]");
    require(!values.empty() && std::all_of(values.begin(), values.end(), [](const Json& value) { return value.is_string(); }), chinese + "旧模式3的Seed数组无效");
    text.replace(match.position(), match.length(), variable + " = [" + join(std::vector<std::string>(values.size(), "\"\""), ",") + "]");
    return replace(std::move(text), "3 = stereo_r_a", "3 = stereo_h_start");
}
std::string encode_ecs(const std::string& text) { return "\xef\xbb\xbf" + replace(text_from_bytes(text, false), "\n", "\r\n"); }
std::string render(const std::string& game, const RawTable& table, const std::string& fingerprint, const std::string& date) {
    base_modes(game, table);
    const std::string chinese = game == "fr" ? "火红" : "叶绿";
    const auto filename = seed_constants().at(game == "fr" ? "FR_ECS_NAME" : "LG_ECS_NAME").get<std::string>();
    const auto maximum = std::to_string(table.times.size() - 1);
    const auto names = seed_constants().at("CANONICAL_NX_ENGLISH_MODES").get<std::vector<std::string>>();
    std::vector<std::string> output{"# ==================================================", "# lib/" + filename,
        "# 由火叶全自动乱数工具根据 Ten Lines 官方 NX 二进制表生成", "# 转换时间：" + date, "# Ten Lines 二进制 SHA-256：" + fingerprint,
        "#", "# 适用：" + chinese + " / " + game + "_nx / NX", "#", "# Seed模式："};
    for (size_t i = 0; i < names.size(); ++i) output.push_back("#   " + std::to_string(i) + " = " + names[i]);
    for (const auto& line : std::vector<std::string>{"#", "# Ten Lines / NX 显示MS换算：", "#   seedTime = rawTime + 5737",
        "#   MS = floor(seedTime * 548625 / 524288)", "#   NX2 = NX - 750ms", "#",
        "# 数据来源：" + seed_constants().at("SEED_BASE_URL").get<std::string>() + "/" + game + "_eng_nx.bin (" + (game == "fr" ? "FireRed" : "LeafGreen") + ")",
        "# ==================================================", "", "FUNC 取Seed最大索引_" + chinese + "(): INT", "    RETURN " + maximum, "ENDFUNC", ""}) output.push_back(line);
    for (const bool ms : {true, false}) {
        const auto variable = "$Seed_" + std::string(ms ? "MS_" : "Raw_") + chinese; std::vector<std::string> values;
        for (const auto time : table.times) values.push_back(std::to_string(ms ? ((uint64_t(time) + 5737) * 548625) / 524288 : time));
        for (const auto& line : std::vector<std::string>{variable + " = [" + join(values, ",") + "]", "",
            "FUNC 取" + std::string(ms ? "MS_" : "RawTime_") + chinese + "($idx: INT): INT", "    IF $idx < 0 or $idx > " + maximum,
            "        RETURN -1", "    ENDIF", "    RETURN " + variable + "[$idx]", "ENDFUNC", ""}) output.push_back(line);
    }
    for (size_t i = 0; i < names.size(); ++i) {
        const auto key = i >= 4 ? names[i].substr(0, names[i].find("_blackout")) : names[i];
        const auto found = table.modes.find(key); std::vector<std::string> values;
        for (size_t j = 0; j < table.times.size(); ++j) {
            if (found == table.modes.end() || !found->second[j]) values.push_back("\"\"");
            else values.push_back('"' + hex((*found->second[j] + (i >= 4 ? 65536 - 36 : 0)) & 0xffff, 4) + '"');
        }
        output.push_back("# mode " + std::to_string(i) + " = " + names[i]);
        output.push_back("$Seed_HEX_" + chinese + "_m" + std::to_string(i) + " = [" + join(values, ",") + "]");
    }
    for (const auto& line : std::vector<std::string>{"", "FUNC 取SeedHEX_" + chinese + "($idx: INT, $mode: INT): STRING",
        "    IF $idx < 0 or $idx > " + maximum, "        RETURN \"\"", "    ENDIF"}) output.push_back(line);
    for (size_t i = 0; i < names.size(); ++i) {
        output.push_back(std::string(i ? "    ELIF" : "    IF") + " $mode == " + std::to_string(i));
        output.push_back("        RETURN $Seed_HEX_" + chinese + "_m" + std::to_string(i) + "[$idx]");
    }
    for (const std::string line : {"    ENDIF", "    RETURN \"\"", "ENDFUNC", ""}) output.push_back(line);
    return join(output, "\n");
}
std::string japanese_table(const Path& path, const std::string& game, const std::string& chinese) {
    auto text = read_text(path);
    if (boost::regex_search(text, pattern("^# mode 10 = japanese_mono_h_a$"))) return text;
    const auto filename = game + "_jpn_nx.bin";
    const auto table = decode(read_bytes(Path(wide(data().path())) / wide(filename)));
    require(table.modes.contains("mono_h_a"), "日版 Seed 表缺少 mono_h_a: " + filename);
    const auto& values = table.modes.at("mono_h_a"); boost::smatch match;
    require(boost::regex_search(text, match, pattern("^FUNC 取Seed最大索引_" + chinese + "\\(\\): INT\\n    RETURN (\\d+)$")) &&
        std::stoull(match[1]) == values.size() - 1, chinese + "日版 Seed 表长度与 2.0 时间表不一致");
    std::vector<std::string> encoded;
    for (const auto& value : values) encoded.push_back(value ? '"' + hex(*value, 4) + '"' : "\"\"");
    const auto anchor = "\nFUNC 取SeedHEX_" + chinese + "($idx: INT, $mode: INT): STRING\n";
    text = once(std::move(text), anchor, "\n# mode 10 = japanese_mono_h_a（临时日版御三家）\n$Seed_HEX_" + chinese + "_m10 = [" + join(encoded, ",") + "]\n" + anchor,
        chinese + " Seed 表缺少唯一的取SeedHEX入口");
    const auto mode = "    ELIF $mode == 9\n        RETURN $Seed_HEX_" + chinese + "_m9[$idx]";
    return once(std::move(text), mode, mode + "\n    ELIF $mode == 10\n        RETURN $Seed_HEX_" + chinese + "_m10[$idx]", chinese + " Seed 表缺少模式9入口");
}
}
Json apply_seed_tables(const Path& root, bool japanese) {
    const auto active = active_directory(); Json result;
    const auto library = root / L"lib";
    if (active.empty()) {
        bool changed = false;
        for (const auto& [name, chinese] : std::vector<std::pair<std::string, std::string>>{{"02_Seed表_火红_NX.ecs", "火红"}, {"03_Seed表_叶绿_NX.ecs", "叶绿"}}) {
            const auto path = library / wide(name);
            if (!std::filesystem::is_regular_file(path)) continue;
            const auto original = read_text(path), configured = legacy_mode3(original, chinese);
            if (configured != original) { write_bytes(path, encode_ecs(configured)); changed = true; }
        }
        if (changed) result = {{"mode3_mapping_upgraded", true}};
    } else {
        const auto manifest = verify_active(active);
        require(std::filesystem::is_directory(library), "EasyCon 工程缺少 lib 目录：" + utf8(library.wstring()));
        Json files = Json::object();
        for (const std::string game : {"fr", "lg"}) {
            const auto name = seed_constants().at(game == "fr" ? "FR_ECS_NAME" : "LG_ECS_NAME").get<std::string>();
            const auto path = library / wide(name);
            if (manifest.value("updater_version", Json()) == seed_constants().at("UPDATER_VERSION")) write_bytes(path, read_bytes(active / wide(name)));
            else {
                const auto bytes = read_bytes(active / wide(game + "_eng_nx.bin"));
                write_bytes(path, encode_ecs(render(game, decode(bytes), sha256(bytes), ecs::python_string(manifest.value("generated_at_utc", Json(""))))));
            }
            const auto bytes = read_bytes(path); files[name] = {{"sha256", sha256(bytes)}, {"size", bytes.size()}};
        }
        result = {{"directory", utf8(active.wstring())}, {"source_fingerprint", manifest.at("source_fingerprint")}, {"files", files}};
    }
    if (japanese) {
        Json tables;
        for (const std::string game : {"fr", "lg"}) {
            const auto name = game == "fr" ? "02_Seed表_火红_NX.ecs" : "03_Seed表_叶绿_NX.ecs";
            const auto text = japanese_table(library / wide(name), game, game == "fr" ? "火红" : "叶绿");
            write_text(library / wide(name), text);
            tables[game] = {{"mode", 10}, {"source", "bundled " + game + "_jpn_nx.bin"}, {"sha256", sha256(text)}};
        }
        if (result.is_null()) result = Json::object();
        result["temporary_japanese_mode10"] = tables;
    }
    return result;
}
}

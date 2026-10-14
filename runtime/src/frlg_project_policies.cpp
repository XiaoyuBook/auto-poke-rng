// Application policies ported from the four preserved FRLG fixes. The ECS
// fragments are pinned data; project adaptation and execution remain native.
#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"

namespace poke::frlg::project::detail {
namespace {
const Json& policies() {
    static const auto value = Json::parse(read_bytes(Path(wide(data().path())) / L"local-policies.json"));
    return value;
}
std::string patch(std::string text, const Json& rule, const std::string& prefix) {
    const auto old = rule.at("old").get<std::string>();
    require(count(text, old) == rule.at("count").get<size_t>(), prefix + rule.at("description").get<std::string>());
    return replace(std::move(text), old, rule.at("new").get<std::string>());
}
}
std::string bingo_policy(std::string source) {
    if (source.find("# GUI_BINGO_OBSERVATIONS_V1") != std::string::npos) return source;
    const auto start = source.find("FUNC 执行自动校准与等待更新(): INT");
    const auto end = source.find("ENDFUNC", start);
    require(start != std::string::npos && end != std::string::npos, "substring not found");
    auto block = source.substr(start, end + 7 - start);
    const auto& recipe = policies().at("bingo");
    for (const auto& rule : recipe.at("patches")) if (rule.at("target") == "block")
        block = patch(std::move(block), rule, "BINGO 展示策略缺少唯一接入点: ");
    source.replace(start, end + 7 - start, block);
    for (const auto& rule : recipe.at("patches")) if (rule.at("target") == "source")
        source = patch(std::move(source), rule, "BINGO 展示策略缺少唯一接入点: ");
    return recipe.at("declarations").get<std::string>() + source + recipe.at("helper").get<std::string>();
}
void summary_shiny_actions(const Path& main) {
    auto text = read_text(main);
    const std::string attempt = "        $本轮流程结果 = 执行RNG启动与目标获取()", reset = "        CALL 清空最近出闪检测\n";
    require(count(text, attempt) == 1, "火叶模板缺少唯一目标获取入口，无法重置能力页出闪证据");
    if (text.find(reset + attempt) == std::string::npos) text = replace(std::move(text), attempt, reset + attempt, 1);
    const std::string shiny = "    IF $道具乱数模式 == 0 and @出闪 >= $识图阈值\n";
    require(count(text, shiny) == 2, "火叶模板缺少已审计的普通／日版能力页出闪入口");
    text = replace(std::move(text), shiny, shiny + "        CALL 处理能力页出闪\n");
    text += "\n\nFUNC 处理能力页出闪\n"
        "    IF 读取最近出闪检测结果() != 1 or 读取最近出闪检测图鉴编号() != $目标全国图鉴编号\n"
        "        $能力页出闪记录 = 记录最近出闪检测($目标全国图鉴编号)\n"
        "        $能力页闪光策略 = 应用普通闪光策略($目标全国图鉴编号)\n";
    for (const auto* name : {"记录图鉴目标出闪", "保存目标出闪预校准"})
        if (text.find(std::string("\nFUNC ") + name + '\n') != std::string::npos)
            text += std::string("        CALL ") + name + '\n';
    text += "    ENDIF\nENDFUNC\n";
    // The preserved adapter deliberately writes the final main file with LF.
    write_bytes(main, text);
}
void shiny_policy(const Path& main, const Json& plan) {
    if (!wild(plan)) return;
    const auto root = main.parent_path();
    const std::map<std::string, Path> paths{{"summary", main},
        {"wild", root / L"lib" / wide("17_获取_野生目标.ecs")},
        {"capture", root / L"lib" / wide("18_获取_抓捕流程.ecs")},
        {"detector", root / L"lib" / wide("20_识图_抓捕对象名称识别.ecs")}};
    std::map<std::string, std::string> texts;
    for (const auto& [key, path] : paths) texts[key] = read_text(path);
    const auto& recipe = policies().at("shiny");
    texts["detector"] += recipe.at("append").at("detector").get<std::string>();
    for (const auto& rule : recipe.at("patches")) {
        const auto key = rule.at("target").get<std::string>();
        texts[key] = patch(std::move(texts[key]), rule, "火叶闪光策略缺少已审计的");
    }
    auto& capture = texts["capture"];
    const auto regex = pattern("^( +)\\$记录出闪检测结果 = 记录最近出闪检测\\(\\$目标全国图鉴编号\\)$");
    std::string next; size_t cursor = 0, total = 0;
    for (auto it = boost::sregex_iterator(capture.begin(), capture.end(), regex); it != boost::sregex_iterator(); ++it) {
        const auto position = static_cast<size_t>(it->position());
        next.append(capture, cursor, position - cursor); next += it->str();
        const auto indent = (*it)[1].str();
        for (const auto* line : {"IF 应用普通闪光策略($目标全国图鉴编号) == 2", "    RETURN -1", "ENDIF",
                "$出闪后继续抓捕 = 普通闪光继续抓捕($目标全国图鉴编号, $出闪后继续抓捕)"})
            next += '\n' + indent + line;
        cursor = position + it->length(); ++total;
    }
    require(total == 3, "火叶闪光策略缺少已审计的抓捕时差检测入口");
    capture = next + capture.substr(cursor);
    if (!boost::regex_search(capture, pattern("^\\$对面状态\\s*="))) capture = "$对面状态 = 1\n" + capture;
    texts["summary"] += recipe.at("append").at("summary").get<std::string>();
    const auto manifest_path = root / L"plan.json";
    auto manifest = Json::parse(read_text(manifest_path));
    Json hashes = Json::object();
    for (const auto& [key, path] : paths) hashes[utf8(path.lexically_relative(root).generic_wstring())] = sha256(texts.at(key));
    manifest["runtime_overrides"]["non_target_shiny"] = {{"policy", "GUI_NON_TARGET_SHINY_POLICY_V2"},
        {"origin", "application_authored"}, {"files", hashes}};
    for (const auto& [key, path] : paths) write_bytes(path, texts.at(key));
    write_bytes(manifest_path, manifest.dump(2) + '\n');
}
}

#include "bdsp_scripts.hpp"
#include <boost/regex.hpp>

namespace poke::automation {
namespace {
const boost::regex& parameter_regex() {
    // Consume complete UTF-8 codepoints in the negative Unicode whitespace
    // class. Value/comment dot matches every character except LF, as in Python.
    // Named captures are unnecessary; four ordered groups mirror the oracle.
    static const auto actual = [] {
        const auto& space = ecs::regex_classes().first;
        const std::string point = "(?:[\\x00-\\x7f]|[\\xc2-\\xdf][\\x80-\\xbf]|[\\xe0-\\xef][\\x80-\\xbf]{2}|[\\xf0-\\xf4][\\x80-\\xbf]{3})";
        return boost::regex("\\A(" + space + "*)(_(?:(?!(?:" + space + "|=))" + point + ")+)" + space + "*=" + space + "*([^\\n]*?)(" + space + "+#[^\\n]*)?(?=\\n?\\z)", boost::regex::perl);
    }();
    return actual;
}
std::string stripped(const std::string& text) { return ecs::encode_utf8(ecs::trim(ecs::codepoints(text))); }
bool integer_text(const std::string& text) {
    const auto value = ecs::trim(ecs::codepoints(text)); size_t start = 0;
    if (!value.empty() && (value[0] == '+' || value[0] == '-')) ++start;
    if (start == value.size()) return false;
    for (size_t i = start; i < value.size(); ++i) if (ecs::decimal(value[i]) < 0) return false;
    return true;
}
void require_parameter(const Json& script, const std::string& name) {
    for (const auto& item : script_parameters(script.at("text"))) if (item.at("name") == name) return;
    throw Error("AutoScriptError", script.at("path").get<std::string>() + " 缺少必需参数 " + name);
}
}
bool starter_species(const Json& species) { return species == 387 || species == 390 || species == 393; }
bool roamer_species(const Json& species) { return species == 481 || species == 488; }
Json script_parameters(const std::string& text) {
    Json result = Json::array(); size_t index = 0;
    for (const auto& line : ecs::split_lines(text)) {
        boost::smatch match;
        if (boost::regex_search(line, match, parameter_regex())) {
            auto points = ecs::codepoints(match[3]); while (!points.empty() && ecs::whitespace(points.back())) points.pop_back();
            const auto value = ecs::encode_utf8(points); auto comment = stripped(match[4]);
            if (comment.starts_with('#')) comment = stripped(comment.substr(1));
            result.push_back({{"name", match[2].str()}, {"value", value}, {"default", value}, {"required", value == "填入这里"},
                {"is_integer", integer_text(value)}, {"comment", comment}, {"line_index", index}});
        }
        ++index;
    }
    return result;
}
std::string apply_script_parameters(const std::string& text, const Json& values) {
    std::string result;
    for (const auto& line : ecs::split_lines(text, true)) {
        auto body = line; std::string newline;
        if (body.ends_with("\r\n")) { body.resize(body.size()-2); newline = "\r\n"; }
        else if (body.ends_with('\n')) { body.pop_back(); newline = "\n"; }
        boost::smatch match;
        if (boost::regex_search(body, match, parameter_regex()) && values.contains(match[2].str()))
            result += match[1].str() + match[2].str() + " = " + ecs::python_string(values.at(match[2].str())) + match[4].str() + newline;
        else result += line;
    }
    return result;
}
std::string replace_script_parameter(const std::string& text, const std::string& name, const ecs::Integer& value) {
    for (const auto& item : script_parameters(text)) if (item.at("name") == name)
        return apply_script_parameters(text, {{name, ecs::integer_value(value)}});
    throw Error("AutoScriptError", "脚本缺少必需参数 " + name);
}
std::string prepare_teleport_script(const std::string& text, const ecs::Integer& slot, const Json& species) {
    return roamer_species(species) ? replace_script_parameter(text, teleport_parameter, slot) : text;
}
Json optional_script_integer(const Json& script, const std::string& name) {
    for (const auto& item : script_parameters(script.at("text"))) if (item.at("name") == name) {
        if (!item.at("is_integer").get<bool>()) throw Error("AutoScriptError", script.at("path").get<std::string>() + " 必需参数 " + name + " 必须是固定数字");
        return ecs::integer_value(ecs::parse_integer(ecs::codepoints(item.at("value"))));
    }
    return nullptr;
}
ecs::Integer advance_script_offset(const std::string& text) {
    static const boost::regex pattern("_目标帧数" + ecs::regex_classes().first + "*-" + ecs::regex_classes().first + "*(" + ecs::regex_classes().second + "+)");
    boost::smatch match; return boost::regex_search(text, match, pattern) ? ecs::parse_integer(ecs::codepoints(match[1])) : ecs::Integer(0);
}
std::string zero_underground_advance(const std::string& text) {
    static const boost::regex pattern("(\\$地下过帧" + ecs::regex_classes().first + "*=" + ecs::regex_classes().first + "*)-?" + ecs::regex_classes().second + "+");
    return boost::regex_replace(text, pattern, "${1}0");
}
void validate_static_scripts(const Json& scripts, const Json& options) {
    const auto advance = scripts.value("advance", Json(nullptr)), hit = scripts.value("hit", Json(nullptr));
    if (advance.is_null()) throw Error("AutoScriptError", "请选择过帧脚本");
    if (hit.is_null()) throw Error("AutoScriptError", "请选择撞闪脚本");
    require_parameter(advance, advance_parameter); optional_script_integer(hit, hit_parameter);
    if (roamer_species(options.value("target_species", Json(nullptr)))) {
        if (optional_script_integer(hit, teleport_parameter).is_null())
            throw Error("AutoScriptError", hit.at("path").get<std::string>() + " 缺少必需参数 " + teleport_parameter);
    }
    if (options.value("escape_continue", false)) {
        const auto threshold = options.value("shiny_threshold_seconds", Json(nullptr));
        if (threshold.is_null() || !(threshold.get<double>() > 0)) throw Error("AutoScriptError", "启用逃跑续搜后必须将闪光阈值设置为大于 0");
        if (scripts.value("escape", Json(nullptr)).is_null()) throw Error("AutoScriptError", "启用逃跑续搜后必须选择逃跑脚本");
    }
}
}

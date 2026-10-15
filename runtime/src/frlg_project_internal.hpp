#pragma once
#include "frlg_project.hpp"
#include "ecs_value.hpp"
#include <algorithm>
#include <array>
#include <boost/regex.hpp>
#include <set>

namespace poke::frlg::project::detail {
const Json& project_resources();
std::string upgrade_common_entry(std::string text);
std::string upgrade_common_library(std::string text);
Json apply_seed_tables(const Path& root, bool japanese);
std::string mode3_mapping(std::string text);
Json execution_options(const Json& payload, const Json& plan);
void finalize_project(const Path& main, const Json& plan, const Json& payload);
std::string bingo_policy(std::string source);
void summary_shiny_actions(const Path& main);
void shiny_policy(const Path& main, const Json& plan);
void calibration_v2(const Path& main, const Json& plan, const Json& options, const Path& store);
inline void require(bool value, const std::string& message) {
    if (!value) throw Error("INVALID_ARGUMENT", message);
}
inline size_t count(const std::string& text, const std::string& needle) {
    size_t result = 0, cursor = 0;
    while ((cursor = text.find(needle, cursor)) != std::string::npos) { ++result; cursor += needle.size(); }
    return result;
}
inline std::string rstrip(const std::string& text) {
    auto points = ecs::codepoints(text);
    while (!points.empty() && ecs::whitespace(points.back())) points.pop_back();
    return ecs::encode_utf8(points);
}
inline std::string constant(const std::string& key, const std::string& module = "easycon118") {
    return constants(module).at(key).get<std::string>();
}
inline const Json& literal(const std::string& key, const std::string& module = "easycon118") {
    return resources().at("modules").at(module).at("literals").at(key);
}
inline std::string asset(const std::string& key, const std::string& module = "easycon118") {
    return resources().at("texts").at(module + "/" + key).get<std::string>();
}
inline std::string once(std::string text, const std::string& old, const std::string& value, const std::string& message) {
    require(count(text, old) == 1, message);
    return replace(std::move(text), old, value, 1);
}
inline std::string quoted_regex(const std::string& text) {
    std::string result;
    for (const char c : text) { if (std::string(R"(\.^$|()[]{}*+?)").find(c) != std::string::npos) result += '\\'; result += c; }
    return result;
}
inline boost::regex pattern(const std::string& text) {
    // Python's Unicode whitespace is broader than the locale-dependent \s
    // class. Reuse the already frozen ECS character classification.
    static const auto whitespace = [] {
        std::string result = "(?:[\\x09-\\x0d\\x1c-\\x20]";
        for (char32_t value = 0x80; value <= 0x10ffff; ++value)
            if (ecs::whitespace(value)) result += "|" + ecs::encode_utf8(std::u32string(1, value));
        return result + ")";
    }();
    return boost::regex(replace(replace(text, "[\\s\\S]", "(?s:.)"), "\\s", whitespace), boost::regex::perl | boost::regex::no_mod_s);
}
inline std::pair<std::string, size_t> substitute(const std::string& text, const std::string& expression,
                                               const std::string& value, size_t limit = SIZE_MAX) {
    const auto regex = pattern(expression);
    std::string result; size_t cursor = 0, total = 0;
    for (auto it = boost::sregex_iterator(text.begin(), text.end(), regex); it != boost::sregex_iterator() && total < limit; ++it) {
        const auto position = static_cast<size_t>(it->position());
        result.append(text, cursor, position - cursor); result += value;
        cursor = position + it->length(); ++total;
    }
    return {result + text.substr(cursor), total};
}
inline std::string ecs_literal(const Json& value) {
    if (value.is_string()) return '"' + replace(replace(value.get<std::string>(), "\\", "\\\\"), "\"", "\\\"") + '"';
    if (value.is_boolean()) return value.get<bool>() ? "1" : "0";
    if (value.is_array()) {
        std::vector<std::string> items; for (const auto& item : value) items.push_back(ecs_literal(item));
        return "[" + join(items, ",") + "]";
    }
    return ecs::python_string(value);
}
inline std::string assignments(std::string text, const Json& values, const std::set<std::string>& optional = {}) {
    for (auto it = values.begin(); it != values.end(); ++it) {
        auto [updated, total] = substitute(text, "^\\s*\\$" + quoted_regex(it.key()) + "\\s*=\\s*[^\\n]*$",
                                          "$" + it.key() + " = " + ecs_literal(it.value()));
        require(total == 1 || (total == 0 && optional.contains(it.key())),
                "2.0 模板字段 $" + it.key() + " 应出现 1 次，实际为 " + std::to_string(total) + " 次");
        text = std::move(updated);
    }
    return text;
}
inline std::string signature_block(const std::string& text, const std::string& signature) {
    require(count(text, signature) == 1, "2.0 模板缺少唯一函数: " + signature);
    const auto start = text.find(signature), end = text.find("\nENDFUNC", start);
    require(end != std::string::npos, "substring not found");
    return text.substr(start, end + 8 - start);
}
inline bool wild(const Json& plan) {
    auto method = plan.at("request").value("method", std::string());
    if (method.empty()) method = plan.at("target").at("method").get<std::string>();
    return ecs::encode_utf8(ecs::lower(ecs::codepoints(method))).find("wild") != std::string::npos;
}
}

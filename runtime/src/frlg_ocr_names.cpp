#include "frlg_ocr_names.hpp"
#include "ecs_value.hpp"
#include "script_diagnostics.hpp"
#include <rapidfuzz/distance/Levenshtein.hpp>
#include <algorithm>
#include <fstream>
#include <limits>
#include <optional>
#include <set>
#include <sstream>

namespace poke::frlg {
namespace {
using Text = std::u32string;
using View = std::u32string_view;
using Counts = std::map<char32_t, int>;
using OrderedJson = nlohmann::ordered_json;

std::string type_name(const Json& value) {
    return value.is_null() ? "NoneType" : value.is_boolean() ? "bool" : value.is_string() ? "str" :
        value.is_array() ? "list" : value.is_object() ? "dict" : value.is_number_integer() ? "int" : "float";
}
[[noreturn]] void json_error(const std::string& message, const std::string& text, size_t byte) {
    const auto prefix = ecs::codepoints(text.substr(0, std::min(byte, text.size())));
    size_t line = 1, column = 1;
    for (auto c : prefix) { if (c == '\n') { ++line; column = 1; } else ++column; }
    throw Error("JSONDecodeError", message + ": line " + std::to_string(line) + " column " +
        std::to_string(column) + " (char " + std::to_string(prefix.size()) + ")");
}
std::vector<Text> read_names(const std::filesystem::path& path) {
    std::ifstream file(path, std::ios::binary);
    if (!file) throw Error("OSError", "无法读取 OCR 名称快照: " + utf8(path.wstring()));
    const std::string text((std::istreambuf_iterator<char>(file)), {});
    if (text.starts_with("\xef\xbb\xbf")) json_error("Unexpected UTF-8 BOM (decode using utf-8-sig)", text, 0);
    OrderedJson payload;
    // ordered_json preserves Python dict insertion order for legacy snapshots
    // whose names field is an iterable object. The library owns JSON parsing.
    std::istringstream stream(text);
    try { stream >> payload; }
    catch (const OrderedJson::parse_error& error) {
        const std::string message = error.what();
        const auto byte = std::min(error.byte - 1, text.size());
        if (message.find("expected string literal") != message.npos)
            json_error("Expecting property name enclosed in double quotes", text, byte);
        if (message.find("expected ':'") != message.npos) json_error("Expecting ':' delimiter", text, byte);
        if (message.find("expected ','") != message.npos) json_error("Expecting ',' delimiter", text, byte);
        json_error("Expecting value", text, byte);
    }
    stream >> std::ws;
    if (!stream.eof()) json_error("Extra data", text, static_cast<size_t>(stream.tellg()));
    if (!payload.is_object()) throw Error("AttributeError", "'" + type_name(payload) + "' object has no attribute 'get'");
    const Json version = payload.value("migration_version", OrderedJson());
    if (!(version == 1 || version == true)) throw Error("ValueError", "OCR 名称迁移版本不受支持");
    if (!payload.contains("names")) throw Error("KeyError", "'names'");
    const auto& source = payload.at("names");
    if (!ecs::truth(Json(source))) throw Error("ValueError", "OCR 名称数据库无效");
    OrderedJson sequence = OrderedJson::array();
    if (source.is_array()) sequence = source;
    else if (source.is_string()) for (auto c : ecs::codepoints(source.get<std::string>())) sequence.push_back(ecs::encode_utf8(Text(1, c)));
    else if (source.is_object()) for (auto it = source.begin(); it != source.end(); ++it) sequence.push_back(it.key());
    else throw Error("TypeError", "object of type '" + type_name(source) + "' has no len()");
    if (sequence.size() > 1000) throw Error("ValueError", "OCR 名称数据库无效");
    std::vector<Text> result;
    std::set<Text> seen;
    for (const auto& value : sequence) {
        if (!value.is_string()) throw Error("ValueError", "OCR 名称数据库无效");
        const auto name = ecs::codepoints(value.get<std::string>());
        if (name.empty() || name.size() > 31) throw Error("ValueError", "OCR 名称数据库无效");
        if (seen.insert(name).second) result.push_back(name);
    }
    return result;
}
Counts counts(View value) { Counts out; for (auto c : value) ++out[c]; return out; }
std::set<std::pair<char32_t, char32_t>> grams(View value) {
    std::set<std::pair<char32_t, char32_t>> result;
    for (size_t i = 1; i < value.size(); ++i) result.emplace(value[i-1], value[i]);
    return result;
}
Text clean(View text) { Text out; for (auto c : text) if (View(U"-.' WZ").find(c) == View::npos) out += c; return out; }
int base_score(View raw, View name) {
    size_t common = 0;
    while (common < std::min(raw.size(), name.size()) && raw[common] == name[common]) ++common;
    int score = std::abs(int(raw.size()) - int(name.size())) * 60;
    if (!raw.empty() && !name.empty()) score += raw[0] == name[0] ? -80 : 80;
    if (common >= 2) score -= 90;
    if (common >= 3) score -= 60;
    score -= int(common) * 70;
    if (common == name.size()) { score -= 180; if (name.size() <= 4) score -= 120; }
    if (raw.find(name) != View::npos) score -= 140;
    if (clean(raw).find(clean(name)) != Text::npos) score -= 420;
    return score;
}
int candidate_score(View raw, View name) {
    int score = int(rapidfuzz::levenshtein_distance(raw, name)) * 1000 + base_score(raw, name);
    if (raw.size() > 1 && name.size() > 1) {
        const auto tail = rapidfuzz::levenshtein_distance(raw.substr(1), name.substr(1));
        score -= tail <= 1 ? 180 : tail <= 2 ? 90 : 0;
    }
    return score;
}
Text alias(View raw) {
    static const std::set<Text> female{U"NIDORANXR", U"NIDORANL", U"NIDORANO", U"NIDORANA", U"NIDORANQ", U"NIDORAN♀"};
    static const std::set<Text> male{U"NIDORAN", U"NIDORANZ", U"NIDORANWA", U"NIDORANX", U"NIDORAN♂"};
    if (female.contains(Text(raw))) return U"NIDORAN♀";
    if (male.contains(Text(raw))) return U"NIDORAN♂";
    return raw == U"|SATUQ|HATU|HNATUY|" ? U"XATU" : U"";
}
class Names {
    std::vector<Text> names_;
    std::set<Text> exact_;
    std::map<size_t, std::set<int>> lengths_;
    std::map<std::pair<char32_t, char32_t>, std::set<int>> grams_;
    std::vector<Counts> counts_;
    std::vector<Text> choices_;
    std::optional<std::set<Text>> allowed_;
    Json context_ = {{"enabled", false}, {"reason", "not_configured"}};
    ScriptCallbacks tables_;
    bool has_tables_;
    Emit diagnostic_;
    void emit(const Json& event) const { if (diagnostic_) diagnostic_(event); }
public:
    Names(const std::filesystem::path& root, ScriptCallbacks tables, Emit diagnostic)
        : names_(read_names(root / L"python_ocr_names.json")), tables_(std::move(tables)),
          has_tables_(std::filesystem::is_regular_file(root / L"python_data.json") && std::filesystem::is_regular_file(root / L"python_wild_data.json")),
          diagnostic_(std::move(diagnostic)) {
        for (size_t i = 0; i < names_.size(); ++i) {
            const auto& name = names_[i];
            exact_.insert(name); lengths_[name.size()].insert(int(i)); counts_.push_back(counts(name));
            for (const auto& gram : grams(name)) grams_[gram].insert(int(i));
        }
    }
    int begin() { choices_.clear(); return 1; }
    int size() const { return int(choices_.size()); }
    int enabled() const { return allowed_.has_value(); }
    std::string choice(const Json& value) const {
        const auto index = value.is_string() ? ecs::parse_integer(ecs::codepoints(value.get<std::string>())) : ecs::integer(value);
        return index >= 0 && index < choices_.size() ? ecs::encode_utf8(choices_[index.convert_to<size_t>()]) : "";
    }
    int scope(const Json& args) {
        begin(); allowed_.reset();
        context_ = {{"game", args.at(0)}, {"encounterType", args.at(1)}, {"method", args.at(2)}, {"location", args.at(3)}, {"enabled", false}};
        if (args.at(1) != 2) context_["reason"] = "not_wild";
        else if (!has_tables_) context_["reason"] = "tables_unavailable";
        else {
            const int table = tables_.at("查找野生遇敌表索引")(Json::array({args[0], args[2], args[3]})).get<int>();
            std::set<int> slots, species;
            for (int value = 0; value < 100; ++value) slots.insert(tables_.at("野生遇敌槽编号")(Json::array({args[2], value})).get<int>());
            slots.erase(-1); context_["tableIndex"] = table;
            if (table < 0 || slots.empty()) context_["reason"] = "encounter_table_unavailable";
            else {
                bool complete = true;
                std::set<Text> names;
                for (const auto slot : slots) {
                    const int packed = tables_.at("取野生遇敌槽打包值")(Json::array({table, slot})).get<int>();
                    const int dex = ((packed % 512) + 512) % 512; // Python's nonnegative modulo here.
                    const auto name = ecs::codepoints(tables_.at("目标英文名称")(Json::array({dex})).get<std::string>());
                    species.insert(dex); names.insert(name);
                    if (packed <= 0 || dex < 1 || dex > 386 || !exact_.contains(name)) complete = false;
                }
                if (!complete) context_["reason"] = "encounter_names_incomplete";
                else { allowed_ = std::move(names); context_.update({{"enabled", true}, {"reason", "encounter_table"}, {"species", species}}); }
            }
        }
        const auto count = allowed_ ? allowed_->size() : 0;
        emit({{"kind", "ocr.encounter-scope"}, {"policy", "GUI_OCR_ENCOUNTER_SCOPE_V1"}, {"context", context_}, {"scopeCount", count}, {"databaseCount", names_.size()}});
        return int(count);
    }
    std::string correct(const Json& value) {
        const auto started = now_ns(); begin();
        const auto raw_text = ecs::python_string(value); const auto raw = ecs::codepoints(raw_text);
        const auto alias_name = alias(raw); std::string mode = "exact"; size_t scored = 0;
        Json scores = Json::array(); std::map<int, int> results;
        const bool valid = raw.size() <= 64 && !ecs::trim(raw).empty();
        if (allowed_) {
            mode = valid ? "scoped" : "empty_or_invalid";
            if (valid) for (size_t i = 0; i < names_.size(); ++i) if (allowed_->contains(names_[i])) results[int(i)] = candidate_score(raw, names_[i]);
        } else if (exact_.contains(raw)) choices_.push_back(raw);
        else if (!alias_name.empty()) { choices_.push_back(alias_name); mode = "alias"; }
        else if (valid) {
            mode = "indexed";
            std::set<int> lengths; std::map<int, int> votes;
            for (size_t n = raw.size() > 2 ? raw.size() - 2 : 1; n < raw.size() + 3; ++n)
                if (auto found = lengths_.find(n); found != lengths_.end()) lengths.insert(found->second.begin(), found->second.end());
            for (const auto& gram : grams(raw)) if (auto found = grams_.find(gram); found != grams_.end()) for (auto index : found->second) ++votes[index];
            std::vector<std::pair<int,int>> initial;
            for (const auto& [index, count] : votes) if (lengths.contains(index)) initial.emplace_back(-count, index);
            std::sort(initial.begin(), initial.end());
            for (size_t i = 0; i < std::min<size_t>(6, initial.size()); ++i) { const auto index = initial[i].second; results[index] = candidate_score(raw, names_[index]); }
            const auto raw_counts = counts(raw); std::vector<std::pair<int,int>> bounds;
            for (size_t i = 0; i < names_.size(); ++i) if (!results.contains(int(i))) {
                int delta = 0;
                for (const auto& [c, count] : raw_counts) { auto it = counts_[i].find(c); delta += std::max(0, count - (it == counts_[i].end() ? 0 : it->second)); }
                for (const auto& [c, count] : counts_[i]) { auto it = raw_counts.find(c); delta += std::max(0, count - (it == raw_counts.end() ? 0 : it->second)); }
                const int lower_distance = std::max(std::abs(int(raw.size()) - int(names_[i].size())), (delta + 1) / 2);
                const int lower = lower_distance * 1000 + base_score(raw, names_[i]) - (raw.size() > 1 && names_[i].size() > 1 ? 180 : 0);
                bounds.emplace_back(lower, int(i));
            }
            // Finite values are bounded by the 64-codepoint raw/31-codepoint name contract.
            int best = std::numeric_limits<int>::max() - 1000;
            for (const auto& [index, score] : results) best = std::min(best, score);
            std::sort(bounds.begin(), bounds.end());
            for (const auto& [lower, index] : bounds) {
                if (lower > best + 1000) break;
                const auto score = candidate_score(raw, names_[index]); results[index] = score; best = std::min(best, score);
            }
        } else mode = "empty_or_invalid";
        if (!results.empty()) {
            std::vector<std::pair<int,int>> ranked;
            for (const auto& [index, score] : results) ranked.emplace_back(score, index);
            std::sort(ranked.begin(), ranked.end()); scored = ranked.size();
            for (const auto& [score, index] : ranked) {
                scores.push_back({{"name", ecs::encode_utf8(names_[index])}, {"score", score}});
                if (allowed_ || (score <= ranked[0].first + 1000 && choices_.size() < 8)) choices_.push_back(names_[index]);
            }
            if (allowed_ && !allowed_->contains(raw) && allowed_->contains(alias_name)) {
                choices_.erase(std::find(choices_.begin(), choices_.end(), alias_name)); choices_.insert(choices_.begin(), alias_name); mode = "scoped_alias";
            }
        }
        Json candidates = Json::array(); for (const auto& name : choices_) candidates.push_back(ecs::encode_utf8(name));
        const auto result = choices_.empty() ? std::string() : ecs::encode_utf8(choices_[0]);
        emit({{"kind", "ocr.name-correction"}, {"raw", raw_text}, {"corrected", result}, {"mode", mode},
            {"databaseCount", names_.size()}, {"scoredCount", scored}, {"candidates", candidates}, {"scores", scores},
            {"scopeCount", allowed_ ? allowed_->size() : names_.size()}, {"encounterContext", context_},
            {"elapsedMs", diagnostic_milliseconds(double(now_ns() - started) / 1e6)}});
        return result;
    }
};
}
ScriptCallbacks ocr_name_extern_functions(const std::filesystem::path& root, const ScriptCallbacks& tables, const Emit& diagnostic) {
    if (!std::filesystem::is_regular_file(root / L"python_ocr_names.json")) return {};
    auto names = std::make_shared<Names>(root, tables, diagnostic);
    return {{"OCR名称V2后处理", [names](const Json& a) { return names->correct(a.at(0)); }},
        {"OCR名称候选数量", [names](const Json&) { return names->size(); }},
        {"OCR名称开始识别", [names](const Json&) { return names->begin(); }},
        {"OCR名称设置遇敌环境", [names](const Json& a) { return names->scope(a); }},
        {"OCR名称遇敌筛选启用", [names](const Json&) { return names->enabled(); }},
        {"OCR名称候选读取", [names](const Json& a) { return names->choice(a.at(0)); }}};
}
Json ocr_names_command(const Json& params) {
    const std::filesystem::path root(wide(params.at("root")));
    Json events = Json::array(), results = Json::array();
    const auto callbacks = ocr_name_extern_functions(root, table_extern_functions(root), [&](const Json& event) { events.push_back(event); });
    for (const auto& call : params.at("calls")) {
        try { results.push_back({{"result", callbacks.at(call.at("name").get<std::string>())(call.at("args"))}}); }
        catch (const Error& error) { results.push_back({{"error", {{"type", error.code}, {"message", error.what()}}}}); }
        catch (const ecs::ScriptError& error) { results.push_back({{"error", {{"type", error.type}, {"message", error.what()}}}}); }
    }
    return {{"results", results}, {"diagnostics", events}};
}
}

#include "frlg_script_flow.hpp"
#include "ecs_value.hpp"
#include <set>

namespace poke::frlg {
namespace {
using ecs::Integer;
const std::set<int> supported_targets{1,4,7,24,35,63,97,101,106,107,123,127,129,131,133,137,138,140,142,143,144,145,146,147,150,175,243,244,245,249,250,386};
const std::set<int> wild_methods{101,102,103,201,202,203};
bool hunting_zone(const Integer& location) { return location >= 54 && location <= 57; }
bool contains(const std::set<int>& set, const Integer& value) {
    return value >= std::numeric_limits<int>::min() && value <= std::numeric_limits<int>::max() && set.contains(value.convert_to<int>());
}
Json seed_wait(const Json& args, const ScriptCallbacks& tables, bool has_tables,
              const std::function<void(const std::string&)>& log) {
    const auto mode = ecs::integer(args.at(2)), model = ecs::integer(args.at(3));
    const auto print = [&](const std::string& text) { if (log) log(text + "\n"); };
    if (mode < 0 || mode > 9) { print("孵蛋Seed模式无效:" + mode.str() + "（仅支持0-9）"); return -1; }
    if (model != 1 && model != 2) { print("孵蛋NX机型无效:" + model.str() + "（仅支持1/2）"); return -1; }
    if (!has_tables) throw Error("RuntimeError", "孵蛋 Seed 计算缺少 Python 表运行时");
    const auto version = ecs::python_string(args.at(0)), target = ecs::python_string(args.at(1));
    const auto call = [&](const std::string& name, const Json& values) { return tables.at(name)(values); };
    const auto game = ecs::integer(call("规范化游戏版本", Json::array({version})));
    if (game < 0) { print("孵蛋游戏版本无效:" + version); return -1; }
    const auto game_json = ecs::integer_value(game);
    const int maximum = ecs::integer(call("取Seed最大索引", Json::array({game_json}))).convert_to<int>();
    const auto decimal = ecs::integer(call("HEX转十进制", Json::array({target})));
    if (decimal < 0) { print("孵蛋目标Seed格式错误:" + target); return -1; }
    int target_index = -1;
    for (int index = 0; index <= maximum; ++index) {
        const auto hex = call("取SeedHEX", Json::array({game_json, index, ecs::integer_value(mode)}));
        if (ecs::integer(call("HEX转十进制", Json::array({hex}))) == decimal) { target_index = index; break; }
    }
    if (target_index < 0) { print("孵蛋Seed表中未找到目标:" + target + " / 模式 " + mode.str()); return -1; }
    const int platform_offset = model == 2 ? -750 : 0;
    const auto calibration = ecs::integer(args.at(model == 2 ? 5 : 4));
    const auto original_ms = ecs::integer(call("取MS", Json::array({game_json, target_index})));
    Integer corrected = target_index + calibration;
    if (corrected < 0) corrected = 0;
    if (corrected > maximum) corrected = maximum;
    const Integer correction = ecs::integer(call("取MS", Json::array({game_json, ecs::integer_value(corrected)}))) - original_ms;
    // Legacy Python computes/logs arbitrary-precision intermediates. ECS applies
    // its int32 conversion only when the final EXTERN return crosses the boundary.
    const Integer wait = original_ms + platform_offset - correction + ecs::integer(args.at(6));
    print("孵蛋目标Seed:" + target + " / 模式 " + mode.str() + " / 等待 " + wait.str() + " ms");
    print("孵蛋Seed预校准: NX偏移" + std::to_string(platform_offset) + " ms，索引 " + calibration.str() + "，查表修正 " + correction.str() + " ms");
    return ecs::integer_value(wait);
}
}
ScriptCallbacks flow_extern_functions(const std::filesystem::path& root, const ScriptCallbacks& tables,
                                     const std::function<void(const std::string&)>& log) {
    if (!std::filesystem::is_regular_file(root / L"python_flow.json")) return {};
    const bool has_tables = std::filesystem::is_regular_file(root / L"seed_tables.json") && std::filesystem::is_regular_file(root / L"python_catalog.json");
    return {{"是否狩猎地带", [](const Json& a) { return Json(int(hunting_zone(ecs::integer(a.at(0))))); }},
        {"目标获取是否支持", [](const Json& a) { return Json(int(hunting_zone(ecs::integer(a.at(2))) || contains(supported_targets, ecs::integer(a.at(0))) || contains(wild_methods, ecs::integer(a.at(1))))); }},
        {"孵蛋测试_查找Seed等待MS", [tables, has_tables, log](const Json& a) { return seed_wait(a, tables, has_tables, log); }}};
}
Json script_flow_command(const Json& params) {
    const std::filesystem::path root(wide(params.at("root")));
    Json logs = Json::array(), results = Json::array();
    const auto callbacks = flow_extern_functions(root, table_extern_functions(root), [&](const auto& value) { logs.push_back(value); });
    for (const auto& call : params.at("calls")) {
        logs.clear(); Json row;
        try { row["result"] = callbacks.at(call.at("name").get<std::string>())(call.at("args")); }
        catch (const Error& error) { row["error"] = {{"type", error.code}, {"message", error.what()}}; }
        row["logs"] = logs; results.push_back(std::move(row));
    }
    return results;
}
}

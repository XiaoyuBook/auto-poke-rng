// The configuration and placement rules are specific to the frozen FRLG
// generator. ECS controllers and their static patches are reused verbatim.
#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"
#include "frlg_precalibration.hpp"

namespace poke::frlg::project {
using namespace detail;
namespace {
const Json& template_resources() {
    static const auto value = Json::parse(read_bytes(Path(wide(data().path())) / L"generator-template.json"));
    return value;
}
int species(const Json& plan) { return data().species_id(plan.at("request").at("pokemon").get<std::string>()); }
std::string game(const Json& plan) { return plan.at("request").at("game").get<std::string>(); }
Json refinement_options(const Json& payload) {
    Json result;
    for (const std::string key : {"refinement_candy_budget", "refinement_time_budget_ms"}) {
        const bool candy = key == "refinement_candy_budget";
        const auto value = payload.value(key, Json(candy ? 0 : 600000));
        const int minimum = candy ? 0 : 1000, maximum = candy ? 99 : 21600000;
        require(value.is_number_integer() && value >= minimum && value <= maximum,
                key + " 必须是 " + std::to_string(minimum) + "–" + std::to_string(maximum) + " 范围内的整数");
        result[key] = value;
    }
    return result;
}
Json options_for(const Json& input, const Json& plan) {
    auto payload=input;
    require(payload.is_object(), "运行参数必须是对象");
    require(!payload.contains("auto_complete_pokedex") || payload["auto_complete_pokedex"].is_boolean(), "auto_complete_pokedex 必须是布尔值");
    refinement_options(payload);
    auto result = resources().at("defaults");
    const auto requested=payload.value("controller_version",Json(2));
    require(requested.is_number_integer() && (requested==1 || requested==2), "controller_version 必须为 1 或 2");
    require(!payload.contains("controller_selection_version") || payload.at("controller_selection_version")==2,"火叶控制器选择版本无效");
    const bool selected=payload.value("controller_selection_version",0)==2;
    const int controller=requested==1 && selected ? 1 : 2;
    result["controller_version"]=controller;
    result["controller_selection_version"]=2;
    result["calibration_scene_id"]="default";
    result["calibration_transport_id"]="default";
    payload["controller_version"]=controller;
    if(controller==2) {
        if(payload.value("policy_version",Json())==1||payload.value("policy_version",Json())==2)payload["policy_version"]=3;
        if(!selected) for(const char* key:{"precalibration_seed_ns1","precalibration_seed_ns2","precalibration_frame_ns1","precalibration_frame_ns2"}) payload.erase(key);
        payload.erase("seed_calibration_scheme");payload.erase("frame_parity_scheme");
    } else for(const char* key:{"policy_version","tv_adv_per_frame","calibration_max_attempts","calibration_f1_probe","calibration_menu_probe"}) payload.erase(key);
    if(controller==2) {
        result.update({{"policy_version",3},{"tv_adv_per_frame",313},{"calibration_max_attempts",0},
            {"calibration_f1_probe",true},{"calibration_menu_probe",true},{"calibration_scene_id","default"},
            {"calibration_transport_id","default"}});
    }
    std::vector<std::string> unknown;
    for (auto it = payload.begin(); it != payload.end(); ++it) {
        if (std::set<std::string>{"entry", "auto_complete_pokedex", "refinement_candy_budget", "refinement_time_budget_ms"}.contains(it.key())) continue;
        if (!result.contains(it.key())) unknown.push_back(it.key()); else result[it.key()] = it.value();
    }
    require(unknown.empty(), "未知运行参数: " + join(unknown, ", "));
    if(controller==2) {
        require(result.at("policy_version")==3,"V2 policy_version 仅支持 3");
        require(result.at("tv_adv_per_frame").is_number_integer() && result.at("tv_adv_per_frame")==313,"V2 当前计时配置使用 313 ADV/TV 帧");
        require(result.at("calibration_max_attempts").is_number_integer() && result.at("calibration_max_attempts")>=0
            && result.at("calibration_max_attempts")<=100000,"V2 尝试上限必须为 0–100000 的整数");
        for(const char* key:{"calibration_f1_probe","calibration_menu_probe"}) require(result.at(key).is_boolean(),std::string(key)+" 必须为布尔值");
        for(const char* key:{"calibration_scene_id","calibration_transport_id"}) require(result.at(key).is_string()
            && !result.at(key).get<std::string>().empty()&&result.at(key).get<std::string>().size()<=256,std::string(key)+" 必须为非空场景标识");
        for(const char* key:{"precalibration_seed_ns1","precalibration_seed_ns2","precalibration_frame_ns1","precalibration_frame_ns2"})
            require(result.at(key).is_null(),"V2 不接受旧版标量预校准，请使用独立 V2 检查点");
        require(species(plan)!=175,"波克比领取／孵化的双阶段校准尚无 V2 执行模型，请使用旧版控制器");
        require(!result.at("item_rng_mode").get<bool>(),"道具连续存档会改变场景，请分开使用旧版道具流程");
    }
    for (const auto& item : template_resources().at("option_order")) {
        const auto key = item.get<std::string>();
        const auto value = result.at(key), default_value = resources().at("defaults").at(key);
        if (value.is_null()) continue;
        if (default_value.is_boolean()) require(value.is_boolean(), key + " 必须是布尔值");
        if (default_value.is_number_integer() || (key.starts_with("precalibration_") && key != "precalibration_context_kind") ||
            key == "reverse_expansion_layers" || key == "togepi_seed_reverse_frame_half_width")
            require(value.is_number_integer(), key + " 必须是整数");
    }
    for (const std::string key : {"reverse_expansion_seed_tolerances", "reverse_expansion_frame_half_widths"})
        if (payload.contains(key)) require(payload[key].is_array() &&
            std::all_of(payload[key].begin(), payload[key].end(), [](const Json& item) { return item.is_number_integer(); }), key + " 必须是整数数组");
    result["japanese_starter"] = game(plan).find("_jpn_") != std::string::npos;
    result["nx_model"] = game(plan).ends_with("nx2") ? 2 : 1;
    return result;
}
Json expansion(const Json& options) {
    Json values = Json::object();
    const auto layers = options.at("reverse_expansion_layers"), seeds = options.at("reverse_expansion_seed_tolerances"), frames = options.at("reverse_expansion_frame_half_widths");
    if (!layers.is_null() || !seeds.is_null() || !frames.is_null()) {
        require(!layers.is_null() && !seeds.is_null() && !frames.is_null(), "反查扩窗覆盖必须同时填写层数、三层 Seed 容差和三层帧半宽");
        require(layers >= 0 && layers <= 3, "反查扩窗层数必须在0-3之间");
        require(seeds.size() == 3 && frames.size() == 3, "反查扩窗必须提供三层 Seed 容差和三层帧半宽");
        for (const auto& value : seeds) require(value >= 0, "反查扩窗 Seed 容差不能为负数");
        for (const auto& value : frames) require(value >= 0, "反查扩窗帧半宽不能为负数");
        values["扩窗层数上限"] = layers;
        for (int index = 0; index < 3; ++index) {
            values["扩窗第" + std::to_string(index + 1) + "层Seed容差"] = seeds[index];
            values["扩窗第" + std::to_string(index + 1) + "层帧半宽"] = frames[index];
        }
    }
    const auto half = options.at("togepi_seed_reverse_frame_half_width");
    if (!half.is_null()) { require(half >= 0, "波克比 Seed 反查帧半宽不能为负数"); values["波克比野生反查帧半宽"] = half; }
    return values;
}
Json user_values(const Json& plan, const Json& options) {
    require(options.at("seed_startup_scheme") == 0 || options.at("seed_startup_scheme") == 1, "Seed启动方案只能是0（当前HOME_BUFFER）或1（固定用户界面HOME）");
    require(options.at("seed_calibration_scheme") == 0 || options.at("seed_calibration_scheme") == 1, "正式版 Seed校准方案只能是0（原始12轮众数）或1（实验锁定细调）");
    require(options.at("debug_log_output") == 0 || options.at("debug_log_output") == 1, "输出日志模式只能是0（精简）或1（完整调试）");
    require(options.at("frame_parity_scheme") == 0 || options.at("frame_parity_scheme") == 1, "奇偶调整方案只能是0（F1/F2）或1（菜单）");
    expansion(options);
    const auto is_wild = wild(plan), japanese = options.at("japanese_starter").get<bool>();
    for (const auto& [key, message] : std::vector<std::pair<std::string, std::string>>{
        {"item_rng_mode", "道具乱数模式必须是布尔值"}, {"record_shiny_video", "出闪录像开关必须是布尔值"}, {"stop_on_non_target_shiny", "非目标闪光停止开关必须是布尔值"}})
        require(options.at(key).is_boolean(), message);
    require(!options.at("item_rng_mode").get<bool>() || is_wild, "道具乱数模式当前仅支持野生目标");
    const bool item = options.at("item_rng_mode").get<bool>() && is_wild;
    auto slots = item ? options.at("party_empty_slots") : Json(1);
    if (item) {
        require(slots.is_number_integer(), "队伍空位数量必须是 1-5 的整数");
        require(slots >= 1 && slots <= 5, "队伍空位数量必须在 1-5 之间");
    }
    const auto& request = plan.at("request");
    const auto category = request.at("category").get<std::string>(), location = request.at("location").get<std::string>();
    require(!japanese || (category == "Starter" && std::set<int>{1, 4, 7}.contains(species(plan))), "日版御三家临时分支仅支持静态图鉴1/4/7");
    for (const std::string key : {"paralysis", "false_swipe", "continue_capture_after_shiny"})
        require(!options.at(key).is_null(), "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'");
    return {{"游戏版本文本", game(plan).starts_with("fr") ? "火红" : "叶绿"},
        {"Seed模式", japanese ? Json(10) : plan.at("execution").at("seed_mode")}, {"NX机型", options.at("nx_model")},
        {"Seed校准方案", options.at("seed_calibration_scheme")}, {"Seed启动方案", options.at("seed_startup_scheme")},
        {"调试日志输出", options.at("debug_log_output")}, {"帧奇偶修正方案", options.at("frame_parity_scheme")},
        {"目标Seed", ecs::encode_utf8(ecs::upper(ecs::codepoints(plan.at("initial_seed").at("seed").get<std::string>())))},
        {"目标消耗帧", plan.at("initial_seed").at("advances")}, {"目标宝可梦名称", ""}, {"目标全国图鉴编号", species(plan)},
        {"静态或野生", is_wild ? "野生" : "静态"}, {"宝可梦遭遇方法", is_wild ? constants("game_text").at("CATEGORY_EN_TO_ZH").value(category, category) : "草丛"},
        {"宝可梦遭遇地点", is_wild ? constants("game_text").at("LOCATION_EN_TO_ZH").value(location, location) : ""},
        {"麻痹", int(ecs::truth(options.at("paralysis")))}, {"点到为止", int(ecs::truth(options.at("false_swipe")))},
        {"出闪后继续抓捕", int(ecs::truth(options.at("continue_capture_after_shiny")))},
        {"道具乱数模式", int(item)}, {"队伍空位数量", slots}};
}
Json load_calibration(const Json& plan, Json& options, const std::string& entry, const Path& store, const std::string& source, const Json& libraries) {
    require(options.at("update_precalibration").is_boolean(), "更新预校准开关必须是布尔值");
    const auto expected_kind = wild(plan) ? "WILD" : "STATIC";
    const auto raw_kind = ecs::truth(options.at("precalibration_context_kind")) ? options.at("precalibration_context_kind") : Json(expected_kind);
    auto kind = ecs::encode_utf8(ecs::upper(ecs::trim(ecs::codepoints(ecs::python_string(raw_kind)))));
    const std::map<std::string, std::string> kinds{{"WILD","WILD"},{"野生","WILD"},{"STATIC","STATIC"},{"定点","STATIC"},{"EGG","EGG"},{"孵蛋","EGG"},{"STARTER","STARTER"},{"御三家","STARTER"}};
    require(kinds.contains(kind), "预校准上下文的流程类型无效: " + ecs::repr(raw_kind)); kind = kinds.at(kind);
    if (kind == "STARTER") require(!wild(plan) && std::set<int>{1,4,7}.contains(species(plan)), "御三家预校准上下文只允许用于图鉴1/4/7的静态流程");
    else require(kind == expected_kind, "预校准流程类型与当前生成计划不一致");
    const auto context = precalibration::normalize_context({{"game", game(plan)}, {"nx_model", options.at("nx_model")},
        {"seed_mode", options.at("japanese_starter").get<bool>() ? Json(10) : plan.at("execution").at("seed_mode")},
        {"seed_startup_scheme", options.at("seed_startup_scheme")}, {"entry", entry == "formal" ? "FORMAL" : "TIMELINE"}, {"kind", kind}});
    const bool frame = entry == "timeline" || kind == "WILD" || kind == "EGG" || kind == "STARTER";
    const bool enabled = options.at("update_precalibration").get<bool>();
    const auto legacy_store=Path(store.wstring()+L".legacy314-total-v2.json");
    Json timing=options;
    for(const char* key:{"update_precalibration","precalibration_seed_ns1","precalibration_seed_ns2","precalibration_frame_ns1","precalibration_frame_ns2"})timing.erase(key);
    const Json identity={{"controller_version",1},{"cache_version",2},{"tv_adv_per_frame",314},
        {"frame_semantics","total_executed_correction"},{"context",context},{"plan",plan},
        {"timing_options",timing},{"template_sha256",sha256(source)},{"source_libraries",libraries},{"generator_timing_version",2}};
    const auto loaded = enabled && options.at("controller_version")==1 ? precalibration::read_legacy_total_record(legacy_store, identity) : Json();
    if (!loaded.is_null()) {
        const std::string suffix = options.at("nx_model") == 1 ? "_ns1" : "_ns2";
        for (const std::string prefix : {"seed", "frame"})
            if ((prefix == "seed" || frame) && !loaded.at(prefix + suffix).is_null()) options["precalibration_" + prefix + suffix] = loaded.at(prefix + suffix);
    }
    Json config={{"enabled", enabled}, {"context", context}, {"target_species_id", species(plan)}, {"source_path", utf8(store.wstring())}, {"frame_enabled", frame}, {"loaded", loaded}, {"legacy_cache_ignored",std::filesystem::exists(store)}};
    if(options.at("controller_version")==1)config.update({{"controller_version",1},{"cache_version",2},{"frame_semantics","total_executed_correction"},
        {"identity",identity},{"store",utf8(legacy_store.wstring())},{"legacy_cache_ignored",std::filesystem::exists(store)}});
    return config;
}
std::string mode3(std::string text) {
    const auto expression = pattern(R"(^(#\s+3\s*=\s*)stereo_r_a\b)");
    text = boost::regex_replace(text, expression, "$1stereo_h_start");
    text = replace(std::move(text), "# Seed模式名称中的mono/stereo和h/r分别对应Sound与Button Mode。", "# 模式0-9均使用HELP；mono/stereo决定Sound，模式3为STEREO/HELP/START。");
    for (const std::string variable : {"游戏设置目标按键", "孵蛋库_目标按键"})
        text = replace(std::move(text), "    IF $Seed模式 == 3\n        $" + variable + " = 1\n    ENDIF\n", "");
    text = replace(std::move(text), "$Seed模式 == 0 or $Seed模式 == 1 or $Seed模式 == 3 or $Seed模式 == 4", "$Seed模式 == 0 or $Seed模式 == 1 or $Seed模式 == 4");
    return replace(std::move(text), "$Seed模式 == 2 or $Seed模式 == 8 or $Seed模式 == 9", "$Seed模式 == 2 or $Seed模式 == 3 or $Seed模式 == 8 or $Seed模式 == 9");
}
std::string configure(std::string text, const Json& plan, const Json& options) {
    require(plan.at("route_support").at("can_start").get<bool>(), "该路线只允许搜索/生成计划，不能生成可启动的 2.0 正式脚本: " + plan.at("route_support").at("summary").get<std::string>());
    const auto values = user_values(plan, options);
    text = mode3(std::move(text));
    const auto boundary = text.find("# ============================进阶设置");
    require(boundary != std::string::npos, "2.0 模板缺少进阶设置分界标记，拒绝在未知版本中替换参数");
    auto user = text.substr(0, boundary);
    // Preserve Python's declaration order when more than one field is invalid.
    for (const std::string name : {"游戏版本文本", "Seed模式", "NX机型", "Seed校准方案", "Seed启动方案", "调试日志输出",
        "帧奇偶修正方案", "目标Seed", "目标消耗帧", "目标宝可梦名称", "目标全国图鉴编号", "静态或野生", "宝可梦遭遇方法",
        "宝可梦遭遇地点", "麻痹", "点到为止", "出闪后继续抓捕", "道具乱数模式", "队伍空位数量"})
        user = assignments(std::move(user), {{name, values.at(name)}}, {"Seed校准方案", "调试日志输出", "帧奇偶修正方案"});
    text = user + text.substr(boundary);
    auto all = expansion(options);
    all["出闪录像"] = int(options.at("record_shiny_video").get<bool>());
    all["非目标闪光停止"] = int(wild(plan) && options.at("stop_on_non_target_shiny").get<bool>());
    text = assignments(std::move(text), all);
    const auto marker = constant("ECS_LOG_POLICY_MARKER");
    const auto policy = marker + " mode=" + (options.at("debug_log_output") == 1 ? "full" : "compact");
    auto [updated, total] = substitute(text, "^" + quoted_regex(marker) + " mode=(?:compact|full)\\s*$", policy);
    if (total) return updated;
    while (text.ends_with('\n')) text.pop_back();
    return text + '\n' + policy + '\n';
}
std::string shortcut(std::string text, const std::string& entry) {
    const auto c = [](const std::string& key) { return constant("SHORTCUT_REGISTRATION_" + key); };
    const auto selected = constant(entry == "formal" ? "STANDARD_TEMPLATE_NAME" : "EGG_TEMPLATE_NAME");
    const auto helper = replace(asset("SHORTCUT_REGISTRATION_MAIN_PATH"), "|" + constant("STANDARD_TEMPLATE_NAME") + "|检查并校正快捷登记|", "|" + selected + "|检查并校正快捷登记|", 1);
    const auto function = c("SETTINGS_FUNCTION");
    if (text.find(c("MAIN_MARKER")) != std::string::npos) {
        const auto start = text.find(c("MAIN_MARKER"));
        require(count(text, function) == 1, "主脚本缺少唯一的游戏设置检查函数，拒绝更新快捷登记检查");
        const auto end = text.find(function, start); require(end != std::string::npos, "substring not found");
        if (rstrip(text.substr(start, end - start)) != rstrip(helper)) text.replace(start, end - start, rstrip(helper) + "\n\n");
    } else text = once(std::move(text), function, rstrip(helper) + "\n\n" + function, "主脚本缺少唯一的游戏设置检查函数，拒绝注入快捷登记检查");
    if (text.find(c("MAIN_CALL_BLOCK")) == std::string::npos) {
        const auto old = text.find(c("MAIN_CALL_PREVIOUS")) != std::string::npos ? c("MAIN_CALL_PREVIOUS") : c("MAIN_CALL_ANCHOR");
        if (old == c("MAIN_CALL_ANCHOR")) require(count(text, old) == 1, "主脚本缺少唯一的游戏设置初始化块，拒绝接入快捷登记检查");
        text = replace(std::move(text), old, c("MAIN_CALL_BLOCK"), 1);
    }
    const auto legacy = count(text, c("OPTIONS_LEGACY")), current = count(text, c("OPTIONS_CURRENT")), original = count(text, c("OPTIONS_ORIGINAL"));
    const std::string mixed = "主脚本Options入口存在重复或混合版本，拒绝迁移菜单光标";
    if (current) require(current == 1 && !legacy && !original, mixed);
    else if (legacy) { require(legacy == 1 && !original, mixed); text = replace(std::move(text), c("OPTIONS_LEGACY"), c("OPTIONS_CURRENT"), 1); }
    else if (!(text.find("$游戏设置快捷目标位 > 0") != std::string::npos && original == 0))
        text = once(std::move(text), c("OPTIONS_ORIGINAL"), c("OPTIONS_CURRENT"), "主脚本缺少唯一的Options入口，拒绝迁移未知菜单结构");
    if (text.find(c("REQUIREMENT_BLOCK")) == std::string::npos)
        text = once(std::move(text), c("REQUIREMENT_ANCHOR"), c("REQUIREMENT_BLOCK"), "主脚本缺少唯一的背包要求位置，拒绝补充快捷位顺序说明");
    for (const auto& pair : constants().at("SHORTCUT_REGISTRATION_REQUIREMENT_REPLACEMENTS")) text = replace(std::move(text), pair[0], pair[1]);
    return text;
}
std::string insert_globals(std::string text, const std::string& globals, const std::string& error, const std::string& switch_name = "") {
    std::vector<std::string> missing;
    for (const auto& line : lines(globals)) {
        if (line.empty()) continue;
        const auto expression = !switch_name.empty() && line.starts_with("$" + switch_name + " =") ?
            "^\\$" + quoted_regex(switch_name) + "\\s*=" : "^" + quoted_regex(line) + "$";
        if (!boost::regex_search(text, pattern(expression))) missing.push_back(line);
    }
    if (!missing.empty()) text = once(std::move(text), "$HOME_BUFFER当前错误退出_NS2 = 0\n",
        "$HOME_BUFFER当前错误退出_NS2 = 0\n" + join(missing, "\n") + '\n', error);
    return text;
}
std::string home_buffer(std::string text, const std::string& entry, bool adaptive) {
    const bool formal = entry == "formal";
    if (!formal) text = insert_globals(std::move(text), constant("EGG_HOME_BUFFER_GLOBALS"), "孵蛋模板缺少唯一的 HOME_BUFFER 状态区，拒绝应用窗口搜索覆盖");
    const auto marker = constant(formal ? "STANDARD_HOME_BUFFER_OVERRIDE_MARKER" : "EGG_HOME_BUFFER_OVERRIDE_MARKER");
    const auto original = constant("EGG_HOME_BUFFER_ORIGINAL_FUNCTION"), next = constant("EGG_HOME_BUFFER_NEXT_FUNCTION");
    auto start = text.find(marker);
    if (start == std::string::npos) {
        require(count(text, original) == 1, formal ? "正式版模板缺少唯一的 HOME_BUFFER 函数，拒绝应用自适应覆盖" : "孵蛋模板缺少唯一的 HOME_BUFFER 函数，拒绝应用窗口搜索覆盖");
        start = text.find(original);
    }
    require(count(text, next) == 1, formal ? "正式版模板缺少 HOME_BUFFER 后继函数，拒绝应用自适应覆盖" : "孵蛋模板缺少 HOME_BUFFER 后继函数，拒绝应用窗口搜索覆盖");
    auto end = text.find(next, start); require(end != std::string::npos, "substring not found");
    text.replace(start, end - start, rstrip(asset(formal ? "STANDARD_HOME_BUFFER_OVERRIDE_PATH" : "EGG_HOME_BUFFER_OVERRIDE_PATH")) + "\n\n" + rstrip(asset("HOME_BUFFER_RECOVERY_PATH")) + "\n\n");
    if (!formal) for (const auto& [key, description] : std::vector<std::pair<std::string, std::string>>{{"initial_restart", "首次 HOME_BUFFER 结果检查"}, {"loop_start", "重试 HOME_BUFFER 结果检查"}}) {
        const auto old = literal("_apply_egg_home_buffer_runtime_override_text/" + key).get<std::string>();
        const auto guarded = literal("_apply_egg_home_buffer_runtime_override_text/guarded_" + key).get<std::string>();
        if (text.find(guarded) == std::string::npos) text = once(std::move(text), old, guarded, "孵蛋模板缺少唯一的" + description + "位置，拒绝应用窗口搜索覆盖");
    }
    const auto switch_name = constant("HOME_BUFFER_ADAPTIVE_SWITCH");
    text = insert_globals(std::move(text), constant("HOME_BUFFER_ADAPTIVE_GLOBALS"), "模板缺少唯一的 HOME_BUFFER 状态区，拒绝应用稳定低分自适应", switch_name);
    const auto classifier = rstrip(asset("HOME_BUFFER_ADAPTIVE_CLASSIFIER_PATH")) + "\n\n";
    start = text.find(constant("HOME_BUFFER_ADAPTIVE_CLASSIFIER_MARKER"));
    size_t anchor = std::string::npos;
    for (const std::string key : {"STANDARD_HOME_BUFFER_OVERRIDE_MARKER", "EGG_HOME_BUFFER_OVERRIDE_MARKER"})
        anchor = std::min(anchor, text.find(constant(key), start == std::string::npos ? 0 : start + 1));
    if (anchor == std::string::npos) {
        const auto suffix = start == std::string::npos ? text : text.substr(start + 1);
        boost::smatch match;
        if (boost::regex_search(suffix, match, pattern("^FUNC HOME_BUFFER\\s*$"))) anchor = match.position() + (start == std::string::npos ? 0 : start + 1);
    }
    require(anchor != std::string::npos, start == std::string::npos ? "模板缺少 HOME_BUFFER 控制器，拒绝插入自适应分类器" : "HOME_BUFFER 自适应分类器缺少后继控制器");
    if (start == std::string::npos) text.insert(anchor, classifier); else text.replace(start, anchor - start, classifier);
    auto [updated, total] = substitute(text, "^\\$" + quoted_regex(switch_name) + "\\s*=\\s*[^\\n]*$", "$" + switch_name + " = " + (adaptive ? "1" : "0"));
    require(total == 1, "HOME_BUFFER 稳定低分自适应开关应出现 1 次"); return updated;
}
std::string seed_hold(std::string text) {
    for (const std::string declaration : {"$Seed曾命中目标 = 0", "$Seed锁定提前多数票数 = 3"})
        if (!boost::regex_search(text, pattern("^" + quoted_regex(declaration.substr(0, declaration.find(" = "))) + "[ \\t]*="))) text = declaration + '\n' + text;
    const auto c = [](const std::string& key) { return constant("SEED_HOLD_OBSERVATION_" + key); };
    if (text.find(c("OLD_GLOBAL")) != std::string::npos) text = once(std::move(text), c("OLD_GLOBAL"), c("GLOBAL_ANCHOR"), "主脚本Seed命中保持样本数不唯一，拒绝升级连续未命中窗口");
    else require(count(text, c("GLOBAL_ANCHOR")) == 1, "主脚本缺少唯一的Seed命中保持样本数，拒绝升级连续未命中窗口");
    if (text.find(c("MIN_GLOBAL")) == std::string::npos)
        text = once(std::move(text), c("GLOBAL_ANCHOR"), c("GLOBAL_ANCHOR") + '\n' + c("MIN_GLOBAL"), "主脚本缺少唯一的Seed命中保持样本数，拒绝升级观察窗口");
    const auto globals = constant("SEED_SCHEME2_CONTINUATION_GLOBALS"); const auto declarations = lines(globals);
    const auto present = std::count_if(declarations.begin(), declarations.end(), [&](const auto& line) { return text.find(line) != std::string::npos; });
    require(present == 0 || static_cast<size_t>(present) == declarations.size(), "主脚本方案2接续方向票全局变量不完整，拒绝生成");
    if (!present) {
        const auto anchor = constant("SEED_SCHEME2_CONTINUATION_GLOBAL_ANCHOR");
        text = once(std::move(text), anchor, anchor + '\n' + globals, "主脚本缺少唯一的Seed保持刷新变量，拒绝添加方案2接续状态");
    }
    require(count(text, c("FUNCTION")) == 1, "主脚本缺少唯一的Seed锁定修正函数，拒绝升级观察窗口");
    const auto start = text.find(c("FUNCTION")), end = text.find("ENDFUNC", start);
    const auto source = asset("SEED_LOCK_CONTROLLER_OVERRIDE_PATH");
    const auto replacement = rstrip(source.substr(source.find(c("FUNCTION"))));
    require(replacement.find(c("DIRECT_HALF_MARKER")) != std::string::npos, "Seed锁定覆盖缺少连续5次未命中固定半步标记");
    text.replace(start, end + 7 - start, replacement); return text;
}
std::string trust_gates(std::string text) {
    const auto signature = constant("FUNCTION_SIGNATURE", "calibration_trust_gates"), marker = constant("MARKER", "calibration_trust_gates");
    if (text.find(signature) == std::string::npos) return text;
    require(count(text, signature) == 1, "主脚本缺少唯一的自动校准函数");
    const auto original = signature_block(text, signature);
    auto block = original;
    const auto old = constant("_FRAME_HOLD_ADV_ONLY", "calibration_trust_gates"), joint = constant("_FRAME_HOLD_JOINT_HIT", "calibration_trust_gates");
    const auto old_count = count(block, old), joint_count = count(block, joint);
    require(old_count + joint_count <= 1, "自动校准函数的帧命中保持条件不唯一：ADV单轴=" + std::to_string(old_count) + "，Seed+ADV双轴=" + std::to_string(joint_count));
    if (old_count) block = replace(std::move(block), old, joint, 1);
    const bool installed = block.find(marker) != std::string::npos;
    if (!installed) {
        block = replace(std::move(block), signature, signature + "\n    " + marker, 1);
        for (const auto& patch : template_resources().at("trust_gate_patches")) {
            const auto from = patch[0].get<std::string>(); const auto total = count(block, from);
            require(total == 1, "自动校准函数缺少唯一的" + patch[2].get<std::string>() + "，实际为 " + std::to_string(total) + " 处");
            block = replace(std::move(block), from, patch[1].get<std::string>(), 1);
        }
        block = replace(std::move(block), "# 实验方案精确命中后进入10次参数保持，视为Seed轴已收敛。", "# 锁定方案精确命中后进入5次参数保持，视为Seed轴已收敛。");
    }
    text = replace(std::move(text), original, block, 1);
    const auto& replacements = literal("apply_calibration_trust_gates_text/replacements", "calibration_trust_gates");
    for (auto it = replacements.begin(); it != replacements.end(); ++it) {
        const auto value = it.value().get<std::string>();
        if (installed && text.find(it.key()) == std::string::npos) require(count(text, value) == 1, "主脚本的校准决策日志不完整");
        else {
            const auto total = count(text, it.key());
            require(total == 1, "自动校准函数缺少唯一的校准决策日志，实际为 " + std::to_string(total) + " 处");
            text = replace(std::move(text), it.key(), value, 1);
        }
    }
    return text;
}
std::string japanese_starter(std::string text) {
    const auto lit = [](const std::string& function, const std::string& name) { return literal("_apply_japanese_starter_" + function + "_text/" + name).get<std::string>(); };
    if (text.find(constant("_JAPANESE_STARTER_GUARD_MARKER")) == std::string::npos) {
        const auto anchor = lit("guard", "anchor");
        text = once(std::move(text), anchor, anchor + lit("guard", "guard"), "2.0 主脚本缺少唯一的运行参数检查入口");
    }
    const auto branch = lit("runtime", "branch"), anchor = lit("runtime", "anchor"), comment = lit("runtime", "mode10_comment");
    if (text.find(branch) == std::string::npos) text = once(std::move(text), anchor, anchor + branch, "2.0 主脚本缺少唯一的识图结果入口");
    if (text.find(comment) == std::string::npos) text = replace(std::move(text), "#   9 = mono_h_start_blackout_l", "#   9 = mono_h_start_blackout_l\n" + comment, 1);
    text = replace(std::move(text), "# 模式0-9均使用HELP；mono/stereo决定Sound，模式3为STEREO/HELP/START。", "# 模式0-9均使用HELP；模式3为STEREO/HELP/START；模式10为日版MONO/HELP/A。");
    const std::string old = "    IF $Seed模式 == 0 or $Seed模式 == 1 or $Seed模式 == 4 or $Seed模式 == 5 or $Seed模式 == 6 or  $Seed模式 == 7";
    text = substitute(text, "^" + quoted_regex(old) + "$", old + " or $Seed模式 == 10", 1).first;
    text = substitute(text, "^    ELIF \\$Seed模式 < 0 or \\$Seed模式 > 9$", "    ELIF $Seed模式 < 0 or $Seed模式 > 10", 1).first;
    const auto helper = template_resources().at("japanese_helper").get<std::string>(), marker = constant("_JAPANESE_STARTER_MARKER");
    if (text.find(marker) == std::string::npos) return text + '\n' + helper;
    if (text.find(constant("_JAPANESE_STARTER_PAGE_SYNC_MARKER")) != std::string::npos) return text;
    const auto start = text.find(marker), function = text.find("FUNC 读取并输出日版御三家识图结果(): INT", start), end = text.find("\nENDFUNC", function);
    text.replace(start, end + 8 - start, rstrip(helper)); return text;
}
std::string regular_precalibration(std::string text, const Json& options, const Json& config) {
    const auto validate = [](const std::string& name, const Json& value, int limit) {
        require(value.is_number_integer(), "预校准值" + name + "必须是整数");
        require(value >= -limit && value <= limit, "预校准值" + name + "超出允许范围");
    };
    for (const std::string suffix : {"NS1", "NS2"}) {
        const auto value = options.at(suffix == "NS1" ? "precalibration_seed_ns1" : "precalibration_seed_ns2");
        if (value.is_null()) continue;
        const auto name = "Seed预校准索引_" + suffix; validate(name, value, 10000);
        auto [updated, total] = substitute(text, "^\\$" + quoted_regex(name) + "\\s*=\\s*[^\\n]*$", "$" + name + " = " + ecs_literal(value));
        require(total == 1, "2.0 模板字段 $" + name + " 应出现 1 次，实际为 " + std::to_string(total) + " 次"); text = std::move(updated);
    }
    std::vector<std::string> globals{"$更新预校准 = " + std::to_string(int(config.at("enabled").get<bool>()))};
    const bool frame = config.at("frame_enabled").get<bool>();
    for (const std::string suffix : {"NS1", "NS2"}) {
        auto value = frame ? options.at(suffix == "NS1" ? "precalibration_frame_ns1" : "precalibration_frame_ns2") : Json(0);
        const bool present=!value.is_null();
        if (!present) value = 0;
        const auto name = "消耗帧预校准修正_" + suffix; validate(name, value, 1000000);
        globals.push_back("$" + name + " = " + ecs_literal(value));
        globals.push_back("$消耗帧预校准存在_"+suffix+" = "+std::to_string(int(present)));
    }
    globals.push_back("$消耗帧预校准修正 = 0");
    globals.push_back("$消耗帧预校准存在 = 0");
    const auto marker = constant("PRECALIBRATION_RUNTIME_MARKER");
    require(text.find(marker) == std::string::npos, "生成脚本已经包含预校准运行时覆盖，拒绝重复注入");
    boost::smatch match; require(boost::regex_search(text, match, pattern("^(\\$Seed预校准索引_NS2\\s*=\\s*[^\\n]*)$")), "2.0 模板缺少唯一的 NS2 Seed 预校准字段");
    text.insert(match.position() + match.length(), '\n' + marker + '\n' + join(globals, "\n"));
    for (const std::string suffix : {"NS1", "NS2"}) {
        const auto anchor = "    $Seed预校准索引 = $Seed预校准索引_" + suffix;
        text = once(std::move(text), anchor, anchor + "\n    $消耗帧预校准修正 = $消耗帧预校准修正_" + suffix+"\n    $消耗帧预校准存在 = $消耗帧预校准存在_"+suffix, "2.0 模板的 NX Seed 预校准选择分支数量异常");
    }
    auto original = signature_block(text, "FUNC 记录固定延迟并开始自动乱数(): INT");
    const std::string recalc = "    $校准成功 = 重新计算等待参数()";
    auto block = once(original, recalc, "    IF $消耗帧预校准存在 == 1\n        # 缓存是总执行修正，替换首轮基线，不能再次相加。\n        $消耗帧实际执行修正量 = $消耗帧预校准修正\n        $消耗帧本次新增修正量 = 0\n        PRINT 原版预校准：恢复总执行修正 & $消耗帧实际执行修正量 & \" ADV；替换首轮固定基线\"\n    ENDIF\n" + recalc, "2.0 固定延迟函数缺少唯一的等待参数重算入口");
    text = replace(std::move(text), original, block, 1);
    if (!config.at("enabled").get<bool>()) return text;
    const auto& context = config.at("context");
    std::string head = "PRECALIBRATION_UPDATE|V=1|GAME=" + ecs::encode_utf8(ecs::upper(ecs::codepoints(context.at("game").get<std::string>())));
    for (const auto& [field, key] : std::vector<std::pair<std::string, std::string>>{{"NX", "nx_model"},{"MODE","seed_mode"},{"STARTUP","seed_startup_scheme"},{"ENTRY","entry"},{"KIND","kind"}})
        head += "|" + field + "=" + ecs::python_string(context.at(key));
    head += "|SEED_INDEX=";
    const std::string marker_line = "        PRINT \"" + head + "\" & $Seed累计修正索引 & \"|FRAME_PRE=\" & $消耗帧实际执行修正量 & \"|FRAME_ENABLED=" + (frame ? "1" : "0") + "|CACHE=2|SEMANTICS=TOTAL|K=314|SEED_MS=\" & $SeedMS & \"|F1=\" & $F1等待帧 & \"|TV=\" & $TV等待帧 & \"|F2=\" & $F2等待帧 & \"|MENU=\" & $帧轴菜单奇偶开关";
    original = signature_block(text, "FUNC 执行自动校准与等待更新(): INT");
    const std::string terminal = "        PRINT 已命中目标，脚本停止";
    block = once(original, terminal, marker_line + '\n' + terminal, "2.0 自动校准函数缺少唯一的完整目标命中分支");
    text = replace(std::move(text), original, block, 1);
    const std::string attempt = "        $本轮流程结果 = 执行RNG启动与目标获取()";
    text = once(std::move(text), attempt, "        CALL 清空最近出闪检测\n" + attempt + "\n        CALL 保存目标出闪预校准", "2.0 模板缺少唯一目标获取入口，拒绝猜测出闪预校准位置");
    const auto dex = ecs_literal(config.at("target_species_id"));
    const auto shiny = marker_line + " & \"|EVIDENCE=TARGET_SHINY|TARGET_DEX=" + dex + "|OBSERVED_DEX=" + dex + "\"";
    return text + "\n\nFUNC 保存目标出闪预校准\n    IF $更新预校准 == 1 and $循环计数 > 0 and 读取最近出闪检测结果() == 1 and 读取最近出闪检测图鉴编号() == " + dex + '\n' +
        shiny + "\n        PRINT 已确认目标闪光，保存本轮执行修正作为预校准\n    ENDIF\nENDFUNC\n";
}
std::string blackout(std::string text) {
    const auto lit = [](const std::string& key) { return literal("_apply_blackout_r_nx2_early_press_text/" + key).get<std::string>(); };
    boost::smatch match;
    require(boost::regex_search(text, match, pattern("^FUNC 执行RNG启动与目标获取\\(\\): INT\\n(?s:.*?)^ENDFUNC")), "主脚本缺少RNG启动函数，无法调整Blackout R时机");
    const auto original = match.str();
    if (original.find(lit("marker")) != std::string::npos) return text;
    require(count(original, lit("original")) == 1 && count(original, "        WAIT 4700\n") == 1, "Blackout启动时序不符合已知结构，拒绝调整未知等待");
    auto block = replace(replace(original, lit("original"), lit("updated"), 1), "        WAIT 4700\n", "        WAIT $SeedBlackout起始等待MS\n", 1);
    const auto anchor = lit("anchor");
    block = once(std::move(block), anchor,
        "    IF $SeedBlackoutR提前MS > 0\n        PRINT \"Blackout R启动测试: 提前 \" & $SeedBlackoutR提前MS & \" ms；起始等待 \" & $SeedBlackout起始等待MS & \" ms；保持 \" & $SeedBlackout肩键保持MS & \" ms\"\n    ENDIF\n" + anchor,
        "Blackout启动原点不唯一，无法添加测试时序记录");
    return replace(std::move(text), original, block, 1);
}
}
Json configure_template(const Json& params) {
    const auto& plan = params.at("plan");
    const auto payload = params.value("options", Json::object());
    auto options = options_for(payload, plan);
    const auto entry_value = payload.value("entry", Json("formal"));
    require(entry_value == "formal" || entry_value == "timeline", "未知火叶脚本入口");
    const auto entry = entry_value.get<std::string>();
    const auto store = std::filesystem::absolute(Path(wide(params.at("calibrationStore").get<std::string>()))).lexically_normal();
    Json libraries=Json::object();
    if(options.at("controller_version")==1 && params.contains("source")) {
        const auto library=Path(wide(params.at("source").get<std::string>()))/L"lib";
        if(std::filesystem::is_directory(library))for(const auto& file:std::filesystem::recursive_directory_iterator(library))
            if(file.is_regular_file() && file.path().extension()==L".ecs")libraries[utf8(file.path().lexically_relative(library).generic_wstring())]=sha256(read_bytes(file.path()));
    }
    const auto config = load_calibration(plan, options, entry, store, params.at("template").get<std::string>(),libraries);
    auto text = configure(params.at("template").get<std::string>(), plan, options);
    text = shortcut(std::move(text), entry);
    text = home_buffer(std::move(text), entry, ecs::truth(options.at("home_buffer_adaptive_threshold")));
    text = trust_gates(seed_hold(std::move(text)));
    if (options.at("japanese_starter").get<bool>()) text = japanese_starter(std::move(text));
    bool manual=false;
    for(const char* key:{"precalibration_seed_ns1","precalibration_seed_ns2","precalibration_frame_ns1","precalibration_frame_ns2"})manual=manual || !options.at(key).is_null();
    if (options.at("controller_version")==1 && (config.at("enabled").get<bool>() || manual)) text = regular_precalibration(std::move(text), options, config);
    text = blackout(std::move(text));
    const auto marker = constant("WILD_PID_RETRY_LIMIT_MARKER");
    if (text.find(marker) == std::string::npos)
        text = once(std::move(text), constant("WILD_PID_RETRY_LIMIT_IMPORTED"), marker + '\n' + constant("WILD_PID_RETRY_LIMIT_RUNTIME"), "2.0 模板的野生 PID 尝试上限不唯一，拒绝生成运行副本");
    return {{"text", text}, {"options", options}, {"precalibration", config}};
}
namespace detail {
Json execution_options(const Json& payload, const Json& plan) { return options_for(payload, plan); }
std::string mode3_mapping(std::string text) { return mode3(std::move(text)); }
void finalize_project(const Path& main, const Json& plan, const Json& payload) {
    const auto options = options_for(payload, plan);
    auto text = read_text(main, false);
    const auto values = user_values(plan, options);
    const auto marker = text.find("# ============================进阶设置");
    require(marker != std::string::npos, "生成脚本缺少进阶设置分界标记，无法核对写入参数");
    const auto user_text = text.substr(0, marker);
    std::map<std::string, std::string> assignments_found;
    // Each line is checked separately, matching the original validator.
    for (const auto& line : lines(user_text)) {
        const auto stripped = trim(line);
        if (!stripped.starts_with('$')) continue;
        const auto equal = stripped.find('=');
        if (equal == std::string::npos) continue;
        const auto name = trim(stripped.substr(1, equal - 1));
        const auto points = ecs::codepoints(name);
        if (name.empty() || std::any_of(points.begin(), points.end(), ecs::whitespace)) continue;
        assignments_found[name] = trim(stripped.substr(equal + 1));
    }
    for (auto it = values.begin(); it != values.end(); ++it) {
        const auto actual = assignments_found.contains(it.key()) ? Json(assignments_found.at(it.key())) : Json();
        const auto wanted = ecs_literal(it.value());
        require(actual == wanted, "生成脚本参数不一致: $" + it.key() + " 应为 " + wanted + "，实际为 " + ecs::repr(actual));
    }
    auto all = expansion(options);
    all["出闪录像"] = int(options.at("record_shiny_video").get<bool>());
    all["非目标闪光停止"] = int(wild(plan) && options.at("stop_on_non_target_shiny").get<bool>());
    for (auto it = all.begin(); it != all.end(); ++it) {
        const auto regex = pattern("^\\s*\\$" + quoted_regex(it.key()) + "\\s*=\\s*([^\\n]*?)\\s*$");
        Json matches = Json::array();
        for (auto found = boost::sregex_iterator(text.begin(), text.end(), regex); found != boost::sregex_iterator(); ++found) matches.push_back((*found)[1].str());
        const auto wanted = ecs_literal(it.value());
        require(matches == Json::array({wanted}), "生成脚本参数不一致: $" + it.key() + " 应为 " + wanted + "，实际为 " + ecs::repr(matches));
    }
    const auto refinement = refinement_options(payload);
    for (const auto& [name, key] : std::vector<std::pair<std::string, std::string>>{
        {"自适应细分糖果预算", "refinement_candy_budget"}, {"自适应细分时间预算MS", "refinement_time_budget_ms"}}) {
        auto [updated, total] = substitute(text, "^\\$" + name + " = \\d+$", "$" + name + " = " + ecs_literal(refinement.at(key)));
        require(total == 1, "生成脚本缺少自适应细分预算: " + name); text = std::move(updated);
    }
    write_text(main, text);
    const auto manifest_path = main.parent_path() / L"plan.json";
    auto manifest = Json::parse(read_text(manifest_path, false));
    auto policy = refinement;
    policy["policy"] = "GUI_ADAPTIVE_REFINEMENT_V1"; policy["origin"] = "application_authored";
    manifest["runtime_overrides"]["candidate_refinement"] = policy;
    write_text(manifest_path, manifest.dump(2) + '\n');
    if (payload.value("auto_complete_pokedex", Json()) != true) return;
    const std::string attempt = "        $本轮流程结果 = 执行RNG启动与目标获取()", reset = "        CALL 清空最近出闪检测\n";
    require(count(text, attempt) == 1, "火叶模板缺少唯一目标获取入口，无法记录图鉴完成证据");
    if (text.find(reset + attempt) == std::string::npos) text = replace(std::move(text), attempt, reset + attempt, 1);
    text = replace(std::move(text), attempt, attempt + "\n        CALL 记录图鉴目标出闪", 1);
    const auto dex = std::to_string(species(plan));
    text += "\n\nFUNC 记录图鉴目标出闪\n    IF $循环计数 > 0 and 读取最近出闪检测结果() == 1 and 读取最近出闪检测图鉴编号() == " + dex +
        "\n        PRINT \"FRLG_TARGET_CONFIRMED|V=1|DEX=" + dex + "|KIND=TARGET_SHINY\"\n    ENDIF\nENDFUNC\n";
    write_text(main, text);
}
}
}

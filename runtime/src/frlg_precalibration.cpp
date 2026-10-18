// Compatibility adapter for the frozen automation/precalibration.py store.
// Cryptography and durable replacement use Windows CNG and filesystem APIs.
#include "frlg_precalibration.hpp"
#include "ecs_value.hpp"
#include <bcrypt.h>
#include <array>
#include <fstream>
#include <iomanip>
#include <regex>
#include <set>
#include <sstream>

namespace poke::frlg::precalibration {
namespace {
constexpr const char* prefix = "PRECALIBRATION_UPDATE";
constexpr const char* invalid_marker = "预校准成功标记不完整或格式无效，未更新记录";
constexpr const char* mismatched_marker = "预校准成功标记与本次生成上下文不一致，未更新记录";
const std::array<const char*, 6> record_fields{"seed_ns1", "seed_ns2", "frame_ns1", "frame_ns2", "held_pre", "pickup_pre"};
[[noreturn]] void invalid(const std::string& message) { throw Error("INVALID_ARGUMENT", message); }
void require(bool ok, const std::string& message) { if (!ok) invalid(message); }
std::string text(const Json& value) { return ecs::python_string(value); }
std::string strip(const std::string& value) { return ecs::encode_utf8(ecs::trim(ecs::codepoints(value))); }
std::string upper(const Json& value) { return ecs::encode_utf8(ecs::upper(ecs::trim(ecs::codepoints(text(value))))); }
std::string game_name(const Json& value) {
    const auto name = ecs::encode_utf8(ecs::lower(ecs::trim(ecs::codepoints(text(value)))));
    if (std::set<std::string>{"fr", "火红", "firered", "fire red", "fire_red"}.contains(name) || name.starts_with("fr_")) return "fr";
    if (std::set<std::string>{"lg", "叶绿", "leafgreen", "leaf green", "leaf_green"}.contains(name) || name.starts_with("lg_")) return "lg";
    invalid("预校准上下文的游戏无效: " + ecs::repr(value));
}
std::string entry_name(const Json& value) {
    const auto name = upper(value);
    if (std::set<std::string>{"FORMAL", "正式", "正式版", "WAIT"}.contains(name)) return "FORMAL";
    if (std::set<std::string>{"TIMELINE", "时间轴", "时间轴版", "TV"}.contains(name)) return "TIMELINE";
    invalid("预校准上下文的脚本入口无效: " + ecs::repr(value));
}
std::string kind_name(const Json& value) {
    const auto name = upper(value);
    static const std::map<std::string, std::string> aliases{{"STATIC","STATIC"},{"定点","STATIC"},
        {"WILD","WILD"},{"野生","WILD"},{"EGG","EGG"},{"孵蛋","EGG"},{"STARTER","STARTER"},{"御三家","STARTER"}};
    if (auto found = aliases.find(name); found != aliases.end()) return found->second;
    invalid("预校准上下文的流程类型无效: " + ecs::repr(value));
}
ecs::Integer python_int(const Json& value) {
    if (value.is_boolean()) return value.get<bool>() ? 1 : 0;
    if (value.is_number_integer()) return ecs::integer(value);
    if (value.is_number_float()) return ecs::Integer(value.get<double>());
    if (value.is_string()) return ecs::parse_integer(ecs::codepoints(value.get<std::string>()));
    invalid("预校准上下文的NX机型、Seed模式和启动方案必须是整数");
}
std::string hash(const std::string& value) {
    BCRYPT_ALG_HANDLE algorithm = nullptr;
    BCRYPT_HASH_HANDLE handle = nullptr;
    struct Cleanup { BCRYPT_ALG_HANDLE& a; BCRYPT_HASH_HANDLE& h;
        ~Cleanup() { if (h) BCryptDestroyHash(h); if (a) BCryptCloseAlgorithmProvider(a, 0); }
    } cleanup{algorithm, handle};
    std::array<unsigned char, 32> digest{};
    if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0 ||
        BCryptCreateHash(algorithm, &handle, nullptr, 0, nullptr, 0, 0) < 0 ||
        BCryptHashData(handle, reinterpret_cast<PUCHAR>(const_cast<char*>(value.data())), static_cast<ULONG>(value.size()), 0) < 0 ||
        BCryptFinishHash(handle, digest.data(), static_cast<ULONG>(digest.size()), 0) < 0)
        throw Error("HASH_FAILED", "Cannot compute calibration context fingerprint");
    std::ostringstream result; result << std::hex << std::setfill('0');
    for (const auto byte : digest) result << std::setw(2) << static_cast<unsigned>(byte);
    return result.str();
}
Json read_json(const std::filesystem::path& path, const std::string& error_prefix) {
    try {
        std::ifstream file(path, std::ios::binary);
        if (!file) throw std::runtime_error("无法读取 " + utf8(path.wstring()));
        std::string contents((std::istreambuf_iterator<char>(file)), {});
        if (contents.starts_with("\xef\xbb\xbf")) throw std::runtime_error("Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)");
        return Json::parse(contents);
    } catch (const std::exception& error) { invalid(error_prefix + error.what()); }
}
Json load_store(const std::filesystem::path& path) {
    if (!std::filesystem::is_regular_file(path)) return {{"schema", 1}, {"records", Json::object()}};
    const auto store = read_json(path, "预校准记录读取失败，原文件保留: ");
    require(store.is_object() && (store.value("schema", Json()) == 1 || store.value("schema", Json()) == true), "预校准记录格式或版本不支持，原文件保留");
    require(store.contains("records") && store["records"].is_object(), "预校准记录缺少records对象，原文件保留");
    return {{"schema", 1}, {"records", store["records"]}};
}
void validate_value(const std::string& name, const Json& value) {
    require(value.is_number_integer(), "预校准值" + name + "必须是整数");
    const auto number = ecs::integer(value);
    const int limit = name.starts_with("seed_") ? 10000 : 1000000;
    require(number >= -limit && number <= limit, "预校准值" + name + "超出允许范围");
}
Json validate_evidence(const Json& value) {
    require(value.is_object() && value.contains("kind") && value["kind"].is_string() &&
        std::set<std::string>{"full_target_hit", "target_shiny", "user_confirmed_target_shiny"}.contains(value["kind"].get<std::string>()), "预校准来源记录无效");
    // Python's default JSON separators add one space after every comma/colon.
    auto encoded = value.dump();
    size_t extra = 0; bool quoted = false, escaped = false;
    for (const auto c : encoded) {
        if (!quoted && (c == ',' || c == ':')) ++extra;
        if (c == '"' && !escaped) quoted = !quoted;
        if (quoted && c == '\\' && !escaped) escaped = true; else escaped = false;
    }
    require(encoded.size() + extra <= 32768, "预校准来源记录无效");
    return value;
}
Json empty_record(const Json& context) {
    Json result = {{"context", context}};
    for (const auto field : record_fields) result[field] = nullptr;
    return result;
}
Json validate_record(const Json& value, const Json& context) {
    bool match = false;
    try { match = value.is_object() && value.contains("context") && normalize_context(value["context"]) == context; } catch (...) {}
    require(match, "预校准记录与当前上下文不一致");
    auto result = empty_record(context);
    for (const auto field : record_fields) {
        if (!value.contains(field) || value[field].is_null()) continue;
        require(value[field].is_number_integer(), std::string("预校准记录字段") + field + "必须是整数");
        validate_value(field, value[field]); result[field] = value[field];
    }
    if (value.contains("updated_at")) {
        require(value["updated_at"].is_string(), "预校准记录更新时间格式无效");
        result["updated_at"] = value["updated_at"];
    }
    if (value.contains("evidence")) result["evidence"] = validate_evidence(value["evidence"]);
    return result;
}
std::string legacy_key(Json context) { context.erase("seed_startup_scheme"); return hash(context.dump()); }
std::string timestamp() {
    const auto now = std::chrono::system_clock::now();
    const auto time = std::chrono::system_clock::to_time_t(now);
    std::tm utc{}; gmtime_s(&utc, &time);
    const auto micros = std::chrono::duration_cast<std::chrono::microseconds>(now.time_since_epoch()).count() % 1000000;
    std::ostringstream out; out << std::put_time(&utc, "%Y-%m-%dT%H:%M:%S") << '.' << std::setw(6) << std::setfill('0') << micros << "+00:00";
    return out.str();
}
void write_atomic(const std::filesystem::path& path, const Json& value) {
    std::filesystem::create_directories(path.parent_path());
    const auto temporary = path.parent_path() / (path.filename().wstring() + L"." + wide(uuid()) + L".tmp");
    struct Cleanup { std::filesystem::path path; ~Cleanup() { std::error_code ignored; std::filesystem::remove(path, ignored); } } cleanup{temporary};
    Handle file(CreateFileW(temporary.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr));
    if (file.get() == INVALID_HANDLE_VALUE) throw Error("IO_ERROR", "预校准记录写入失败，原文件保留");
    const auto bytes = value.dump(2) + "\n"; size_t written = 0;
    while (written < bytes.size()) {
        DWORD count = 0;
        if (!WriteFile(file.get(), bytes.data() + written, static_cast<DWORD>(std::min<size_t>(bytes.size() - written, MAXDWORD)), &count, nullptr) || !count)
            throw Error("IO_ERROR", "预校准记录写入失败，原文件保留");
        written += count;
    }
    if (!FlushFileBuffers(file.get())) throw Error("IO_ERROR", "预校准记录写入失败，原文件保留");
    file.reset();
    if (!MoveFileExW(temporary.c_str(), path.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH))
        throw Error("IO_ERROR", "预校准记录写入失败，原文件保留");
}
using Marker = std::map<std::string, Json>;
std::optional<Marker> parse_marker(const std::string& text) {
    static const std::regex ansi("\x1b(?:[@-Z\\\\-_]|\\[[0-?]*[ -/]*[@-~])");
    const auto clean = std::regex_replace(text, ansi, "");
    std::string last, preferred;
    const std::string start_text = std::string(prefix) + '|';
    for (size_t cursor = 0;;) {
        const auto start = clean.find(start_text, cursor); if (start == std::string::npos) break;
        const auto stop = clean.find_first_of("\r\n", start);
        cursor = stop == std::string::npos ? clean.size() : stop;
        const auto candidate = clean.substr(start, cursor - start);
        if (candidate.size() == start_text.size()) continue;
        last = candidate;
        if (candidate.find("|EVIDENCE=TARGET_SHINY") == std::string::npos) preferred = candidate;
    }
    const auto selected = preferred.empty() ? last : preferred;
    if (selected.empty() || selected.back() == '|') return {};
    const std::set<std::string> integers{"V","NX","MODE","STARTUP","SEED_INDEX","FRAME_PRE","FRAME_ENABLED","HELD_PRE","PICKUP_PRE","TARGET_DEX","OBSERVED_DEX","CACHE","K","SEED_MS","F1","TV","F2","MENU"};
    Marker result;
    for (size_t cursor = start_text.size(); cursor < selected.size();) {
        const auto next = selected.find('|', cursor);
        const auto item = selected.substr(cursor, next == std::string::npos ? selected.size() - cursor : next - cursor);
        const auto equal = item.find('=');
        if (!equal || equal == std::string::npos) return {};
        const auto key = item.substr(0, equal), value = item.substr(equal + 1);
        if (result.contains(key)) return {};
        try { result[key] = integers.contains(key) ? ecs::integer_value(ecs::parse_integer(ecs::codepoints(value))) : Json(strip(value)); }
        catch (...) { return {}; }
        if (next == std::string::npos) break; cursor = next + 1;
    }
    if (result["V"] != 1) return {};
    if (result.contains("EVIDENCE")) {
        if (result["EVIDENCE"] != "TARGET_SHINY" || !result["TARGET_DEX"].is_number_integer() ||
            ecs::integer(result["TARGET_DEX"]) < 1 || ecs::integer(result["TARGET_DEX"]) > 386 || result["OBSERVED_DEX"] != result["TARGET_DEX"]) return {};
    }
    for (const auto key : {"GAME","NX","MODE","ENTRY","KIND","SEED_INDEX","FRAME_ENABLED"}) if (!result.contains(key)) return {};
    if (result["NX"] != 1 && result["NX"] != 2) return {};
    if (!result["MODE"].is_number_integer() || ecs::integer(result["MODE"]) < 0 || ecs::integer(result["MODE"]) > 10) return {};
    if (!result.contains("STARTUP")) result["STARTUP"] = 0;
    if (result["STARTUP"] != 0 && result["STARTUP"] != 1) return {};
    if (result["FRAME_ENABLED"] != 0 && result["FRAME_ENABLED"] != 1) return {};
    if (result["KIND"] == "EGG") { if (!result.contains("HELD_PRE") || !result.contains("PICKUP_PRE")) return {}; }
    else if (!result.contains("FRAME_PRE")) return {};
    return result;
}
Json marker_updates(const Marker& marker, const Json& context) {
    Json updates;
    try {
        const Json actual = {{"game", marker.at("GAME")}, {"nx_model", marker.at("NX")}, {"seed_mode", marker.at("MODE")},
            {"entry", marker.at("ENTRY")}, {"kind", marker.at("KIND")}, {"seed_startup_scheme", marker.at("STARTUP")}};
        if (normalize_context(actual) != context) return nullptr;
        const auto nx = context.at("nx_model").get<int>();
        const auto seed = nx == 1 ? "seed_ns1" : "seed_ns2", frame = nx == 1 ? "frame_ns1" : "frame_ns2";
        validate_value(seed, marker.at("SEED_INDEX")); updates[seed] = marker.at("SEED_INDEX");
        if (marker.at("KIND") == "EGG") {
            for (const auto& [field, key] : std::array<std::pair<const char*, const char*>, 2>{{{"held_pre","HELD_PRE"},{"pickup_pre","PICKUP_PRE"}}}) {
                validate_value(field, marker.at(key)); updates[field] = marker.at(key);
            }
        } else {
            validate_value(frame, marker.at("FRAME_PRE"));
            if (marker.at("FRAME_ENABLED") != 0) updates[frame] = marker.at("FRAME_PRE");
        }
        return updates;
    } catch (...) { return nullptr; }
}
}

Json normalize_context(const Json& value) {
    require(value.is_object(), "预校准上下文必须是对象");
    for (const auto field : {"game", "nx_model", "seed_mode", "entry", "kind"})
        require(value.contains(field), std::string("预校准上下文缺少字段: ") + field);
    const auto game = game_name(value["game"]);
    ecs::Integer nx, mode, startup;
    try { nx = python_int(value["nx_model"]); mode = python_int(value["seed_mode"]); startup = python_int(value.value("seed_startup_scheme", Json(0))); }
    catch (...) { invalid("预校准上下文的NX机型、Seed模式和启动方案必须是整数"); }
    require(nx == 1 || nx == 2, "预校准上下文的NX机型必须是1或2");
    require(mode >= 0 && mode <= 10, "预校准上下文的Seed模式必须在0-10之间");
    require(startup == 0 || startup == 1, "预校准上下文的Seed启动方案必须是0或1");
    return {{"game", game}, {"nx_model", nx.convert_to<int>()}, {"seed_mode", mode.convert_to<int>()},
        {"seed_startup_scheme", startup.convert_to<int>()}, {"entry", entry_name(value["entry"])}, {"kind", kind_name(value["kind"])}};
}
std::string context_key(const Json& context) { return hash(normalize_context(context).dump()); }
void validate_project(const std::filesystem::path& root,const std::string& script) {
    const bool v2=script.find("# FRLG_CALIBRATION_V2 controller_version=2")!=std::string::npos;
    const auto manifest_path=root/L"plan.json";
    const std::string stale="火叶生成项目版本已过期，请通过火叶页面重新搜索并正常开始运行";
    if(!std::filesystem::is_regular_file(manifest_path)) {
        require(!v2 && !(script.find("FUNC 执行自动校准与等待更新")!=std::string::npos && script.find("$TV单次消耗帧 = 314")!=std::string::npos),stale);
        return;
    }
    const auto manifest=read_json(manifest_path,"火叶生成项目清单无法读取: ");
    if(!manifest.contains("easycon118_options") || !manifest.contains("plan"))return;
    const auto options=manifest.at("easycon118_options");
    require(options.value("controller_selection_version",0)==2,stale);
    if(options.value("controller_version",0)==1) {
        require(!v2 && manifest.at("precalibration").value("cache_version",0)==2,stale);return;
    }
    require(options.value("controller_version",0)==2 && v2 && std::filesystem::is_regular_file(root/L"calibration_v2.json"),stale);
    const auto config=read_json(root/L"calibration_v2.json","V2 执行配置无法读取: ");
    require(config.value("controller_version",0)==2 && config.value("policy_version",0)==2 && config.value("tv_adv_per_frame",0)==313,"V2 执行配置必须使用 controller=2 / policy=2 / K=313");
    require(config==manifest.at("runtime_overrides").at("calibration_v2"),"V2 执行配置与生成清单不一致，请重新生成");
    require(Json(hash(script))==config.at("context").at("frame_identity").at("script_sha256"),"V2 脚本与生成指纹不一致，请重新生成");
    for(const auto& [name,expected]:config.at("context").at("frame_identity").at("timing_libraries").items()) {
        require(name.find('/')==std::string::npos && name.find('\\')==std::string::npos && name!="..","V2 库路径无效");
        std::ifstream file(root/L"lib"/wide(name),std::ios::binary);
        require(file.good(),"V2 计时库缺失，请重新生成");
        const std::string bytes((std::istreambuf_iterator<char>(file)),{});
        require(Json(hash(bytes))==expected,"V2 计时库与生成指纹不一致，请重新生成");
    }
}
Json read_legacy_total_record(const std::filesystem::path& path,const Json& identity) {
    if(!std::filesystem::is_regular_file(path))return nullptr;
    const auto store=read_json(path,"原版总量预校准读取失败，原文件保留: ");
    require(store.value("schema",0)==2 && store.value("controller_version",0)==1 && store.value("tv_adv_per_frame",0)==314,"原版总量预校准版本不兼容");
    const auto record=store.at("records").value(hash(identity.dump()),Json());
    if(record.is_null())return nullptr;
    require(record.at("identity")==identity && record.at("frame_semantics")=="total_executed_correction","原版总量预校准上下文不匹配");
    auto result=validate_record(record,normalize_context(identity.at("context")));
    result["executed_request"]=record.at("executed_request");
    return result;
}
Json read_record(const std::filesystem::path& path, const Json& raw_context) {
    const auto context = normalize_context(raw_context), store = load_store(path);
    const auto& records = store["records"];
    auto raw = records.value(context_key(context), Json());
    if (raw.is_null() && context["seed_startup_scheme"] == 0) raw = records.value(legacy_key(context), Json());
    return raw.is_null() ? raw : validate_record(raw, context);
}
Json read_v2_record(const std::filesystem::path& path, const Json& context) {
    if (!std::filesystem::is_regular_file(path)) return nullptr;
    const auto store=read_json(path,"V2 校准记录读取失败: ");
    if (store.value("schema",0)!=2) return nullptr;
    const auto key=hash(context.dump());
    Json selected=nullptr;std::string selected_time;
    // Successful menu branches and unfinished checkpoints never share a slot.
    for (const char* section:{"checkpoints","successes"}) {
        const auto entries=store.value(section,Json::object());
        for(const auto& id:{key,key+"/menu_off",key+"/menu_on"}) {
            if(!entries.contains(id))continue;
            const auto& entry=entries.at(id);if(entry.value("context",Json())!=context)continue;
            const auto s=entry.value("snapshot",Json::object());
            if(s.value("schema",0)!=2||s.value("controller_version",0)!=context.at("controller_version")
                ||s.value("policy_version",0)!=context.at("policy_version")||s.value("tv_adv_per_frame",0)!=context.at("tv_adv_per_frame"))continue;
            if(std::string(section)=="checkpoints")return s;
            const auto time=entry.value("updated_at",std::string());
            if(selected.is_null()||time>=selected_time){selected=s;selected_time=time;}
        }
    }
    return selected;
}
void write_v2_checkpoint(const std::filesystem::path& path,const Json& snapshot) { write_atomic(path,snapshot); }
void write_v2_record(const std::filesystem::path& path,const Json& context,const Json& snapshot) {
    require(snapshot.value("schema",0)==2 && snapshot.value("controller_version",0)==2,"V2 检查点版本无效");
    Json store={{"schema",2},{"successes",Json::object()},{"checkpoints",Json::object()},
        {"seed_models",Json::object()},{"frame_models",Json::object()}};
    if(std::filesystem::is_regular_file(path)) {
        store=read_json(path,"V2 校准记录读取失败，原文件保留: ");
        require(store.value("schema",0)==2,"V2 校准记录版本不兼容，原文件保留");
    }
    const bool success=!snapshot.at("success").is_null();
    const auto key=hash(context.dump());
    const auto branch=snapshot.at("incumbent").at("menu").get<bool>()?"menu_on":"menu_off";
    const auto record_key=success?key+"/"+branch:key;
    store[success?"successes":"checkpoints"][record_key]={{"context",context},{"snapshot",snapshot},{"updated_at",timestamp()}};
    if(success)store["checkpoints"].erase(key);
    // Startup and frame identities remain separate; these are evidence summaries,
    // not transferable exact waits for another target or menu branch.
    store["seed_models"][context.at("seed_key").get<std::string>()]={{"last_context",key},{"reuse","audit_only"}};
    store["frame_models"][context.at("frame_key").get<std::string>()+"/"+branch]={{"last_context",key},{"record_key",record_key},{"reuse","audit_only"}};
    write_atomic(path,store);
}
Json finalize(const Json& params) {
    const Json absent = {{"calibrationUpdated", false}, {"record", nullptr}};
    const auto manifest_path = std::filesystem::path(wide(params.at("manifest").get<std::string>()));
    if (!std::filesystem::is_regular_file(manifest_path)) return absent;
    const auto manifest = read_json(manifest_path, "预校准生成清单读取失败，未更新记录: ");
    require(manifest.is_object(), "预校准生成清单格式无效，未更新记录");
    const auto config = manifest.value("precalibration", Json());
    if (!config.is_object() || config.value("enabled", Json()) != Json(true)) return absent;
    if(config.value("controller_version",0)==2) {
        const auto path=manifest_path.parent_path()/L"calibration_v2_checkpoint.json";
        if(!std::filesystem::is_regular_file(path))return absent;
        const auto snapshot=read_json(path,"V2 本次执行记录读取失败: ");
        if(snapshot.value("schema",0)!=2||snapshot.at("success").is_null())return absent;
        return {{"calibrationUpdated",true},{"record",{{"evidence",snapshot.at("success")},{"controller_version",2}}}};
    }
    require(config.contains("context"), "预校准生成清单缺少上下文，未更新记录");
    const auto log = params.value("log", std::string());
    const auto parsed = parse_marker(log);
    if (parsed && parsed->contains("EVIDENCE") && parsed->at("EVIDENCE") == "TARGET_SHINY")
        require(parsed->at("TARGET_DEX") == config.value("target_species_id", Json()), "出闪预校准标记不是本次方案目标，未更新记录");
    if (log.find(prefix) == std::string::npos) return absent;
    require(parsed.has_value(), invalid_marker);
    const auto context = normalize_context(config["context"]), updates = marker_updates(*parsed, context);
    require(!updates.is_null(), mismatched_marker);
    if(config.value("cache_version",0)==2) {
        require(parsed->contains("CACHE") && parsed->at("CACHE")==2 && parsed->contains("SEMANTICS") && parsed->at("SEMANTICS")=="TOTAL" && parsed->contains("K") && parsed->at("K")==314,"总量预校准缺少执行语义，未更新记录");
        Json request;
        for(const auto& [field,key]:std::vector<std::pair<std::string,std::string>>{{"seed_ms","SEED_MS"},{"f1","F1"},{"tv","TV"},{"f2","F2"},{"menu","MENU"}}) {
            require(parsed->contains(key) && parsed->at(key).is_number_integer() && parsed->at(key)>=0,"总量预校准缺少合法实际执行请求");request[field]=parsed->at(key);
        }
        require(request.at("seed_ms")>0 && request.at("menu")<=1,"总量预校准实际请求无效");
        const auto path=std::filesystem::path(wide(config.at("store").get<std::string>()));
        Json store={{"schema",2},{"controller_version",1},{"tv_adv_per_frame",314},{"records",Json::object()}};
        if(std::filesystem::is_regular_file(path)) {
            store=read_json(path,"原版总量预校准读取失败，原文件保留: ");
            require(store.value("schema",0)==2 && store.value("controller_version",0)==1 && store.value("tv_adv_per_frame",0)==314,"原版总量预校准版本不兼容");
        }
        auto record=empty_record(context);record.update(updates);
        record.update({{"identity",config.at("identity")},{"frame_semantics","total_executed_correction"},{"executed_request",request},{"updated_at",timestamp()},
            {"evidence",parsed->contains("EVIDENCE")?Json{{"kind","target_shiny"},{"target_species_id",parsed->at("TARGET_DEX")}}:Json{{"kind","full_target_hit"}}}});
        store["records"][hash(config.at("identity").dump())]=record;write_atomic(path,store);
        return {{"calibrationUpdated",true},{"record",record}};
    }
    const auto store_path = std::filesystem::absolute(std::filesystem::path(wide(params.at("calibrationStore").get<std::string>())));
    auto store = load_store(store_path);
    const auto key = context_key(context);
    auto old = store["records"].value(key, Json());
    std::string legacy;
    if (old.is_null() && context["seed_startup_scheme"] == 0) { legacy = legacy_key(context); old = store["records"].value(legacy, Json()); }
    auto record = old.is_null() ? empty_record(context) : validate_record(old, context);
    record.update(updates);
    record["evidence"] = parsed->contains("EVIDENCE")
        ? Json{{"kind", "target_shiny"}, {"target_species_id", parsed->at("TARGET_DEX")}} : Json{{"kind", "full_target_hit"}};
    record["updated_at"] = timestamp(); store["records"][key] = record;
    if (!legacy.empty() && legacy != key) store["records"].erase(legacy);
    write_atomic(store_path, store);
    return {{"calibrationUpdated", true}, {"record", record}};
}
}

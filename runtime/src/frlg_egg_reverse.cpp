// FRLG egg session compatibility with frozen project code (GPL-3.0).
// PokeFinder supplies the LCRNG and jump table. The legacy project's Pickup
// order and size-1 option deletion differ from EggGenerator3; keep those rules.
#include "frlg_egg_reverse.hpp"
#include "ecs_value.hpp"
#include <Core/RNG/LCRNG.hpp>
#include <algorithm>
#include <array>
#include <optional>

namespace poke::frlg {
namespace {
using I = int64_t;
using Six = std::array<I, 6>;
I number(const Json& value) { return ecs::integer(value).convert_to<I>(); }
I map_stat(I choice) { constexpr Six order{0, 1, 2, 5, 3, 4}; return order[std::clamp<I>(choice, 0, 5)]; }
size_t assignment_index(I index) {
    if (index < 0) index += 6;
    if (index < 0 || index >= 6) throw Error("IndexError", "list assignment index out of range");
    return static_cast<size_t>(index);
}
ecs::Integer hex_seed(const Json& value) {
    auto text = ecs::trim(ecs::codepoints(ecs::python_string(value)));
    const size_t sign = !text.empty() && (text[0] == U'+' || text[0] == U'-') ? 1 : 0;
    // Python int(base=16) also accepts Unicode decimal zero before x and one
    // underscore immediately after the prefix. Reuse the ECS Unicode parser
    // for the remaining digits, sign and separator validation.
    if (text.size() >= sign + 2 && ecs::decimal(text[sign]) == 0 && (text[sign + 1] == U'x' || text[sign + 1] == U'X')) {
        text[sign] = U'0';
        if (text.size() > sign + 2 && text[sign + 2] == U'_') text.erase(sign + 2, 1);
    }
    return ecs::parse_integer(text, 16);
}
const std::map<std::string, size_t> signatures{
    {"孵蛋反查_设置双亲", 12}, {"孵蛋反查_设置观察", 19}, {"孵蛋反查_设置观察IV", 13}, {"孵蛋反查_设置个体观察", 15},
    {"孵蛋反查_异或16", 2}, {"孵蛋反查_RNG前进一步", 0}, {"孵蛋反查_RNG推进", 1}, {"孵蛋反查_取双亲IV", 2},
    {"孵蛋反查_取可选项", 1}, {"孵蛋反查_删除可选项", 2}, {"孵蛋反查_能力顺序映射", 1}, {"孵蛋反查_应用一项遗传", 2},
    {"孵蛋反查_应用FRLG遗传", 0}, {"孵蛋反查_计算实际性别", 1}, {"孵蛋反查_当前IV匹配", 0}, {"孵蛋反查_当前结果匹配", 0},
    {"孵蛋反查_保存当前结果", 0}, {"孵蛋反查_重置结果", 0}, {"孵蛋反查_执行HEX", 12}, {"孵蛋反查_执行", 12},
    {"孵蛋反查_取总命中数", 0}, {"孵蛋反查_取已保存结果数", 0}, {"孵蛋反查_候选是否唯一", 0},
    {"孵蛋反查_取结果Held帧", 1}, {"孵蛋反查_取结果Pickup帧", 1}, {"孵蛋反查_取结果PID高", 1}, {"孵蛋反查_取结果PID低", 1},
    {"孵蛋反查_取结果IV", 2}, {"孵蛋反查_取结果遗传来源", 2}};
}
struct EggReverseSession::Impl {
    ScriptCallbacks tables;
    std::function<bool()> cancelled;
    I parents_set = 0, observation_set = 0, species = 0, nature = -1, gender = -1, ability = -1, shiny = -1, tid = 0, sid = 0;
    Six a{}, b{}, iv_min{}, iv_max{31, 31, 31, 31, 31, 31}, inheritance{}, inheritance_source{};
    std::vector<I> held_frames, held_pid_lows;
    Json results = Json::array();
    I total_hits = 0, save_limit = 0, work_hi = 0, work_lo = 0, random16 = 0;
    std::map<std::string, I> current, threshold_cache;
    std::optional<std::array<I, 3>> inherit_random, parent_random;
    std::optional<Six> options;
    bool invalid_iv_observed = false;
    Impl(ScriptCallbacks callbacks, std::function<bool()> cancel) : tables(std::move(callbacks)), cancelled(std::move(cancel)) {}
    void check() const { if (cancelled && cancelled()) throw ecs::ScriptError("ScriptCancelled", "脚本已取消"); }
    [[noreturn]] static void missing(const std::string& name) { throw Error("AttributeError", "'EggReverseSession' object has no attribute '" + name + "'"); }
    I threshold(I value) {
        const auto key = std::to_string(value);
        if (const auto cached = threshold_cache.find(key); cached != threshold_cache.end()) return cached->second;
        const auto callback = tables.find("取性别阈值");
        const I result = callback == tables.end() ? -1 : number(callback->second(Json::array({value})));
        threshold_cache[key] = result; return result;
    }
    I step() {
        PokeRNG rng((static_cast<uint32_t>(work_hi) << 16) | static_cast<uint32_t>(work_lo));
        const auto state = rng.next(); work_hi = state >> 16; work_lo = state & 65535; random16 = work_hi; return random16;
    }
    I advance(I steps) {
        if (steps <= 0) return 1;
        check();
        PokeRNG rng((static_cast<uint32_t>(work_hi) << 16) | static_cast<uint32_t>(work_lo));
        rng.jump(static_cast<uint32_t>(static_cast<uint64_t>(steps) & 0xffffffffULL));
        const auto state = rng.getSeed(); work_hi = state >> 16; work_lo = state & 65535; random16 = work_hi; return 1;
    }
    I parent_iv(I parent, I stat) const { return (parent == 0 ? a : b)[static_cast<size_t>(std::clamp<I>(stat, 0, 5))]; }
    I option_delete(I start, I size) {
        for (I i = std::max<I>(0, start); i < std::min<I>(5, size - 1); ++i) {
            if (!options) missing("_options");
            (*options)[static_cast<size_t>(i)] = (*options)[static_cast<size_t>(i + 1)];
        }
        return 1;
    }
    I apply_one(I stat, I parent) {
        const size_t index = assignment_index(stat);
        inheritance[index] = parent_iv(parent, stat); inheritance_source[index] = parent + 1; return 1;
    }
    I current_value(const std::string& key, bool required = false) const {
        const auto found = current.find(key);
        if (found != current.end()) return found->second;
        if (required) throw Error("KeyError", ecs::repr(Json(key)));
        return 0;
    }
    I apply_inheritance() {
        inheritance.fill(0); inheritance_source.fill(0); options = Six{0, 1, 2, 3, 4, 5};
        if (!inherit_random) missing("_inherit_random");
        if (!parent_random) missing("_parent_random");
        for (size_t index = 0; index < 3; ++index) {
            const I choice = (*options)[static_cast<size_t>((*inherit_random)[index])];
            apply_one(map_stat(choice), (*parent_random)[index]); option_delete(choice, 5 - static_cast<I>(index));
        }
        for (size_t i = 0; i < 6; ++i) {
            const auto key = "iv" + std::to_string(i);
            const I value = inheritance_source[i] ? inheritance[i] : current_value(key, true);
            current[key] = value;
        }
        return 1;
    }
    I actual_gender(I pid_low) {
        I actual = species;
        if (species == 29 && (pid_low & 32768)) actual = 32;
        else if (species == 314 && (pid_low & 32768)) actual = 313;
        const I ratio = threshold(actual);
        if (ratio < 0) return -1;
        // Frozen Static_性别 uses ECS remainder (towards zero), including
        // negative diagnostic PID words; a byte mask would change the result.
        if (ratio == 255) return 2;
        if (ratio == 254) return 1;
        if (ratio == 0) return 0;
        return pid_low % 256 < ratio ? 1 : 0;
    }
    I iv_match() const {
        for (size_t i = 0; i < 6; ++i) { const I value = current_value("iv" + std::to_string(i)); if (value < iv_min[i] || value > iv_max[i]) return 0; }
        return 1;
    }
    I result_match() {
        const I hi = current_value("pid_hi", true), lo = current_value("pid_lo", true);
        const I actual_nature = ((hi % 25) * 11 + lo % 25) % 25;
        const I actual_ability = lo & 1, actual_gender_value = actual_gender(lo);
        const I actual_shiny = ((tid ^ sid) ^ (hi ^ lo)) < 8 ? 1 : 0;
        if (nature >= 0 && nature != actual_nature) return 0;
        if (gender >= 0 && gender != actual_gender_value) return 0;
        if (ability >= 0 && ability != actual_ability) return 0;
        if (shiny >= 0 && shiny != actual_shiny) return 0;
        current["nature"] = actual_nature; current["gender"] = actual_gender_value; current["ability"] = actual_ability; current["shiny"] = actual_shiny; return 1;
    }
    I save() {
        ++total_hits;
        if (results.size() < static_cast<size_t>(save_limit)) {
            // Evaluate required fields first, preserving KeyError precedence.
            const I held = current_value("held", true), pickup = current_value("pickup", true), hi = current_value("pid_hi", true), lo = current_value("pid_lo", true);
            Six ivs{}; for (size_t i = 0; i < 6; ++i) ivs[i] = current_value("iv" + std::to_string(i));
            results.push_back({{"held", held}, {"pickup", pickup}, {"pid_hi", hi}, {"pid_lo", lo}, {"iv", ivs}, {"inheritance", inheritance_source}});
        }
        return 1;
    }
    I reset_results() { held_frames.clear(); held_pid_lows.clear(); results = Json::array(); total_hits = save_limit = 0; return 1; }
    I set_parents(const Json& args) {
        if (args.size() != 12) { parents_set = 0; return 0; }
        for (const auto& value : args) if (number(value) < 0 || number(value) > 31) { parents_set = 0; return 0; }
        for (size_t i = 0; i < 6; ++i) { a[i] = number(args[i]); b[i] = number(args[i + 6]); }
        parents_set = 1; return 1;
    }
    I set_observation(const Json& args) {
        if (number(args[0]) <= 0 || number(args[1]) < -1 || number(args[1]) > 24 || number(args[2]) < -1 || number(args[2]) > 2 ||
            number(args[3]) < -1 || number(args[3]) > 1 || number(args[4]) < -1 || number(args[4]) > 1 ||
            number(args[5]) < 0 || number(args[5]) > 65535 || number(args[6]) < 0 || number(args[6]) > 65535 || args.size() != 19) { observation_set = 0; return 0; }
        for (size_t i = 0; i < 6; ++i) {
            const I low = number(args[7 + i * 2]), high = number(args[8 + i * 2]);
            if (low < 0 || high > 31 || low > high) {
                // Legacy bug: writes a separate Chinese attribute, leaving a
                // previous valid observation active. Preserve, do not fix here.
                invalid_iv_observed = true; return 0;
            }
        }
        species = number(args[0]); nature = number(args[1]); gender = number(args[2]); ability = number(args[3]); shiny = number(args[4]); tid = number(args[5]); sid = number(args[6]);
        for (size_t i = 0; i < 6; ++i) { iv_min[i] = number(args[7 + i * 2]); iv_max[i] = number(args[8 + i * 2]); }
        observation_set = 1; return 1;
    }
    I execute(const Json& args) {
        reset_results();
        const I relation = number(args[0]), held_seed = number(args[1]), pickup_seed = number(args[2]), held_min = number(args[3]), held_max = number(args[4]),
            pickup_min = number(args[5]), pickup_max = number(args[6]), held_offset = number(args[7]), pickup_offset = number(args[8]), method = number(args[9]), compatibility = number(args[10]), limit = number(args[11]);
        if (!parents_set || !observation_set || (relation != 0 && relation != 1)) return -1;
        if (held_seed < 0 || held_seed > 65535 || pickup_seed < 0 || pickup_seed > 65535 || (relation == 0 && held_seed != pickup_seed)) return -1;
        if (held_min < 0 || held_max < held_min || pickup_min < 0 || pickup_max < pickup_min) return -1;
        if (held_max - held_min > 20000 || pickup_max - pickup_min > 20000) return -1;
        if (held_offset < 0 || pickup_offset < 0 || method < 11 || method > 14 || (compatibility != 20 && compatibility != 50 && compatibility != 70) || limit <= 0 || limit > 256) return -1;
        if (threshold(species) < 0) return -1;
        save_limit = limit; work_hi = 0; work_lo = held_seed; advance(held_min + held_offset);
        auto held_state = std::pair{work_hi, work_lo};
        for (I frame = held_min; frame <= held_max; ++frame) {
            if ((frame - held_min) % 128 == 0) check();
            work_hi = held_state.first; work_lo = held_state.second;
            const I compatibility_random = step(); const auto next = std::pair{work_hi, work_lo};
            const I pid_low = step() % 65534 + 1;
            held_state = next;
            if (compatibility_random * 100 / 65535 >= compatibility) continue;
            const I actual_ability = pid_low & 1, actual_gender_value = actual_gender(pid_low);
            if ((ability >= 0 && actual_ability != ability) || (gender >= 0 && actual_gender_value != gender)) continue;
            held_frames.push_back(frame); held_pid_lows.push_back(pid_low);
        }
        if (held_frames.empty()) return 0;
        work_hi = 0; work_lo = pickup_seed; advance(pickup_min + pickup_offset);
        auto pickup_state = std::pair{work_hi, work_lo};
        for (I frame = pickup_min; frame <= pickup_max; ++frame) {
            if ((frame - pickup_min) % 128 == 0) check();
            work_hi = pickup_state.first; work_lo = pickup_state.second;
            const I pid_hi = step(); const auto next = std::pair{work_hi, work_lo};
            if (method == 11 || method == 13) advance(1);
            const I iv1 = step(); if (method == 12) advance(1); const I iv2 = step();
            advance(method == 11 || method == 12 ? 1 : 2);
            const I inh0 = step() % 6, inh1 = step() % 5, inh2 = step() % 4;
            inherit_random = std::array<I, 3>{inh0, inh1, inh2};
            const I par0 = step() % 2, par1 = step() % 2, par2 = step() % 2;
            parent_random = std::array<I, 3>{par0, par1, par2};
            current = {{"pid_hi", pid_hi}, {"iv0", iv1 & 31}, {"iv1", (iv1 >> 5) & 31}, {"iv2", (iv1 >> 10) & 31},
                {"iv3", (iv2 >> 5) & 31}, {"iv4", (iv2 >> 10) & 31}, {"iv5", iv2 & 31}};
            apply_inheritance();
            if (iv_match()) for (size_t i = 0; i < held_frames.size(); ++i) {
                if (i % 128 == 0) check();
                current["held"] = held_frames[i]; current["pickup"] = frame; current["pid_lo"] = held_pid_lows[i];
                if (result_match()) save();
            }
            pickup_state = next;
        }
        return total_hits;
    }
    I execute_hex(const Json& args) {
        ecs::Integer held, pickup;
        try { held = hex_seed(args[1]); pickup = hex_seed(args[2]); }
        catch (const ecs::ScriptError& error) { if (error.type == "ValueError" || error.type == "TypeError") return -1; throw; }
        auto values = args;
        // Oversized but valid integers enter execute (and reset), whereas a
        // lexical error returns before reset. Never narrow them by wrapping.
        values[1] = held >= 0 && held <= 65535 ? held.convert_to<I>() : -1;
        values[2] = pickup >= 0 && pickup <= 65535 ? pickup.convert_to<I>() : -1;
        return execute(values);
    }
    Json result_value(I index, const std::string& key, I stat = -1) const {
        if (index < 0 || static_cast<uint64_t>(index) >= results.size()) return -1;
        const auto& result = results[static_cast<size_t>(index)];
        if (key == "iv" || key == "inheritance") return stat >= 0 && stat < 6 ? result.at(key)[static_cast<size_t>(stat)] : Json(-1);
        return result.at(key);
    }
    Json call(const std::string& name, const Json& args) {
        if (name == "孵蛋反查_设置双亲") return set_parents(args);
        if (name == "孵蛋反查_设置观察") return set_observation(args);
        if (name == "孵蛋反查_设置观察IV" || name == "孵蛋反查_设置个体观察") {
            const bool individual = name == "孵蛋反查_设置个体观察";
            Json values = Json::array({args[0], individual ? args[1] : Json(-1), individual ? args[2] : Json(-1), -1, -1, 0, 0});
            for (size_t i = individual ? 3 : 1; i < args.size(); ++i) values.push_back(args[i]);
            return set_observation(values);
        }
        if (name == "孵蛋反查_异或16") return ecs::integer_value(ecs::integer(args[0]) ^ ecs::integer(args[1]));
        if (name == "孵蛋反查_RNG前进一步") return step();
        if (name == "孵蛋反查_RNG推进") return advance(number(args[0]));
        if (name == "孵蛋反查_取双亲IV") return parent_iv(number(args[0]), number(args[1]));
        if (name == "孵蛋反查_取可选项") return args[0];
        if (name == "孵蛋反查_删除可选项") return option_delete(number(args[0]), number(args[1]));
        if (name == "孵蛋反查_能力顺序映射") return map_stat(number(args[0]));
        if (name == "孵蛋反查_应用一项遗传") return apply_one(number(args[0]), number(args[1]));
        if (name == "孵蛋反查_应用FRLG遗传") return apply_inheritance();
        if (name == "孵蛋反查_计算实际性别") return actual_gender(number(args[0]));
        if (name == "孵蛋反查_当前IV匹配") return iv_match();
        if (name == "孵蛋反查_当前结果匹配") return result_match();
        if (name == "孵蛋反查_保存当前结果") return save();
        if (name == "孵蛋反查_重置结果") return reset_results();
        if (name == "孵蛋反查_执行") return execute(args);
        if (name == "孵蛋反查_执行HEX") return execute_hex(args);
        if (name == "孵蛋反查_取总命中数") return total_hits;
        if (name == "孵蛋反查_取已保存结果数") return results.size();
        if (name == "孵蛋反查_候选是否唯一") return total_hits == 1 ? 1 : 0;
        if (name == "孵蛋反查_取结果Held帧") return result_value(number(args[0]), "held");
        if (name == "孵蛋反查_取结果Pickup帧") return result_value(number(args[0]), "pickup");
        if (name == "孵蛋反查_取结果PID高") return result_value(number(args[0]), "pid_hi");
        if (name == "孵蛋反查_取结果PID低") return result_value(number(args[0]), "pid_lo");
        if (name == "孵蛋反查_取结果IV") return result_value(number(args[0]), "iv", number(args[1]));
        if (name == "孵蛋反查_取结果遗传来源") return result_value(number(args[0]), "inheritance", number(args[1]));
        throw Error("METHOD_NOT_FOUND", "Unknown egg callback: " + name);
    }
    Json state() const {
        Json value{{"parents_set", parents_set}, {"observation_set", observation_set}, {"A", a}, {"B", b}, {"species", species}, {"nature", nature},
            {"gender", gender}, {"ability", ability}, {"shiny", shiny}, {"tid", tid}, {"sid", sid}, {"iv_min", iv_min}, {"iv_max", iv_max},
            {"held_frames", held_frames}, {"held_pid_lows", held_pid_lows}, {"results", results}, {"total_hits", total_hits}, {"save_limit", save_limit},
            {"work_hi", work_hi}, {"work_lo", work_lo}, {"random16", random16}, {"current", current}, {"inheritance", inheritance}, {"inheritance_source", inheritance_source}};
        if (inherit_random) value["_inherit_random"] = *inherit_random;
        if (parent_random) value["_parent_random"] = *parent_random;
        if (options) value["_options"] = *options;
        if (invalid_iv_observed) value["观察已设置"] = 0;
        return value;
    }
};
EggReverseSession::EggReverseSession(ScriptCallbacks tables, std::function<bool()> cancelled) : impl_(std::make_shared<Impl>(std::move(tables), std::move(cancelled))) {}
ScriptCallbacks EggReverseSession::callbacks() const {
    ScriptCallbacks out;
    for (const auto& [name, arity] : signatures) out[name] = [state = impl_, name, arity](const Json& args) {
        const bool variadic = name == "孵蛋反查_设置双亲" || name == "孵蛋反查_设置观察" || name == "孵蛋反查_设置观察IV" || name == "孵蛋反查_设置个体观察";
        const size_t minimum = name == "孵蛋反查_设置观察" ? 7 : name == "孵蛋反查_设置观察IV" ? 1 : name == "孵蛋反查_设置个体观察" ? 3 : 0;
        if (!args.is_array() || (variadic ? args.size() < minimum : args.size() != arity)) throw Error("INVALID_ARGUMENT", "Invalid argument count for " + name);
        return state->call(name, args);
    };
    return out;
}
Json EggReverseSession::state() const { return impl_->state(); }
Json egg_reverse_command(const Json& params) {
    EggReverseSession egg(params.value("withData", true) ? table_extern_functions(std::filesystem::path(wide(params.at("project").get<std::string>()))) : ScriptCallbacks{});
    const auto callbacks = egg.callbacks(); Json results = Json::array();
    for (const auto& call : params.at("calls")) {
        Json result;
        try { result = {{"result", callbacks.at(call.at("name").get<std::string>())(call.at("args"))}}; }
        catch (const Error& error) { result = {{"error", {{"type", error.code}, {"message", error.what()}}}}; }
        catch (const ecs::ScriptError& error) { result = {{"error", {{"type", error.type}, {"message", error.what()}}}}; }
        if (call.value("snapshot", false)) result["state"] = egg.state();
        results.push_back(std::move(result));
    }
    return {{"results", results}, {"state", egg.state()}};
}
}

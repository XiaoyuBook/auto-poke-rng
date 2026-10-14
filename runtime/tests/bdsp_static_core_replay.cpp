#include "bdsp_scripts.hpp"
#include "bdsp_static_core.hpp"
#include "automation_utilities.hpp"
#include <iostream>

using namespace poke;
using namespace poke::automation;
namespace {
Json error(const std::exception& e) {
    const auto typed = dynamic_cast<const Error*>(&e); const auto script = dynamic_cast<const ecs::ScriptError*>(&e);
    return {{"type", typed ? typed->code : script ? script->type : "RuntimeError"}, {"message", e.what()}};
}
Json counter(const Json& data) {
    const bool timeline = data.at("kind") == "timeline";
    LinearCounter linear; linear.frame_seconds = data.value("frame_seconds", 1.018);
    StaticTimelineCounter clock;
    double now = data.value("now", 100.0); bool stopped = false; int checks = 0;
    Json events = Json::array(), results = Json::array();
    CounterIo io;
    io.monotonic = [&] {return now;};
    io.should_stop = [&] {if (++checks == data.value("stop_check", 0)) stopped = true; return stopped;};
    io.sleep = [&](double seconds) { events.push_back({"sleep", seconds, now}); now += seconds + data.value("sleep_lag", 0.0); if (data.value("stop_sleep", false)) stopped = true; };
    if (!data.value("no_frame", false)) io.on_frame = [&](const Integer& current) { events.push_back({"frame", ecs::integer_value(current), now}); if (data.value("stop_frame", false)) stopped = true; };
    if (!data.value("no_target", false)) io.on_target = [&](const Integer& current) {events.push_back({"target", ecs::integer_value(current), now});};
    auto snapshot = [&] {return timeline ? clock.snapshot() : linear.snapshot();};
    for (const auto& action : data.at("actions")) {
        try {
            Json result; const auto op = action.at("op").get<std::string>();
            if (op == "reset") {
                if (timeline) clock.reset(ecs::integer(action.at("current_advances")), seed_words(action.at("words")), action.at("now"), action);
                else linear.reset(ecs::integer(action.at("current_advances")), ecs::integer(action.at("npc")), action.at("now"));
            } else if (op == "set_current") linear.set_current(ecs::integer(action.at("current_advances")), action.at("now"));
            else if (op == "advance_one_frame") result = ecs::integer_value(linear.advance_one());
            else if (op == "advance_to") result = ecs::integer_value(timeline ? clock.advance_to(action.at("now")) : Integer(linear.advance_to(action.at("now"))));
            else if (op == "run_until") result = ecs::integer_value(timeline ? clock.run_until(ecs::integer(action.at("target_advances")), io) : linear.run_until(ecs::integer(action.at("target_advances")), io));
            else throw Error("AssertionError", op);
            results.push_back({{"result", result}, {"state", snapshot()}});
        } catch (const std::exception& e) { results.push_back({{"error", error(e)}, {"state", snapshot()}}); }
    }
    if (timeline && !data.value("snapshot_immediately", false)) {
        // v1 Python recorder retained each mutable heap until encoding. Rebuild
        // exactly that recorded representation; v2 cases compare real snapshots.
        size_t begin = 0;
        for (size_t i = 0; i < results.size(); ++i) {
            const bool end = i + 1 == results.size() || data.at("actions")[i+1].at("op") == "reset";
            if (end) {
                const auto queue = results[i].at("state").at("_queue");
                for (size_t j = begin; j <= i; ++j) results[j]["state"]["_queue"] = queue;
                begin = i+1;
            }
        }
    }
    return {{"results", results}, {"events", events}, {"clock", now}, {"checks", checks}, {"stopped", stopped}};
}
Json execute(const Json& data) {
    const auto method = data.at("method").get<std::string>();
    if (method == "parse") return script_parameters(data.at("text"));
    if (method == "apply") return apply_script_parameters(data.at("text"), data.at("values"));
    if (method == "replace") return replace_script_parameter(data.at("text"), data.at("name"), ecs::integer(data.at("value")));
    if (method == "teleport") return prepare_teleport_script(data.at("text"), ecs::integer(data.at("value")), data.at("species"));
    if (method == "read_integer") { auto script = data; if (!script.contains("path")) script["path"] = "中文 空格/参数.ecs"; return optional_script_integer(script, data.at("name")); }
    if (method == "offset") return ecs::integer_value(advance_script_offset(data.at("text")));
    if (method == "underground") return zero_underground_advance(data.at("text"));
    if (method == "validate") {
        auto scripts = data.at("scripts");
        for (auto& script : scripts) if (!script.is_null() && !script.contains("path")) script["path"] = "中文 空格/参数.ecs";
        validate_static_scripts(scripts, data.value("options", Json::object())); return nullptr;
    }
    if (method == "search") return decide_static_search(data.at("rows"));
    if (method == "counter") return counter(data);
    const auto& args = data.at("arguments");
    if (method == "reachable") return linear_trigger_reachable(ecs::integer(args.at("target_advances")), ecs::integer(args.at("current_advances")), ecs::integer(args.at("npc")), ecs::integer(args.at("fixed_delay")), args.at("fixed_flash_frames"));
    if (method == "after") return decide_after_static_advance(ecs::integer(args.at("requested_advances")), ecs::integer(args.at("reseed_threshold_frames")));
    if (method == "decide") return decide_static_advance(static_target(data.at("target")), args);
    if (method == "finalize") return finalize_static_flash(static_target(data.at("target")), args);
    throw Error("AssertionError", method);
}
Json wire(Json value) {
    if (ecs::is_integer(value)) { const auto number = ecs::integer(value); if (number > 9007199254740991LL || number < -9007199254740991LL) return ecs::integer_literal(number); }
    if (value.is_object() || value.is_array()) for (auto& item : value) item = wire(std::move(item));
    return value;
}
}
int main() {
    std::cout << Json({{"event", "runtime.ready"}, {"protocol", 1}, {"role", "bdsp-static-core-replay"}}).dump() << std::endl;
    std::string line;
    while (std::getline(std::cin, line)) {
        Json id;
        try {
            const auto message = Json::parse(line); id = message.at("id"); Json result;
            try { result = {{"result", execute(message.at("params"))}}; } catch (const std::exception& e) {result = {{"error", error(e)}};}
            std::cout << Json({{"id", id}, {"ok", true}, {"result", wire(std::move(result))}}).dump() << std::endl;
        } catch (const std::exception& e) {std::cout << Json({{"id", id}, {"ok", false}, {"error", {{"message", e.what()}}}}).dump() << std::endl;}
    }
}

#include "bdsp_tid.hpp"
#include <iostream>

using namespace poke;
using namespace poke::automation;
namespace {
[[noreturn]] void service_error(const Json& spec) {
    if (spec.contains("cause")) {
        try { service_error(spec.at("cause")); }
        catch (...) { std::throw_with_nested(Error(spec.value("type", std::string("RuntimeError")), spec.at("message"))); }
    }
    throw Error(spec.value("type", std::string("RuntimeError")), spec.at("message"));
}
Json replay(const Json& data) {
    const Json words = {"12345678", "87654321", "87654321", "12345678"};
    double clock = data.value("now", 100.0);
    Json events = Json::array(), calls = Json::array(), returns = Json::array();
    size_t captures = 0, searches = 0, sleeps = 0, scripts = 0, progresses = 0;
    bool stopped = false; TidRunner* runner = nullptr;
    auto stop_once = [&] {
        if (stopped) return; stopped = true;
        for (const auto& reason : data.value("stop_reasons", Json::array({"用户　停止； 测试"}))) runner->stop(reason);
    };
    TidIo io;
    io.monotonic = [&] { return clock; }; io.wall_time = [&] { return 10000.0 + clock; };
    io.capture = [&] {
        const auto index = captures++;
        calls.push_back({{"method", "capture"}, {"clock", clock}});
        const auto items = data.value("captures", Json::array({Json::object()})); const auto& item = items.at(std::min(index, items.size()-1));
        clock += item.value("seconds", 0.0);
        if (item.value("stop", false)) stop_once();
        if (item.contains("error")) service_error(item.at("error"));
        return Json{{"seed", BlinkRng(seed_words(item.value("words", words))).payload()}, {"current_advances", item.value("current_advances", Json(0))},
            {"npc", item.value("npc", Json(0))}, {"seed_text", item.value("seed_text", Json(""))}, {"measured_at", item.value("measured_at", Json(nullptr))},
            {"measured_wall_time", item.value("measured_wall_time", Json(nullptr))}};
    };
    io.search = [&](const Json& seed, int64_t threshold, const Json& targets) {
        const auto index = searches++;
        calls.push_back({{"method", "search"}, {"seed", seed}, {"threshold", threshold}, {"targets", targets}, {"clock", clock}});
        clock += data.value("search_seconds", 0.0);
        if (data.contains("search_error")) service_error(data.at("search_error"));
        if (data.value("stop_search", false)) stop_once();
        if (data.contains("search_batches")) { const auto& items = data.at("search_batches"); return items.at(std::min(index, items.size()-1)); }
        return tid_search(seed, threshold);
    };
    io.script = [&](const std::string& text, const std::string& name) {
        ++scripts; calls.push_back({{"method", "script"}, {"text", text}, {"name", name}, {"clock", clock}});
        clock += data.value("script_seconds", 0.0);
        if (data.value("stop_script", size_t(0)) == scripts) stop_once();
        if (data.value("script_error_at", size_t(0)) == scripts) service_error(data.value("script_error", Json{{"message", "模拟控制器断开"}}));
    };
    io.sleep = [&](double seconds) {
        ++sleeps; calls.push_back({{"method", "sleep"}, {"seconds", seconds}, {"clock", clock}});
        clock += seconds + data.value("sleep_lag", 0.0);
        if (data.value("stop_sleep", size_t(0)) == sleeps) stop_once();
        if (data.value("sleep_error_at", size_t(0)) == sleeps) service_error({{"message", "模拟时钟服务失败"}});
    };
    if (!data.value("no_zoom_service", false)) io.zoom = [&] {
        calls.push_back({{"method", "zoom"}, {"clock", clock}});
        if (data.value("stop_zoom", false)) stop_once();
        if (data.contains("zoom_error")) service_error(data.at("zoom_error"));
        return data.value("zoom", false);
    };
    if (!data.value("no_stop_service", false)) io.stop_script = [&] {
        calls.push_back({{"method", "stop_script"}, {"clock", clock}});
        if (data.contains("stop_error")) service_error(data.at("stop_error"));
    };
    io.recognize = [&] {
        calls.push_back({{"method", "recognize"}, {"clock", clock}});
        if (data.contains("ocr_error")) service_error(data.at("ocr_error"));
        return data.value("ocr", std::to_string(generate_ids(seed_words(words), 0, 4)[3].at("tid").get<int>()));
    };
    io.lookup = [&](const Json& seed, int64_t tid, int64_t center, int64_t window) {
        calls.push_back({{"method", "lookup"}, {"seed", seed}, {"tid", tid}, {"center", center}, {"window", window}, {"clock", clock}});
        return tid_lookup(seed, tid, center, window);
    };
    io.log = [&](const std::string& message) { events.push_back({{"event", "log"}, {"message", message}}); };
    io.progress = [&](const Json& value) {
        ++progresses; events.push_back({{"event", "progress"}, {"progress", value}, {"clock", clock}, {"wall", 10000.0 + clock}});
        const auto condition = data.value("stop_progress", Json::object());
        if (!condition.empty() && (!condition.contains("phase") || condition.at("phase") == value.at("phase")) &&
            value.at("loop_index").get<int64_t>() >= condition.value("loop", int64_t(0)) && progresses >= condition.value("index", size_t(0)) &&
            (!condition.contains("current") || condition.at("current").is_null() || (!value.at("current_advances").is_null() && value.at("current_advances") >= condition.at("current")))) stop_once();
    };
    TidRunner instance(data.at("config"), io); runner = &instance;
    for (const auto& action : data.value("actions", Json::array({{{"method", "run"}, {"max_steps", 30}}}))) {
        Json result;
        try {
            const auto method = action.at("method").get<std::string>();
            if (method == "run") result = runner->run(action.value("max_steps", int64_t(10000)));
            else if (method == "stop") runner->stop(action.value("reason", Json(nullptr)));
            else if (method == "advance_clock") clock += action.at("seconds").get<double>();
            else if (method == "set_phase") { runner->progress["phase"] = action.at("phase"); runner->progress.update(action.value("updates", Json::object())); }
            else throw Error("AssertionError", "Unknown replay action");
            returns.push_back({{"result", result}});
        } catch (const Error& error) { returns.push_back({{"error", {{"type", error.code}, {"message", error.what()}}}}); }
    }
    auto result = runner->snapshot(); result.update({{"events", events}, {"calls", calls}, {"returns", returns}, {"clock", clock}}); return result;
}
}
int main() {
    std::cout << Json({{"event", "runtime.ready"}, {"protocol", 1}, {"role", "bdsp-tid-replay"}}).dump() << std::endl;
    std::string line;
    while (std::getline(std::cin, line)) {
        Json id;
        try { const auto message = Json::parse(line); id = message.at("id");
            std::cout << Json({{"id", id}, {"ok", true}, {"result", replay(message.at("params"))}}).dump() << std::endl;
        } catch (const std::exception& error) { std::cout << Json({{"id", id}, {"ok", false}, {"error", {{"message", error.what()}}}}).dump() << std::endl; }
    }
}

#include "bdsp_dialog.hpp"
#include "ecs_value.hpp"
#include "automation_utilities.hpp"
#include "script_diagnostics.hpp"
#include <algorithm>
#include <optional>

namespace poke::automation {
DialogFailure::DialogFailure(const std::string& type, const std::string& message, Json extra)
    : Error(type, message), detail(std::move(extra)) { detail.update({{"type", type}, {"message", message}}); }
Json dialog_error(const std::exception& error) {
    if (const auto failure = dynamic_cast<const DialogFailure*>(&error)) return failure->detail;
    const auto typed = dynamic_cast<const Error*>(&error);
    return {{"type", typed ? typed->code : "RuntimeError"}, {"message", error.what()}};
}
std::string normalize_dialog_text(const Json& text) {
    if (!text.is_string()) throw Error("TypeError", "expected string or bytes-like object, got '" + python_type(text) + "'");
    std::u32string result;
    for (const auto c : ecs::codepoints(text.get<std::string>())) if (ecs::word(c) || c == U'！' || c == U'!') result += c == U'!' ? U'！' : c;
    for (size_t index = 0; (index = result.find(U"出現了！", index)) != result.npos; index += 4) result.replace(index, 4, U"出现了！");
    return ecs::encode_utf8(result);
}
bool contains_zoom_overlay(const std::string& text) {
    std::u32string result;
    for (const auto c : ecs::codepoints(text)) if (!ecs::whitespace(c)) result += c;
    for (const auto keyword : {U"缩放", U"縮放", U"锁定", U"鎖定", U"重新调整", U"重新調整"}) if (result.find(keyword) != result.npos) return true;
    return false;
}
double suggested_shiny_threshold(double interval, double multiplier) {
    return diagnostic_milliseconds(std::max(0.0, interval) * multiplier);
}
Json measure_keyword_interval(const DialogIo& io, const DialogOptions& options) {
    std::vector<std::string> firsts, seconds;
    for (const auto& word : options.first) firsts.push_back(normalize_dialog_text(word));
    for (const auto& word : options.second) seconds.push_back(normalize_dialog_text(word));
    const double started = io.monotonic();
    std::optional<double> first_seen, script_ended;
    Json events = Json::array();
    auto record = [&](const std::string& kind, double now, Json interval = nullptr, Json keyword = nullptr, bool debug = true) {
        Json item = {{"event", kind}, {"observed_at", now}, {"elapsed_seconds", now - started}, {"interval_seconds", interval}, {"keyword", keyword}};
        events.push_back(item);
        if (io.event) io.event(item);
        if (debug && io.debug) io.debug(kind, now - started, interval);
        return item;
    };
    record("monitor_started", started, nullptr, nullptr, false);
    auto check_stopped = [&](double now) {
        if (io.stopped && io.stopped()) {
            record("cancelled", now, nullptr, nullptr, false);
            throw DialogFailure("DialogTimingCancelledError", "Dialog timing calibration stopped");
        }
    };
    auto update_deadline = [&](double now) {
        if (io.script_done && io.script_done() && !script_ended) script_ended = now;
    };
    auto timeout = [&](const std::string& type, const std::string& message, const std::string& stage, const Json& event) {
        throw DialogFailure(type, message, {{"stage", stage}, {"event", event}, {"events", events},
            {"elapsed_seconds", event.at("elapsed_seconds")}, {"interval_seconds", event.at("interval_seconds")}});
    };
    auto join = [](const std::vector<std::string>& words) {
        std::string result; for (size_t i = 0; i < words.size(); ++i) { if (i) result += '/'; result += words[i]; } return result;
    };
    auto check_timeout = [&](double now) {
        if (first_seen) {
            const auto interval = now - *first_seen;
            if (interval >= options.timeout) timeout("DialogKeywordTimeoutError", "Timed out while waiting for second OCR keyword: " + join(options.second),
                "after_first", record("timeout_after_first", now, interval));
            return;
        }
        bool expired = false;
        if (!io.script_done) expired = now - started >= options.timeout;
        else if (script_ended) expired = now - *script_ended >= options.grace;
        else {
            if (now - started >= options.hard_timeout) timeout("DialogScriptTimeoutError", "Controller script did not finish before the dialog monitoring hard timeout",
                "script_running", record("script_timeout", now, nullptr, nullptr, false));
            return;
        }
        if (expired) timeout("DialogKeywordTimeoutError", "Timed out while waiting for first OCR keyword: " + join(options.first),
            "before_first", record("timeout_before_first", now));
    };
    for (;;) {
        const auto iteration_started = io.monotonic();
        check_stopped(iteration_started); update_deadline(iteration_started); check_timeout(iteration_started);
        const auto& capture = first_seen && io.second_capture ? io.second_capture : io.capture;
        const auto& read = first_seen && io.second_read ? io.second_read : io.read;
        cv::Mat frame;
        try { frame = capture(); }
        catch (const std::exception& error) {
            record("capture_error", io.monotonic(), nullptr, nullptr, false);
            throw DialogFailure("DialogFrameCaptureError", "Dialog frame capture failed: " + std::string(error.what()), {{"cause", dialog_error(error)}});
        }
        check_stopped(io.monotonic());
        Json raw;
        try { raw = read(frame); }
        catch (const std::exception& error) {
            record("ocr_error", io.monotonic(), nullptr, nullptr, false);
            throw DialogFailure("DialogOcrError", "Dialog OCR inference failed: " + std::string(error.what()), {{"cause", dialog_error(error)}});
        }
        const auto completed = io.monotonic();
        check_stopped(completed); update_deadline(completed); check_timeout(completed);
        const auto text = normalize_dialog_text(raw);
        const auto& words = first_seen ? seconds : firsts;
        for (size_t index = 0; index < words.size(); ++index) if (text.find(words[index]) != text.npos) {
            if (!first_seen) {
                first_seen = completed; record("first_seen", completed, nullptr, options.first[index]);
            } else {
                const auto interval = completed - *first_seen;
                record("second_seen", completed, interval, options.second[index]);
                return {{"first_seen_at", *first_seen}, {"second_seen_at", completed}, {"interval_seconds", interval}, {"events", events}};
            }
            break;
        }
        const auto sleep_seconds = options.poll - (completed - iteration_started);
        if (sleep_seconds > 0) io.sleep(sleep_seconds);
    }
}
Json calibrate_dialog(int species, DialogIo io) {
    DialogOptions options; options.timeout = 45;
    if (species == 387 || species == 390 || species == 393) {
        options.first = {"去吧", "上吧"}; options.second = {"战斗", "戰鬥"};
        io.second_capture = io.capture;
    } else { io.second_capture = {}; io.second_read = {}; }
    const auto timing = measure_keyword_interval(io, options);
    const double interval = timing.at("interval_seconds");
    return {{"interval", interval}, {"suggested", suggested_shiny_threshold(interval)}};
}
bool recover_zoom_overlay(const DialogIo& io, const std::function<void(const std::string&, const std::string&)>& script) {
    auto stopped = [&] { return io.stopped && io.stopped(); };
    if (stopped()) return false;
    const auto first = io.capture();
    if (stopped() || !contains_zoom_overlay(ecs::python_string(io.read(first)))) return false;
    io.sleep(0.1);
    if (stopped()) return false;
    const auto second = io.capture();
    if (stopped() || !contains_zoom_overlay(ecs::python_string(io.read(second)))) return false;
    if (stopped()) return false;
    script("WAIT 2000\nHOME DOWN\nWAIT 100\nHOME UP\nWAIT 50\nHOME DOWN\nWAIT 100\nHOME UP\nWAIT 1000\n", "自动退出放大模式");
    if (stopped()) return false;
    const auto clear = io.capture();
    if (stopped()) return false;
    if (contains_zoom_overlay(ecs::python_string(io.read(clear)))) throw Error("RuntimeError", "双 HOME 后仍检测到缩放模式");
    io.sleep(0.1);
    if (stopped()) return false;
    const auto final = io.capture();
    if (stopped()) return false;
    if (contains_zoom_overlay(ecs::python_string(io.read(final)))) throw Error("RuntimeError", "双 HOME 后仍检测到缩放模式");
    return true;
}
}

// Fixed-time harness around the same services used by the production host.
#include "bdsp_dialog.hpp"
#include "automation_host.hpp"
#include <iostream>
#include <limits>

using namespace poke;
using namespace poke::automation;
namespace {
struct Replay {
    Json data, trace = Json::array();
    double now;
    int index = 0, checks = 0;
    bool stopped = false, done = false;
    explicit Replay(Json data) : data(std::move(data)), now(this->data.value("start", 100.0)) {}
    Json step(int i) const { const auto rows = data.value("steps", Json::array({Json::object()})); return rows.at(std::min<size_t>(i, rows.size() - 1)); }
    bool stop() {
        ++checks;
        const auto value = stopped || now >= data.value("stop_at", std::numeric_limits<double>::infinity()) || checks == data.value("stop_check", -1);
        trace.push_back({"check", value}); return value;
    }
    void sleep(double duration) { trace.push_back({"sleep", duration}); now += duration; if (data.value("stop_on_sleep", false)) stopped = true; }
    cv::Mat capture(const std::string& label) {
        const auto i = index++;
        if (index >= 10000) throw Error("AssertionError", "Replay must terminate");
        trace.push_back({"capture", label, i}); const auto row = step(i); now += row.value("capture_seconds", 0.0);
        if (row.value("stop_after", std::string()) == "capture") stopped = true;
        if (row.contains("capture_error")) throw Error("RuntimeError", row.at("capture_error"));
        return cv::Mat(1, 1, CV_32SC1, cv::Scalar(i));
    }
    std::string read(const cv::Mat& frame, const std::string& label) {
        const auto i = frame.at<int>(0, 0);
        trace.push_back({"read", label, i}); const auto row = step(i); now += row.value("ocr_seconds", 0.0);
        if (row.value("stop_after", std::string()) == "ocr") stopped = true;
        if (row.value("done_after", false)) done = true;
        if (row.contains("ocr_error")) throw Error("RuntimeError", row.at("ocr_error"));
        return row.value("text", std::string());
    }
    void script(const std::string& text, const std::string& name) {
        trace.push_back({"script", text, name});
        if (data.value("stop_on_script", false)) stopped = true;
        if (data.contains("script_error")) throw Error("RuntimeError", data.at("script_error"));
    }
    DialogIo io(const std::string& capture_label, const std::string& read_label) {
        DialogIo result;
        result.capture = [this, capture_label] { return capture(capture_label); };
        result.read = [this, read_label](const cv::Mat& frame) { return read(frame, read_label); };
        result.monotonic = [this] { return now; }; result.sleep = [this](double value) { sleep(value); };
        result.stopped = [this] { return stop(); }; return result;
    }
};
Json replay(const Json& request) {
    Replay replay(request.at("input")); const auto& data = replay.data;
    const auto operation = request.at("operation").get<std::string>();
    Json output;
    try {
        Json result;
        if (operation == "clock") result = monotonic_from_ticks(data.at("ticks"));
        else if (operation == "normalize") result = {{"dialog", normalize_dialog_text(data.at("text"))}, {"zoom", contains_zoom_overlay(data.at("text"))}};
        else if (operation == "threshold") result = suggested_shiny_threshold(data.at("interval"), data.value("multiplier", 1.2));
        else if (operation == "keyword") {
            auto io = replay.io("first", "first"); DialogOptions options;
            const auto values = data.value("options", Json::object());
            auto words = [](const Json& value) { return value.is_string() ? std::vector<std::string>{value.get<std::string>()} : value.get<std::vector<std::string>>(); };
            if (values.contains("first_keyword")) options.first = words(values.at("first_keyword"));
            if (values.contains("second_keyword")) options.second = words(values.at("second_keyword"));
            options.timeout = values.value("timeout_seconds", options.timeout); options.poll = values.value("poll_interval_seconds", options.poll);
            options.grace = values.value("grace_seconds", options.grace); options.hard_timeout = values.value("hard_timeout_seconds", options.hard_timeout);
            if (data.value("second_capture", false)) io.second_capture = [&] { return replay.capture("second"); };
            if (data.value("second_read", false)) io.second_read = [&](const cv::Mat& frame) { return replay.read(frame, "second"); };
            if (data.value("script", false)) io.script_done = [&] { return replay.done || replay.now >= data.value("done_at", std::numeric_limits<double>::infinity()); };
            io.event = [&](const Json& event) { replay.trace.push_back({"event", event}); };
            io.debug = [&](const std::string& kind, double elapsed, const Json& interval) { replay.trace.push_back({"debug", kind, elapsed, interval}); };
            result = measure_keyword_interval(io, options);
        } else if (operation == "zoom") result = recover_zoom_overlay(replay.io("frame", "zoom"), [&] {
            // Keep the frozen Python oracle's action representation and fault boundaries.
            replay.script("WAIT 2000\nHOME DOWN\nWAIT 100\nHOME UP\nWAIT 50\nHOME DOWN\nWAIT 100\nHOME UP\nWAIT 1000\n", "自动退出放大模式");
        });
        else if (operation == "calibrate") {
            auto io = replay.io("frame", "shiny_dialog");
            io.second_read = [&](const cv::Mat& frame) { return replay.read(frame, "starter_battle"); };
            const auto value = calibrate_dialog(data.at("species"), io);
            result = Json::array({{{"event", "ready"}}, {{"event", "result"}, {"result", value}}});
        } else throw Error("AssertionError", operation);
        output["result"] = result;
    } catch (const std::exception& error) { output["error"] = dialog_error(error); }
    output["trace"] = replay.trace; output["time"] = replay.now; return output;
}
}
int main() {
    std::cout << Json({{"event", "runtime.ready"}, {"protocol", 1}, {"role", "bdsp-services-replay"}}).dump() << std::endl;
    std::string line;
    while (std::getline(std::cin, line)) {
        Json id;
        try {
            const auto request = Json::parse(line); id = request.at("id");
            if (request.at("method") == "shutdown") break;
            std::cout << Json({{"id", id}, {"ok", true}, {"result", replay(request.at("params"))}}).dump() << std::endl;
        } catch (const std::exception& error) { std::cout << Json({{"id", id}, {"ok", false}, {"error", {{"message", error.what()}}}}).dump() << std::endl; }
    }
}

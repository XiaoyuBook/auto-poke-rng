#include "bdsp_capture.hpp"
#include "automation_utilities.hpp"
#include <opencv2/imgcodecs.hpp>
#include <filesystem>
#include <fstream>
#include <iostream>
using namespace poke;
using namespace poke::automation;
namespace {
Json replay(const Json& data, const std::map<std::string, cv::Mat>& images) {
    const auto& config = data.at("config"); const auto& sequence = data.at("frames");
    Json events = Json::array(), sleeps = Json::array(), output;
    size_t reads = 0; double now = 100, perf = 0; bool opened = false, closed = false, cancelled = false;
    CaptureIo io;
    io.emit = [&](const Json& event) { events.push_back(event); if (data.contains("cancel_stage") && event.value("stage", Json(nullptr)) == data.at("cancel_stage")) cancelled = true; };
    io.identifier = [] { return "fixed-capture-id"; };
    io.check = [&] { if (cancelled) throw Error("Cancelled", "自动流程已停止"); };
    io.open = [&] { opened = true; }; io.close = [&] { closed = true; };
    io.monotonic = [&] { return now; }; io.perf_counter = [&] { return perf + data.value("solve_seconds", 0.0); }; io.wall_time = [&] { return 10000.0 + now; };
    io.sleep = [&](double duration) { sleeps.push_back(duration); now += duration; perf += duration; io.check(); };
    io.read = [&]() -> FrameRead {
        const auto index = reads++;
        if (index >= sequence.size()) {
            if (reads > sequence.size() + 1100) throw Error("AssertionError", "Replay did not end");
            return {};
        }
        const auto& item = sequence.at(index); now = item.at("now"); perf = double(item.at("timestamp_ns").get<uint64_t>()) / 1e9;
        if (data.contains("cancel_frame") && data.at("cancel_frame") == index) cancelled = true;
        if (item.contains("error")) throw Error("RuntimeError", item.at("error"));
        if (item.value("none", false)) return {};
        auto frame = std::make_shared<Frame>(); frame->bgr = images.at(item.at("image").get<std::string>()); frame->timestamp_ns = item.at("timestamp_ns"); frame->sequence = index + 1;
        return {std::move(frame), 0};
    };
    Json previous = nullptr;
    if (data.contains("previous")) {
        previous = static_seed(BlinkRng(seed_words(data.at("previous").value("seed", config.at("blink").at("seed")))).payload());
        for (const auto& [key, value] : data.at("previous").items()) if (key != "seed") previous[key] = value;
    }
    try { output["result"] = capture_seed(config, previous, data.value("tid", false), data.value("exit_scene", false), io); }
    catch (const Error& error) { output["error"] = {{"type", error.code}, {"message", error.what()}}; }
    output.update({{"events", events}, {"reads", reads}, {"sleeps", sleeps}, {"frame_state", {{"read", reads}, {"closed", closed}, {"opened", opened}}}, {"now", {now, perf}}});
    return output;
}
}
int wmain(int argc, wchar_t** argv) {
    if (argc != 2) return 2;
    std::map<std::string, cv::Mat> images;
    for (const auto name : {"open-frame", "closed-frame", "screen"}) {
        std::ifstream file(std::filesystem::path(argv[1]) / (std::string(name) + ".png"), std::ios::binary);
        const std::vector<unsigned char> bytes((std::istreambuf_iterator<char>(file)), {});
        images[name] = cv::imdecode(bytes, cv::IMREAD_COLOR);
    }
    std::cout << Json({{"event", "runtime.ready"}, {"protocol", 1}, {"role", "bdsp-capture-replay"}}).dump() << std::endl;
    std::string line;
    while (std::getline(std::cin, line)) {
        Json id;
        try {
            const auto request = Json::parse(line); id = request.at("id");
            std::cout << Json({{"id", id}, {"ok", true}, {"result", replay(request.at("params"), images)}}).dump() << std::endl;
        } catch (const std::exception& error) { std::cout << Json({{"id", id}, {"ok", false}, {"error", {{"message", error.what()}}}}).dump() << std::endl; }
    }
}

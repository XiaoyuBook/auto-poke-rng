// Test executable only. The production Session/Runner/Detector/Solver and
// JSONL requests are unchanged; only frame reads and clocks are deterministic.
#include "automation_host.hpp"
#include <opencv2/imgcodecs.hpp>
#include <filesystem>
#include <fstream>
#include <iostream>

int wmain(int argc, wchar_t** argv) {
    using namespace poke;
    using namespace poke::automation;
    std::filesystem::path fixture;
    for (int i = 1; i+1 < argc; ++i) if (std::wstring(argv[i]) == L"--fixture") fixture = argv[++i];
    if (fixture.empty()) return 2;
    std::ifstream file(fixture, std::ios::binary); const auto data = Json::parse(file);
    std::map<std::string, cv::Mat> images;
    for (const auto& [name, path] : data.at("images").items()) {
        std::ifstream image(std::filesystem::path(wide(path)), std::ios::binary);
        const std::vector<unsigned char> bytes((std::istreambuf_iterator<char>(image)), {});
        images[name] = cv::imdecode(bytes, cv::IMREAD_COLOR);
        if (images.at(name).empty()) return 3;
    }
    size_t reads = 0, opens = 0, closes = 0;
    double clock = 100.0, perf = 0.0;
    Json sleeps = Json::array(); const auto& sequence = data.at("frames");
    HostServices services;
    services.monotonic = [&] { return clock; }; services.perf_counter = [&] { return perf; }; services.wall_time = [&] { return 10000.0 + clock; };
    services.capture_id = [] { return "fixed-capture-id"; };
    services.sleep = [&](double seconds) { sleeps.push_back(seconds); clock += std::max(0.0, seconds); perf += std::max(0.0, seconds); };
    services.frame_open = [&] { ++opens; }; services.frame_close = [&] { ++closes; };
    services.frame_read = [&]() -> FrameRead {
        const auto index = reads++;
        if (index >= sequence.size()) {
            if (index > sequence.size()+1100) throw Error("AssertionError", "Replay exhausted");
            return {};
        }
        const auto& row = sequence.at(index); clock = row.at("now"); perf = double(row.at("timestamp_ns").get<uint64_t>()) / 1e9;
        auto frame = std::make_shared<Frame>(); frame->sequence = index+1; frame->timestamp_ns = row.at("timestamp_ns"); frame->bgr = images.at(row.at("image"));
        return {std::move(frame), 0};
    };
    std::mutex output;
    Emit emit = [&](const Json& event) { std::lock_guard lock(output); std::cout << event.dump() << std::endl; };
    emit({{"event", "runtime.ready"}, {"role", "automation"}, {"protocol", 1}});
    std::string line;
    if (!std::getline(std::cin, line)) return 2;
    run_host(std::cin, emit, Json::parse(line), services);
    emit({{"event", "replay.stats"}, {"state", {{"reads", reads}, {"opens", opens}, {"closes", closes}}}, {"clock", {clock, perf}}, {"sleeps", sleeps}});
}

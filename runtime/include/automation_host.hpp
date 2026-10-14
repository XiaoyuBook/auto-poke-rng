#pragma once
#include "common.hpp"
#include "bdsp_capture.hpp"
#include "bdsp_shiny.hpp"
#include <istream>
namespace poke::automation {
// Frozen CPython 3.12.10 uses GetTickCount64 for time.monotonic on Windows;
// its separate perf_counter/shared-frame timestamps continue to use QPC.
inline double monotonic_from_ticks(uint64_t ticks) {
    if (ticks > uint64_t(INT64_MAX) / 1'000'000) throw Error("OverflowError", "timestamp too large to convert to C _PyTime_t");
    const auto nanoseconds = ticks * 1'000'000;
    return nanoseconds % 1'000'000'000 == 0 ? static_cast<double>(nanoseconds / 1'000'000'000) : static_cast<double>(nanoseconds) / 1e9;
}
inline double monotonic_seconds() { return monotonic_from_ticks(GetTickCount64()); }
// Optional host boundaries let deterministic replay exercise the same session
// and capture implementation. Production callers supply no overrides.
struct HostServices {
    std::function<double()> monotonic, perf_counter, wall_time;
    std::function<void(double)> sleep;
    std::function<void()> frame_open, frame_close;
    std::function<FrameRead()> frame_read;
    std::function<std::string()> capture_id;
    std::function<std::string()> script_id;
    std::function<cv::Mat()> latest_frame;
    std::function<std::shared_ptr<ShinyScript>(std::function<void()>,std::function<void(bool)>)> shiny_script;
};
void run_host(std::istream& input, const Emit& emit, const Json& config, HostServices services = {});
}

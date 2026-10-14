#pragma once
#include "blink.hpp"
namespace poke::automation {
struct CaptureIo {
    Emit emit;
    std::function<std::string()> identifier;
    std::function<void()> check, open, close;
    std::function<FrameRead()> read;
    std::function<double()> monotonic, perf_counter, wall_time;
    std::function<void(double)> sleep;
    std::stop_token stop;
};
Json static_seed(const Json& seed, int64_t advances = 0, int npc = 0, const std::string& text = "", Json measured = nullptr);
Json capture_seed(const Json& config, const Json& previous, bool tid, bool exit_scene, const CaptureIo& io);
}

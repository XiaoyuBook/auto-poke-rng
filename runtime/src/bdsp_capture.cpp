#include "bdsp_capture.hpp"
#include <algorithm>
#include <cmath>
#include <set>

namespace poke::automation {
Json static_seed(const Json& seed, int64_t advances, int npc, const std::string& text, Json measured) {
    return {{"seed", seed}, {"current_advances", advances}, {"npc", npc}, {"seed_text", text}, {"measured_at", measured},
        {"expected_advances_hint", nullptr}, {"after_exit_reseed", false}, {"advance_mode", "linear"}, {"timing_seed", nullptr},
        {"timeline_npc", 0}, {"pokemon_npc", 0}, {"white_delay", 0.0}, {"advance_delay", 0}, {"advance_delay_2", 0}};
}
namespace {
using Window = std::pair<int64_t, int64_t>;
std::vector<Window> windows(bool noisy, const Json& hint, int64_t max_advances, bool exit_scene) {
    if (exit_scene) return {{0, 1'000'000}};
    const Window full{0, noisy ? 100'000 : std::max<int64_t>(100'000, max_advances)};
    if (hint.is_null()) return {full};
    const auto value = hint.get<int64_t>();
    if (value > INT64_MAX - 100'000 || value < INT64_MIN + 100'000) throw Error("OverflowError", "Blink search window exceeds native range");
    const auto low = std::max<int64_t>(0, value - 10'000);
    std::vector<Window> result{{low, std::max<int64_t>(low + 1, value + 20'000)}};
    const auto broad = std::max<int64_t>(0, value - 100'000);
    for (const auto& window : noisy ? std::vector<Window>{{broad, broad + 100'000}, {value, value + 100'000}} : std::vector<Window>{full})
        if (std::find(result.begin(), result.end(), window) == result.end()) result.push_back(window);
    return result;
}
}
Json capture_seed(const Json& config, const Json& previous, bool tid, bool exit_scene, const CaptureIo& io) {
    const bool post_exit = exit_scene || (!previous.is_null() && previous.value("after_exit_reseed", false));
    auto blink = post_exit && config.contains("exitBlink") && !config.at("exitBlink").is_null() && !config.at("exitBlink").empty() ? config.at("exitBlink") : config.at("blink");
    const std::string mode = tid ? "munchlax" : !previous.is_null() ? "reidentify" : "recover";
    blink["mode"] = mode;
    if (post_exit) blink["noisy"] = true;
    if (!previous.is_null()) blink["seed"] = previous.at("seed").at("words");
    const size_t count = tid ? 64 : exit_scene || (!previous.is_null() && blink.at("noisy").get<bool>()) ? 20 : !previous.is_null() ? 7 : 40;
    const auto identifier = io.identifier();
    auto emit_capture = [&](const std::string& stage, size_t captured, Json extra = Json::object()) {
        extra.update({{"event", "capture"}, {"captureId", identifier}, {"stage", stage}, {"captured", captured}, {"target", count}}); io.emit(extra);
    };
    emit_capture("start", 0, {{"roi", blink.at("roi")}, {"sourceWidth", blink.at("sourceWidth")}, {"sourceHeight", blink.at("sourceHeight")}});
    cv::Mat eye;
    try { eye = decode_blink_eye(blink.at("eye")); }
    catch (const Error& error) { if (error.code == "BLINK_ERROR") throw Error("ValueError", error.what()); throw; }
    std::unique_ptr<BlinkDetector> detector;
    cv::Mat previous_gray;
    std::optional<double> last_timestamp;
    double last_progress = 0, last_frame_at = io.monotonic(), started = 0;
    std::set<size_t> milestones;
    {
        io.open();
        struct Close { const CaptureIo& io; ~Close() { io.close(); } } close{io};
        for (;;) {
            io.check(); const auto read = io.read();
            if (!read.frame) {
                if (io.monotonic() - last_frame_at > 3) throw Error("RuntimeError", "采集画面已中断");
                io.sleep(0.003); continue;
            }
            last_frame_at = io.monotonic();
            const auto& frame = *read.frame;
            const double timestamp = double(frame.timestamp_ns) / 1e9;
            if (last_timestamp && timestamp - *last_timestamp > 0.2) throw Error("RuntimeError", "视频帧间隔超过200毫秒，可能漏掉眨眼");
            last_timestamp = timestamp;
            if (frame.bgr.cols != blink.at("sourceWidth") || frame.bgr.rows != blink.at("sourceHeight")) throw Error("RuntimeError", "画面分辨率已改变，请重新框选");
            if (!detector) { detector = std::make_unique<BlinkDetector>(mode, blink.at("threshold"), count, timestamp); started = timestamp; }
            EyeMatch match;
            try { match = match_blink_eye(frame.bgr, eye, blink.at("roi")); }
            catch (const Error& error) { if (error.code == "BLINK_ERROR") throw Error("ValueError", error.what()); throw; }
            const bool changed = previous_gray.empty() || cv::norm(previous_gray, match.gray, cv::NORM_INF) != 0;
            detector->feed(match.score, timestamp, changed); previous_gray = match.gray;
            if (detector->intervals.size() == 1 && detector->offset - started < 1 && timestamp - detector->offset > 0.7) {
                detector->intervals.clear(); detector->blinks.clear();
            }
            const auto captured = detector->intervals.size();
            if (io.monotonic() - last_progress >= 0.1) {
                emit_capture("capturing", captured, {{"score", match.score}, {"location", match.location}}); last_progress = io.monotonic();
            }
            if (captured && captured % 10 == 0 && captured < count && milestones.insert(captured).second) io.emit({{"event", "keepalive"}});
            if (detector->done()) break;
        }
    }
    emit_capture("solving", count);
    const auto hint = previous.is_null() ? Json(nullptr) : previous.value("expected_advances_hint", Json(nullptr));
    const auto ranges = windows(blink.at("noisy"), hint, config.at("parameters").value("max_advances", int64_t(100'000)), exit_scene);
    std::optional<BlinkRecovery> recovered;
    for (const auto& [low, high] : ranges) {
        io.check(); blink.update({{"searchMin", low}, {"searchMax", high}});
        try { recovered.emplace(recover_blink(blink, detector->blinks, detector->intervals, io.stop)); break; }
        catch (const Error& error) {
            if (error.code == "CANCELLED") { io.check(); throw; }
            if (error.code != "BLINK_ERROR") throw;
            if (Window{low, high} == ranges.back()) throw Error("ValueError", error.what());
            io.emit({{"event", "log"}, {"message", "校正范围 " + std::to_string(low) + ".." + std::to_string(high) + " 未命中，复用观测扩大范围"}});
        }
    }
    io.check();
    int64_t elapsed = 0;
    if (!tid) {
        const auto seconds = std::max(0.0, std::nearbyint(io.perf_counter() - detector->offset));
        const auto npc = blink.at("npc").get<int64_t>();
        if (!std::isfinite(seconds) || npc < -1 || npc == INT64_MAX || seconds >= double(INT64_MAX) / std::max<int64_t>(1, npc + 1))
            throw Error("OverflowError", "Blink elapsed advances exceed native range");
        elapsed = int64_t(seconds) * (npc + 1);
    }
    recovered->rng.advance(uint64_t(elapsed)); const auto state = recovered->rng.payload(); const auto now = io.monotonic();
    const auto text = state.at("pair").at(0).get<std::string>() + " " + state.at("pair").at(1).get<std::string>();
    Json seed;
    if (tid) seed = {{"seed", state}, {"current_advances", 0}, {"npc", std::max(0, blink.value("pokemonNpc", 0))}, {"seed_text", text}, {"measured_at", now}, {"measured_wall_time", io.wall_time()}};
    else if (!previous.is_null()) {
        seed = previous; const bool timeline = blink.at("noisy");
        const auto advance = recovered->result.at("matchedAdvance").is_null() ? int64_t(0) : recovered->result.at("matchedAdvance").get<int64_t>();
        seed.update({{"current_advances", advance + elapsed}, {"npc", blink.at("npc")}, {"measured_at", now}, {"advance_mode", timeline ? "timeline" : "linear"},
            {"timing_seed", state}, {"timeline_npc", blink.value("timelineNpc", 0)}, {"pokemon_npc", timeline ? std::max(1, blink.value("pokemonNpc", 0)) : 0},
            {"white_delay", blink.value("timeDelay", Json(0))}, {"advance_delay", blink.value("advanceDelay", Json(0))}, {"advance_delay_2", blink.value("advanceDelay2", Json(0))}});
    } else seed = static_seed(state, config.at("parameters").value("starter_automation", false) ? int(blink.value("menuClose", true)) : 0, blink.at("npc"), text, now);
    io.emit({{"event", "seed"}, {"seed", seed}}); emit_capture("complete", count); return seed;
}
}

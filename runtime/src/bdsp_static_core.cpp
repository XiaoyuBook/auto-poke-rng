#include "bdsp_static_core.hpp"
#include <algorithm>

namespace poke::automation {
namespace {
Integer number(const Json& object, const char* name, int64_t fallback = 0) { return ecs::integer(object.value(name, Json(fallback))); }
Json decision(const std::string& kind, const std::string& phase, const std::string& message, Json values = Json::object()) {
    Json result = {{"kind", kind}, {"phase", phase}, {"message", message}};
    for (const auto key : {"target", "raw_target_advances", "fixed_delay", "trigger_advances", "current_advances", "remaining_to_trigger", "requested_advances", "flash_frames"}) result[key] = nullptr;
    result.update(values); return result;
}
template<class Current, class Next, class Advance> Integer run_counter(const Integer& target, const CounterIo& io, Current current, Next next, Advance advance) {
    auto stop = [&] { return io.should_stop && io.should_stop(); };
    while (current() < target && !stop()) {
        const auto seconds = next() - io.monotonic();
        if (seconds > 0) io.sleep(seconds);
        if (advance(io.monotonic()) <= 0) continue;
        if (io.on_frame) io.on_frame(current());
    }
    if (current() >= target && !stop() && io.on_target) io.on_target(current());
    return current();
}
}
Integer LinearCounter::step() const { return std::max(Integer(1), Integer(npc+1)); }
void LinearCounter::reset(const Integer& advances, const Integer& count, double now) { current = advances; npc = count; next = now + frame_seconds; }
void LinearCounter::set_current(const Integer& advances, double now) { current = advances; next = now + frame_seconds; }
Integer LinearCounter::advance_one() { current += step(); next += frame_seconds; return current; }
int64_t LinearCounter::advance_to(double now) { int64_t advanced = 0; while (now + 1e-9 >= next) { advance_one(); ++advanced; } return advanced; }
Integer LinearCounter::run_until(const Integer& target, const CounterIo& io) {
    return run_counter(target, io, [&] {return current;}, [&] {return next;}, [&](double now) {return advance_to(now);});
}
Json LinearCounter::snapshot() const { return {{"current_advances", ecs::integer_value(current)}, {"npc", ecs::integer_value(npc)}, {"next_tick_at", next}, {"frame_seconds", frame_seconds}}; }
void StaticTimelineCounter::reset(const Integer& advance, const std::array<uint32_t,4>& words, double now, Json settings) {
    const auto npc = settings.value("timeline_npc", 0), pokemon = settings.value("pokemon_npc", 0);
    if (npc < 0 || pokemon < 0) throw Error("ValueError", "timeline NPC counts must be non-negative");
    settings_ = {{"timeline_npc", npc}, {"pokemon_npc", pokemon}, {"white_delay", std::max(0.0, settings.value("white_delay", 0.0))},
        {"advance_delay", std::max(int64_t(0), settings.value("advance_delay", int64_t(0)))}, {"advance_delay_2", std::max(int64_t(0), settings.value("advance_delay_2", int64_t(0)))}};
    rng_.emplace(words);
    Json config = {{"timelineNpc", npc}, {"pokemonNpc", pokemon}, {"timeDelay", settings_.at("white_delay")},
        {"advanceDelay", settings_.at("advance_delay")}, {"advanceDelay2", settings_.at("advance_delay_2")}, {"menuClose", false}};
    clock_ = std::make_unique<TimelineClock>(*rng_, config, advance, now, true);
}
Integer StaticTimelineCounter::current() const { return clock_ ? clock_->advances() : Integer(0); }
Integer StaticTimelineCounter::advance_to(double now) {
    if (!clock_) throw Error("RuntimeError", "timeline counter has not been reset");
    const auto before = current(); clock_->update(now); return current() - before;
}
Integer StaticTimelineCounter::run_until(const Integer& target, const CounterIo& io) {
    return run_counter(target, io, [&] {return Integer(current());}, [&] {return clock_ ? clock_->next_event_time() : 0.0;}, [&](double now) {return advance_to(now);});
}
Json StaticTimelineCounter::snapshot() const {
    if (!clock_) return {{"current_advances", 0}, {"timeline_npc", 0}, {"pokemon_npc", 0}, {"white_delay", 0.0},
        {"advance_delay", 0}, {"advance_delay_2", 0}, {"_timeline_start_at", 0.0}, {"_started", false},
        {"_delay2_countdown", 10}, {"_rng", nullptr}, {"_queue", nullptr}, {"_sequence", 0}};
    auto result = settings_; result.update(clock_->schedule()); result.update({{"current_advances", ecs::integer_value(current())}, {"_rng", rng_->words()}}); return result;
}
Json static_target(Json fields) {
    Json target = {{"state", nullptr}, {"label", ""}, {"sync_source", nullptr}, {"sync_nature", nullptr}, {"used_delay", nullptr}};
    target.update(fields); return target;
}
Json decide_static_search(const Json& rows) {
    if (rows.empty()) return decision("run_seed_script", "运行测种脚本", "无候选，运行测种脚本后重新捕获 seed");
    const auto best = std::min_element(rows.begin(), rows.end(), [](const auto& a, const auto& b) {return number(a, "advances") < number(b, "advances");});
    const auto advance = number(*best, "advances"); auto target = static_target({{"raw_target_advances", ecs::integer_value(advance)}, {"state", *best}});
    return decision(advance == 0 ? "final_calibrate" : "run_advance_script", "决策过帧", "候选最低帧 " + advance.str(), {{"target", target}, {"raw_target_advances", ecs::integer_value(advance)}});
}
Json decide_static_advance(const Json& target, const Json& args) {
    const auto raw = number(target, "raw_target_advances"), delay = number(args, "fixed_delay"), current = number(args, "current_advances"), window = number(args, "max_wait_frames");
    const auto flash_value = args.value("fixed_flash_frames", Json(0)); const Integer flash = flash_value.is_null() ? Integer(0) : ecs::integer(flash_value);
    const Integer trigger = raw - delay - flash, remaining = trigger - current;
    const Json common = {{"target", target}, {"raw_target_advances", ecs::integer_value(raw)}, {"fixed_delay", ecs::integer_value(delay)},
        {"trigger_advances", ecs::integer_value(trigger)}, {"current_advances", ecs::integer_value(current)}, {"remaining_to_trigger", ecs::integer_value(remaining)}};
    auto result = [&](const std::string& kind, const std::string& phase, const std::string& message) { return decision(kind, phase, message, common); };
    if (remaining < 0 || (remaining == 0 && !flash_value.is_null()))
        return result("target_missed", "搜索目标", "错过脚本启动点（脚本启动帧 " + trigger.str() + "，目前帧数 " + current.str() + "）");
    if (remaining > window) {
        auto value = result("run_advance_script", "运行过帧脚本", "还需过 " + remaining.str() + " 帧（大于最大等待窗口 " + window.str() + "），继续运行过帧脚本");
        value["requested_advances"] = ecs::integer_value(remaining); return value;
    }
    if (flash_value.is_null()) {
        if (remaining == 0) return result("final_calibrate", "最终校准", "已到达脚本启动点，直接进入校准");
        return result("final_wait", "等待触发", "还需过 " + remaining.str() + " 帧，由软件等待到脚本启动点");
    }
    if (flash > 0) {
        if (remaining > flash) return result("final_wait", "等待触发", "还需过 " + remaining.str() + " 帧（≤ 最大等待窗口 " + window.str() + "），不再运行过帧脚本，直接等待 " + remaining.str() + " 帧");
        if (remaining == flash) return result("final_calibrate", "最终校准", "正好到达脚本启动点，剩余帧数等于撞闪_闪帧 " + flash.str() + "，直接进入校准");
        if (remaining >= 6) return result("final_adjust", "动态调整闪帧", "过帧过头（还需过 " + remaining.str() + " 帧），动态调整撞闪_闪帧为 " + Integer(remaining-1).str());
        return result("target_missed", "搜索目标", "还需过 " + remaining.str() + " 帧，不足 6 帧无法调整闪帧，放弃");
    }
    return result("final_calibrate", "最终校准", "进入最终实时校准（无固定闪帧，还需过 " + remaining.str() + " 帧）");
}
Json finalize_static_flash(const Json& target, const Json& args) {
    const auto raw = number(target, "raw_target_advances"), delay = number(args, "fixed_delay"), minimum = number(args, "min_final_flash_frames", 30);
    const auto flash_value = args.value("fixed_flash_frames", Json(0)); const Integer flash = flash_value.is_null() ? Integer(0) : ecs::integer(flash_value);
    LinearCounter counter; counter.reset(number(args, "current_advances_at_ref"), number(args, "npc"), args.at("ref_time")); counter.advance_to(args.at("now_monotonic"));
    const Integer trigger = raw - delay - flash, remaining = trigger - counter.current;
    const Json frames = flash_value.is_null() ? Json(nullptr) : ecs::integer_value(flash > 0 ? flash : remaining);
    const Json common = {{"target", target}, {"raw_target_advances", ecs::integer_value(raw)}, {"fixed_delay", ecs::integer_value(delay)},
        {"trigger_advances", ecs::integer_value(trigger)}, {"current_advances", ecs::integer_value(counter.current)}, {"remaining_to_trigger", ecs::integer_value(remaining)}, {"flash_frames", frames}};
    auto result = [&](const std::string& kind, const std::string& phase, const std::string& message) {return decision(kind, phase, message, common);};
    if (remaining < 0) return result("target_missed", "搜索目标", "已过脚本启动点 " + Integer(-remaining).str() + " 帧，不运行撞闪脚本");
    if (flash_value.is_null() && remaining > 0) return result("final_wait", "等待触发", "还需过 " + remaining.str() + " 帧，由软件继续等待到脚本启动点");
    if (remaining > 0 && remaining < minimum && flash > 0) return result("target_too_close", "搜索目标", "还需过 " + remaining.str() + " 帧（小于最小允许 " + minimum.str() + "），放弃");
    const auto label = flash_value.is_null() ? std::string("软件等待模式") : std::string(flash > 0 ? "撞闪_闪帧=" : "动态闪帧=") + ecs::integer(frames).str();
    return result("run_hit_script", "运行撞闪脚本", "启动撞闪脚本（" + label + "，还需过 " + remaining.str() + " 帧）");
}
Json decide_after_static_advance(const Integer& requested, const Integer& threshold) {
    if (requested > threshold) return decision("capture_seed", "捕获Seed", "过帧量 " + requested.str() + " 超过重测阈值 " + threshold.str() + "，重新捕获 seed", {{"requested_advances", ecs::integer_value(requested)}});
    return decision("reidentify", "校正位置", "过帧量 " + requested.str() + " 未超过重测阈值 " + threshold.str() + "，执行校正", {{"requested_advances", ecs::integer_value(requested)}});
}
bool linear_trigger_reachable(const Integer& target, const Integer& current, const Integer& npc, const Integer& delay, const Json& flash) {
    const Integer delta = target - delay - (flash.is_null() ? Integer(0) : ecs::integer(flash)) - current;
    return delta >= 0 && delta % std::max(Integer(1), Integer(npc+1)) == 0;
}
}

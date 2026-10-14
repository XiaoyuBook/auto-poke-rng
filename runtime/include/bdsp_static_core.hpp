#pragma once
#include "blink.hpp"
#include "ecs_value.hpp"

namespace poke::automation {
using ecs::Integer;
struct CounterIo {
    std::function<double()> monotonic;
    std::function<void(double)> sleep;
    std::function<bool()> should_stop;
    std::function<void(const Integer&)> on_frame, on_target;
};
class LinearCounter {
public:
    Integer current = 0, npc = 0;
    double next = 0, frame_seconds = 1.018;
    Integer step() const;
    void reset(const Integer& advances, const Integer& npc, double now);
    void set_current(const Integer& advances, double now);
    Integer advance_one();
    int64_t advance_to(double now);
    Integer run_until(const Integer& target, const CounterIo& io);
    Json snapshot() const;
};
class StaticTimelineCounter {
    std::optional<BlinkRng> rng_;
    std::unique_ptr<TimelineClock> clock_;
    Json settings_;
public:
    void reset(const Integer& advance, const std::array<uint32_t,4>& words, double now, Json settings = Json::object());
    Integer current() const;
    Integer advance_to(double now);
    Integer run_until(const Integer& target, const CounterIo& io);
    Json snapshot() const;
};
Json static_target(Json fields);
Json decide_static_search(const Json& rows);
Json decide_static_advance(const Json& target, const Json& arguments);
Json finalize_static_flash(const Json& target, const Json& arguments);
Json decide_after_static_advance(const Integer& requested, const Integer& threshold);
bool linear_trigger_reachable(const Integer& target, const Integer& current, const Integer& npc, const Integer& delay, const Json& flash);
}

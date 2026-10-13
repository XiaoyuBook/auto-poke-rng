#pragma once
#include "ecs.hpp"
#include <functional>
#include <map>

namespace poke::ecs {
struct LoopProgress {
    Location location;
    int64_t iteration = 0;
    Json total;
    Json json() const;
};
struct ExecutionPoint {
    Location location;
    std::string action;
    double started_at = 0;
    std::optional<int64_t> duration_ms;
    std::optional<Location> caller;
    std::vector<LoopProgress> loops;
    Json json(bool include_clock = true) const;
};
// JSON values supply immutable-by-copy arrays and the existing host boundary.
// INTs outside int64 are represented as {integer:decimal}; no signed overflow
// or implicit JSON numeric conversion defines ECS arithmetic/type semantics.
struct RuntimeOptions {
    std::function<void(const std::string&, const Json&)> device;
    std::map<std::string, std::function<Json()>> external_getters;
    std::map<std::string, std::function<Json(const Json&)>> extern_functions;
    std::function<void(const std::string&, bool)> print;
    std::function<void(const std::string&)> alert;
    std::function<bool()> cancelled;
    std::function<void(int64_t)> wait;
    std::function<void(int64_t, int64_t)> beep;
    std::function<void(const ExecutionPoint&)> trace;
    std::function<uint32_t()> random_word;
    std::function<int64_t()> monotonic_ns;
};
std::string value_type(const Json& value);
std::string format_value(const Json& value);
Json encode_value(const Json& value);
Json evaluate(const Program& program, const RuntimeOptions& options = {});
void cancellable_wait(int64_t milliseconds, const std::function<bool()>& cancelled);
}

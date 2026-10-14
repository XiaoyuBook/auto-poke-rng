#pragma once
#include "blink_rng.hpp"
#include <optional>

namespace poke::automation {
// One live Project_Xs schedule; preview and automation consume the same counter.
class MunchlaxCounter {
    std::optional<BlinkRng> rng_;
    double interval();
public:
    int64_t current = 0;
    double next = 0;
    std::optional<double> last, last_interval, lag, max_lag;
    bool initialized() const { return rng_.has_value(); }
    void reset(int64_t advance, const std::array<uint32_t, 4>& words, double now);
    std::optional<double> estimate(int64_t target) const;
    int64_t advance_one();
    int64_t advance_to(double now);
    Json snapshot() const;
};
}

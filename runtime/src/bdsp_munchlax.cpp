#include "bdsp_munchlax.hpp"
#include <algorithm>
#include <cmath>

namespace poke::automation {
double MunchlaxCounter::interval() {
    if (!rng_) throw Error("RuntimeError", "Munchlax counter has not been reset");
    return rng_->range_float(3.0, 12.0) + 0.285;
}
void MunchlaxCounter::reset(int64_t advance, const std::array<uint32_t, 4>& words, double now) {
    current = advance; rng_.emplace(words); next = now + interval();
    last.reset(); last_interval = next - now; lag = 0.0; max_lag = 0.0;
}
std::optional<double> MunchlaxCounter::estimate(int64_t target) const {
    if (!rng_ || target <= current || uint64_t(target) - uint64_t(current) > 100'000) return {};
    auto clone = *rng_; auto at = next;
    for (uint64_t i = 1; i < uint64_t(target) - uint64_t(current); ++i) at += clone.range_float(3.0, 12.0) + 0.285;
    return std::isfinite(at) ? std::optional<double>(at) : std::nullopt;
}
int64_t MunchlaxCounter::advance_one() {
    if (!rng_) throw Error("RuntimeError", "Munchlax counter has not been reset");
    if (current == INT64_MAX) throw Error("OverflowError", "Munchlax advances exceed native range");
    const auto scheduled = next; ++current; last = scheduled; last_interval = interval(); next = scheduled + *last_interval;
    return current;
}
int64_t MunchlaxCounter::advance_to(double now) {
    int64_t advanced = 0;
    while (now + 1e-9 >= next) {
        lag = std::max(0.0, now - next); max_lag = std::max(max_lag.value_or(*lag), *lag);
        advance_one(); ++advanced;
    }
    if (!advanced) lag = std::max(0.0, now - next);
    return advanced;
}
Json MunchlaxCounter::snapshot() const {
    auto value = [](auto item) -> Json { return item ? Json(*item) : Json(nullptr); };
    return {{"current_advances", current}, {"next_tick_at", next}, {"last_tick_at", value(last)},
        {"last_interval_seconds", value(last_interval)}, {"last_tick_lag_seconds", value(lag)}, {"max_tick_lag_seconds", value(max_lag)},
        {"words", rng_ ? Json(rng_->words()) : Json(nullptr)}};
}
}

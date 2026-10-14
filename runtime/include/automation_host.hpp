#pragma once
#include "common.hpp"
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
void run_host(std::istream& input, const Emit& emit, const Json& config);
}

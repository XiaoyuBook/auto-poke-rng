#pragma once
#include "common.hpp"
#include <array>

namespace poke::automation {
using CancelCheck = std::function<bool()>;
std::string python_type(const Json& value);
Json estimate_delay_profile(const Json& profile);
Json normalize_delay_candidates(const Json& values);
std::array<uint32_t, 4> seed_words(const Json& words);
Json generate_ids(const std::array<uint32_t, 4>& words, uint32_t initial, uint32_t count,
    const CancelCheck& cancelled = {});
Json tid_elapsed(const std::array<uint32_t, 4>& words, const Json& frames,
    int64_t current = 0, const CancelCheck& cancelled = {});
Json utility_command(const Json& config, const CancelCheck& cancelled = {});
void run_utility_host(std::istream& input, const Emit& emit, const Json& config);
}

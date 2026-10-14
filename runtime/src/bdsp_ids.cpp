#include "automation_utilities.hpp"
#include "blink_rng.hpp"
#include <Core/Gen8/Generators/IDGenerator8.hpp>
#include <Core/Gen8/States/IDState8.hpp>
#include <algorithm>
#include <map>
#include <set>

namespace poke::automation {
Json generate_ids(const std::array<uint32_t, 4>& words, uint32_t initial, uint32_t count, const CancelCheck& cancelled) {
    const uint64_t seed0 = (uint64_t(words[0]) << 32) | words[1];
    const uint64_t seed1 = (uint64_t(words[2]) << 32) | words[3];
    const IDFilter filter({}, {}, {}, {}, {}, {});
    Json rows = Json::array();
    // Each batch uses the upstream RNGList with the original seed and its own
    // absolute advance. Its two-value lookahead/zero retry is unchanged.
    for (uint64_t offset = 0; offset < count; offset += 1024) {
        if (cancelled && cancelled()) throw Error("Cancelled", "自动流程已停止");
        IDGenerator8 generator(initial + static_cast<uint32_t>(offset), static_cast<uint32_t>(std::min<uint64_t>(1024, count - offset)), filter);
        for (const auto& state : generator.generate(seed0, seed1)) rows.push_back({
            {"advances", state.getAdvances()}, {"tid", state.getTID()}, {"sid", state.getSID()},
            {"tsv", state.getTSV()}, {"display_tid", state.getDisplayTID()}});
    }
    return rows;
}
Json tid_elapsed(const std::array<uint32_t, 4>& words, const Json& frames, int64_t current, const CancelCheck& cancelled) {
    if (frames.empty()) return Json::array();
    BlinkRng rng(words);
    double next = rng.range_float(3.0, 12.0) + 0.285, last = 0;
    std::set<int64_t> ordered;
    for (const auto& frame : frames) ordered.insert(frame.get<int64_t>());
    std::map<int64_t, double> times{{current, 0.0}};
    int64_t advance = current;
    for (const auto frame : ordered) {
        while (advance < frame) {
            if (advance % 1024 == 0 && cancelled && cancelled()) return Json::array();
            ++advance; last = next;
            next = last + (rng.range_float(3.0, 12.0) + 0.285);
        }
        if (frame >= current) times[frame] = frame > current ? last : 0.0;
    }
    Json result = Json::array();
    for (const auto& frame : frames) {
        const auto found = times.find(frame.get<int64_t>());
        result.push_back(found == times.end() ? Json() : Json(found->second));
    }
    return result;
}
}

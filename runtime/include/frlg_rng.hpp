#pragma once
#include "common.hpp"
#include <array>
#include <optional>
#include <vector>

// FRLG compatibility adapters around the unchanged PokeFinder RNG primitives.
// Algorithms, data access, and orchestration remain separate from device owners.
namespace poke::frlg {
using Ivs = std::array<int, 6>;
struct Filter {
    std::optional<std::vector<int>> natures, slots;
    std::optional<int> shiny, gender, hp_type, ability;
    Ivs min{0,0,0,0,0,0}, max{31,31,31,31,31,31};
    bool pid(int nature, int shiny_value, int ability_value) const;
};
struct Slot { int species=0, form=0, gender_ratio=127, min_level=1, max_level=1; };
struct State {
    uint32_t seed=0, pid=0;
    Ivs ivs{};
    int ability=0, gender=0, nature=0, shiny=0, hidden_type=0, hidden_power=0;
    int level=0, encounter_slot=0, species=0, form=0;
    Json json(bool wild=false) const;
};
struct Search {
    Ivs min{0,0,0,0,0,0}, max{31,31,31,31,31,31};
    int method=1, tsv=0, gender_ratio=127, encounter_type=0;
    bool bugged_roamer=false;
    std::optional<int> total;
    Filter filter;
    std::vector<Slot> slots;
    std::function<bool()> cancelled;
};
using Sink = std::function<void(const State&)>;
void search_static(const Search&, const Sink&);
void search_wild(const Search&, const Sink&);
void search_roamer(const Search&, const Sink&);
void each_iv(const Ivs&, const Ivs&, std::optional<int>, const std::function<void(const Ivs&)>&);
std::vector<uint64_t> iv_counts(const Ivs&,const Ivs&);
const std::vector<std::array<uint32_t,2>>& initial_index();
Json compute(const Json&);
}

#pragma once
#include "common.hpp"
#include <array>

namespace poke {
// C++20-facing adapter for the unchanged C++23 PokeFinder RNG.
class BlinkRng {
    std::array<uint32_t,4> words_;
public:
    explicit BlinkRng(std::array<uint32_t,4> words):words_(words){}
    uint32_t next();
    void advance(uint64_t count);
    double range_float(double minimum,double maximum);
    const std::array<uint32_t,4>& words() const {return words_;}
    Json payload() const;
};
}

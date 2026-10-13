#include "blink_rng.hpp"
#include <Core/RNG/Xorshift.hpp>
#include <iomanip>
#include <sstream>

namespace poke {
uint32_t BlinkRng::next() {
    Xorshift rng((uint64_t(words_[0])<<32)|words_[1],(uint64_t(words_[2])<<32)|words_[3]);
    const auto value=rng.next();words_={words_[1],words_[2],words_[3],value};return value;
}
void BlinkRng::advance(uint64_t count) {
    while(count>UINT32_MAX){advance(UINT32_MAX);count-=UINT32_MAX;}
    if(count<4){for(uint64_t i=0;i<count;++i)next();return;}
    Xorshift rng((uint64_t(words_[0])<<32)|words_[1],(uint64_t(words_[2])<<32)|words_[3]);rng.jump(uint32_t(count-4));
    // Four outputs give the complete state after the jump without accessing
    // PokeFinder's private SIMD layout or editing the upstream source.
    for(auto& word:words_)word=rng.next();
}
double BlinkRng::range_float(double minimum,double maximum){const double f=double(next()&0x7fffff)/8388607.0;return f*minimum+(1.0-f)*maximum;}
Json BlinkRng::payload() const {
    std::vector<std::string> words;for(auto value:words_){std::ostringstream stream;stream<<std::uppercase<<std::hex<<std::setfill('0')<<std::setw(8)<<value;words.push_back(stream.str());}
    return {{"words",words},{"pair",{words[0]+words[1],words[2]+words[3]}}};
}
}

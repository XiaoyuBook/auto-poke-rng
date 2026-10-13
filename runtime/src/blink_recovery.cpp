// Project_Xs 5439cec (MIT): fixed blink observation equations, validation and
// search order. The RNG itself is the unmodified PokeFinder implementation.
#include "blink.hpp"
#include <algorithm>
#include <bitset>
#include <cmath>
#include <numeric>

namespace poke {
namespace {
constexpr auto recovery_error="无法从本次眨眼推算 Seed，请检查模板、阈值和 NPC 数后重新捕获。";
[[noreturn]] void failed(){throw Error("BLINK_ERROR",recovery_error);}
void cancelled(std::stop_token stop){if(stop.stop_requested())throw Error("CANCELLED","Blink operation cancelled");}
using Equation=std::bitset<128>;
using Words=std::array<uint32_t,4>;
std::vector<BlinkRng> basis() {
    std::vector<BlinkRng> result;result.reserve(128);
    for(int i=0;i<128;++i){Words words{};words[i/32]=uint32_t(1)<<(31-i%32);result.emplace_back(words);result.back().next();}
    return result;
}
void append_equations(std::vector<Equation>& equations,const std::vector<BlinkRng>& states,int first_bit) {
    for(int bit=first_bit;bit>first_bit-4;--bit){Equation row;for(int i=0;i<128;++i)row.set(127-i,((states[i].words()[3]>>bit)&1)!=0);equations.push_back(row);}
}
void advance_basis(std::vector<BlinkRng>& states,int64_t steps) {if(steps>0)for(auto& state:states)state.advance(uint64_t(steps));}
Words solve_observations(std::vector<Equation> matrix,std::vector<int> observed) {
    // Preserve calc.gauss_jordan's column order, pivot scan and full-rank
    // requirement. This is the 128-bit blink contract, not a new matrix library.
    const auto height=matrix.size();if(height<128||observed.size()<height)failed();
    size_t pivot=0;
    for(size_t i=0;i<128;++i) {
        bool found=false;
        for(size_t j=i;j<height;++j)if(matrix[j].test(127-i)) {
            if(found){matrix[j]^=matrix[pivot];observed[j]^=observed[pivot];}
            else {found=true;std::swap(matrix[j],matrix[pivot]);std::swap(observed[j],observed[pivot]);}
        }
        if(found)++pivot;
    }
    for(size_t i=0;i<128;++i)if(!matrix[i].test(127-i))failed();
    for(int i=127;i>0;--i)for(int j=i-1;j>=0;--j)if(matrix[j].test(127-i)){matrix[j]^=matrix[i];observed[j]^=observed[i];}
    Words result{};for(size_t i=0;i<128;++i)result[i/32]|=uint32_t(observed[i])<<(31-i%32);return result;
}
bool agrees(const std::vector<int>& observed,const std::vector<int>& expected) {
    for(size_t i=0;i<std::min(observed.size(),expected.size());++i)if(observed[i]!=expected[i])return false;return true;
}
std::vector<int> blink_values(BlinkRng& rng,int64_t count,int distance,int step,std::stop_token stop) {
    std::vector<int> result;
    for(int64_t i=0;i<count;++i){if((i&4095)==0)cancelled(stop);auto value=rng.next();if(i>=distance&&(i-distance)%step==0&&(value&14)==0)result.push_back(int(value&15));}
    return result;
}
BlinkRng recover_player(const std::vector<int>& blinks,const std::vector<int64_t>& raw,int npc,std::stop_token stop) {
    if(blinks.size()<40||raw.size()!=blinks.size())throw Error("BLINK_ERROR","玩家恢复至少需要 40 次完整眨眼。");
    std::vector<int64_t> intervals(raw.begin()+1,raw.end());for(auto& n:intervals)n*=npc+1;
    auto states=basis();std::vector<Equation> equations;
    for(size_t i=0;i<39;++i){cancelled(stop);append_equations(equations,states,3);advance_basis(states,intervals[i]);}
    std::vector<int> observed;for(auto blink:blinks){observed.insert(observed.end(),{0,0,0,blink});}
    auto words=solve_observations(std::move(equations),std::move(observed));
    BlinkRng validation(words);auto advance=std::accumulate(intervals.begin(),intervals.end(),int64_t(0));
    if(npc==0){if(!agrees(blinks,blink_values(validation,advance,0,1,stop)))failed();}
    else {
        // The upstream loop intentionally keeps the validation RNG moving
        // between distances. Do not reset it or alter its zip-prefix check.
        bool found=false;
        for(int distance=0;distance<=npc;++distance)if(agrees(blinks,blink_values(validation,advance*npc,distance,npc+1,stop))){advance+=distance;found=true;break;}
        if(!found)failed();
    }
    BlinkRng result(words);if(advance>0)result.advance(uint64_t(advance));auto check=result;
    if((check.next()&15)!=uint32_t(blinks.back()))throw Error("BLINK_ERROR","最后一次眨眼与恢复状态不一致，请检查识别后重新捕获。");
    return result;
}
double ranged(uint32_t value,double minimum,double maximum) {const double f=double(value&0x7fffff)/8388607.0;return f*minimum+(1.0-f)*maximum;}
BlinkRng recover_munchlax(const std::vector<double>& raw,std::stop_token stop) {
    if(raw.size()<64)throw Error("BLINK_ERROR","小卡比兽恢复至少需要 64 次眨眼。");
    // Literal boundaries from calc.get_ref_matrix_munchlax; rounding these
    // values would change which observations are safe to use.
    static const std::array<double,33> sections{0,3.4333333333333336,3.795832327504833,3.995832327504833,4.358332394560066,
        4.558332394560066,4.9208324616153,5.120832461615299,5.483332528670533,5.683332528670532,6.045832595725767,
        6.2458325957257665,6.608332662781,6.808332662780999,7.170832729836233,7.370832729836232,7.733332796891467,
        7.933332796891467,8.2958328639467,8.4958328639467,8.858332931001934,9.058332931001933,9.420832998057167,
        9.620832998057166,9.9833330651124,10.1833330651124,10.545833132167635,10.745833132167634,11.108333199222866,
        11.308333199222865,11.6708332662781,11.8708332662781,12.233333333333334};
    std::vector<double> intervals;for(size_t i=1;i<raw.size();++i)intervals.push_back(raw[i]+.048);
    auto states=basis();std::vector<Equation> equations;std::vector<int> observed;size_t cursor=0;
    for(int row=0;row<36;++row) {
        cancelled(stop);
        while(true){if(cursor>=intervals.size())failed();auto section=std::upper_bound(sections.begin(),sections.end(),intervals[cursor])-sections.begin();if(section%2==0)break;advance_basis(states,1);++cursor;}
        append_equations(equations,states,22);advance_basis(states,1);
        const double f=(370-30.0*intervals[cursor++])/270;
        const auto bits=(int64_t(f*8388607.0)&0x7fffff)>>19;for(int bit=3;bit>=0;--bit)observed.push_back(int((bits>>bit)&1));
    }
    const auto words=solve_observations(std::move(equations),std::move(observed));BlinkRng validation(words);
    for(const double value:intervals)if(!(std::abs(value-ranged(validation.next(),100,370)/30)<.1))failed();
    BlinkRng result(words);result.advance(intervals.size());return result;
}
std::optional<int64_t> reidentify(BlinkRng original,const std::vector<int64_t>& raw,int npc,int64_t minimum,int64_t maximum,std::stop_token stop) {
    if(maximum<minimum)std::swap(maximum,minimum);
    std::vector<uint8_t> pattern{1};
    for(size_t i=1;i<raw.size();++i){if(raw[i]<0)throw Error("BLINK_ERROR","negative shift count");if(raw[i]){pattern.insert(pattern.end(),size_t(raw[i]-1),0);pattern.push_back(1);}}
    for(int distance=0;distance<=npc;++distance) {
        cancelled(stop);auto rng=original;std::vector<uint8_t> stream;
        for(int64_t i=0;i<maximum;++i){if((i&4095)==0)cancelled(stop);auto value=rng.next();if(i>=distance&&(i-distance)%(npc+1)==0)stream.push_back((value&14)==0);}
        auto cursor=stream.begin();
        while(cursor!=stream.end()) {
            cancelled(stop);const auto found=std::search(cursor,stream.end(),pattern.begin(),pattern.end());if(found==stream.end())break;
            const auto last=(found-stream.begin()+int64_t(pattern.size())-1)*(npc+1)+distance;
            if(last>=minimum)return last;cursor=found+1;
        }
    }
    return std::nullopt;
}
int64_t reidentify_noisy(BlinkRng original,const std::vector<int64_t>& raw,int64_t minimum,int64_t length,std::stop_token stop) {
    std::vector<uint8_t> pattern{1};for(size_t i=1;i<raw.size();++i){if(raw[i]>1)pattern.insert(pattern.end(),size_t(raw[i]-1),0);pattern.push_back(1);}
    const int64_t reident_time=int64_t(pattern.size()),possible_length=reident_time*4/3;
    if(minimum>0)original.advance(uint64_t(minimum));std::vector<uint8_t> rands;
    for(int64_t i=0;i<length;++i){if((i&4095)==0)cancelled(stop);rands.push_back((original.next()&14)==0);}
    std::optional<std::pair<int64_t,int64_t>> best;
    for(int64_t advance=0;advance<length-possible_length;++advance) {
        if((advance&255)==0)cancelled(stop);int64_t j=0,skips=0;
        for(auto expected:pattern) {
            while(j<possible_length&&rands[size_t(advance+j)]!=expected){++skips;++j;}
            if(j>=possible_length)break;++j;
        }
        if(j<=possible_length&&j-skips==reident_time){const std::pair candidate{skips,advance};if(!best||candidate<*best)best=candidate;}
    }
    if(!best)throw Error("BLINK_ERROR","min() iterable argument is empty");
    return minimum+best->first+best->second+reident_time;
}
}
BlinkRecovery recover_blink(const Json& config,const std::vector<int>& blinks,const std::vector<double>& raw,std::stop_token stop) {
    cancelled(stop);const auto mode=config.at("mode").get<std::string>();
    std::vector<int64_t> intervals;for(double value:raw){if(!std::isfinite(value)||std::abs(value)>100000000)throw Error("BLINK_ERROR","Invalid blink interval");intervals.push_back(int64_t(value));}
    std::optional<int64_t> advance;
    auto run=[&]()->BlinkRng {
        if(mode=="recover")return recover_player(blinks,intervals,config.at("npc"),stop);
        if(mode=="munchlax")return recover_munchlax(raw,stop);
        Words words;for(size_t i=0;i<4;++i)words[i]=uint32_t(std::stoul(config.at("seed").at(i).get<std::string>(),nullptr,16));BlinkRng rng(words);
        const auto minimum=config.at("searchMin").get<int64_t>(),maximum=config.at("searchMax").get<int64_t>();
        if(config.at("noisy").get<bool>())advance=reidentify_noisy(rng,intervals,minimum,maximum-minimum,stop);
        else advance=reidentify(rng,intervals,config.at("npc"),minimum,maximum,stop);
        if(!advance)throw Error("BLINK_ERROR","搜索范围内未找到匹配状态，请核对 Seed、NPC 数和识别区域。");
        if(*advance>0)rng.advance(uint64_t(*advance));return rng;
    };
    auto rng=run();if(std::all_of(rng.words().begin(),rng.words().end(),[](auto word){return word==0;}))throw Error("BLINK_ERROR","观测得到无效的全零状态，请检查单／双眨眼识别后重新捕获。");
    auto result=rng.payload();result["matchedAdvance"]=advance?Json(*advance):Json(nullptr);return {rng,result};
}
}

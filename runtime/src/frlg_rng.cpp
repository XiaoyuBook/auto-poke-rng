// SPDX-License-Identifier: GPL-3.0-or-later
// Ordering/filter adaptations of the frozen FRLG tenlines.py and PokeFinder
// StaticSearcher3/WildSearcher3 (see third_party/PokeFinder and its manifest).
#include "frlg_rng.hpp"
#include <Core/Enum/Method.hpp>
#include <Core/RNG/LCRNG.hpp>
#include <Core/RNG/LCRNGReverse.hpp>
#include <algorithm>
#include <numeric>
#include <unordered_set>

namespace poke::frlg {
namespace {
bool contains(const std::optional<std::vector<int>>& values, int value) {
    return !values || std::find(values->begin(), values->end(), value)!=values->end();
}
int shiny(uint32_t pid, int tsv) {
    auto value=(pid>>16)^(pid&65535)^static_cast<uint32_t>(tsv);
    return value==0 ? 2 : value<8 ? 1 : 0;
}
int gender(uint32_t pid, int ratio) {
    return ratio==255 ? 2 : ratio==254 ? 1 : ratio==0 ? 0 : (pid&255)<static_cast<uint32_t>(ratio) ? 1 : 0;
}
std::array<int,2> hidden_power(const Ivs& ivs) {
    constexpr int order[]{0,1,2,5,3,4};
    int type=0,power=0;
    for(int i=0;i<6;++i) { type|=(ivs[order[i]]&1)<<i; power|=((ivs[order[i]]>>1)&1)<<i; }
    return {type*15/63,30+power*40/63};
}
auto recover(const Ivs& ivs,int method) {
    return LCRNGReverse::recoverPokeRNGIV(static_cast<u8>(ivs[0]),static_cast<u8>(ivs[1]),static_cast<u8>(ivs[2]),
        static_cast<u8>(ivs[3]),static_cast<u8>(ivs[4]),static_cast<u8>(ivs[5]),static_cast<Method>(method));
}
State state(uint32_t pid,const Ivs& ivs,int tsv,int ratio) {
    State result;result.pid=pid;result.ivs=ivs;result.ability=pid&1;result.nature=pid%25;
    result.shiny=shiny(pid,tsv);result.gender=gender(pid,ratio);
    const auto hp=hidden_power(ivs);result.hidden_type=hp[0];result.hidden_power=hp[1];return result;
}
bool accepts(const State& s,const Filter& f,bool wild=false) {
    for(size_t i=0;i<6;++i) if(s.ivs[i]<f.min[i]||s.ivs[i]>f.max[i])return false;
    return f.pid(s.nature,s.shiny,s.ability) && (!f.gender||*f.gender==255||*f.gender==s.gender)
        && (!f.hp_type||*f.hp_type==s.hidden_type) && (!wild||contains(f.slots,s.encounter_slot));
}
void check_cancel(const Search& q) {
    if(q.cancelled && q.cancelled())throw Error("SEARCH_CANCELLED","搜索已取消");
}
// These exact thresholds are the frozen FRLG Lead::None slot mapping. Upstream
// has additional safari/Feebas/lead behavior which must not enter this adapter.
int hslot(uint32_t value,int encounter) {
    static const std::vector<std::vector<int>> thresholds{
        {20,40,50,60,70,80,85,90,94,98,99,100},{60,90,95,99,100},
        {70,100},{60,80,100},{40,80,95,99,100},{60,90,95,99,100}};
    if(encounter<0||encounter>=static_cast<int>(thresholds.size()))return 0;
    auto& t=thresholds[encounter];return static_cast<int>(std::upper_bound(t.begin(),t.end(),static_cast<int>(value%100))-t.begin());
}
Ivs read_ivs(const Json& j,const char* key,Ivs fallback) {
    if(!j.contains(key)||j[key].is_null())return fallback;
    if(!j[key].is_array()||j[key].size()!=6)throw Error("INVALID_ARGUMENT",std::string(key)+" must contain six IVs");
    Ivs values;
    for(size_t i=0;i<6;++i) {
        if(!j[key][i].is_number_integer())throw Error("INVALID_ARGUMENT","IV must be an integer");
        auto value=j[key][i].get<int64_t>();
        if(value<0||value>31)throw Error("INVALID_ARGUMENT","IV out of range");
        values[i]=static_cast<int>(value);
    }
    return values;
}
template<class T>std::optional<T> optional(const Json& j,const char* key) {
    if(!j.contains(key)||j[key].is_null())return {};
    return j[key].get<T>();
}
Search read_search(const Json& j) {
    Search s;s.min=read_ivs(j,"iv_min",s.min);s.max=read_ivs(j,"iv_max",s.max);
    s.method=integer(j,"method",1,1,4);s.tsv=integer(j,"tsv",0,0,65535);
    s.gender_ratio=integer(j,"gender_ratio",127,0,255);s.bugged_roamer=j.value("bugged_roamer",false);
    s.total=optional<int>(j,"iv_total");
    if(j.contains("encounter_type")&&j["encounter_type"].is_string()) {
        static const std::vector<std::string> names{"Grass","Surfing","OldRod","GoodRod","SuperRod","RockSmash"};
        auto it=std::find(names.begin(),names.end(),j["encounter_type"].get<std::string>());
        s.encounter_type=it==names.end()?0:static_cast<int>(it-names.begin());
    } else s.encounter_type=j.value("encounter_type",0);
    auto f=j.value("filter",Json::object());if(f.is_null())f=Json::object();
    s.filter.natures=optional<std::vector<int>>(f,"natures");s.filter.slots=optional<std::vector<int>>(f,"slots");
    s.filter.shiny=optional<int>(f,"shiny");s.filter.gender=optional<int>(f,"gender");
    s.filter.hp_type=optional<int>(f,"hp_type");s.filter.ability=optional<int>(f,"ability");
    s.filter.min=read_ivs(f,"iv_min",s.filter.min);s.filter.max=read_ivs(f,"iv_max",s.filter.max);
    for(auto& item:j.value("encounter_slots",Json::array())) {
        Slot slot;slot.species=item.value("species",0);slot.form=item.value("form",0);slot.gender_ratio=item.value("gender_ratio",127);
        slot.min_level=item.value("min_level",1);slot.max_level=item.value("max_level",1);
        if(slot.max_level<slot.min_level)throw Error("INVALID_ARGUMENT","Invalid encounter level range");
        s.slots.push_back(slot);
    }
    return s;
}
uint32_t word(const Json& j,const char* key) {
    if(!j.at(key).is_number_integer())throw Error("INVALID_ARGUMENT",std::string(key)+" must be an integer");
    const auto value=j.at(key).get<int64_t>();
    if(value<0||value>0xffffffffLL)throw Error("INVALID_ARGUMENT",std::string(key)+" out of range");
    return static_cast<uint32_t>(value);
}
}

bool Filter::pid(int nature,int shiny_value,int ability_value) const {
    return contains(natures,nature) && (!shiny||*shiny==255||(*shiny==3?(shiny_value==1||shiny_value==2):shiny_value==*shiny))
        && (!ability||*ability==ability_value);
}
Json State::json(bool wild) const {
    Json j{{"seed",seed},{"pid",pid},{"ivs",ivs},{"ability",ability},{"gender",gender},
        {"nature",nature},{"shiny",shiny},{"hidden_type",hidden_type},{"hidden_power",hidden_power}};
    if(wild) {j["level"]=level;j["encounter_slot"]=encounter_slot;j["species"]=species;j["form"]=form;}return j;
}
void each_iv(const Ivs& lo,const Ivs& hi,std::optional<int> total,const std::function<void(const Ivs&)>& sink) {
    std::array<int,7> lower{},upper{};Ivs current{};
    for(int i=5;i>=0;--i) { if(lo[i]>hi[i])return;lower[i]=lower[i+1]+lo[i];upper[i]=upper[i+1]+hi[i]; }
    const auto visit=[&](auto&& self,int index,int remain)->void {
        if(index==6) {if(!total||remain==0)sink(current);return;}
        const int from=total?std::max(lo[index],remain-upper[index+1]):lo[index];
        const int to=total?std::min(hi[index],remain-lower[index+1]):hi[index];
        if(total) {for(int v=to;v>=from;--v) {current[index]=v;self(self,index+1,remain-v);}}
        else {for(int v=from;v<=to;++v) {current[index]=v;self(self,index+1,0);}}
    };
    visit(visit,0,total.value_or(0));
}
void search_static(const Search& q,const Sink& sink) {
    each_iv(q.min,q.max,q.total,[&](const Ivs& source) {
        check_cancel(q);auto ivs=source;if(q.bugged_roamer)ivs={source[0],source[1]&7,0,0,0,0};
        if(q.filter.hp_type&&hidden_power(ivs)[0]!=*q.filter.hp_type)return;
        auto seeds=recover(source,q.method);
        for(int i=0;i<seeds.count;++i) {
            PokeRNGR rng(seeds[i]);if(q.method==3)rng.next();
            uint32_t pid=uint32_t(rng.nextUShort())<<16;pid|=rng.nextUShort();
            auto s=state(pid,ivs,q.tsv,q.gender_ratio);if(!accepts(s,q.filter))continue;
            s.seed=rng.next();sink(s);
        }
    });
}
std::vector<uint64_t> iv_counts(const Ivs& lo,const Ivs& hi) {
    std::vector<uint64_t> values{1};
    for(int i=0;i<6;++i) {
        if(lo[i]>hi[i])return {};
        std::vector<uint64_t> next(values.size()+hi[i]);
        for(size_t j=0;j<values.size();++j)for(int v=lo[i];v<=hi[i];++v)next[j+v]+=values[j];
        values=std::move(next);
    }
    return values;
}
void search_wild(const Search& q,const Sink& sink) {
    each_iv(q.min,q.max,q.total,[&](const Ivs& ivs) {
        check_cancel(q);if(q.filter.hp_type&&hidden_power(ivs)[0]!=*q.filter.hp_type)return;
        auto seeds=recover(ivs,q.method);
        for(int i=0;i<seeds.count;++i) {
            PokeRNGR rng(seeds[i]);if(q.method==3)rng.next();
            uint32_t pid=uint32_t(rng.nextUShort())<<16;pid|=rng.nextUShort();
            auto s=state(pid,ivs,q.tsv,127);if(!q.filter.pid(s.nature,s.shiny,s.ability))continue;
            uint32_t next=rng.nextUShort(),next2=rng.nextUShort();size_t iterations=0;
            for(;;) {
                if((++iterations&63)==0)check_cancel(q);
                if(next%25==static_cast<uint32_t>(s.nature)) {
                    PokeRNGR test(rng);int slot=hslot(test.nextUShort()%100,q.encounter_type);
                    if(contains(q.filter.slots,slot)&&static_cast<size_t>(slot)<q.slots.size()) {
                        const auto& info=q.slots[slot];s.encounter_slot=slot;s.species=info.species;s.form=info.form;
                        s.level=info.min_level+static_cast<int>(next2%static_cast<uint32_t>(info.max_level-info.min_level+1));
                        s.gender=gender(pid,info.gender_ratio);
                        if(accepts(s,q.filter,true)) {s.seed=test.next();sink(s);}
                    }
                }
                if(((next<<16)|next2)%25==static_cast<uint32_t>(s.nature))break;
                next=rng.nextUShort();next2=rng.nextUShort();
            }
        }
    });
}
void search_roamer(const Search& q,const Sink& sink) {
    if(q.method==3)throw Error("INVALID_ARGUMENT","FRLG bugged roamers do not support Method 2");
    if(q.method!=1&&q.method!=4)throw Error("INVALID_ARGUMENT","Unsupported FRLG roamer method: "+std::to_string(q.method));
    int from=0,to=0;
    if(q.filter.shiny==2)to=1;else if(q.filter.shiny==1){from=1;to=8;}else if(q.filter.shiny==3)to=8;
    else throw Error("INVALID_ARGUMENT","FRLG roamer search requires a shiny filter");
    for(int i=2;i<6;++i)if(q.min[i]>0||q.max[i]<0)return;
    std::unordered_set<uint32_t> seen;
    for(uint32_t low=0;low<65536;++low) {
        if((low&255)==0)check_cancel(q);
        for(int x=from;x<to;++x) {
            uint32_t high=(static_cast<uint32_t>(q.tsv)^low^static_cast<uint32_t>(x))&65535,pid=low|(high<<16);
            if(!contains(q.filter.natures,pid%25))continue;
            Ivs packed{int(high&31),int((high>>5)&31),int((high>>10)&31),int((low>>5)&31),int((low>>10)&31),int(low&31)};
            auto seeds=recover(packed,1);
            for(int i=0;i<seeds.count;++i) {
                if((seeds[i]>>16)!=high)continue;
                PokeRNG rng(seeds[i]);if(rng.nextUShort()!=low)continue;
                if(q.method==4)rng.next();auto byte=rng.nextUShort()&255;
                Ivs ivs{byte&31,(byte>>5)&7,0,0,0,0};
                if(ivs[0]<q.min[0]||ivs[0]>q.max[0]||ivs[1]<q.min[1]||ivs[1]>q.max[1])continue;
                if(q.total&&ivs[0]+ivs[1]!=*q.total)continue;
                auto s=state(pid,ivs,q.tsv,q.gender_ratio);s.seed=PokeRNGR(seeds[i]).next();
                if(seen.contains(s.seed)||!accepts(s,q.filter))continue;seen.insert(s.seed);sink(s);
            }
        }
    }
}
const std::vector<std::array<uint32_t,2>>& initial_index() {
    // Native upstream distance is cheap enough to remove the Python-specific
    // modular-inverse optimization. Every one of the 65536 entries is tested.
    static const auto index=[] {
        std::vector<std::array<uint32_t,2>> data;data.reserve(65536);
        for(uint32_t seed=0;seed<65536;++seed)data.push_back({uint32_t(0)-PokeRNG::distance(0,seed),seed});
        std::sort(data.begin(),data.end());return data;
    }();return index;
}
Json compute(const Json& j) {
    const auto op=j.at("operation").get<std::string>();
    if(op=="jump") {PokeRNG rng(word(j,"seed"));return rng.jump(word(j,"advances"));}
    if(op=="distance")return PokeRNG::distance(word(j,"start"),word(j,"end"));
    if(op=="initial_index")return initial_index();
    if(op=="hidden_power")return hidden_power(read_ivs(j,"ivs",{}));
    if(op=="iv_counts")return iv_counts(read_ivs(j,"iv_min",{}),read_ivs(j,"iv_max",{31,31,31,31,31,31}));
    if(op=="recover") {
        auto seeds=recover(read_ivs(j,"ivs",{}),integer(j,"method",1,1,4));Json out=Json::array();
        for(int i=0;i<seeds.count;++i)out.push_back(seeds[i]);return out;
    }
    if(op=="iv_combinations") {
        Json out=Json::array();each_iv(read_ivs(j,"iv_min",{}),read_ivs(j,"iv_max",{31,31,31,31,31,31}),optional<int>(j,"iv_total"),
            [&](const Ivs& ivs){out.push_back(ivs);});return out;
    }
    const auto q=read_search(j);Json out=Json::array();const Sink sink=[&](const State& s){out.push_back(s.json(op=="wild"));};
    if(op=="static")search_static(q,sink);else if(op=="wild")search_wild(q,sink);else if(op=="roamer")search_roamer(q,sink);
    else throw Error("INVALID_ARGUMENT","Unknown FRLG compute operation: "+op);
    return out;
}
}

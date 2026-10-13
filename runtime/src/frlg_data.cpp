// SPDX-License-Identifier: GPL-3.0-or-later
#include "frlg_data.hpp"
#include "frlg_rng.hpp"
#include <Core/RNG/LCRNG.hpp>
#include <bcrypt.h>
#include <algorithm>
#include <cmath>
#include <fstream>
#include <iomanip>
#include <set>
#include <sstream>

namespace poke::frlg {
namespace {
std::vector<uint8_t> read(const std::filesystem::path& p) {
    std::ifstream f(p,std::ios::binary);if(!f)throw Error("FILE_NOT_FOUND","Unable to load FRLG data: "+utf8(p.wstring()));
    return {std::istreambuf_iterator<char>(f),{}};
}
std::string sha256(const std::vector<uint8_t>& bytes) {
    // The system SHA256 provider avoids introducing a project crypto implementation.
    BCRYPT_ALG_HANDLE algorithm=nullptr;BCRYPT_HASH_HANDLE hash=nullptr;
    struct Cleanup {BCRYPT_ALG_HANDLE& a;BCRYPT_HASH_HANDLE& h;~Cleanup(){if(h)BCryptDestroyHash(h);if(a)BCryptCloseAlgorithmProvider(a,0);}} cleanup{algorithm,hash};
    if(BCryptOpenAlgorithmProvider(&algorithm,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0 ||
       BCryptCreateHash(algorithm,&hash,nullptr,0,nullptr,0,0)<0 ||
       BCryptHashData(hash,const_cast<PUCHAR>(bytes.data()),static_cast<ULONG>(bytes.size()),0)<0)
        throw Error("HASH_FAILED","Cannot compute data fingerprint");
    std::array<uint8_t,32> digest{};if(BCryptFinishHash(hash,digest.data(),32,0)<0)throw Error("HASH_FAILED","Cannot finish data fingerprint");
    std::ostringstream out;out<<std::hex<<std::setfill('0');for(auto b:digest)out<<std::setw(2)<<int(b);return out.str();
}
SeedTable parse(const std::vector<uint8_t>& bytes,bool strict=false) {
    size_t cursor=0;
    const auto number=[&](size_t n)->uint32_t {
        if(cursor+n>bytes.size())throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 二进制不完整");
        uint32_t value=0;for(size_t i=0;i<n;++i)value|=uint32_t(bytes[cursor++])<<(8*i);return value;
    };
    SeedTable table;table.count=number(4);
    if(table.count>100000 || (strict&&table.count==0))throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 记录数异常");
    std::vector<uint32_t> times;for(uint32_t i=0;i<table.count;++i)times.push_back(number(2));
    while(cursor<bytes.size()) {
        std::string key;while(cursor<bytes.size()&&bytes[cursor])key+=char(bytes[cursor++]);
        if(cursor==bytes.size())throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 模式名称未终止");++cursor;
        if(strict&&!std::all_of(key.begin(),key.end(),[](unsigned char c){return c<128;}))throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 模式名称不是 ASCII");
        if(strict&&(key.empty()||table.by_key.contains(key)))throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 模式名称无效或重复");
        auto first=key.find('_'),last=key.find('_',first+1);auto button=first==std::string::npos?"a":key.substr(first+1,last-first-1);
        uint32_t count=number(4);if(strict&&count!=table.count)throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 模式记录数不一致");
        auto& entries=table.by_key[key];std::optional<uint32_t> previous;
        for(uint32_t i=0;i<count;++i) {
            auto seed=number(2),invalid=number(1);
            if(strict&&invalid>1)throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 模式 "+key+" 含未知无效标志 "+std::to_string(invalid));
            if(invalid)continue;if(previous==seed)continue;previous=seed;
            SeedEntry entry{key,button,i<times.size()?int(times[i]+5737):0,seed};
            entries.push_back(entry);table.by_seed[seed].push_back(entry);
        }
    }
    if(strict&&table.by_key.empty())throw Error("INVALID_ARGUMENT","Ten Lines NX Seed 二进制不含任何模式");
    return table;
}
std::wstring environment(const wchar_t* name) {
    DWORD size=GetEnvironmentVariableW(name,nullptr,0);if(!size)return {};
    std::wstring value(size,L'\0');size=GetEnvironmentVariableW(name,value.data(),size);value.resize(size);return value;
}
std::filesystem::path user_root() {
    if(auto env=environment(L"AUTO_POKE_FRLG_DATA");!env.empty())return env;
    if(auto env=environment(L"LOCALAPPDATA");!env.empty())return std::filesystem::path(env)/L"auto-poke-rng"/L"frlg";
    throw Error("FILE_NOT_FOUND","LOCALAPPDATA is unavailable");
}
void verify_active(const std::filesystem::path& current) {
    auto manifest_path=current/L"manifest.json";
    if(!std::filesystem::is_regular_file(manifest_path))throw Error("INVALID_ARGUMENT","Seed 表目录缺少 manifest.json："+utf8(current.wstring()));
    auto raw=read(manifest_path);auto manifest=Json::parse(raw);
    if(manifest.value("format_version",0)!=1)throw Error("INVALID_ARGUMENT","Seed 表清单格式版本不受支持");
    if(!manifest.contains("files")||!manifest["files"].is_object())throw Error("INVALID_ARGUMENT","Seed 表清单缺少文件指纹");
    for(const std::string name:{"fr_eng_nx.bin","lg_eng_nx.bin","02_Seed表_火红_NX.ecs","03_Seed表_叶绿_NX.ecs"}) {
        auto p=current/wide(name);
        if(!manifest["files"].contains(name)||!manifest["files"][name].is_object()||!std::filesystem::is_regular_file(p))
            throw Error("INVALID_ARGUMENT","Seed 表清单或目录缺少 "+name);
        auto bytes=read(p);auto& meta=manifest["files"][name];
        if(meta.value("sha256","")!=sha256(bytes)||meta.value("size",uint64_t(-1))!=bytes.size())
            throw Error("INVALID_ARGUMENT","Seed 表文件校验失败："+name);
    }
    if(!manifest.contains("games")||!manifest["games"].is_object())throw Error("INVALID_ARGUMENT","Seed 表清单缺少游戏记录数");
    for(const std::string game:{"fr","lg"}) {
        auto table=parse(read(current/(game+"_eng_nx.bin")),true);
        for(const std::string key:{"mono_h_a","stereo_h_a","mono_h_start"})
            if(!table.by_key.contains(key))throw Error("INVALID_ARGUMENT","Seed 表缺少模式："+key);
        if(!manifest["games"].contains(game)||!manifest["games"][game].is_object())throw Error("INVALID_ARGUMENT","Seed 表清单游戏记录格式无效");
        if(manifest["games"][game].value("record_count",0u)!=table.count)
            throw Error("INVALID_ARGUMENT",std::string(game=="fr"?"火红":"叶绿")+" Seed 表记录数与清单不一致");
    }
}
std::string lower(std::string value){std::transform(value.begin(),value.end(),value.begin(),[](unsigned char c){return static_cast<char>(std::tolower(c));});return value;}
std::string setting_key(const Json& s) {return s["sound"].get<std::string>()+"_"+s["button_mode"].get<std::string>()+"_"+s["seed_button"].get<std::string>();}
Json entry_settings(const SeedEntry& e,const std::string& extra) {
    auto a=e.key.find('_'),b=e.key.find('_',a+1);
    return {{"sound",e.key.substr(0,a)},{"button_mode",e.button},{"seed_button",e.key.substr(b+1)},{"extra_button",extra}};
}
struct Held {std::string button,extra;int offset;};
std::vector<Held> held(const std::string& game) {
    if(game.find("_jpn_")!=std::string::npos)return {{"h","none",0}};
    return {{"a","none",0},{"h","none",0},{"h","blackout_r",-36},{"h","blackout_l",-36},{"r","none",0}};
}
}
Data::Data() {
    std::wstring executable(32768,L'\0');auto length=GetModuleFileNameW(nullptr,executable.data(),static_cast<DWORD>(executable.size()));
    if(!length||length>=executable.size())throw Error("FILE_NOT_FOUND","Cannot locate native data");executable.resize(length);
    root_=std::filesystem::path(executable).parent_path()/L"frlg";
    auto bytes=read(root_/L"planner-data.json");values=Json::parse(bytes);
}
Data& data() {static Data d;return d;}
const SeedTable& Data::seeds(const std::string& game) {
    if(seeds_.contains(game))return seeds_.at(game);
    const auto family=game.substr(0,2);const bool jpn=game.find("_jpn_")!=std::string::npos;
    auto filename=family+(jpn?"_jpn_nx.bin":"_eng_nx.bin");auto p=root_/filename;
    if(!jpn) {auto current=user_root()/L"seed_tables"/L"current";if(std::filesystem::exists(current)) {verify_active(current);p=current/filename;}}
    return seeds_.emplace(game,parse(read(p))).first->second;
}
int Data::species_id(const std::string& name) const {
    try {size_t end=0;int n=std::stoi(name,&end);if(end==name.size())return n;}catch(const std::exception&){}
    const auto wanted=lower(name);for(size_t i=0;i<values["species"].size();++i)if(lower(values["species"][i])==wanted)return static_cast<int>(i);
    throw Error("INVALID_ARGUMENT","Unknown species: "+name);
}
std::string Data::species_name(int id) const {return id>=0&&id<values["species"].size()?values["species"][id].get<std::string>():std::to_string(id);}
std::string Data::ability_name(int id) const {return id>0&&id<=values["abilities"].size()?values["abilities"][id-1].get<std::string>():std::to_string(id);}
Json Data::personal(int id) const {return id>=0&&id<values["personal"].size()?values["personal"][id]:Json{{"stats",{0,0,0,0,0,0}},{"gender",127},{"abilities",{0,0}}};}
std::string hex(uint32_t value,int digits) {std::ostringstream s;s<<std::uppercase<<std::hex<<std::setfill('0')<<std::setw(digits)<<value;return s.str();}
Json settings(int mode) {if(mode<0||mode>9)throw Error("INVALID_ARGUMENT","Seed 模式必须在 0-9 之间");return data().values["seed_modes"][mode];}
Json mode_of(const Json& s) {for(int i=0;i<10;++i)if(settings(i)==s)return i;return nullptr;}
Json route_result(const std::string& game,uint32_t seed,uint64_t advances,int time,const Json& s) {
    const double frames=double(time)/16+advances;
    const double ms=(frames/(16777216.0/280896))*1000-(game.ends_with("nx2")?750:0);
    const double total=ms/1000,h=std::floor(total/3600),m=std::floor((total-h*3600)/60),seconds=total-std::floor(total/60)*60;
    std::ostringstream display;display<<std::setfill('0')<<std::setw(2)<<static_cast<int64_t>(h)<<":"<<std::setw(2)<<static_cast<int>(m)<<":"<<std::fixed<<std::setprecision(3)<<std::setw(6)<<seconds;
    return {{"seed",hex(seed,4)},{"advances",advances},{"total_frames",static_cast<int64_t>(std::nearbyint(frames))},
        {"total_time",display.str()},{"seed_time",time},{"settings",s}};
}
Json initial_routes(const std::string& game,uint32_t target,int count,int64_t offset,const Json& mode) {
    if(count<=0)throw Error("INVALID_ARGUMENT","No reachable initial seed for game/settings: "+game);
    PokeRNG rng(target);target=rng.jump(uint32_t(0)-static_cast<uint32_t>(offset));
    auto distance=PokeRNG::distance(0,target);auto& index=initial_index();
    auto it=std::upper_bound(index.begin(),index.end(),uint32_t(0xffffffff)-distance,[](uint32_t v,const auto& item){return v<item[0];});
    size_t start=it==index.end()?0:static_cast<size_t>(it-index.begin());auto& table=data().seeds(game);Json out=Json::array();
    std::set<std::tuple<uint32_t,uint32_t,int,std::string>> seen;
    for(size_t i=0;i<index.size()&&out.size()<static_cast<size_t>(count);++i) {
        auto [off,seed]=index[(start+i)%index.size()];uint32_t advances=off+distance;
        for(auto& h:held(game)) {
            uint32_t unoffset=(seed-static_cast<uint32_t>(h.offset))&65535;auto pos=table.by_seed.find(unoffset);if(pos==table.by_seed.end())continue;
            for(auto& e:pos->second) {
                if(e.button!=h.button)continue;auto s=entry_settings(e,h.extra);if(!mode.is_null()&&s!=settings(mode.get<int>()))continue;
                if(!seen.emplace(seed,advances,e.time,e.key+"_"+h.extra).second)continue;
                out.push_back(route_result(game,seed,advances,e.time,s));if(out.size()>=static_cast<size_t>(count))break;
            }
            if(out.size()>=static_cast<size_t>(count))break;
        }
    }
    if(out.empty())throw Error("INVALID_ARGUMENT","No reachable initial seed for game/settings: "+game);return out;
}
Json exact_seed(const std::string& game,uint32_t seed,const Json& requested) {
    auto& table=data().seeds(game);int reachable=0;std::optional<std::tuple<int,bool,int>> best;Json chosen;
    const int begin=requested.is_null()?0:requested.get<int>(),end=requested.is_null()?(game.find("_jpn_")!=std::string::npos?1:10):begin+1;
    for(int mode=begin;mode<end;++mode) {
        auto s=settings(mode);auto key=setting_key(s);int offset=0;
        for(auto& h:held(game))if(h.button==s["button_mode"].get<std::string>()&&h.extra==s["extra_button"].get<std::string>()){offset=h.offset;break;}
        uint32_t unoffset=(seed-static_cast<uint32_t>(offset))&65535;auto pos=table.by_seed.find(unoffset);if(pos==table.by_seed.end())continue;
        std::optional<int> time;for(auto& entry:pos->second)if(entry.key==key&&(!time||entry.time<*time))time=entry.time;
        if(!time)continue;++reachable;auto candidate=std::tuple{*time,s["extra_button"]!="none",mode};
        if(!best||candidate<*best){best=candidate;chosen={{"seed",hex(seed,4)},{"seed_mode",mode},{"seed_time",*time},{"settings",s}};}
    }
    if(!best)throw Error("INVALID_ARGUMENT",requested.is_null()?"指定 Seed "+hex(seed,4)+" 在 "+game+" 的所有可用 Seed 模式中均不可达":
        "指定 Seed "+hex(seed,4)+" 不在 "+game+" 的 Seed 表/模式 "+std::to_string(requested.get<int>())+" 中");
    chosen["reachable_mode_count"]=reachable;return chosen;
}
}

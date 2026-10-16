#include "bdsp_reverse.hpp"
#include "ecs_value.hpp"
#include "ocr_text_data.hpp"
#include <Core/Parents/States/State.hpp>
#include <set>

namespace poke::automation {
Json search_rows(const Json& seed, const Json& lead, const Json& nature, const Json& reverse, const AutomationRequest& request) {
    auto rows=request("search", {{"seed",seed.at("seed")},{"lead",lead},{"nature",nature},{"reverse",reverse}});
    for(auto& row:rows)for(const auto key:{"pid","ec"})row[key]=ecs::integer_value(ecs::parse_integer(ecs::codepoints(row.at(key).get<std::string>()),16));
    return rows;
}
std::string compute_characteristic(const Json& ec, const Json& ivs) {
    if(ivs.size()<6)return "";
    std::array<u8,6> values{};
    bool byte_range=true; ecs::Integer highest=0;
    for(size_t i=0;i<6;++i){const auto value=ecs::integer(ivs[i]);byte_range=byte_range&&value>=0&&value<=255;highest=std::max(highest,value);}
    for(size_t i=0;i<6;++i){
        const auto value=ecs::integer(ivs[i]);
        // External service data may exceed PokeFinder's byte IV domain. Preserve
        // the old positive-maximum ties and residue; PokeFinder still chooses
        // the characteristic's EC-dependent stat. Ordinary IVs pass unchanged.
        values[i]=byte_range?value.convert_to<u8>():highest>0&&value==highest?(highest%5+5).convert_to<u8>():0;
    }
    static constexpr PersonalInfo info({1,1,1,1,1,1},{0,0},{0,0,0},0,{0,0,0},1,0,0,true);
    const State state((ecs::integer(ec)&ecs::Integer(0xffffffffU)).convert_to<u32>(),0,values,0,0,1,0,0,&info);
    const auto characteristic=state.getCharacteristic();
    static constexpr int order[]={0,1,2,5,3,4};
    return ecs::encode_utf8(ocr_data::characteristics[order[characteristic/5]*5+characteristic%5]);
}
Json reverse_lookup(const Json& script, const Json& seed, const Json& target, const Json& fixed_delay, const ReverseIo& io) {
    auto activity=[&](const char* stage){io.emit({{"event","activity"},{"kind","reverse"},{"stage",stage}});};
    auto run=[&](const Json& text,const Json& name){io.request("script",{{"text",text},{"name",name},{"scriptId",nullptr}});};
    activity("script");run(script.at("text"),script.at("path"));io.sleep(1);
    activity("notes_ocr");const auto notes=io.ocr("notes",0);
    if(ecs::truth(notes.value("characteristic_match_failed",Json(nullptr))))io.emit({{"event","log"},{"message","个性匹配失败：ROI与全图均未命中，按性格和能力值反查"}});
    io.request("controller_action",{{"action","reverse_page"}});activity("matching");
    const auto rows=search_rows(seed,nullptr,nullptr,{{"target",target},{"nature",notes.value("nature",Json(nullptr))}},io.request);
    Json matches=Json::array();
    for(int expansion=0;expansion<3;++expansion){
        const auto response=io.ocr("stats",expansion);const auto stats=response.value("stats",Json(nullptr));
        bool complete=true;Json expected=Json::array();
        for(const auto key:{"HP","攻击","防御","特攻","特防","速度"}){
            const auto value=stats.is_object()?stats.value(key,Json(nullptr)):Json(nullptr);complete=complete&&ecs::truth(value);expected.push_back(value);
        }
        if(complete){matches=Json::array();for(const auto& row:rows)if(row.at("stats")==expected){
            const auto characteristic=notes.value("characteristic",Json(nullptr));
            if(!ecs::truth(characteristic)||Json(compute_characteristic(row.at("ec"),row.at("ivs")))==characteristic)matches.push_back(row);
        }}
        if(!matches.empty())break;
        if(expansion<2)io.sleep(.5);
    }
    const auto delay=ecs::integer(target.at("used_delay").is_null()?fixed_delay:target.at("used_delay"));
    const auto raw=ecs::integer(target.at("raw_target_advances"));std::set<ecs::Integer> unique;
    for(const auto& row:matches){ecs::Integer value=ecs::integer(row.at("advances"))-raw+delay;if(value>=0)unique.insert(value);}
    Json delays=Json::array();std::string list="[";
    for(const auto& value:unique){if(delays.size())list+=", ";list+=value.str();delays.push_back(ecs::integer_value(value));}list+="]";
    io.emit({{"event","history"},{"name","reverse_result"},{"args",{matches,delays}}});activity("complete");
    io.emit({{"event","log"},{"message","反查完成："+std::to_string(matches.size())+" 个候选；实际 delay："+(delays.empty()?"未匹配":list)}});
    return delays;
}
}

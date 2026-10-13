// SPDX-License-Identifier: GPL-3.0-or-later
// Compatibility port of the frozen application's planner, using PokeFinder
// primitives in frlg_rng.cpp. No device, interpreter, or process dependencies.
#include "frlg_planner.hpp"
#include "frlg_data.hpp"
#include "frlg_rng.hpp"
#include <algorithm>
#include <cmath>
#include <numeric>
#include <set>

namespace poke::frlg {
namespace {
void require(bool condition,const std::string& message) {if(!condition)throw Error("INVALID_ARGUMENT",message);}
std::string lower(std::string value) {std::transform(value.begin(),value.end(),value.begin(),[](unsigned char c){return static_cast<char>(std::tolower(c));});return value;}
std::string trim(std::string value) {auto a=value.find_first_not_of(" \t\r\n"),b=value.find_last_not_of(" \t\r\n");return a==std::string::npos?"":value.substr(a,b-a+1);}
bool includes(const Json& values,const Json& value) {return std::find(values.begin(),values.end(),value)!=values.end();}
void game_valid(const std::string& game,bool request=true) {
    static const std::set<std::string> games{"fr_nx","fr_nx2","lg_nx","lg_nx2","fr_jpn_nx","fr_jpn_nx2","lg_jpn_nx","lg_jpn_nx2"};
    require(games.contains(game),(request?"首版只支持火红/叶绿 Switch 1/2，当前游戏为 '":"不支持的 Seed 表游戏版本: '")+game+"'");
}
bool static_supported(const std::string& game,const std::string& category,const std::string& pokemon) {
    auto& all=data().values["static_targets"];auto family=game.substr(0,2);
    return all.contains(family)&&all[family].contains(category)&&includes(all[family][category],pokemon);
}
uint32_t parse_hex(const Json& value,int digits,const std::string& error) {
    std::string text=value.is_number_integer()?hex(value.get<uint32_t>(),1):value.is_string()?trim(value.get<std::string>()):"";
    if(text.starts_with("0x")||text.starts_with("0X"))text=text.substr(2);
    require(!text.empty()&&text.size()<=static_cast<size_t>(digits),error);
    // Python int(...,16) allows one sign and underscores between digits.
    // Length is checked before removing either, as in the frozen interpreter.
    bool negative=text[0]=='-';size_t i=(text[0]=='+'||negative)?1:0;bool digit=false;
    std::string digits_text;
    for(;i<text.size();++i) {
        if(text[i]=='_') {require(digit&&i+1<text.size()&&std::isxdigit(static_cast<unsigned char>(text[i+1])),error);digit=false;continue;}
        require(std::isxdigit(static_cast<unsigned char>(text[i]))!=0,error);digits_text+=text[i];digit=true;
    }
    require(digit,error);auto result=static_cast<uint32_t>(std::stoul(digits_text,nullptr,16));return negative?uint32_t(0)-result:result;
}
Json request_with_defaults(const Json& input) {
    require(input.is_object(),"运行参数必须是对象");
    Json r{{"min_advances",0},{"iv_min",{0,0,0,0,0,0}},{"iv_max",{31,31,31,31,31,31}},
        {"shiny","Star/Square"},{"nature","Any"},{"gender","Any"},{"ability","Any"},{"hidden_type","Any"},
        {"initial_seed_result_count",1},{"max_iv_combinations",25000000},{"seed_mode",nullptr},
        {"direct_mode",false},{"direct_seed",nullptr},{"direct_advances",nullptr},{"dunsparce_three_segment",false}};
    const std::set<std::string> required{"game","tid","sid","method","category","location","pokemon","max_advances"};
    for(auto& [key,value]:input.items()) {
        require(r.contains(key)||required.contains(key),"AutoSearchRequest.__init__() got an unexpected keyword argument '"+key+"'");r[key]=value;
    }
    for(auto& key:required)require(r.contains(key),"AutoSearchRequest.__init__() missing 1 required positional argument: '"+key+"'");
    return r;
}
int validate(const Json& r) {
    const auto game=r["game"].get<std::string>(),method=r["method"].get<std::string>(),category=r["category"].get<std::string>(),pokemon=r["pokemon"].get<std::string>();
    game_valid(game);
    const auto range=[&](const char* key,int64_t lo,int64_t hi,const char* error){require(r[key].is_number_integer()&&r[key].get<int64_t>()>=lo&&r[key].get<int64_t>()<=hi,error);};
    range("tid",0,65535,"TID 必须在 0-65535 之间");range("sid",0,65535,"SID 必须在 0-65535 之间");
    if(game.find("_jpn_")!=std::string::npos) {
        require(method=="Static 1"&&category=="Starter"&&(pokemon=="Bulbasaur"||pokemon=="Charmander"||pokemon=="Squirtle"),"日版当前只支持静态御三家（妙蛙种子/小火龙/杰尼龟）");
        require(r["seed_mode"].is_null()||r["seed_mode"]==0,"日版御三家当前只有 mono_h_a Seed 表，请选择自动或模式 0");
    }
    range("min_advances",0,INT64_MAX,"最小 Advance 不能为负数");range("max_advances",0,INT64_MAX,"最大 Advance 不能为负数");
    const bool direct=r["direct_mode"].get<bool>(),wild=method.find("Wild")!=std::string::npos;
    require(direct||r["min_advances"]<=r["max_advances"],"最小 Advance 不能大于最大 Advance");
    range("initial_seed_result_count",1,INT_MAX,"初始 Seed 候选数必须大于 0");range("max_iv_combinations",1,INT64_MAX,"搜索工作量上限必须大于 0");
    require(r["seed_mode"].is_null()||(r["seed_mode"].is_number_integer()&&r["seed_mode"]>=0&&r["seed_mode"]<=9),"Seed 模式必须在 0-9 之间");
    require(r["iv_min"].is_array()&&r["iv_max"].is_array()&&r["iv_min"].size()==6&&r["iv_max"].size()==6,"个体值范围必须各包含 6 项");
    for(int i=0;i<6;++i)require(r["iv_min"][i].is_number_integer()&&r["iv_max"][i].is_number_integer()&&r["iv_min"][i]>=0&&r["iv_min"][i]<=r["iv_max"][i]&&r["iv_max"][i]<=31,"每项个体值必须满足 0 <= 最小值 <= 最大值 <= 31");
    int species=data().species_id(pokemon);require(species>=1&&species<=386,"全国图鉴编号必须在 1-386 之间");
    require(r["dunsparce_three_segment"].is_boolean(),"土龙弟弟三节形态筛选必须是布尔值");
    static const std::set<std::string> methods{"Static","Static 1","Static 2","Static 4","Wild","Wild 1","Wild 2","Wild 4","All Wild Methods"};
    require(methods.contains(method),"不支持的 Ten Lines 方法: "+method);
    for(auto [key,names,message]:{std::tuple{"shiny","shininess","不支持的闪光筛选: "},
        std::tuple{"nature","natures","不支持的性格筛选: "},std::tuple{"gender","genders","不支持的性别筛选: "},std::tuple{"hidden_type","types","不支持的隐藏属性筛选: "}})
        require(r[key]=="Any"||includes(data().values[names],r[key]),std::string(message)+(r[key].is_string()?r[key].get<std::string>():r[key].dump()));
    if(direct) {
        const auto seed=parse_hex(r["direct_seed"],8,"指定 Seed 必须是十六进制数");require(seed<=65535,"指定 Seed 必须在 0000-FFFF 范围内");
        require(r["direct_advances"].is_number_integer()&&r["direct_advances"]>=0,"指定消耗帧必须为非负整数");
    }
    require(!wild||!r["location"].get<std::string>().empty(),"野生搜索必须选择遭遇地点");
    if(r["dunsparce_three_segment"].get<bool>()) {
        require(species==206&&wild,"“可进化为三节形态”仅适用于野生土龙弟弟");require(!direct,"“可进化为三节形态”需要筛选搜索才能判定 PID");
    }
    if(!wild&&category=="Roaming"&&!direct) {
        require(method!="Static 2","火红/叶绿游走兽不支持 Static 2，请使用 Static 1 或 Static 4");
        require(r["shiny"]=="Star"||r["shiny"]=="Square"||r["shiny"]=="Star/Square","游走搜索必须选择星形闪光、方形闪光或星形/方形闪光");
        require(r["iv_min"][1]<=7,"游走兽的攻击个体值只能是 0-7，请降低攻击最低值");
        for(int i=2;i<6;++i)require(r["iv_min"][i]<=0,"游走兽的防御、特攻、特防和速度个体值固定为 0");
    }
    require(wild||static_supported(game,category,data().species_name(species)),"2.0 不支持该版本的静态组合: "+category+" / "+pokemon);return species;
}
Json support(const Json& r,int species) {
    const auto method=r["method"].get<std::string>(),category=r["category"].get<std::string>();
    auto out=[](const char* level,const char* message,bool start){return Json{{"level",level},{"summary",message},{"can_start",start}};};
    if(method.find("Wild")==std::string::npos) {
        if(!static_supported(r["game"],category,data().species_name(species)))return out("unsupported","该游戏版本、静态类别与宝可梦组合不在 2.0 支持白名单中。",false);
        return category=="Roaming"?out("baseline_118","2.0 游走流程；按截断 IV 规则搜索，运行前确认存档的御三家对应所选游走兽。",true):out("baseline_118","2.0 定点流程基线；仍需按具体目标完成实机验收。",true);
    }
    auto key=lower(category);
    if(key=="rocksmash")return out("unsupported","2.0 主脚本明确暂不支持碎岩；只允许搜索，不开放自动运行。",false);
    if(!data().values["safari_aliases"].contains(lower(trim(r["location"]))))return out("baseline_118","2.0 普通野生流程基线；仍需按地点完成实机验收。",true);
    if(key=="grass")return out("baseline_118","2.0 已实现中央/东/北/西区草丛路线，可生成并启动。",true);
    if(key=="oldrod"||key=="goodrod"||key=="superrod"||key=="rod")return out("baseline_118","2.0 已实现狩猎区三种钓竿路线，可生成并启动。",true);
    if(key=="surfing")return out("experimental","2.0 未把狩猎区冲浪列入已声明范围；只允许生成计划，不开放运行。",false);
    return out("unsupported","该狩猎区地点与遭遇方式目前没有可验证的自动路线。",false);
}
Json iv_object(const Ivs& ivs) {return {{"hp",ivs[0]},{"attack",ivs[1]},{"defense",ivs[2]},{"sp_attack",ivs[3]},{"sp_defense",ivs[4]},{"speed",ivs[5]}};}
Json target(const State& s,bool wild,int method) {
    auto& d=data();auto personal=d.personal(s.species);std::string method_name=(wild?"Wild ":"Static ")+std::to_string(method==3?2:method);
    return {{"target_seed",hex(s.seed,8)},{"method",method_name},{"pokemon",s.species?d.species_name(s.species):""},{"level",wild?s.level:0},{"pid",hex(s.pid,8)},
        {"shiny",d.values["shininess"][s.shiny]},{"nature",d.values["natures"][s.nature]},
        {"ability",d.ability_name(personal["abilities"][s.ability])},{"ivs",iv_object(s.ivs)},
        {"hidden_type",d.values["types"][s.hidden_type]},{"hidden_power",s.hidden_power},{"gender",d.values["genders"][s.gender]}};
}
Json plan(const Json& r,const Json& t,const Json& route,int total,int species,Json warnings,int64_t matches,int64_t reachable,int64_t feasible) {
    auto mode=mode_of(route["settings"]);require(!mode.is_null(),"选中的初始 Seed 设置无法映射到 2.0 Seed 模式");
    return {{"request",r},{"target",t},{"initial_seed",route},{"selection",{{"iv_total",total},{"iv_average",std::nearbyint(total/6.0*100)/100},{"rule","highest_iv_total_then_lowest_advances"}}},
        {"execution",{{"seed_mode",mode},{"game_settings",route["settings"]}}},{"route_support",support(r,species)},{"warnings",warnings},
        {"search_summary",{{"matching_outcomes",matches},{"reachable_outcomes",reachable},{"feasible_routes",feasible}}}};
}
Json direct_plan(const Json& r,int species) {
    auto game=r["game"].get<std::string>();auto selection=exact_seed(game,parse_hex(r["direct_seed"],4,"指定 Seed 必须是 0000-FFFF 的十六进制数"),r["seed_mode"]);
    auto route=route_result(game,parse_hex(selection["seed"],4,"Seed"),r["direct_advances"].get<uint64_t>(),selection["seed_time"],selection["settings"]);
    auto method=r["method"].get<std::string>();auto ivs=r["iv_min"].get<Ivs>();
    Json t{{"target_seed",selection["seed"]},{"method",method.find("Wild")!=std::string::npos?"Wild 1":"Static 1"},{"pokemon",data().species_name(species)},
        {"shiny",r["shiny"]},{"nature",r["nature"]},{"ability",r["ability"]},{"hidden_type",r["hidden_type"]},{"ivs",iv_object(ivs)},
        {"gender",r["gender"]},{"level",0},{"pid",""},{"hidden_power",0}};
    Json warnings={"指定 Seed/帧数模式未执行筛选搜索，直接使用用户输入的目标参数。"};
    if(r["seed_mode"].is_null()) {
        auto display=game.find("_jpn_")!=std::string::npos?"10（日版 mono_h_a）":std::to_string(selection["seed_mode"].get<int>());
        warnings.push_back("指定 Seed 在 "+std::to_string(selection["reachable_mode_count"].get<int>())+" 个模式中可达；已按启动等待最短选择 Seed 模式 "+display+"（"+std::to_string(selection["seed_time"].get<int>())+" ms）。");
    }
    auto scope=support(r,species);if(!scope["can_start"].get<bool>())warnings.push_back(scope["summary"]);
    return plan(r,t,route,std::accumulate(ivs.begin(),ivs.end(),0),species,warnings,1,1,1);
}
std::vector<int> methods(const std::string& name) {
    if(name=="Wild"||name=="All Wild Methods")return {1,3,4};
    return {name.ends_with("2")?3:name.ends_with("4")?4:1};
}
Search make_search(const Json& r,int species,bool wild) {
    Search q;q.min=r["iv_min"].get<Ivs>();q.max=r["iv_max"].get<Ivs>();q.tsv=r["tid"].get<int>()^r["sid"].get<int>();
    q.gender_ratio=data().personal(species)["gender"];q.filter.min=q.min;q.filter.max=q.max;
    for(auto [key,name,destination]:{std::tuple{"shiny","shininess",&q.filter.shiny},std::tuple{"gender","genders",&q.filter.gender},std::tuple{"hidden_type","types",&q.filter.hp_type}}) {
        auto& names=data().values[name];auto it=std::find(names.begin(),names.end(),r[key]);if(it!=names.end())*destination=static_cast<int>(it-names.begin());
    }
    if(r["nature"]!="Any") {auto& names=data().values["natures"];auto it=std::find(names.begin(),names.end(),r["nature"]);q.filter.natures=std::vector<int>{static_cast<int>(it-names.begin())};}
    auto ability=r["ability"].get<std::string>();
    if(!ability.empty()&&lower(trim(ability))!="any"&&trim(ability)!="不限") {
        std::vector<int> matched;auto abilities=data().personal(species)["abilities"];
        for(int slot=0;slot<2;++slot)if(lower(data().ability_name(abilities[slot]))==lower(ability))matched.push_back(slot);
        require(!matched.empty(),"Unknown ability '"+ability+"' for species "+std::to_string(species));if(matched.size()==1)q.filter.ability=matched[0];
    }
    if(wild) {
        auto game=r["game"].get<std::string>(),location=r["location"].get<std::string>(),category=r["category"].get<std::string>();
        auto& encounters=data().values["encounters"][game.substr(0,2)+"_nx"];auto key=location+"|"+category;
        require(encounters.contains(key),"No encounter data for location="+location+" category="+category);
        q.filter.slots=std::vector<int>{};int index=0;
        for(auto& s:encounters[key]["slots"]) {
            int id=s["species"];q.slots.push_back({id,s.value("form",0),data().personal(id)["gender"],s["min_level"],s["max_level"]});
            if(id==species)q.filter.slots->push_back(index);++index;
        }
        static const std::vector<std::string> categories{"Grass","Surfing","OldRod","GoodRod","SuperRod","RockSmash"};auto it=std::find(categories.begin(),categories.end(),category);
        q.encounter_type=it==categories.end()?0:static_cast<int>(it-categories.begin());
    }
    return q;
}
Json search_plan(const Json& r,int species) {
    if(r["direct_mode"].get<bool>())return direct_plan(r,species);
    const auto method=r["method"].get<std::string>(),game=r["game"].get<std::string>(),category=r["category"].get<std::string>();
    const bool wild=method.find("Wild")!=std::string::npos,roamer=!wild&&category=="Roaming";
    auto q=make_search(r,species,wild);auto method_list=methods(method);auto tier_counts=iv_counts(q.min,q.max);
    const int minimum=roamer?q.min[0]+q.min[1]:std::accumulate(q.min.begin(),q.min.end(),0);
    const int maximum=roamer?q.max[0]+std::min(7,q.max[1]):std::accumulate(q.max.begin(),q.max.end(),0);
    int64_t matching=0,reachable=0,feasible=0;uint64_t work=0;
    using Key=std::tuple<int,int64_t,int,uint32_t,std::string,std::string>;
    std::optional<Key> best;Json best_target,best_route;int best_total=0;
    for(int total=maximum;total>=minimum;--total) {
        uint64_t tier_work=(roamer?(r["shiny"]=="Square"?65536u:r["shiny"]=="Star"?7u*65536:8u*65536):tier_counts[total])*method_list.size();
        if(work+tier_work>r["max_iv_combinations"].get<uint64_t>())throw Error("SEARCH_WORK_LIMIT","搜索已达到首版安全工作量上限，搜索尚未完成，不能判定为无结果。请收紧 IV 范围、选择单一 RNG 方法、提高最大 Advance，或通过命令行显式提高搜索上限。");
        work+=tier_work;q.total=total;std::set<std::tuple<uint32_t,int,uint32_t,int,int>> seen;
        for(int m:method_list) {
            q.method=m;const Sink sink=[&](const State& raw) {
                if(r["dunsparce_three_segment"].get<bool>()&&raw.pid%100!=0)return;
                auto s=raw;if(!wild)s.species=species;
                if(!seen.emplace(s.seed,m,s.pid,s.species,s.level).second)return;++matching;
                auto routes=initial_routes(game,s.seed,r["initial_seed_result_count"],0,r["seed_mode"]);if(routes.empty())return;++reachable;
                for(auto& route:routes) {
                    const int64_t adv=route["advances"];if(adv<r["min_advances"].get<int64_t>()||adv>r["max_advances"].get<int64_t>())continue;
                    if(!r["seed_mode"].is_null()&&mode_of(route["settings"])!=r["seed_mode"])continue;++feasible;
                    const int sum=std::accumulate(s.ivs.begin(),s.ivs.end(),0);
                    Key key{-sum,adv,route["seed_time"],parse_hex(route["seed"],4,"Seed"),hex(s.seed,8),hex(s.pid,8)};
                    if(!best||key<*best){best=key;best_target=target(s,wild,m);best_route=route;best_total=sum;}
                }
            };
            if(wild)search_wild(q,sink);else if(roamer)search_roamer(q,sink);else search_static(q,sink);
        }
        if(best)break;
    }
    if(!best) {
        if(!matching)throw Error("NO_MATCHING_TARGET",std::string("Ten Lines 没有找到满足宝可梦、闪光、性格、个体值")+(r["dunsparce_three_segment"].get<bool>()?"、可进化为三节形态":"")+"条件的结果");
        throw Error("NO_REACHABLE_PLAN","找到了 "+std::to_string(matching)+" 个个体结果，但没有初始 Seed 方案落在 Advance "+std::to_string(r["min_advances"].get<int64_t>())+"-"+std::to_string(r["max_advances"].get<int64_t>()));
    }
    Json warnings=Json::array();auto scope=support(r,species);if(!scope["can_start"].get<bool>())warnings.push_back(scope["summary"]);
    if(r["seed_mode"].is_null())warnings.push_back("已自动选择 Seed 模式 "+std::to_string(mode_of(best_route["settings"]).get<int>())+"；运行前必须确认游戏内 SOUND/BUTTON MODE 与该模式一致。");
    if((category=="OldRod"||category=="GoodRod"||category=="SuperRod")&&best_route["advances"]>14400)
        warnings.push_back("钓鱼TV路线固定由背包重要道具第一格打开Teachy TV，并用Y快捷键抛竿；启动前确认两项位置。");
    else if(r["location"].get<std::string>().find("Safari Zone")!=std::string::npos&&best_route["advances"]>14400)
        warnings.push_back("该狩猎区路线会进入 Teachy TV 长流程；启动前确认游戏内钓竿/道具快捷键设置。");
    return plan(r,best_target,best_route,best_total,species,warnings,matching,reachable,feasible);
}
}
Json planner_command(const std::string& method,const Json& p) {
    if(method=="frlg.clear_cache"){data().clear_cache();return Json::object();}
    if(method=="frlg.initial"||method=="frlg.exact_seed") {
        const auto game=p.value("game","fr_nx");game_valid(game,false);auto mode=p.value("seed_mode",Json(nullptr));if(!mode.is_null())settings(mode.get<int>());
        if(method=="frlg.initial")return initial_routes(game,parse_hex(p.at("target_seed"),8,"target_seed is required"),p.value("result_count",10),p.value("offset",int64_t{0}),mode);
        return exact_seed(game,parse_hex(p.at("seed"),4,"指定 Seed 必须是 0000-FFFF 的十六进制数"),mode);
    }
    auto r=request_with_defaults(p);int species=validate(r);
    if(method=="frlg.validate")return {{"valid",true},{"source",data().path()}};
    if(method=="frlg.search")return search_plan(r,species);
    throw Error("INVALID_ARGUMENT","Unknown FRLG method: "+method);
}
}

// Generated FRLG sidecar compatibility boundary.  The sidecars are produced
// from the preserved ECS tables; this reader replaces the old interpreted
// array scans while retaining their public names and sentinel values.
#include "frlg_script_compute.hpp"
#include "ecs_text.hpp"
#include "ecs_value.hpp"
#include "stream_bytes.hpp"
#include <algorithm>
#include <fstream>
#include <limits>
#include <map>
#include <set>
#include <unordered_map>

namespace poke::frlg {
namespace {
using ecs::Integer;
using Args = std::vector<Json>;

Json read_json(const std::filesystem::path& root, const char* filename, const char* label) {
    const auto path=root/wide(filename); std::ifstream stream(path,std::ios::binary);
    if (!stream) return nullptr;
    try {
        const auto text = read_stream_bytes(stream);
        if (text.starts_with("\xef\xbb\xbf")) throw std::runtime_error("UTF-8 BOM");
        return Json::parse(text);
    } catch (...) {
        throw Error("ValueError",std::string("无法读取 ")+label+"快照: "+utf8(path.wstring()));
    }
}
Json require_object(const Json& value,const std::string& message) {
    if (!value.is_object()) throw Error("ValueError",message);
    return value;
}
Integer as_integer(const Json& value) {
    if (value.is_number_integer()) return value.get<int64_t>();
    if (value.is_number_unsigned()) return value.get<uint64_t>();
    if (value.is_string()) return ecs::parse_integer(ecs::codepoints(value.get<std::string>()));
    throw std::runtime_error("invalid integer");
}
int32_t i32(const Integer& value) { return ecs::int32(value); }
int32_t mod(const Integer& left,const Integer& right) {
    if (right==0) throw std::runtime_error("division by zero");
    return i32(left % right);
}
std::string string_value(const Json& value) {
    if (value.is_string()) return value.get<std::string>();
    if (value.is_boolean()) return value.get<bool>() ? "True" : "False";
    return value.dump();
}
const Json* key(const Json& value,const std::string& name) {
    return value.is_object() && value.contains(name) ? &value.at(name) : nullptr;
}
const Json* key(const Json* value,const std::string& name) {
    return value ? key(*value,name) : nullptr;
}
const Json* map_key(const Json* value,const Integer& index) {
    if (!value || !value->is_object()) return nullptr;
    const auto name=index.convert_to<std::string>();
    return value->contains(name) ? &value->at(name) : nullptr;
}
const Json* map_key(const Json* value,const std::string& name) {
    return value && value->is_object() && value->contains(name) ? &value->at(name) : nullptr;
}
Json fallback_string(const Json* value,const std::string& fallback) { return value ? string_value(*value) : fallback; }
int value_int(const Json* value,int fallback=-1) {
    if (!value) return fallback;
    try { return as_integer(*value).convert_to<int>(); } catch (...) { return fallback; }
}

struct Tables {
    Json seed, data, catalog, text, wild;
    bool seed_loaded=false, data_loaded=false, catalog_loaded=false, text_loaded=false, wild_loaded=false;
    std::filesystem::path root;
    explicit Tables(std::filesystem::path value):root(std::move(value)) {
        seed_loaded=std::filesystem::is_regular_file(root/L"seed_tables.json");
        data_loaded=std::filesystem::is_regular_file(root/L"python_data.json");
        catalog_loaded=std::filesystem::is_regular_file(root/L"python_catalog.json");
        text_loaded=std::filesystem::is_regular_file(root/L"python_text.json");
        wild_loaded=std::filesystem::is_regular_file(root/L"python_wild_data.json");
        seed=read_json(root,"seed_tables.json","Python Seed 表");
        data=read_json(root,"python_data.json","FRLG 数据 Python ");
        catalog=read_json(root,"python_catalog.json","FRLG catalog Python ");
        text=read_json(root,"python_text.json","FRLG 文本 Python ");
        wild=read_json(root,"python_wild_data.json","FRLG 野生遇敌 Python ");
        if (seed_loaded) validate_seed();
        if (data_loaded) validate_data();
        if (catalog_loaded) validate_catalog();
        if (text_loaded) validate_text();
        if (wild_loaded) validate_wild();
    }
    void version(const Json& value,const std::string& message) {
        if (!value.is_object()) throw Error("ValueError",message.substr(0,message.find("根节点")) + "根节点必须是对象");
        if (value.value("migration_version",0)!=1) throw Error("ValueError",message.substr(0,message.find("根节点")) + "迁移版本不受支持");
    }
    void validate_seed() {
        if (!seed.is_object()) throw Error("ValueError","seed_tables.json 根节点必须是对象");
        if (seed.value("migration_version",0)!=1) throw Error("ValueError","Seed 表 Python 迁移版本不受支持");
        if (!seed.contains("games") || !seed.at("games").is_object()) throw Error("ValueError","seed_tables.json 缺少 games");
        for (const char* game:{"fr","lg"}) {
            if (!seed["games"].contains(game)) throw Error("KeyError",std::string("'")+game+"'");
            const auto& table=seed["games"][game];
            if (!table.is_object()) throw Error("ValueError",std::string("Seed 表 ")+game+" 数据无效");
            const auto maximum=value_int(key(table,"max_index"),-1); const auto count=maximum+1;
            if (count<=0 || !table.contains("ms") || !table.contains("raw_time") || !table.contains("modes") ||
                !table["ms"].is_array() || !table["raw_time"].is_array() || !table["modes"].is_array() ||
                table["ms"].size()!=size_t(count) || table["raw_time"].size()!=size_t(count) || table["modes"].size()!=11)
                throw Error("ValueError", "Seed 表索引和 MS/raw 数组长度不一致");
            for (const auto& mode:table["modes"]) if (!mode.is_array() || mode.size()!=size_t(count)) throw Error("ValueError","Seed 表索引和 MS/raw 数组长度不一致");
        }
    }
    void validate_data() {
        if (!data.is_object()) throw Error("ValueError","python_data.json 根节点必须是对象");
        if (data.value("migration_version",0)!=1) throw Error("ValueError","FRLG 数据 Python 迁移版本不受支持");
        if (!data.contains("names") || !data["names"].is_object() || !data.contains("stats") || !data["stats"].is_object() || !data.contains("gender") || !data["gender"].is_object()) throw Error("ValueError","python_data.json 缺少 names/stats/gender");
    }
    void validate_catalog() {
        if (!catalog.is_object()) throw Error("ValueError","python_catalog.json 根节点必须是对象");
        if (catalog.value("migration_version",0)!=1) throw Error("ValueError","FRLG catalog Python 迁移版本不受支持");
        for (const char* name:{"targets","versions","methods","locations"}) if (!catalog.contains(name) || !catalog[name].is_object()) throw Error("ValueError","python_catalog.json 缺少 catalog sections");
    }
    void validate_text() {
        if (!text.is_object()) throw Error("ValueError","python_text.json 根节点必须是对象");
        if (text.value("migration_version",0)!=1) throw Error("ValueError","FRLG 文本 Python 迁移版本不受支持");
        if (!text.contains("tables") || !text["tables"].is_object()) throw Error("ValueError","python_text.json 缺少 tables");
    }
    void validate_wild() {
        if (!wild.is_object()) throw Error("ValueError","python_wild_data.json 根节点必须是对象");
        if (wild.value("migration_version",0)!=1) throw Error("ValueError","FRLG 野生遇敌 Python 迁移版本不受支持");
        if (!wild.contains("keys") || !wild["keys"].is_array() || !wild.contains("packed_tables") || !wild["packed_tables"].is_array() || wild["keys"].size()!=630 || wild["packed_tables"].size()!=9) throw Error("ValueError","python_wild_data.json 表尺寸不符合原 ECS 629/0..8 分块");
        for (size_t i=0;i<9;++i) if (!wild["packed_tables"][i].is_array()) throw Error("ValueError","python_wild_data.json 表尺寸不符合原 ECS 629/0..8 分块");
    }
    const Json& game(int value) const { return seed.at("games").at(value==1?"fr":"lg"); }
    Json seed_max(const Args& a) const { int g=as_integer(a[0]).convert_to<int>(); return g==1||g==2 ? game(g)["max_index"] : Json(-1); }
    Json seed_ms(const Args& a) const { int g=as_integer(a[0]).convert_to<int>(), index=as_integer(a[1]).convert_to<int>(); const auto& t=game(g); return (g==1||g==2) && index>=0 && index<=value_int(key(t,"max_index")) ? t["ms"][index] : Json(-1); }
    Json seed_raw(const Args& a) const { int g=as_integer(a[0]).convert_to<int>(), index=as_integer(a[1]).convert_to<int>(); const auto& t=game(g); return (g==1||g==2) && index>=0 && index<=value_int(key(t,"max_index")) ? t["raw_time"][index] : Json(-1); }
    Json seed_hex(const Args& a) const { int g=as_integer(a[0]).convert_to<int>(), index=as_integer(a[1]).convert_to<int>(), mode=as_integer(a[2]).convert_to<int>(); const auto& t=game(g); return (g==1||g==2) && index>=0 && index<=value_int(key(t,"max_index")) && mode>=0 && mode<11 ? t["modes"][mode][index] : ""; }
    Json hex_decimal(const Args& a) const { const auto text=string_value(a[0]); size_t p=(text.size()>=2&&(text.substr(0,2)=="0x"||text.substr(0,2)=="0X"))?2:0; if (p>=text.size()) return -1; Integer result=0; for (;p<text.size();++p) { char c=text[p]; int digit=c>='0'&&c<='9'?c-'0':c>='A'&&c<='F'?c-'A'+10:c>='a'&&c<='f'?c-'a'+10:-1; if(digit<0){return -1;} result=result*16+digit; if(result>0xffff)return -1;} return result.convert_to<int>(); }
    Json data_name(const std::string& section,int g,int species,const std::string& fallback) const { const auto* records=key(key(data,"names"),section); const auto* record=map_key(records,Integer(species)); if (!record || !record->is_object()) return fallback; const auto* games=key(*record,"games"); if (const auto* value=map_key(games,Integer(g))) return string_value(*value); return fallback_string(key(*record,"default"),fallback); }
    Json data_en(int species) const { const auto* values=key(key(data,"names"),"en"); if(const auto* value=map_key(values,Integer(species))) return string_value(*value); return "UNKNOWN"; }
    Json data_alias(const Args& a,bool english) const { const auto value=string_value(a[0]); if(!english && value=="尼多兰♀") return 29; if(!english && value=="尼多兰♂") return 32; const auto* values=key(key(data,"names"),english?"english_to_id":"input_to_id"); if(const auto* result=map_key(values,value)) return ecs::integer_value(as_integer(*result)); if(!english) {const auto* aliases=key(key(data,"names"),"english_to_id"); if(const auto* result=map_key(aliases,value)) return ecs::integer_value(as_integer(*result));} return -1; }
    Json stat(const std::string& fn,int g,int species) const { const auto* table=map_key(key(data,"stats"),fn); if(!table||!table->is_object())return -1; const auto* values=key(*table,"values"); const auto* record=map_key(values,Integer(species)); if(!record||!record->is_object())return value_int(key(*table,"default")); if(const auto* games=key(*record,"games")){if(const auto* value=map_key(games,Integer(g)))return ecs::integer_value(as_integer(*value));} return value_int(key(*record,"default"),value_int(key(*table,"default"))); }
    Json gender(int species) const { const auto* values=key(key(data,"gender"),"values"); if(const auto* value=map_key(values,Integer(species))) return ecs::integer_value(as_integer(*value)); return value_int(key(key(data,"gender"),"default")); }
    Json normalize(const Json& section,const Args& a) const { const auto* values=key(key(catalog,section.get<std::string>()),"normalize"); const auto* result=map_key(values,string_value(a[0])); return result?ecs::integer_value(as_integer(*result)):Json(-1); }
    Json named(const Json& section,const Args& a) const { const auto* values=key(key(catalog,section.get<std::string>()),"names"); const auto* result=map_key(values,as_integer(a[0])); return result?Json(string_value(*result)):Json(section=="versions"?"未知版本":section=="methods"?"未知遭遇方法":"未知地点"); }
    int encode_target(const Args& a) const { return i32(i32(i32(as_integer(a[0])*400)+as_integer(a[1]))*256*256+i32(as_integer(a[2])*256)+as_integer(a[3])); }
    int corner(int g,int species,int method) const { if(method!=4)return 0; if(std::set<int>{35,63,137,147}.contains(species))return 1; return (g==1&&species==123)||(g==2&&species==127); }
    int corner_level(int g,int species) const { const auto* values=key(key(key(catalog,"targets"),"game_corner_levels"),std::to_string(g)+":"+std::to_string(species)); return values?value_int(values):-1; }
    int combination(const Args& a) const { const auto* keys=key(key(catalog,"targets"),"keys"); if(!keys||!keys->is_array())return -1; const int exact=encode_target(a), wildcard=encode_target({a[0],a[1],a[2],Json(0)}); for(size_t i=0;i<std::min<size_t>(2000,keys->size());++i){const int value=as_integer((*keys)[i]).convert_to<int>();if(value==exact||value==wildcard)return int(i);}return -1; }
    Json catalog_value(const std::string& field,const Args& a) const { const int g=as_integer(a[0]).convert_to<int>(),species=as_integer(a[1]).convert_to<int>(),method=as_integer(a[2]).convert_to<int>(),location=as_integer(a[3]).convert_to<int>(); if(corner(g,species,method)){if(field=="default_level"||field=="min_level"||field=="max_level")return corner_level(g,species);return field=="rate"?Json(100):Json(1);} const int index=combination(a); if(index<0)return -1; const auto* values=key(key(catalog,"targets"),field); return values&&values->is_array()&&size_t(index)<values->size()?(*values)[index]:Json(-1); }
    int wild_encode(int game,int method,int location) const {return i32(i32(i32(game)*256+method)*256+location);}
    int wild_find(int game,int method,int location) const {const auto* values=key(wild,"keys");if(!values)return -1;const int wanted=wild_encode(game,method,location);for(size_t i=0;i<values->size();++i)if(as_integer((*values)[i])==wanted)return int(i);return -1;}
    int wild_packed(int index,int slot) const {if(index<0||slot<0||slot>=12)return 0;const int flat=index*12+slot,table=flat/900,offset=flat%900;const auto* values=key(wild,"packed_tables");return table<0||table>=9||!values||offset>=int((*values)[table].size())?0:as_integer((*values)[table][offset]).convert_to<int>();}
    int wild_slot(int method,int value) const {const int percent=mod(value,100);if(method==101){for(const auto& p:std::array<std::pair<int,int>,11>{{{20,0},{40,1},{50,2},{60,3},{70,4},{80,5},{85,6},{90,7},{94,8},{98,9},{99,10}}})if(percent<p.first)return p.second;return 11;}if(method==102||method==103){for(const auto& p:std::array<std::pair<int,int>,4>{{{60,0},{90,1},{95,2},{99,3}}})if(percent<p.first)return p.second;return 4;}if(method==201)return percent<70?0:1;if(method==202)return percent<60?0:percent<80?1:2;if(method==203){for(const auto& p:std::array<std::pair<int,int>,4>{{{40,0},{80,1},{95,2},{99,3}}})if(percent<p.first)return p.second;return 4;}return -1;}
};

} // anonymous implementation helpers

ScriptCallbacks table_extern_functions(const std::filesystem::path& root) {
    auto tables=std::make_shared<Tables>(root); ScriptCallbacks out;
    auto add=[&](const std::string& name,size_t count,std::function<Json(const Tables&,const Args&)> fn){out.emplace(name,[tables,name,count,fn](const Json& input){if(!input.is_array()||input.size()!=count)throw Error("INVALID_ARGUMENT","Invalid argument count for "+name);return fn(*tables,input);});};
    add("取Seed最大索引",1,[](const auto&t,const auto&a){return t.seed_max(a);}); add("取MS",2,[](const auto&t,const auto&a){return t.seed_ms(a);}); add("取RawTime",2,[](const auto&t,const auto&a){return t.seed_raw(a);}); add("取SeedHEX",3,[](const auto&t,const auto&a){return t.seed_hex(a);});
    add("取Seed最大索引_火红",0,[](const auto&t,const auto&){return t.seed.at("games").at("fr")["max_index"];}); add("取Seed最大索引_叶绿",0,[](const auto&t,const auto&){return t.seed.at("games").at("lg")["max_index"];});
    for(const auto* zh:{"火红","叶绿"}) {const int g=std::string(zh)=="火红"?1:2;add(std::string("取MS_")+zh,1,[g](const auto&t,const auto&a){return t.seed_ms({Json(g),a[0]});});add(std::string("取RawTime_")+zh,1,[g](const auto&t,const auto&a){return t.seed_raw({Json(g),a[0]});});add(std::string("取SeedHEX_")+zh,2,[g](const auto&t,const auto&a){return t.seed_hex({Json(g),a[0],a[1]});});}
    add("HEX转十进制",1,[](const auto&t,const auto&a){return t.hex_decimal(a);});
    for(const auto* fn:{"目标名称","目标中文名称"})add(fn,2,[fn](const auto&t,const auto&a){return t.data_name(fn==std::string("目标名称")?"target":"zh",as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>(),fn==std::string("目标名称")?"未知 / Unknown":"未知");});
    add("目标英文名称",1,[](const auto&t,const auto&a){return t.data_en(as_integer(a[0]).convert_to<int>());});add("英文名称查图鉴编号",1,[](const auto&t,const auto&a){return t.data_alias(a,true);});add("目标宝可梦名称查图鉴编号",1,[](const auto&t,const auto&a){return t.data_alias(a,false);});
    for(const auto* fn:{"取种族HP","取种族ATK","取种族DEF","取种族SPA","取种族SPD","取种族SPE"})add(fn,2,[fn](const auto&t,const auto&a){return t.stat(fn,as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>());});add("取性别阈值",1,[](const auto&t,const auto&a){return t.gender(as_integer(a[0]).convert_to<int>());});
    for(const auto& p:std::map<std::string,std::string>{{"规范化游戏版本","versions"},{"规范化遭遇方法","methods"},{"规范化遭遇地点","locations"}})add(p.first,1,[section=p.second](const auto&t,const auto&a){return t.normalize(section,a);});
    for(const auto& p:std::map<std::string,std::string>{{"游戏版本名称","versions"},{"目标遭遇方法名称","methods"},{"目标遭遇地点名称","locations"}})add(p.first,1,[section=p.second](const auto&t,const auto&a){return t.named(section,a);});
    add("是否游戏角目标",3,[](const auto&t,const auto&a){return t.corner(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>(),as_integer(a[2]).convert_to<int>());});add("游戏角目标等级",2,[](const auto&t,const auto&a){return t.corner_level(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>());});add("目标组合编码",4,[](const auto&t,const auto&a){return t.encode_target(a);});add("查找目标组合索引",4,[](const auto&t,const auto&a){return t.combination(a);});add("目标是否支持",4,[](const auto&t,const auto&a){return int(t.corner(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>(),as_integer(a[2]).convert_to<int>())||t.combination(a)>=0);});add("调试_目标组合存在",4,[](const auto&t,const auto&a){return int(t.corner(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>(),as_integer(a[2]).convert_to<int>())||t.combination(a)>=0);});
    for(const auto* fn:{"目标默认等级","目标最低等级","目标最高等级","目标出现率","目标默认计算方法"}){std::string field=fn==std::string("目标默认等级")?"default_level":fn==std::string("目标最低等级")?"min_level":fn==std::string("目标最高等级")?"max_level":fn==std::string("目标出现率")?"rate":"method";add(fn,4,[field](const auto&t,const auto&a){return t.catalog_value(field,a);});}
    for(const auto& p:std::map<std::string,std::string>{{"性别文本","性别文本"},{"性格文本","性格文本"},{"反查算法文本","反查算法文本"},{"雌性比例文本","雌性比例文本"}})add(p.first,1,[section=p.second](const auto&t,const auto&a){const auto* values=key(key(t.text,"tables"),section);const auto* value=map_key(values,as_integer(a[0]));return value?string_value(*value):(section=="反查算法文本"?"未知算法":section=="雌性比例文本"?"未知":"未知 / Unknown");});
    add("野生遇敌表编码",3,[](const auto&t,const auto&a){return t.wild_encode(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>(),as_integer(a[2]).convert_to<int>());});add("查找野生遇敌表索引",3,[](const auto&t,const auto&a){return t.wild_find(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>(),as_integer(a[2]).convert_to<int>());});add("取野生遇敌槽打包值",2,[](const auto&t,const auto&a){return t.wild_packed(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>());});add("野生遇敌槽编号",2,[](const auto&t,const auto&a){return t.wild_slot(as_integer(a[0]).convert_to<int>(),as_integer(a[1]).convert_to<int>());});
    return out;
}
ScriptCallbacks all_script_extern_functions(const std::filesystem::path& root,std::function<bool()> cancelled) {auto result=compute_extern_functions(cancelled);auto tables=table_extern_functions(root);result.insert(tables.begin(),tables.end());return result;}
Json script_tables_command(const std::string& method,const Json& params) {
    if(method!="script.tables") throw Error("METHOD_NOT_FOUND","Unknown script tables method");
    const auto callbacks=table_extern_functions(wide(params.at("root")));Json result=Json::array();
    for(const auto& call:params.at("calls")) try {result.push_back({{"result",callbacks.at(call.at("name").get<std::string>())(call.at("args"))}});} catch(const std::exception& error) {result.push_back({{"error",{{"type","ValueError"},{"message",error.what()}}}});}
    return result;
}
}

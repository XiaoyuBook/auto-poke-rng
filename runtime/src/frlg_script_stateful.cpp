#include "frlg_script_stateful.hpp"
#include "frlg_vote.hpp"
#include "frlg_main_reverse.hpp"
#include "frlg_bingo.hpp"
#include "ecs_value.hpp"
#include <Core/RNG/LCRNG.hpp>
#include <algorithm>
#include <array>
#include <cmath>
#include <climits>
#include <map>
#include <numeric>
#include <set>
#include <tuple>

namespace poke::frlg {
namespace {
using Args = std::vector<Json>;
using Callback = std::function<Json(const Json&)>;

ecs::Integer integer_value(const Json& value) {
    if (value.is_number_integer()) return value.get<int64_t>();
    if (value.is_number_unsigned()) return value.get<uint64_t>();
    if (value.is_string()) return ecs::parse_integer(ecs::codepoints(value.get<std::string>()));
    if (value.is_object() && value.contains("integer")) return ecs::parse_integer(ecs::codepoints(value.at("integer").get<std::string>()));
    throw Error("INVALID_ARGUMENT", "需要整数");
}
int i32(const Json& value) { return ecs::int32(integer_value(value)); }
std::string text(const Json& value) { return value.is_string() ? value.get<std::string>() : value.dump(); }
Json int_json(int value) { return ecs::integer_value(ecs::Integer(value)); }

void add_callback(ScriptCallbacks& out, const std::string& name, size_t count,
                  std::function<Json(const Args&)> fn) {
    out[name] = [name, count, fn = std::move(fn)](const Json& input) {
        if (!input.is_array() || input.size() != count)
            throw Error("INVALID_ARGUMENT", "函数 " + name + " 参数数量不正确");
        return fn(input);
    };
}


class EggReverse {
    std::function<int(int)> threshold_;
    int parents_set_=0, observation_set_=0, species_=0, nature_=-1, gender_=-1, ability_=-1, shiny_=-1, tid_=0, sid_=0;
    std::array<int,6> a_{}, b_{}, iv_min_{}, iv_max_{};
    std::vector<int> held_frames_, held_pid_lows_;
    struct Result { int held=0,pickup=0,pid_hi=0,pid_lo=0;std::array<int,6> iv{};std::array<int,6> inheritance{}; };
    std::vector<Result> results_;
    int total_hits_=0, save_limit_=0, work_hi_=0,work_lo_=0,random16_=0;
    std::array<int,6> inheritance_{}, inheritance_source_{};
    std::map<std::string,int> current_;
    std::array<int,3> inherit_random_{}, parent_random_{};
    std::array<int,6> options_{0,1,2,3,4,5};
    int rng_step() {
        const auto seed=(static_cast<uint32_t>(work_hi_&65535)<<16)|static_cast<uint32_t>(work_lo_&65535);
        PokeRNG rng(seed);
        const auto value=rng.next(); // canonical 32-bit LCRNG step
        work_hi_=int((value>>16)&65535); work_lo_=int(value&65535); random16_=work_hi_; return random16_;
    }
    int threshold(int species) const { return threshold_ ? threshold_(species) : -1; }
    int actual_gender(int pid_low) const {
        int actual=species_; if(species_==29&&(pid_low&32768))actual=32;else if(species_==314&&(pid_low&32768))actual=313;
        const int ratio=threshold(actual); if(ratio<0)return -1; if(ratio==255)return 2;if(ratio==254)return 1;if(ratio==0)return 0;return (pid_low&255)<ratio?1:0;
    }
    static int nature(int hi,int lo) { return (((hi%25)*11)+(lo%25))%25; }
    int iv_match() const {for(int i=0;i<6;++i){auto found=current_.find("iv"+std::to_string(i));const int value=found==current_.end()?0:found->second;if(value<iv_min_[i]||value>iv_max_[i])return 0;}return 1;}
    int result_match() {
        const int hi=current_.at("pid_hi"),lo=current_.at("pid_lo"), current_nature=nature(hi,lo), current_ability=lo&1, current_gender=actual_gender(lo);
        const int shiny_value=(tid_^sid_)^(hi^lo), current_shiny=shiny_value<8;
        if(nature_>=0&&current_nature!=nature_)return 0;if(gender_>=0&&current_gender!=gender_)return 0;if(ability_>=0&&current_ability!=ability_)return 0;if(shiny_>=0&&current_shiny!=shiny_)return 0;
        current_["nature"]=current_nature;current_["gender"]=current_gender;current_["ability"]=current_ability;current_["shiny"]=current_shiny;return 1;
    }
    static int ability_map(int choice) { static constexpr int values[]{0,1,2,5,3,4};return values[std::clamp(choice,0,5)]; }
    int parent_iv(int parent,int stat) const {return (parent==0?a_:b_)[std::clamp(stat,0,5)];}
    int apply_inheritance() {
        inheritance_.fill(0);inheritance_source_.fill(0);options_={0,1,2,3,4,5};
        for(int n=0;n<3;++n){const int choice=options_[inherit_random_[n]];const int stat=ability_map(choice);inheritance_[stat]=parent_iv(parent_random_[n],stat);inheritance_source_[stat]=parent_random_[n]+1;option_delete({Json(choice),Json(n==0?5:n==1?4:3)});}
        for(int i=0;i<6;++i)if(inheritance_source_[i])current_["iv"+std::to_string(i)]=inheritance_[i];return 1;
    }
    void reset_results(){held_frames_.clear();held_pid_lows_.clear();results_.clear();total_hits_=save_limit_=0;}
    int result_value(int index,const std::string& key,int stat=-1) const {
        if(index<0||index>=static_cast<int>(results_.size()))return -1;const auto&r=results_[index];if(key=="iv")return stat>=0&&stat<6?r.iv[stat]:-1;if(key=="inheritance")return stat>=0&&stat<6?r.inheritance[stat]:-1;if(key=="held")return r.held;if(key=="pickup")return r.pickup;if(key=="pid_hi")return r.pid_hi;if(key=="pid_lo")return r.pid_lo;return -1;
    }
public:
    explicit EggReverse(std::function<int(int)> threshold):threshold_(std::move(threshold)){iv_max_.fill(31);}
    int set_parents(const Args&a){if(a.size()!=12){parents_set_=0;return 0;}for(size_t i=0;i<a.size();++i){int value=i32(a[i]);if(value<0||value>31){parents_set_=0;return 0;}if(i<6)a_[i]=value;else b_[i-6]=value;}parents_set_=1;return 1;}
    int set_observation(const Args&a){if(a.size()!=19){observation_set_=0;return 0;}int species=i32(a[0]),nature_v=i32(a[1]),gender_v=i32(a[2]),ability_v=i32(a[3]),shiny_v=i32(a[4]),tid=i32(a[5]),sid=i32(a[6]);if(species<=0||nature_v<-1||nature_v>24||gender_v<-1||gender_v>2||ability_v<-1||ability_v>1||shiny_v<-1||shiny_v>1||tid<0||tid>65535||sid<0||sid>65535){observation_set_=0;return 0;}for(int i=0;i<6;++i){int lo=i32(a[7+i*2]),hi=i32(a[8+i*2]);if(lo<0||hi>31||lo>hi){observation_set_=0;return 0;}iv_min_[i]=lo;iv_max_[i]=hi;}species_=species;nature_=nature_v;gender_=gender_v;ability_=ability_v;shiny_=shiny_v;tid_=tid;sid_=sid;observation_set_=1;return 1;}
    int set_observation_iv(const Args&a){if(a.size()!=13)return 0;Args values{a[0],Json(-1),Json(-1),Json(-1),Json(-1),Json(0),Json(0)};for(size_t i=1;i<a.size();++i)values.push_back(a[i]);return set_observation(values);}
    int set_individual(const Args&a){if(a.size()!=15)return 0;Args values{a[0],a[1],a[2],Json(-1),Json(-1),Json(0),Json(0)};for(size_t i=3;i<a.size();++i)values.push_back(a[i]);return set_observation(values);}
    int xor16(const Args&a) const {return (i32(a[0])^i32(a[1]))&65535;}
    int step(){return rng_step();}
    int advance(const Args&a){int steps=std::max(0,i32(a[0]));while(steps--)rng_step();return 1;}
    int parent(const Args&a) const{return parent_iv(i32(a[0]),i32(a[1]));}
    int option_get(const Args&a) const { const int index=i32(a[0]); return index>=0&&index<6?options_[index]:-1; }
    int option_delete(const Args&a) {
        const int start=i32(a[0]), size=i32(a[1]);
        if (start<0 || start>=6 || size<=0 || size>6) return 0;
        for (int i=start; i+1<size && i<5; ++i) options_[i]=options_[i+1];
        return 1;
    }
    int map_ability(const Args&a) const{return ability_map(i32(a[0]));}
    int apply_one(const Args&a){int stat=i32(a[0]),parent_v=i32(a[1]);if(stat<0||stat>=6)return 0;inheritance_[stat]=parent_iv(parent_v,stat);inheritance_source_[stat]=parent_v+1;return 1;}
    int actual(const Args&a) const{return actual_gender(i32(a[0]));}
    int match_iv() const{return iv_match();}
    int match_result(){return result_match();}
    int save(){++total_hits_;if(static_cast<int>(results_.size())<save_limit_){Result r;r.held=current_["held"];r.pickup=current_["pickup"];r.pid_hi=current_["pid_hi"];r.pid_lo=current_["pid_lo"];for(int i=0;i<6;++i){r.iv[i]=current_["iv"+std::to_string(i)];r.inheritance[i]=inheritance_source_[i];}results_.push_back(r);}return 1;}
    int execute(const Args&a){if(a.size()!=12){return -1;}reset_results();int relation=i32(a[0]),held_seed=i32(a[1]),pickup_seed=i32(a[2]),held_min=i32(a[3]),held_max=i32(a[4]),pickup_min=i32(a[5]),pickup_max=i32(a[6]),held_offset=i32(a[7]),pickup_offset=i32(a[8]),method=i32(a[9]),compatibility=i32(a[10]),limit=i32(a[11]);if(!parents_set_||!observation_set_||(relation!=0&&relation!=1)||held_seed<0||held_seed>65535||pickup_seed<0||pickup_seed>65535||(relation==0&&held_seed!=pickup_seed)||held_min<0||held_max<held_min||pickup_min<0||pickup_max<pickup_min||held_max-held_min>20000||pickup_max-pickup_min>20000||held_offset<0||pickup_offset<0||method<11||method>14||!(compatibility==20||compatibility==50||compatibility==70)||limit<=0||limit>256||threshold(species_)<0)return -1;save_limit_=limit;work_hi_=0;work_lo_=held_seed;for(int i=0;i<held_min+held_offset;++i)rng_step();auto held_state=std::pair<int,int>{work_hi_,work_lo_};for(int frame=held_min;frame<=held_max;++frame){work_hi_=held_state.first;work_lo_=held_state.second;int compatibility_random=rng_step();auto next_state=std::pair<int,int>{work_hi_,work_lo_};int pid_low=(rng_step()%65534)+1;if((compatibility_random*100)/65535>=compatibility){held_state=next_state;continue;}int current_ability=pid_low&1,current_gender=actual_gender(pid_low);if((ability_>=0&&current_ability!=ability_)||(gender_>=0&&current_gender!=gender_)){held_state=next_state;continue;}held_frames_.push_back(frame);held_pid_lows_.push_back(pid_low);held_state=next_state;}if(held_frames_.empty())return 0;work_hi_=0;work_lo_=pickup_seed;for(int i=0;i<pickup_min+pickup_offset;++i)rng_step();auto pickup_state=std::pair<int,int>{work_hi_,work_lo_};for(int frame=pickup_min;frame<=pickup_max;++frame){work_hi_=pickup_state.first;work_lo_=pickup_state.second;int pid_hi=rng_step();auto next_state=std::pair<int,int>{work_hi_,work_lo_};if(method==11||method==13)rng_step();int iv1=rng_step();if(method==12)rng_step();int iv2=rng_step();std::array<int,6> ivs{iv1&31,(iv1>>5)&31,(iv1>>10)&31,(iv2>>5)&31,(iv2>>10)&31,iv2&31};rng_step();if(method==13||method==14)rng_step();inherit_random_={rng_step()%6,rng_step()%5,rng_step()%4};parent_random_={rng_step()%2,rng_step()%2,rng_step()%2};current_.clear();current_["pid_hi"]=pid_hi;for(int i=0;i<6;++i)current_["iv"+std::to_string(i)]=ivs[i];apply_inheritance();if(iv_match())for(size_t i=0;i<held_frames_.size();++i){current_["held"]=held_frames_[i];current_["pickup"]=frame;current_["pid_lo"]=held_pid_lows_[i];if(result_match())save();}pickup_state=next_state;}return total_hits_;}
    int execute_hex(const Args&a){if(a.size()!=12)return -1;try{int held=std::stoi(text(a[1]),nullptr,16),pickup=std::stoi(text(a[2]),nullptr,16);Args values{a[0],Json(held),Json(pickup)};for(size_t i=3;i<a.size();++i)values.push_back(a[i]);return execute(values);}catch(...){return -1;}}
    ScriptCallbacks callbacks(){ScriptCallbacks out;add_callback(out,"孵蛋反查_设置双亲",12,[this](const Args&a){return int_json(set_parents(a));});add_callback(out,"孵蛋反查_设置观察",19,[this](const Args&a){return int_json(set_observation(a));});add_callback(out,"孵蛋反查_设置观察IV",13,[this](const Args&a){return int_json(set_observation_iv(a));});add_callback(out,"孵蛋反查_设置个体观察",15,[this](const Args&a){return int_json(set_individual(a));});add_callback(out,"孵蛋反查_异或16",2,[this](const Args&a){return int_json(xor16(a));});add_callback(out,"孵蛋反查_RNG前进一步",0,[this](const Args&){return int_json(step());});add_callback(out,"孵蛋反查_RNG推进",1,[this](const Args&a){return int_json(advance(a));});add_callback(out,"孵蛋反查_取双亲IV",2,[this](const Args&a){return int_json(parent(a));});add_callback(out,"孵蛋反查_取可选项",1,[this](const Args&a){return int_json(option_get(a));});add_callback(out,"孵蛋反查_删除可选项",2,[this](const Args&a){return int_json(option_delete(a));});add_callback(out,"孵蛋反查_能力顺序映射",1,[this](const Args&a){return int_json(map_ability(a));});add_callback(out,"孵蛋反查_应用一项遗传",2,[this](const Args&a){return int_json(apply_one(a));});add_callback(out,"孵蛋反查_应用FRLG遗传",0,[this](const Args&){return int_json(apply_inheritance());});add_callback(out,"孵蛋反查_计算实际性别",1,[this](const Args&a){return int_json(actual(a));});add_callback(out,"孵蛋反查_当前IV匹配",0,[this](const Args&){return int_json(match_iv());});add_callback(out,"孵蛋反查_当前结果匹配",0,[this](const Args&){return int_json(match_result());});add_callback(out,"孵蛋反查_保存当前结果",0,[this](const Args&){return int_json(save());});add_callback(out,"孵蛋反查_重置结果",0,[this](const Args&){reset_results();return int_json(1);});add_callback(out,"孵蛋反查_执行",12,[this](const Args&a){return int_json(execute(a));});add_callback(out,"孵蛋反查_执行HEX",12,[this](const Args&a){return int_json(execute_hex(a));});add_callback(out,"孵蛋反查_取总命中数",0,[this](const Args&){return int_json(total_hits_);});add_callback(out,"孵蛋反查_取已保存结果数",0,[this](const Args&){return int_json(static_cast<int>(results_.size()));});add_callback(out,"孵蛋反查_候选是否唯一",0,[this](const Args&){return int_json(total_hits_==1);});for(const auto& [name,key] : std::map<std::string,std::string>{{"孵蛋反查_取结果Held帧","held"},{"孵蛋反查_取结果Pickup帧","pickup"},{"孵蛋反查_取结果PID高","pid_hi"},{"孵蛋反查_取结果PID低","pid_lo"}})add_callback(out,name,1,[this,key](const Args&a){return int_json(result_value(i32(a[0]),key));});add_callback(out,"孵蛋反查_取结果IV",2,[this](const Args&a){return int_json(result_value(i32(a[0]),"iv",i32(a[1])));});add_callback(out,"孵蛋反查_取结果遗传来源",2,[this](const Args&a){return int_json(result_value(i32(a[0]),"inheritance",i32(a[1])));});return out;}
};

}

ScriptCallbacks stateful_extern_functions(const std::filesystem::path& root,const Emit& emit_log,const std::function<void(const Json&)>& emit_bingo,const std::function<bool()>& cancelled) {
    ScriptCallbacks out;
    auto merge_owned=[&out](const auto& owner,const ScriptCallbacks& values) {
        for (const auto& [name,callback] : values) out[name]=[owner,callback](const Json& input){return callback(input);};
    };
    const auto tables=table_extern_functions(root);
    std::shared_ptr<VoteSession> vote;
    if (std::filesystem::is_regular_file(root/L"python_vote.json")) {
        vote=std::make_shared<VoteSession>(tables,std::filesystem::is_regular_file(root/L"seed_tables.json"));
        merge_owned(vote,vote->callbacks());
    }
    if (std::filesystem::is_regular_file(root/L"python_bingo.json")) {
        auto bingo=std::make_shared<BingoSession>(emit_log,emit_bingo,cancelled);
        merge_owned(bingo,bingo->callbacks());
    }
    // Egg reverse uses the same generated gender table as the stateless FRLG
    // EXTERN boundary.  Capture the table callbacks once per script session so
    // every candidate uses the frozen sidecar data without reopening files.
    auto egg=std::make_shared<EggReverse>([tables](int species) {
        try {
            return i32(tables.at("取性别阈值")(Json::array({Json(species)})));
        } catch (...) { return -1; }
    });
    merge_owned(egg,egg->callbacks());
    if (std::filesystem::is_regular_file(root/L"python_main_reverse.json")) {
        if (!vote || !std::filesystem::is_regular_file(root/L"seed_tables.json")) throw std::runtime_error("主脚本 Python 反查缺少 Seed 表或投票会话");
        auto reverse=std::make_shared<MainReverseSession>(tables,vote,emit_log,[cancelled] {
            if (cancelled && cancelled()) throw ecs::ScriptError("ScriptCancelled","脚本已取消");
        });
        merge_owned(reverse,reverse->callbacks());
    }
    return out;
}
}

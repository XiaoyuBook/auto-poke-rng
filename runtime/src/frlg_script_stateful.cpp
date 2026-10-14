#include "frlg_script_stateful.hpp"
#include "frlg_vote.hpp"
#include "frlg_main_reverse.hpp"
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

class Bingo {
    std::function<void(const std::string&)> log_;
    std::function<void(const Json&)> update_;
    std::array<std::array<int, 9>, 9> counts_{};
    std::array<int, 9> tv_counts_{};
    std::array<std::string, 9> seed_text_{};
    int seed_difference_=0, frame_difference_=0, count_=0, observed_=0, reverse_count_=0, outside_count_=0;
    int row_offset_=0, hit_seed_offset_=0, hit_frame_error_=0;
    int frame_dead_zone_=0, frame_dead_zone_negative_=0, frame_dead_zone_positive_=0;
    int seed_tolerance_=0, seed_dead_zone_=0, seed_dead_zone_negative_=0, seed_dead_zone_positive_=0;
    int target_index_=0, seed_max_index_=0, game_=0, seed_mode_=0, enter_tv_=0, tv_frame_cost_=0;
    int tv_positive_rounds_=0, tv_negative_rounds_=0;
    int cluster_seed_center_=0, cluster_seed_radius_=0, cluster_frame_center_=0, cluster_frame_radius_=0;
    int tv_enabled_=0, tv_current_=0, tv_prediction_=0, tv_prediction_radius_=0, tv_current_in_range_=0, tv_column_=0;
    int stable_threshold_=5, stable_type_=0, stable_seed_difference_=0, stable_frame_difference_=0, stable_count_=0, stable_result_=0;
    std::string cell_, row_text_, tv_cell_;
    static constexpr std::array<int,9> axis_{-4,-3,-2,-1,0,1,2,3,4};
    static constexpr const char* digits_[10] = {"０","１","２","３","４","５","６","７","８","９"};
    static constexpr const char* circled_[9] = {"①","②","③","④","⑤","⑥","⑦","⑧","⑨"};
    bool in_axis(int value) const { return value >= -4 && value <= 4; }
    int normalized_frame(int raw) const {
        if (enter_tv_ == 1) for (int k=-1-tv_negative_rounds_; k<=1+tv_positive_rounds_; ++k) if (k) {
            const int centre=k*tv_frame_cost_;
            if (raw>=centre-4 && raw<=centre+4) return raw-centre;
        }
        return raw;
    }
    int cell_count(int seed, int frame) const { return in_axis(seed)&&in_axis(frame) ? counts_[seed+4][frame+4] : 0; }
    std::string cell_text(int value, bool circled=false) const {
        const int index=std::clamp(value, circled ? 1 : 0, circled ? 9 : 9)-(circled ? 1 : 0);
        return std::string("　") + (circled ? circled_[std::clamp(value,1,9)-1] : digits_[std::clamp(value,0,9)]);
    }
    std::string grid_marker(int seed,int frame) const {
        const int value=cell_count(seed,frame);
        if (!seed && !frame) return hit_seed_offset_==0 && hit_frame_error_==0 ? "＠" : "＋";
        if (seed==hit_seed_offset_ && frame==normalized_frame(hit_frame_error_)) return current_in_range() ? circled_[std::clamp(value,1,9)-1] : "ｘ";
        if (value>0) return digits_[std::clamp(value,0,9)];
        const bool inside=seed>=cluster_seed_center_-cluster_seed_radius_ && seed<=cluster_seed_center_+cluster_seed_radius_
            && frame>=cluster_frame_center_-cluster_frame_radius_ && frame<=cluster_frame_center_+cluster_frame_radius_;
        return inside ? "ｏ" : "．";
    }
    std::string tv_marker(int frame) const {
        int value=(in_axis(frame)?tv_counts_[frame+4]:0); std::string marker=frame==0?"＋":"．";
        if (frame>=tv_prediction_-tv_prediction_radius_ && frame<=tv_prediction_+tv_prediction_radius_) marker="ｏ";
        if (value>0) marker=digits_[std::clamp(value,0,9)];
        if (frame==tv_current_) marker=tv_current_in_range_?circled_[std::clamp(value,1,9)-1]:"ｘ";
        return marker;
    }
    int current_in_range() const { return current_in_range_; }
    int current_in_range_=0;
    void publish() const {
        if (update_) update_(snapshot());
    }
    Json snapshot() const {
        Json grid=Json::array();
        for (int seed:axis_) { Json row=Json::array(); for (int frame:axis_) row.push_back({{"seed",seed},{"frame",frame},{"count",cell_count(seed,frame)},{"marker",grid_marker(seed,frame)}}); grid.push_back(row); }
        Json tv_cells=Json::array(); for (int frame:axis_) tv_cells.push_back({{"frame",frame},{"count",in_axis(frame)?tv_counts_[frame+4]:0},{"marker",tv_marker(frame)}});
        Json seed_text=Json::array(); for (const auto& value:seed_text_) seed_text.push_back(value);
        return {{"version",1},{"observed",bool(observed_)},{"reverseCount",reverse_count_},{"outsideCount",outside_count_},
            {"prediction",{{"seed",cluster_seed_center_},{"seedRadius",cluster_seed_radius_},{"frame",cluster_frame_center_},{"frameRadius",cluster_frame_radius_}}},
            {"axis",axis_},{"seedText",seed_text},{"grid",grid},
            {"tv",{{"enabled",bool(tv_enabled_)},{"current",tv_current_},{"inRange",bool(tv_current_in_range_)},{"prediction",tv_prediction_},{"radius",tv_prediction_radius_},{"counts",tv_counts_},{"cells",tv_cells}}},
            {"current",{{"seed",hit_seed_offset_},{"frame",normalized_frame(hit_frame_error_)},{"hitSeed",hit_seed_offset_},{"hitFrame",hit_frame_error_},{"inRange",bool(current_in_range_)},{"inDeadZone",bool(stable_result_)}}},
            {"context",{{"seedTolerance",seed_tolerance_},{"targetIndex",target_index_},{"seedMaxIndex",seed_max_index_},{"game",game_},{"seedMode",seed_mode_},{"enterTv",bool(enter_tv_)},{"tvFrameCost",tv_frame_cost_}}},
            {"stable",{{"type",stable_type_},{"count",stable_count_},{"threshold",stable_threshold_},{"seed",stable_seed_difference_},{"frame",stable_frame_difference_},{"result",bool(stable_result_)}}},
            {"count",cell_count(hit_seed_offset_,normalized_frame(hit_frame_error_))}};
    }
    void print(const std::string& value) const { if (log_) log_(value+"\n"); }
    int read_count() { count_=cell_count(seed_difference_,frame_difference_); return count_; }
    int add_count() { if (in_axis(seed_difference_)&&in_axis(frame_difference_)) ++counts_[seed_difference_+4][frame_difference_+4]; count_=cell_count(seed_difference_,frame_difference_); return count_; }
    int current_hit_in_dead_zone() const {
        if (!current_in_range_) return 0;
        if (hit_seed_offset_<seed_dead_zone_negative_ || hit_seed_offset_>seed_dead_zone_positive_) return 0;
        if (hit_frame_error_>=frame_dead_zone_negative_ && hit_frame_error_<=frame_dead_zone_positive_) return 1;
        if (enter_tv_==1) for (int k=-1-tv_negative_rounds_; k<=1+tv_positive_rounds_; ++k) if(k) {
            const int centre=k*tv_frame_cost_;
            if (hit_frame_error_>=centre-frame_dead_zone_negative_ && hit_frame_error_<=centre+frame_dead_zone_positive_) return 1;
        }
        return 0;
    }
public:
    Bingo(std::function<void(const std::string&)> log, std::function<void(const Json&)> update)
        : log_(std::move(log)), update_(std::move(update)) { auto saved=std::move(update_); update_={}; clear(); update_=std::move(saved); }
    int set_context(const Args& a) {
        hit_seed_offset_=i32(a[0]); observed_=1; hit_frame_error_=i32(a[1]); frame_dead_zone_=i32(a[2]);
        frame_dead_zone_negative_=i32(a[3]); frame_dead_zone_positive_=i32(a[4]); seed_tolerance_=i32(a[5]);
        target_index_=i32(a[6]); seed_max_index_=i32(a[7]); game_=i32(a[8]); seed_mode_=i32(a[9]);
        enter_tv_=i32(a[10]); tv_frame_cost_=i32(a[11]); tv_positive_rounds_=i32(a[12]); tv_negative_rounds_=i32(a[13]);
        current_in_range_=tv_current_in_range_=0; publish(); return 1;
    }
    int set_cluster(const Args& a) { cluster_seed_center_=i32(a[0]);cluster_seed_radius_=i32(a[1]);cluster_frame_center_=i32(a[2]);cluster_frame_radius_=i32(a[3]);publish();return 1; }
    int set_tv_axis(const Args& a) { tv_enabled_=i32(a[0]);tv_current_=i32(a[1]);tv_prediction_=i32(a[2]);tv_prediction_radius_=i32(a[3]);tv_current_in_range_=0;publish();return 1; }
    int set_seed_text(const Args& a) { for(size_t i=0;i<9;++i)seed_text_[i]=i<a.size()?text(a[i]):"";publish();return 1; }
    int normalize(const Args& a) const { return normalized_frame(i32(a[0])); }
    int record_hit() {
        ++reverse_count_;
        const int frame=normalized_frame(hit_frame_error_);
        if (!in_axis(hit_seed_offset_) || !in_axis(frame)) { ++outside_count_; publish(); }
        if (!in_axis(hit_seed_offset_)) return 0;
        seed_difference_=hit_seed_offset_; frame_difference_=frame;
        if (!in_axis(frame)) return 0;
        if (enter_tv_==1 && hit_frame_error_!=frame) { print("");print("【BINGO TV归一化】");print("原始帧误差: "+std::to_string(hit_frame_error_)+" 帧");print("归一化帧偏移: "+std::to_string(frame)+" 帧"); }
        add_count(); current_in_range_=1; publish(); return 1;
    }
    int record_tv_hit() { if(!tv_enabled_||!in_axis(tv_current_)){tv_current_in_range_=0;return 0;}++tv_counts_[tv_current_+4];tv_current_in_range_=1;publish();return 1; }
    int set_seed_dead_zone(const Args& a) { seed_dead_zone_=seed_dead_zone_negative_=seed_dead_zone_positive_=i32(a[0]);return 0; }
    int set_seed_one_sided(const Args& a) { seed_dead_zone_=std::max(i32(a[0]),i32(a[1]));seed_dead_zone_negative_=i32(a[0]);seed_dead_zone_positive_=i32(a[1]);return 0; }
    int update_cell() {
        read_count(); if(seed_difference_==0&&frame_difference_==0){cell_=hit_seed_offset_==0&&hit_frame_error_==0?"　＠":"　＋";return 1;}
        if(seed_difference_==hit_seed_offset_&&frame_difference_==normalized_frame(hit_frame_error_)){cell_=current_in_range_?cell_text(count_,true):"　ｘ";return 1;}
        if(count_<=0){const bool inside=seed_difference_>=cluster_seed_center_-cluster_seed_radius_&&seed_difference_<=cluster_seed_center_+cluster_seed_radius_&&frame_difference_>=cluster_frame_center_-cluster_frame_radius_&&frame_difference_<=cluster_frame_center_+cluster_frame_radius_;cell_=inside?"　ｏ":"　．";}
        else cell_=cell_text(count_); return 1;
    }
    int read_tv_count() { return in_axis(tv_column_)?tv_counts_[tv_column_+4]:0; }
    int update_tv_cell() { const int value=read_tv_count();tv_cell_="　．";if(tv_column_==0)tv_cell_="　＋";if(tv_column_>=tv_prediction_-tv_prediction_radius_&&tv_column_<=tv_prediction_+tv_prediction_radius_)tv_cell_="　ｏ";if(value>0)tv_cell_=cell_text(value);if(tv_column_==tv_current_)tv_cell_="　"+std::string(tv_current_in_range_?circled_[std::clamp(value,1,9)-1]:"ｘ");return 1; }
    int output_row() { const int row=row_offset_;std::string row_label=row==0?"　０":row>0?"＋"+std::string(digits_[row]):"－"+std::string(digits_[-row]);Json cells=Json::array();for(int frame:axis_){seed_difference_=row;frame_difference_=frame;update_cell();cells.push_back(cell_);}std::string line=row_label+"　　";for(const auto& c:cells)line+=c.get<std::string>();print(line);return 1; }
    int output_tv_axis() {if(!tv_enabled_)return 0;print("TV帧　　－４－３－２－１　０＋１＋２＋３＋４");std::string line="TV帧　　";for(int col:axis_){tv_column_=col;update_tv_cell();line+=tv_cell_;}print(line);return 1;}
    int output() { print("");print("【BINGO】");if(!current_in_range_) {print("");print("命中未进入BINGO范围");}print("");print("横轴: 消耗帧偏移，表格范围 ±4");if(enter_tv_==1)print("TV模式: 横轴为距最近死区中心(0/±"+std::to_string(tv_frame_cost_)+" 帧)的偏移");print("纵轴: Seed 距离差，表格范围 ±4");print("");print("图例: ＋目标中心 ＠命中中心 ①本轮命中 ２累计命中 ｘ本轮命中未计入 ｏ剩余帧/TV帧下轮命中预测 ．簇外");print("");print("消耗帧　－４－３－２－１　０＋１＋２＋３＋４");print("Seed");for(int row:axis_){row_offset_=row;output_row();}print("");output_tv_axis();publish();return 1; }
    int stable_count_row() {stable_count_=0;seed_difference_=hit_seed_offset_;for(int frame:axis_){frame_difference_=frame;if(seed_difference_>=seed_dead_zone_negative_&&seed_difference_<=seed_dead_zone_positive_&&frame_difference_>=frame_dead_zone_negative_&&frame_difference_<=frame_dead_zone_positive_)stable_count_+=cell_count(seed_difference_,frame_difference_);}return stable_count_;}
    int stable_count_col() {stable_count_=0;frame_difference_=normalized_frame(hit_frame_error_);for(int seed:axis_){seed_difference_=seed;if(seed>=seed_dead_zone_negative_&&seed<=seed_dead_zone_positive_&&frame_difference_>=frame_dead_zone_negative_&&frame_difference_<=frame_dead_zone_positive_)stable_count_+=cell_count(seed,frame_difference_);}return stable_count_;}
    int check_stable() {stable_type_=0;stable_seed_difference_=hit_seed_offset_;stable_frame_difference_=hit_frame_error_;stable_count_=0;stable_result_=current_hit_in_dead_zone();if(!stable_result_)return 0;if(hit_seed_offset_!=0&&stable_count_row()>=stable_threshold_){stable_type_=1;return 1;}if(hit_frame_error_!=0&&stable_count_col()>=stable_threshold_){stable_type_=2;return 2;}return 0;}
    int output_stable() {print("");print("【BINGO稳定校准】");if(stable_type_==1){print("条件: 同Seed行在死区内累计达到 "+std::to_string(stable_threshold_)+" 次");print("Seed距离: "+std::to_string(stable_seed_difference_));}else if(stable_type_==2){print("条件: 同消耗帧列在死区内累计达到 "+std::to_string(stable_threshold_)+" 次");print("消耗帧偏移: "+std::to_string(stable_frame_difference_)+" 帧");}print("累计命中: "+std::to_string(stable_count_));publish();return 1;}
    int clear() {observed_=reverse_count_=outside_count_=0;for(auto& row:counts_)row.fill(0);tv_counts_.fill(0);current_in_range_=tv_current_in_range_=0;stable_type_=stable_count_=stable_result_=0;publish();return 1;}
    ScriptCallbacks callbacks() {
        ScriptCallbacks out;
        add_callback(out,"设置BINGO上下文",14,[this](const Args&a){return int_json(set_context(a));});
        add_callback(out,"设置BINGO簇",4,[this](const Args&a){return int_json(set_cluster(a));}); add_callback(out,"设置BINGOTV帧轴",4,[this](const Args&a){return int_json(set_tv_axis(a));}); add_callback(out,"设置BINGOSeed文本",9,[this](const Args&a){return int_json(set_seed_text(a));});
        add_callback(out,"记录BINGO命中",0,[this](const Args&a){return int_json(record_hit());}); add_callback(out,"记录BINGOTV帧命中",0,[this](const Args&a){return int_json(record_tv_hit());}); add_callback(out,"输出BINGO",0,[this](const Args&a){return int_json(output());}); add_callback(out,"输出BINGOTV帧轴",0,[this](const Args&a){return int_json(output_tv_axis());}); add_callback(out,"输出BINGO行",0,[this](const Args&a){return int_json(output_row());}); add_callback(out,"更新BINGO行Seed文本",0,[this](const Args&a){return int_json(1);}); add_callback(out,"更新BINGO行差文本",0,[this](const Args&a){return int_json(1);}); add_callback(out,"更新BINGO格子文本",0,[this](const Args&a){return int_json(update_cell());});
        add_callback(out,"获取Seed死区",1,[this](const Args&a){return int_json(set_seed_dead_zone(a));}); add_callback(out,"获取Seed单边死区",2,[this](const Args&a){return int_json(set_seed_one_sided(a));}); add_callback(out,"BINGO归一化帧差",1,[this](const Args&a){return int_json(normalize(a));}); add_callback(out,"更新BINGO未命中格子文本",0,[this](const Args&a){cell_="　．";return int_json(1);}); add_callback(out,"更新BINGO次数文本",0,[this](const Args&a){read_count();return int_json(1);}); add_callback(out,"更新BINGO带圈次数文本",0,[this](const Args&a){return int_json(1);}); add_callback(out,"更新BINGOTV帧格子",0,[this](const Args&a){return int_json(update_tv_cell());}); add_callback(out,"更新BINGOTV帧次数文本",0,[this](const Args&a){return int_json(1);}); add_callback(out,"更新BINGOTV帧带圈次数文本",0,[this](const Args&a){tv_cell_="　"+std::string(circled_[0]);return int_json(1);});
        add_callback(out,"BINGO当前命中是否在表格",0,[this](const Args&a){return int_json(current_in_range_);}); add_callback(out,"BINGO当前命中是否在死区",0,[this](const Args&a){return int_json(current_hit_in_dead_zone());}); add_callback(out,"累加BINGO死区格次数",0,[this](const Args&a){return int_json(stable_count_);}); add_callback(out,"读取BINGOTV帧次数",0,[this](const Args&a){return int_json(read_tv_count());}); add_callback(out,"统计BINGO当前Seed行死区次数",0,[this](const Args&a){return int_json(stable_count_row());}); add_callback(out,"统计BINGO当前帧列死区次数",0,[this](const Args&a){return int_json(stable_count_col());}); add_callback(out,"检查BINGO稳定簇",0,[this](const Args&a){return int_json(check_stable());}); add_callback(out,"输出BINGO稳定簇触发原因",0,[this](const Args&a){return int_json(output_stable());}); add_callback(out,"清空BINGO记录",0,[this](const Args&a){return int_json(clear());}); add_callback(out,"读取BINGO次数",0,[this](const Args&a){return int_json(read_count());}); add_callback(out,"增加BINGO次数",0,[this](const Args&a){return int_json(add_count());});
        return out;
    }
};
constexpr std::array<int,9> Bingo::axis_;
constexpr const char* Bingo::digits_[10];
constexpr const char* Bingo::circled_[9];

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
    auto bingo=std::make_shared<Bingo>([emit_log](const std::string& value){if(emit_log)emit_log(value);},[emit_bingo](const Json& state){if(emit_bingo)emit_bingo(state);});
    merge_owned(bingo,bingo->callbacks());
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

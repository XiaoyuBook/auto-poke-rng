#include "frlg_script_stateful.hpp"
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

int trunc_div(int left, int right) {
    if (right == 0) throw Error("DIVISION_BY_ZERO", "除数不能为 0");
    const int quotient = std::abs(left) / std::abs(right);
    return ((left < 0) != (right < 0)) ? -quotient : quotient;
}
int signed_round(int numerator, int denominator) {
    if (denominator <= 0) return 0;
    const int half = trunc_div(denominator, 2);
    return numerator >= 0 ? trunc_div(ecs::int32(ecs::Integer(numerator) + half), denominator)
                          : -trunc_div(ecs::int32(ecs::Integer(-numerator) + half), denominator);
}
int candidate_mse(int seed_distance, int frame_distance, int seed_weight, int frame_weight) {
    const auto square=[](int weight,int distance) { return ecs::int32(ecs::Integer(weight) * distance * distance); };
    return ecs::int32(ecs::Integer(square(seed_weight,seed_distance)) + square(frame_weight,frame_distance));
}

class Vote {
    using Pair = std::array<int,3>;
    std::function<int(int,int)> seed_value_;
    int phase_half_=40, phase_slots_=81, ring_half_=0, ring_slots_=1, period_=0;
    int frame_window_=2, seed_window_=1, seed_half_=20, seed_slots_=41;
    int stop_lead_=4, stable_rounds_=3;
    std::vector<int> phase_, ring_, seed_, joint_keys_, joint_votes_, frame_samples_, seed_samples_, ring_samples_, seed_calibration_;
    int sample_mean_=0, seed_sample_mean_=0, ring_sample_mean_=0, ring_window_=2;
    int phase_peak_=0, phase_lead_=0, phase_peak_slot_=-1, true_frame_=0, ring_mode_=0, seed_center_=0, joint_lead_=0;
    int stable_count_=0, last_best_slot_=-1, stop_flag_=0, stop_reason_=0, truth_streak_=0;
    int seed_calibration_target_=0, seed_calibration_votes_=0;
    int common_enabled_=0, common_strict_=0, common_bad_=0, common_submitted_=0, common_usable_=0, common_ambiguous_=0;
    std::vector<std::vector<Pair>> common_rounds_; std::vector<Pair> common_current_;
    int common_best_seed_low_=0,common_best_seed_high_=0,common_best_adv_low_=0,common_best_adv_high_=0;
    int common_best_coverage_=0,common_best_seed_span_=0,common_best_adv_span_=0;
    int common_index_low_=0,common_index_high_=0,common_envelope_adv_low_=0,common_envelope_adv_high_=0;
    int common_seed_span_limit_=100, common_adv_span_limit_=30, common_rank_enabled_=1;
    static int abs_value(int value) { return value < 0 ? -value : value; }
    int phase_absolute(int raw,int frame_cumulative,int tv) const {
        int absolute=raw+frame_cumulative;
        if(tv==1&&period_>0) { int k=signed_round(absolute,period_); int remainder=absolute-k*period_; if(remainder==-phase_half_)remainder=phase_half_; return remainder; }
        return absolute;
    }
    static std::pair<int,int> cluster(const std::vector<int>& samples,int previous,bool frame_axis) {
        if(samples.size()<2)return {0,2};
        const int radius=std::max(frame_axis?3:2,previous); int best_count=-1,best_sum=0,best_kernel=0,best_spread=0;
        for(int kernel:samples) { std::vector<int> values;for(int value:samples)if(abs_value(value-kernel)<=radius)values.push_back(value);int spread=values.empty()?0:*std::max_element(values.begin(),values.end())-*std::min_element(values.begin(),values.end());if(static_cast<int>(values.size())>best_count||(static_cast<int>(values.size())==best_count&&abs_value(kernel)<abs_value(best_kernel))){best_count=static_cast<int>(values.size());best_sum=std::accumulate(values.begin(),values.end(),0);best_kernel=kernel;best_spread=spread;} }
        const int centre=signed_round(best_sum,best_count); int max_distance=0;for(int value:samples)if(abs_value(value-best_kernel)<=radius)max_distance=std::max(max_distance,abs_value(value-centre));return {centre,std::min(10,std::max(2,max_distance))};
    }
    std::tuple<int,int,int> best_slot(const std::vector<int>& values,int half,int window) const {
        int best=-1,stack=0,distance=INT_MAX;for(size_t slot=0;slot<values.size();++slot){if(values[slot]<=0)continue;int total=0;for(int i=std::max<int>(0,int(slot)-window);i<std::min<int>(values.size(),int(slot)+window+1);++i)total+=values[i];const int d=abs_value(int(slot)-half);if(total>stack||(total==stack&&d<distance)){best=int(slot);stack=total;distance=d;}}return {best,stack,distance};
    }
    int common_collect_pair(int ms,int adv,int index) {
        if(!common_enabled_)return 0;Pair pair{ms,adv,index};if(std::find(common_current_.begin(),common_current_.end(),pair)!=common_current_.end())return 1;if(common_current_.size()>=200){common_bad_=1;return 0;}common_current_.push_back(pair);std::sort(common_current_.begin(),common_current_.end());return 1;
    }
    void recompute_common() {
        if (common_rounds_.empty()) { common_usable_ = 0; return; }
        struct Point { int seed, adv, index, round; };
        std::vector<Point> points;
        for (size_t round = 0; round < common_rounds_.size(); ++round)
            for (const auto& pair : common_rounds_[round]) points.push_back({pair[0], pair[1], pair[2], static_cast<int>(round)});
        bool found = false;
        int best_coverage = 0, best_adv_span = INT_MAX, best_seed_span = INT_MAX, best_seed_low = 0;
        int best_seed_high = 0, best_adv_low = 0, best_adv_high = 0, best_index_low = 0, best_index_high = 0;
        std::set<int> seed_starts;
        for (const auto& point : points) seed_starts.insert(point.seed);
        for (const int seed_low : seed_starts) {
            const int seed_high = seed_low + common_seed_span_limit_;
            std::vector<Point> y_points;
            for (const auto& point : points)
                if (seed_low <= point.seed && point.seed <= seed_high) y_points.push_back(point);
            std::sort(y_points.begin(), y_points.end(), [](const Point& left, const Point& right) {
                return std::tie(left.adv, left.seed, left.index) < std::tie(right.adv, right.seed, right.index);
            });
            std::vector<int> counts(common_rounds_.size(), 0);
            size_t left = 0;
            int coverage = 0;
            for (size_t right = 0; right < y_points.size(); ++right) {
                const int round = y_points[right].round;
                if (counts[round]++ == 0) ++coverage;
                while (left <= right && y_points[right].adv - y_points[left].adv > common_adv_span_limit_
                       && counts[y_points[left].round] <= 1) {
                    if (--counts[y_points[left].round] == 0) --coverage;
                    ++left;
                }
                if (coverage == 0) continue;
                std::vector<Point> x_points(y_points.begin() + static_cast<std::ptrdiff_t>(left), y_points.begin() + static_cast<std::ptrdiff_t>(right + 1));
                std::sort(x_points.begin(), x_points.end(), [](const Point& a, const Point& b) {
                    return std::tie(a.seed, a.adv, a.index) < std::tie(b.seed, b.adv, b.index);
                });
                std::vector<int> x_counts(common_rounds_.size(), 0);
                size_t x_left = 0;
                int x_coverage = 0;
                for (size_t x_right = 0; x_right < x_points.size(); ++x_right) {
                    const int x_round = x_points[x_right].round;
                    if (x_counts[x_round]++ == 0) ++x_coverage;
                    while (x_left <= x_right && x_coverage == coverage && x_counts[x_points[x_left].round] > 1) {
                        --x_counts[x_points[x_left].round];
                        ++x_left;
                    }
                    if (x_coverage != coverage) continue;
                    std::vector<Point> selected(x_points.begin() + static_cast<std::ptrdiff_t>(x_left), x_points.begin() + static_cast<std::ptrdiff_t>(x_right + 1));
                    std::vector<Point> actual_window;
                    for (const auto& point : selected)
                        if (point.seed <= x_points[x_right].seed) actual_window.push_back(point);
                    if (actual_window.empty()) continue;
                    int actual_seed_low = INT_MAX, actual_seed_high = INT_MIN;
                    int actual_adv_low = INT_MAX, actual_adv_high = INT_MIN;
                    int actual_index_low = INT_MAX, actual_index_high = INT_MIN;
                    for (const auto& point : actual_window) {
                        actual_seed_low = std::min(actual_seed_low, point.seed);
                        actual_seed_high = std::max(actual_seed_high, point.seed);
                        actual_adv_low = std::min(actual_adv_low, point.adv);
                        actual_adv_high = std::max(actual_adv_high, point.adv);
                        actual_index_low = std::min(actual_index_low, point.index);
                        actual_index_high = std::max(actual_index_high, point.index);
                    }
                    if (actual_adv_high - actual_adv_low > common_adv_span_limit_) continue;
                    const int adv_span = actual_adv_high - actual_adv_low;
                    const int seed_span = actual_seed_high - actual_seed_low;
                    const bool better = !found || coverage > best_coverage
                        || (coverage == best_coverage && (adv_span < best_adv_span
                        || (adv_span == best_adv_span && (seed_span < best_seed_span
                        || (seed_span == best_seed_span && actual_seed_low > best_seed_low)))));
                    if (better) {
                        found = true; best_coverage = coverage; best_adv_span = adv_span; best_seed_span = seed_span;
                        best_seed_low = actual_seed_low; best_seed_high = actual_seed_high;
                        best_adv_low = actual_adv_low; best_adv_high = actual_adv_high;
                        best_index_low = actual_index_low; best_index_high = actual_index_high;
                    }
                }
            }
        }
        if (!found) { common_usable_ = 0; return; }
        common_best_coverage_ = best_coverage;
        common_best_seed_low_ = best_seed_low; common_best_seed_high_ = best_seed_high;
        common_best_adv_low_ = best_adv_low; common_best_adv_high_ = best_adv_high;
        common_best_seed_span_ = best_seed_span; common_best_adv_span_ = best_adv_span;
        common_index_low_ = best_index_low; common_index_high_ = best_index_high;
        common_envelope_adv_low_ = best_adv_low; common_envelope_adv_high_ = best_adv_high;
        common_usable_ = common_rank_enabled_ && best_coverage >= 3 && best_coverage * 2 > static_cast<int>(common_rounds_.size());
    }
public:
    explicit Vote(std::function<int(int,int)> seed_value):seed_value_(std::move(seed_value)){reset();}
    int set_config(const Args&a){phase_half_=std::clamp(i32(a[0]),1,157);phase_slots_=phase_half_*2+1;ring_half_=std::clamp(i32(a[2]),0,6);ring_slots_=ring_half_*2+1;period_=i32(a[4]);frame_window_=i32(a[5]);seed_window_=i32(a[6]);seed_half_=std::clamp(i32(a[7]),1,20);seed_slots_=seed_half_*2+1;stop_lead_=i32(a[9]);stable_rounds_=i32(a[10]);return 1;}
    int reset(){phase_.assign(phase_slots_,0);ring_.assign(ring_slots_,0);seed_.assign(seed_slots_,0);joint_keys_.clear();joint_votes_.clear();frame_samples_.clear();seed_samples_.clear();ring_samples_.clear();stable_count_=0;last_best_slot_=-1;stop_flag_=stop_reason_=truth_streak_=0;phase_peak_=phase_lead_=0;phase_peak_slot_=-1;true_frame_=ring_mode_=seed_center_=joint_lead_=0;common_current_.clear();common_submitted_=0;if(!common_strict_)common_reset();return 1;}
    int reset_seed_calibration(){seed_calibration_.clear();seed_calibration_target_=seed_calibration_votes_=0;return 1;}
    int vote_candidate(const Args&a){int sr=i32(a[0]),fr=i32(a[1]),sc=i32(a[2]),fc=i32(a[3]),same=i32(a[4]),tv=i32(a[5]);int phase=phase_absolute(fr,fc,tv),ps=phase+phase_half_;if(ps>=0&&ps<phase_slots_)phase_[ps]++;int absolute=fr+fc,ring=signed_round(absolute,period_),rs=ring+ring_half_;if(tv!=1||period_<=0)rs=ring_half_;if(rs>=0&&rs<ring_slots_)ring_[rs]++;int ss=sr+sc+seed_half_;bool seed_valid=ss>=0&&ss<seed_slots_;if(seed_valid)seed_[ss]++;if(ps>=0&&ps<phase_slots_){int key=same?ps:(seed_valid?ss*phase_slots_+ps:-1);if(key>=0){auto it=std::find(joint_keys_.begin(),joint_keys_.end(),key);if(it==joint_keys_.end()){if(joint_keys_.size()<256){joint_keys_.push_back(key);joint_votes_.push_back(1);}}else joint_votes_[it-joint_keys_.begin()]++;}}return 1;}
    int decide(const Args&a){int tv=i32(a[0]),fc=i32(a[1]),sc=i32(a[2]);auto [slot,peak,peak_distance]=best_slot(phase_,phase_half_,frame_window_);(void)peak_distance;if(slot<0)return 0;phase_peak_slot_=slot;phase_peak_=peak;phase_lead_=peak;int second=0;for(size_t i=0;i<phase_.size();++i)if(phase_[i]&&abs_value(int(i)-slot)>frame_window_){int total=0;for(int j=std::max<int>(0,int(i)-frame_window_);j<std::min<int>(phase_.size(),int(i)+frame_window_+1);++j)total+=phase_[j];second=std::max(second,total);}phase_lead_=peak-second;auto [ring_slot,ring_stack,ring_distance]=best_slot(ring_,ring_half_,0);(void)ring_stack;(void)ring_distance;ring_mode_=ring_slot>=0?ring_slot-ring_half_:0;if(frame_samples_.size()){auto p=cluster(frame_samples_,frame_window_,true);sample_mean_=p.first;frame_window_=p.second;}if(seed_samples_.size()){auto p=cluster(seed_samples_,seed_window_,false);seed_sample_mean_=p.first;seed_window_=p.second;}if(ring_samples_.size())ring_sample_mean_=cluster(ring_samples_,2,false).first;seed_center_=seed_sample_mean_-sc;true_frame_=(tv&&period_>0&&ring_samples_.size()>=2?ring_sample_mean_:ring_mode_)*period_+slot-phase_half_-fc;if(!(tv&&period_>0))true_frame_=sample_mean_;if(joint_votes_.empty())joint_lead_=0;else{auto sorted=joint_votes_;std::sort(sorted.begin(),sorted.end());joint_lead_=sorted.back()-(sorted.size()>1?sorted[sorted.size()-2]:0);}return 1;}
    int update_stop(){if(truth_streak_>=2){stop_reason_=stop_flag_=1;return 1;}int rounds=std::clamp(signed_round(frame_window_,2),2,4);int denominator=phase_peak_*2-phase_lead_;int ratio=phase_peak_&&denominator>0?phase_peak_*100/denominator:0;if(phase_peak_slot_==last_best_slot_&&ratio>=70)stable_count_++;else{stable_count_=1;last_best_slot_=phase_peak_slot_;}if(stable_count_>=rounds){stop_reason_=stop_flag_=2;return 1;}stop_flag_=0;return 0;}
    int remember_truth(const Args&a){int truth=i32(a[0]),distance=i32(a[1]);truth_streak_=truth&&distance<=frame_window_?truth_streak_+1:(truth?1:0);return 1;}
    int set_frame_window(const Args&a){frame_samples_.push_back(phase_absolute(i32(a[0]),i32(a[1]),i32(a[2])));if(frame_samples_.size()>6)frame_samples_.erase(frame_samples_.begin());if(frame_samples_.size()<2){sample_mean_=0;frame_window_=2;}else{auto p=cluster(frame_samples_,frame_window_,true);sample_mean_=p.first;frame_window_=p.second;}return 1;}
    int set_seed_window(const Args&a){seed_samples_.push_back(i32(a[0])+i32(a[1]));if(seed_samples_.size()>6)seed_samples_.erase(seed_samples_.begin());if(seed_samples_.size()<2){seed_sample_mean_=0;seed_window_=2;}else{auto p=cluster(seed_samples_,seed_window_,false);seed_sample_mean_=p.first;seed_window_=p.second;}return 1;}
    int set_seed_calibration(const Args&a){seed_calibration_.push_back(i32(a[0])+i32(a[1]));if(seed_calibration_.size()>12)seed_calibration_.erase(seed_calibration_.begin());std::map<int,int> counts;for(int value:seed_calibration_)counts[value]++;int best=0,best_count=-1;for(const auto&[value,count]:counts)if(count>best_count||(count==best_count&&(abs_value(value-seed_sample_mean_)<abs_value(best-seed_sample_mean_)||(abs_value(value-seed_sample_mean_)==abs_value(best-seed_sample_mean_)&&abs_value(value-seed_calibration_target_)<abs_value(best-seed_calibration_target_))))){best=value;best_count=count;}seed_calibration_target_=best;seed_calibration_votes_=best_count;return 1;}
    int set_ring_window(const Args&a){int raw=i32(a[0]),cum=i32(a[1]),tv=i32(a[2]);if(tv&&period_>0){ring_samples_.push_back(signed_round(raw+cum,period_));if(ring_samples_.size()>6)ring_samples_.erase(ring_samples_.begin());auto p=cluster(ring_samples_,2,false);ring_sample_mean_=p.first;ring_window_=p.second;}return 1;}
    int candidate_stack(const Args&a)const{int slot=phase_absolute(i32(a[0]),i32(a[1]),i32(a[2]))+phase_half_;if(slot<0||slot>=phase_slots_)return 0;int total=0;for(int i=std::max(0,slot-frame_window_);i<std::min(phase_slots_,slot+frame_window_+1);++i)total+=phase_[i];return total;}
    int candidate_outlier(const Args&a)const{return int(frame_samples_.size()>=2&&phase_peak_>1&&abs_value(phase_absolute(i32(a[0]),i32(a[1]),i32(a[2]))-sample_mean_)>frame_window_*3);}
    int seed_outlier(const Args&a)const{return int(seed_samples_.size()>=2&&abs_value(i32(a[0])+i32(a[1])-seed_sample_mean_)>seed_window_*3);}
    int tv_outlier(const Args&a)const{return int(i32(a[2])&&period_>0&&ring_samples_.size()>=2&&abs_value(signed_round(i32(a[0])+i32(a[1]),period_)-ring_sample_mean_)>ring_window_*3);}
    int common_reset(){common_rounds_.clear();common_current_.clear();common_bad_=common_submitted_=common_usable_=common_ambiguous_=common_best_coverage_=0;return 1;}
    int common_start(){if(common_enabled_){common_current_.clear();common_bad_=common_submitted_=0;}return 1;}
    int common_set_strict(const Args&a){common_enabled_=i32(a[0])==1;common_strict_=common_enabled_;if(!common_enabled_)common_reset();return 1;}
    int common_collect_pair_cb(const Args&a){return common_collect_pair(i32(a[0]),i32(a[1]),i32(a[2]));}
    int common_collect_cb(const Args&a){if(!common_enabled_||!seed_value_)return 0;int game=i32(a[0]),index=i32(a[1])+i32(a[2]),adv=i32(a[3])+i32(a[4]),platform=i32(a[5]);int max=seed_value_(game,-1);if(index<0||index>max){common_bad_=1;return 0;}return common_collect_pair(seed_value_(game,index)+platform,adv,index);}
    int common_submit(){if(!common_enabled_){common_current_.clear();return 0;}if(common_submitted_)return 0;common_submitted_=1;if(common_bad_||common_current_.empty()){common_usable_=0;return 0;}if(std::find(common_rounds_.begin(),common_rounds_.end(),common_current_)!=common_rounds_.end())return 0;common_rounds_.push_back(common_current_);recompute_common();return 1;}
    int common_select()const{if(!common_enabled_||common_bad_||common_current_.empty())return -1;if(common_current_.size()==1)return 0;if(!common_usable_)return -1;int match=-1;for(size_t i=0;i<common_current_.size();++i){const auto&p=common_current_[i];if(p[0]>=common_best_seed_low_&&p[0]<=common_best_seed_high_&&p[1]>=common_best_adv_low_&&p[1]<=common_best_adv_high_){if(match>=0)return -1;match=int(i);}}return match;}
    int common_predict(const Args&a)const{return common_enabled_&&common_usable_&&!common_bad_?trunc_div(common_best_adv_low_+common_best_adv_high_,2)-i32(a[1]):i32(a[0])-i32(a[1]);}
    int common_index(const Args&a)const{int slot=i32(a[0]);return slot>=0&&slot<static_cast<int>(common_current_.size())?common_current_[slot][2]:-1;}
    int common_adv(const Args&a)const{int slot=i32(a[0]);return slot>=0&&slot<static_cast<int>(common_current_.size())?common_current_[slot][1]:-1;}
    int common_distance(const Args&a)const{if(!common_enabled_||!common_usable_||common_bad_)return 0;int index=i32(a[0]),adv=i32(a[1]),dx=std::max({common_index_low_-index,0,index-common_index_high_}),dy=std::max({common_envelope_adv_low_-adv,0,adv-common_envelope_adv_high_});return candidate_mse(dx,dy,i32(a[2]),i32(a[3]));}
    int getter(const std::string&name)const{if(name=="投票取停糖原因")return stop_reason_;if(name=="投票取帧中心")return sample_mean_;if(name=="投票取剩余帧中心")return period_>0?sample_mean_%period_:sample_mean_;if(name=="投票取动态窗"||name=="投票取剩余帧动态窗")return frame_window_;if(name=="投票取剩余帧样本数")return int(frame_samples_.size());if(name=="投票取Seed动态窗")return seed_window_;if(name=="投票取Seed样本数")return int(seed_samples_.size());if(name=="投票取圈动态窗"||name=="投票取TV帧动态窗")return ring_window_;if(name=="投票取TV帧中心")return ring_sample_mean_;if(name=="投票取TV帧样本数")return int(ring_samples_.size());if(name=="投票取真帧")return true_frame_;if(name=="投票取帧领先")return phase_lead_;if(name=="投票取帧最高堆")return phase_peak_;if(name=="投票取稳定计数")return stable_count_;if(name=="投票取Seed中心")return seed_center_;if(name=="投票取Seed绝对中心")return seed_sample_mean_;if(name=="投票取Seed校准目标")return seed_calibration_target_;if(name=="投票取Seed校准目标票数")return seed_calibration_votes_;if(name=="投票取Seed校准样本数")return int(seed_calibration_.size());if(name=="投票取联合领先")return joint_lead_;return 0;}
    ScriptCallbacks callbacks(){ScriptCallbacks out;add_callback(out,"投票设置配置",11,[this](const Args&a){return int_json(set_config(a));});add_callback(out,"投票重置",0,[this](const Args&){return int_json(reset());});add_callback(out,"投票重置Seed校准",0,[this](const Args&){return int_json(reset_seed_calibration());});add_callback(out,"投票投候选",7,[this](const Args&a){return int_json(vote_candidate(a));});add_callback(out,"投票决策",3,[this](const Args&a){return int_json(decide(a));});add_callback(out,"投票更新停糖",0,[this](const Args&){return int_json(update_stop());});add_callback(out,"投票记真值解",2,[this](const Args&a){return int_json(remember_truth(a));});add_callback(out,"算相位绝对",3,[this](const Args&a){return int_json(phase_absolute(i32(a[0]),i32(a[1]),i32(a[2])));});add_callback(out,"投票查候选票堆",3,[this](const Args&a){return int_json(candidate_stack(a));});add_callback(out,"投票候选是否离群",3,[this](const Args&a){return int_json(candidate_outlier(a));});add_callback(out,"投票TV帧候选是否离群",3,[this](const Args&a){return int_json(tv_outlier(a));});add_callback(out,"投票设置帧窗",3,[this](const Args&a){return int_json(set_frame_window(a));});add_callback(out,"投票设置Seed窗",2,[this](const Args&a){return int_json(set_seed_window(a));});add_callback(out,"投票设置Seed校准样本",2,[this](const Args&a){return int_json(set_seed_calibration(a));});add_callback(out,"投票Seed候选是否离群",2,[this](const Args&a){return int_json(seed_outlier(a));});add_callback(out,"投票设置圈窗",3,[this](const Args&a){return int_json(set_ring_window(a));});add_callback(out,"投票设置TV帧窗",3,[this](const Args&a){return int_json(set_ring_window(a));});add_callback(out,"投票打印直方图",1,[](const Args&){return int_json(1);});add_callback(out,"共同区重置",0,[this](const Args&){return int_json(common_reset());});add_callback(out,"共同区开始扫描",0,[this](const Args&){return int_json(common_start());});add_callback(out,"共同区设置严格模式",1,[this](const Args&a){return int_json(common_set_strict(a));});add_callback(out,"共同区选择本轮配对",0,[this](const Args&){return int_json(common_select());});add_callback(out,"共同区取本轮索引",1,[this](const Args&a){return int_json(common_index(a));});add_callback(out,"共同区取本轮ADV",1,[this](const Args&a){return int_json(common_adv(a));});add_callback(out,"共同区预测ADV",2,[this](const Args&a){return int_json(common_predict(a));});add_callback(out,"共同区收集",6,[this](const Args&a){return int_json(common_collect_cb(a));});add_callback(out,"共同区收集配对",3,[this](const Args&a){return int_json(common_collect_pair_cb(a));});add_callback(out,"共同区提交",0,[this](const Args&){return int_json(common_submit());});add_callback(out,"共同区重算",0,[this](const Args&){recompute_common();return int_json(1);});add_callback(out,"共同区排序",1,[](const Args&){return int_json(1);});add_callback(out,"共同区记录解释包络",0,[](const Args&){return int_json(1);});add_callback(out,"共同区评价矩形",0,[](const Args&){return int_json(1);});add_callback(out,"共同区记录最优窗口",0,[](const Args&){return int_json(1);});add_callback(out,"共同区候选加权距离",4,[this](const Args&a){return int_json(common_distance(a));});add_callback(out,"共同区打印",0,[](const Args&){return int_json(1);});for(const std::string name:{"投票取停糖原因","投票取帧中心","投票取剩余帧中心","投票取动态窗","投票取剩余帧动态窗","投票取剩余帧样本数","投票取Seed动态窗","投票取Seed样本数","投票取圈动态窗","投票取TV帧中心","投票取TV帧动态窗","投票取TV帧样本数","投票取真帧","投票取帧领先","投票取帧最高堆","投票取稳定计数","投票取Seed中心","投票取Seed绝对中心","投票取Seed校准目标","投票取Seed校准目标票数","投票取Seed校准样本数","投票取联合领先"})add_callback(out,name,0,[this,name](const Args&){return int_json(getter(name));});return out;}
};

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
    (void)cancelled;
    ScriptCallbacks out;
    auto merge_owned=[&out](const auto& owner,const ScriptCallbacks& values) {
        for (const auto& [name,callback] : values) out[name]=[owner,callback](const Json& input){return callback(input);};
    };
    const auto tables=table_extern_functions(root);
    auto seed_value=[tables](int game,int index) {
        try {
            const auto name=index<0?"取Seed最大索引":"取MS";
            return i32(tables.at(name)(index<0?Json::array({Json(game)}):Json::array({Json(game),Json(index)})));
        } catch (...) { return -1; }
    };
    auto vote=std::make_shared<Vote>(seed_value);
    merge_owned(vote,vote->callbacks());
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
    // Stateless flow helpers are deliberately registered here so a generated
    // project never falls through to a Python module for a simple decision.
    add_callback(out,"是否狩猎地带",1,[](const Args&a){const int location=i32(a[0]);return int_json(location==54||location==55||location==56||location==57);});
    add_callback(out,"目标获取是否支持",3,[](const Args&a){const int species=i32(a[0]),method=i32(a[1]),location=i32(a[2]);static const std::set<int> targets{1,4,7,24,35,63,97,101,106,107,123,127,129,131,133,137,138,140,142,143,144,145,146,147,150,175,243,244,245,249,250,386};return int_json(location>=54&&location<=57||targets.contains(species)||std::set<int>{101,102,103,201,202,203}.contains(method));});
    return out;
}
}

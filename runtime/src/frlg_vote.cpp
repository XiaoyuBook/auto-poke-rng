// Frozen FRLG vote/common-region compatibility. Standard containers provide
// sorting and windows; Boost integers and the audited compute callbacks own
// arithmetic. Only those compute functions deliberately apply int32 wrapping.
#include "frlg_vote.hpp"
#include "ecs_value.hpp"
#include <algorithm>
#include <array>
#include <map>
#include <set>
#include <tuple>

namespace poke::frlg {
namespace {
using N = ecs::Integer;
N number(const Json& value) { return ecs::integer(value); }
N absn(N value) { return value < 0 ? -value : value; }
N maxn(N left, N right) { return left > right ? left : right; }
N minn(N left, N right) { return left < right ? left : right; }
N clamp(N value, N low, N high) { return maxn(low, minn(value, high)); }
Json integer(const N& value) { return ecs::integer_value(value); }
size_t slice_index(N index, size_t count) {
    if (index < 0) index += count;
    return clamp(index, 0, N(count)).convert_to<size_t>();
}
N slice_sum(const Json& values, N first, N last) {
    N total = 0;
    const auto end = slice_index(last, values.size());
    for (size_t i = slice_index(first, values.size()); i < end; ++i) total += number(values[i]);
    return total;
}
size_t index_of(const Json& values, N index) {
    if (index < 0) index += values.size();
    if (index < 0 || index >= values.size()) throw Error("IndexError", "list index out of range");
    return index.convert_to<size_t>();
}
const std::array<const char*, 5> provisional{"phase_table", "ring_table", "seed_table", "joint_keys", "joint_votes"};
const std::map<std::string, std::string> getters{
    {"投票取停糖原因","stop_reason"},{"投票取帧中心","sample_mean"},{"投票取动态窗","frame_vote_window"},
    {"投票取剩余帧动态窗","frame_vote_window"},{"投票取Seed动态窗","seed_vote_window"},
    {"投票取TV帧中心","ring_sample_mean"},{"投票取真帧","true_frame"},{"投票取帧领先","phase_lead"},
    {"投票取帧最高堆","phase_peak"},{"投票取稳定计数","stable_count"},{"投票取Seed中心","seed_center"},
    {"投票取Seed绝对中心","seed_sample_mean"},{"投票取Seed校准目标","seed_calibration_target"},
    {"投票取Seed校准目标票数","seed_calibration_target_votes"},{"投票取联合领先","joint_lead"}};
const std::map<std::string, std::string> counts{
    {"投票取剩余帧样本数","frame_samples"},{"投票取Seed样本数","seed_samples"},
    {"投票取TV帧样本数","ring_samples"},{"投票取Seed校准样本数","seed_calibration_samples"}};
}
struct VoteSession::Impl {
    Json state = {
        {"phase_half",40},{"phase_slots",81},{"ring_half",0},{"ring_slots",1},{"period",0},
        {"frame_vote_window",2},{"seed_vote_window",1},{"seed_half",20},{"seed_slots",41},
        {"stop_lead_threshold",4},{"stop_stable_rounds",3},{"sample_mean",0},{"seed_sample_mean",0},{"ring_sample_mean",0},
        {"phase_peak",0},{"phase_lead",0},{"phase_peak_slot",-1},{"true_frame",0},{"ring_mode",0},{"seed_center",0},{"joint_lead",0},
        {"stable_count",0},{"last_best_slot",-1},{"stop_flag",0},{"stop_reason",0},{"truth_streak",0},
        {"seed_calibration_target",0},{"seed_calibration_target_votes",0},{"common_enabled",0},{"common_strict",0},
        {"common_bad_round",0},{"common_submitted",0},{"common_usable",0},{"common_ambiguous",0},
        {"common_best_seed_low",0},{"common_best_seed_high",0},{"common_best_adv_low",0},{"common_best_adv_high",0},
        {"common_best_coverage",0},{"common_best_seed_span",0},{"common_best_adv_span",0},
        {"common_envelope_index_low",0},{"common_envelope_index_high",0},{"common_envelope_adv_low",0},{"common_envelope_adv_high",0},
        {"common_seed_span_limit",100},{"common_adv_span_limit",30},{"common_rank_enabled",1}};
    ScriptCallbacks tables, compute = compute_extern_functions();
    bool has_seed;
    explicit Impl(ScriptCallbacks values, bool present) : tables(std::move(values)), has_seed(present) {
        for (const auto* key : {"seed_calibration_samples","common_rounds","common_current"}) state[key] = Json::array();
        reset();
    }
    N n(const std::string& key) const { return number(state.at(key)); }
    void set(const std::string& key, const N& value) { state[key] = integer(value); }
    N round(const N& numerator, const N& denominator) const {
        return number(compute.at("带符号整除四舍五入")(Json::array({integer(numerator), integer(denominator)})));
    }
    N mse(const N& dx, const N& dy, const N& wx, const N& wy) const {
        return number(compute.at("候选MSE评分")(Json::array({integer(dx),integer(dy),integer(wx),integer(wy)})));
    }
    void common_reset() {
        state["common_rounds"] = state["common_current"] = Json::array();
        for (const auto* key : {"common_bad_round","common_submitted","common_usable","common_ambiguous","common_best_coverage"}) set(key, 0);
    }
    void reset() {
        for (const auto* axis : {"phase","ring","seed"}) state[std::string(axis)+"_table"] = std::vector<int>(n(std::string(axis)+"_slots").convert_to<size_t>(), 0);
        for (const auto* key : {"joint_keys","joint_votes","frame_samples","seed_samples","ring_samples","common_current"}) state[key] = Json::array();
        for (const auto* key : {"stable_count","stop_flag","stop_reason","truth_streak","phase_peak","phase_lead","true_frame","ring_mode","seed_center","joint_lead","common_submitted"}) set(key, 0);
        set("last_best_slot", -1); set("phase_peak_slot", -1);
        if (!n("common_strict")) common_reset();
    }
    N phase(const N& raw, const N& cumulative, const N& tv) const {
        const N absolute = raw + cumulative;
        if (tv == 1 && n("period") > 0) {
            const N remainder = absolute - round(absolute, n("period")) * n("period");
            return remainder == -n("phase_half") ? n("phase_half") : remainder;
        }
        return absolute;
    }
    std::pair<N,N> cluster(const Json& samples, const N& previous, bool frame = false) const {
        if (samples.size() < 2) return {0,2};
        const N radius = maxn(frame ? 3 : 2, previous);
        int best_count = -1; N best_sum = 0, best_kernel = 0;
        for (const auto& item : samples) {
            const N kernel = number(item); int count = 0; N sum = 0;
            for (const auto& entry : samples) if (absn(number(entry) - kernel) <= radius) { ++count; sum += number(entry); }
            if (count > best_count || (count == best_count && absn(kernel) < absn(best_kernel))) { best_count=count; best_sum=sum; best_kernel=kernel; }
        }
        const N centre = round(best_sum, best_count); N spread = 2;
        for (const auto& entry : samples) if (absn(number(entry)-best_kernel) <= radius) spread = maxn(spread, absn(number(entry)-centre));
        return {centre, minn(10,spread)};
    }
    void append(const std::string& key, const N& value, size_t limit) {
        auto& values = state.at(key); values.push_back(integer(value));
        if (values.size() > limit) values.erase(values.begin());
    }
    void cluster_into(const std::string& samples, const std::string& centre, const std::string& window, bool frame = false) {
        const auto value = cluster(state.at(samples), n(window), frame); set(centre,value.first); set(window,value.second);
    }
    std::pair<N,N> best_slot(const Json& values, const N& half, const N& window) const {
        N best = -1, stack = 0, distance = 2147483647;
        for (size_t i = 0; i < values.size(); ++i) if (number(values[i]) > 0) {
            const N total = slice_sum(values, maxn(0,N(i)-window), minn(N(values.size()), N(i)+window+1));
            const N d = absn(N(i)-half);
            if (total > stack || (total == stack && d < distance)) { best=i; stack=total; distance=d; }
        }
        return {best,stack};
    }
    N vote(const std::vector<N>& a) {
        const N slot = phase(a[1],a[3],a[5]) + n("phase_half");
        const bool valid = slot >= 0 && slot < n("phase_slots");
        auto increment = [&](const char* key, const N& i) { auto& values=state.at(key); const auto index=index_of(values,i); values[index]=integer(number(values[index])+1); };
        if (valid) increment("phase_table",slot);
        const N ring = (a[5] == 1 && n("period") > 0) ? round(a[1]+a[3],n("period")) : N(0);
        const N ring_slot = ring+n("ring_half");
        if (ring_slot >= 0 && ring_slot < n("ring_slots")) increment("ring_table",ring_slot);
        const N seed_slot = a[0]+a[2]+n("seed_half");
        const bool seed_valid = seed_slot >= 0 && seed_slot < n("seed_slots");
        if (seed_valid) increment("seed_table",seed_slot);
        if (valid) {
            const N key = a[4] != 0 ? slot : seed_valid ? N(seed_slot*n("phase_slots")+slot) : N(-1);
            if (key >= 0) {
                auto& keys=state.at("joint_keys");auto& votes=state.at("joint_votes");size_t index=0;
                for (;index<keys.size();++index) if(number(keys[index])==key)break;
                if(index<keys.size()) votes[index]=integer(number(votes[index])+1);
                else if(keys.size()<256){keys.push_back(integer(key));votes.push_back(1);}
            }
        }
        return 1;
    }
    N decide(const std::vector<N>& a) {
        const auto [slot,peak]=best_slot(state.at("phase_table"),n("phase_half"),n("frame_vote_window"));
        if(slot<0)return 0;
        set("phase_peak_slot",slot);set("phase_peak",peak);set("phase_lead",peak);N second=0;
        const auto& phases=state.at("phase_table");const N window=n("frame_vote_window");
        for(size_t i=0;i<phases.size();++i)if(number(phases[i])!=0&&absn(N(i)-slot)>window)
            second=maxn(second,slice_sum(phases,maxn(0,N(i)-window),minn(N(phases.size()),N(i)+window+1)));
        set("phase_lead",peak-second);
        const auto ring=best_slot(state.at("ring_table"),n("ring_half"),0).first;set("ring_mode",ring>=0?N(ring-n("ring_half")):N(0));
        if(!state.at("frame_samples").empty())cluster_into("frame_samples","sample_mean","frame_vote_window",true);
        if(!state.at("seed_samples").empty())cluster_into("seed_samples","seed_sample_mean","seed_vote_window");
        if(!state.at("ring_samples").empty())set("ring_sample_mean",cluster(state.at("ring_samples"),2).first);
        set("seed_center",n("seed_sample_mean")-a[2]);
        set("true_frame",a[0]!=0&&n("period")>0 ? N((state.at("ring_samples").size()>=2?n("ring_sample_mean"):n("ring_mode"))*n("period")+slot-n("phase_half")-a[1]) : n("sample_mean"));
        std::vector<N> votes;for(const auto& value:state.at("joint_votes"))votes.push_back(number(value));std::sort(votes.begin(),votes.end());
        set("joint_lead",(votes.empty()?N(0):votes.back())-(votes.size()>1?votes[votes.size()-2]:N(0)));return 1;
    }
    N update_stop() {
        if(n("truth_streak")>=2){set("stop_reason",1);set("stop_flag",1);return 1;}
        const N rounds=clamp(round(n("frame_vote_window"),2),2,4),denominator=n("phase_peak")*2-n("phase_lead");
        const N ratio=n("phase_peak")!=0&&denominator>0?N(n("phase_peak")*100/denominator):N(0);
        if(n("phase_peak_slot")==n("last_best_slot")&&ratio>=70)set("stable_count",n("stable_count")+1);
        else{set("stable_count",1);set("last_best_slot",n("phase_peak_slot"));}
        if(n("stable_count")>=rounds){set("stop_reason",2);set("stop_flag",1);return 1;}
        set("stop_flag",0);return 0;
    }
    N common_pair(const N& ms,const N& adv,const N& index) {
        if(!n("common_enabled"))return 0;
        auto& current=state.at("common_current");const Json pair=Json::array({integer(ms),integer(adv),integer(index)});
        if(std::find(current.begin(),current.end(),pair)!=current.end())return 1;
        if(current.size()>=200){set("common_bad_round",1);return 0;}
        current.push_back(pair);
        std::sort(current.begin(),current.end(),[](const auto& left,const auto& right){
            return std::tuple(number(left[0]),number(left[1]),number(left[2]))<std::tuple(number(right[0]),number(right[1]),number(right[2]));
        });return 1;
    }
    void recompute_common() {
        const auto& rounds=state.at("common_rounds");
        if(rounds.empty()){set("common_usable",0);return;}
        struct Point {N seed,adv,index;size_t round;};
        std::vector<Point> points;
        for(size_t round=0;round<rounds.size();++round)for(const auto& p:rounds[round])points.push_back({number(p[0]),number(p[1]),number(p[2]),round});
        std::set<N> starts;for(const auto& point:points)starts.insert(point.seed);
        std::vector<Point> best_window;std::tuple<N,N,N,N> best_key;bool found=false;size_t best_coverage=0;
        for(const auto& low:starts){
            const N high=low+n("common_seed_span_limit");std::vector<Point> y;
            for(const auto& p:points)if(p.seed>=low&&p.seed<=high)y.push_back(p);
            std::stable_sort(y.begin(),y.end(),[](const auto& a,const auto& b){return std::tie(a.adv,a.seed,a.index)<std::tie(b.adv,b.seed,b.index);});
            std::vector<size_t> covered(rounds.size());size_t left=0,coverage=0;
            for(size_t right=0;right<y.size();++right){
                const auto& p=y[right];if(covered[p.round]++==0)++coverage;
                while(left<=right&&p.adv-y[left].adv>n("common_adv_span_limit")&&covered[y[left].round]<=1){
                    if(--covered[y[left].round]==0)--coverage;++left;
                }
                if(!coverage)continue;
                std::vector<Point> x(y.begin()+left,y.begin()+right+1);
                std::stable_sort(x.begin(),x.end(),[](const auto& a,const auto& b){return std::tie(a.seed,a.adv,a.index)<std::tie(b.seed,b.adv,b.index);});
                std::vector<size_t> x_counts(rounds.size());size_t x_left=0,x_coverage=0;
                for(size_t x_right=0;x_right<x.size();++x_right){
                    if(x_counts[x[x_right].round]++==0)++x_coverage;
                    while(x_left<=x_right&&x_coverage==coverage&&x_counts[x[x_left].round]>1){--x_counts[x[x_left].round];++x_left;}
                    if(x_coverage!=coverage)continue;
                    N seed_low=x[x_left].seed,seed_high=seed_low,adv_low=x[x_left].adv,adv_high=adv_low;
                    for(size_t i=x_left;i<=x_right;++i){seed_low=minn(seed_low,x[i].seed);seed_high=maxn(seed_high,x[i].seed);adv_low=minn(adv_low,x[i].adv);adv_high=maxn(adv_high,x[i].adv);}
                    if(adv_high-adv_low>n("common_adv_span_limit"))continue;
                    const auto key=std::tuple<N,N,N,N>(N(x_coverage),adv_low-adv_high,seed_low-seed_high,-seed_low);
                    if(!found||key>best_key){found=true;best_key=key;best_window.assign(x.begin()+x_left,x.begin()+x_right+1);best_coverage=x_coverage;}
                }
            }
        }
        if(!found){set("common_usable",0);return;}
        N seed_low=best_window[0].seed,seed_high=seed_low,adv_low=best_window[0].adv,adv_high=adv_low,index_low=best_window[0].index,index_high=index_low;
        for(const auto& p:best_window){seed_low=minn(seed_low,p.seed);seed_high=maxn(seed_high,p.seed);adv_low=minn(adv_low,p.adv);adv_high=maxn(adv_high,p.adv);index_low=minn(index_low,p.index);index_high=maxn(index_high,p.index);}
        set("common_best_coverage",N(best_coverage));set("common_best_seed_low",seed_low);set("common_best_seed_high",seed_high);
        set("common_best_adv_low",adv_low);set("common_best_adv_high",adv_high);set("common_best_seed_span",seed_high-seed_low);set("common_best_adv_span",adv_high-adv_low);
        set("common_envelope_index_low",index_low);set("common_envelope_index_high",index_high);set("common_envelope_adv_low",adv_low);set("common_envelope_adv_high",adv_high);
        set("common_usable",int(n("common_rank_enabled")!=0&&best_coverage>=3&&best_coverage*2>rounds.size()));
    }
    N common_submit() {
        auto& current=state.at("common_current");auto& rounds=state.at("common_rounds");
        if(!n("common_enabled")){current=Json::array();return 0;}
        if(n("common_submitted"))return 0;set("common_submitted",1);
        if(n("common_bad_round")||current.empty()){set("common_usable",0);return 0;}
        if(std::find(rounds.begin(),rounds.end(),current)!=rounds.end())return 0;
        rounds.push_back(current);recompute_common();return 1;
    }
    N common_select() const {
        const auto& current=state.at("common_current");
        if(!n("common_enabled")||n("common_bad_round")||current.empty())return -1;
        if(current.size()==1)return 0;if(!n("common_usable"))return -1;
        N match=-1;
        for(size_t i=0;i<current.size();++i){const N ms=number(current[i][0]),adv=number(current[i][1]);
            if(ms>=n("common_best_seed_low")&&ms<=n("common_best_seed_high")&&adv>=n("common_best_adv_low")&&adv<=n("common_best_adv_high")){
                if(match>=0)return -1;match=i;
            }
        }return match;
    }
    N call(const std::string& name,const std::vector<N>& a) {
        if(auto field=getters.find(name);field!=getters.end())return n(field->second);
        if(auto field=counts.find(name);field!=counts.end())return N(state.at(field->second).size());
        if(name=="投票取剩余帧中心")return n("period")>0?N((n("sample_mean")%n("period")+n("period"))%n("period")):n("sample_mean");
        if(name=="投票取圈动态窗"||name=="投票取TV帧动态窗")return state.contains("ring_vote_window")?n("ring_vote_window"):N(2);
        if(name=="投票设置配置"){
            set("phase_half",clamp(a[0],1,157));set("phase_slots",n("phase_half")*2+1);
            set("ring_half",clamp(a[2],0,6));set("ring_slots",n("ring_half")*2+1);set("period",a[4]);
            set("frame_vote_window",a[5]);set("seed_vote_window",a[6]);set("seed_half",clamp(a[7],1,20));set("seed_slots",n("seed_half")*2+1);
            set("stop_lead_threshold",a[9]);set("stop_stable_rounds",a[10]);return 1;
        }
        if(name=="投票重置"){reset();return 1;}
        if(name=="投票重置Seed校准"){state["seed_calibration_samples"]=Json::array();set("seed_calibration_target",0);set("seed_calibration_target_votes",0);return 1;}
        if(name=="算相位绝对")return phase(a[0],a[1],a[2]);
        if(name=="投票投候选")return vote(a);
        if(name=="投票决策")return decide(a);
        if(name=="投票更新停糖")return update_stop();
        if(name=="投票记真值解"){set("truth_streak",a[0]!=0&&a[1]<=n("frame_vote_window")?N(n("truth_streak")+1):N(a[0]!=0));return 1;}
        if(name=="投票设置帧窗"){
            append("frame_samples",phase(a[0],a[1],a[2]),6);cluster_into("frame_samples","sample_mean","frame_vote_window",true);return 1;
        }
        if(name=="投票设置Seed窗"){
            append("seed_samples",a[0]+a[1],6);cluster_into("seed_samples","seed_sample_mean","seed_vote_window");return 1;
        }
        if(name=="投票设置Seed校准样本"){
            append("seed_calibration_samples",a[0]+a[1],12);
            std::vector<std::pair<N,int>> values;
            for(const auto& item:state.at("seed_calibration_samples")){
                const N value=number(item);auto found=std::find_if(values.begin(),values.end(),[&](const auto& pair){return pair.first==value;});
                if(found==values.end())values.emplace_back(value,1);else ++found->second;
            }
            bool first=true;std::tuple<N,N,N,N> best_key;N best=0;int best_votes=0;
            for(const auto& [value,count]:values){
                auto key=std::tuple<N,N,N,N>(count,-absn(value-n("seed_sample_mean")),-absn(value-n("seed_calibration_target")),-absn(value));
                if(first||key>best_key){first=false;best_key=key;best=value;best_votes=count;}
            }
            set("seed_calibration_target",best);set("seed_calibration_target_votes",best_votes);return 1;
        }
        if(name=="投票设置圈窗"||name=="投票设置TV帧窗"){
            if(!a[2]||n("period")<=0)return 1;
            append("ring_samples",round(a[0]+a[1],n("period")),6);
            const auto value=cluster(state.at("ring_samples"),2);set("ring_sample_mean",value.first);set("ring_vote_window",value.second);return 1;
        }
        if(name=="投票候选是否离群")return int(state.at("frame_samples").size()>=2&&n("phase_peak")>1&&absn(phase(a[0],a[1],a[2])-n("sample_mean"))>n("frame_vote_window")*3);
        if(name=="投票Seed候选是否离群")return int(state.at("seed_samples").size()>=2&&absn(a[0]+a[1]-n("seed_sample_mean"))>n("seed_vote_window")*3);
        if(name=="投票TV帧候选是否离群")return int(a[2]!=0&&n("period")>0&&state.at("ring_samples").size()>=2&&absn(round(a[0]+a[1],n("period"))-n("ring_sample_mean"))>n("ring_vote_window")*3);
        if(name=="投票查候选票堆"){
            const N slot=phase(a[0],a[1],a[2])+n("phase_half"),window=n("frame_vote_window");
            return slot<0||slot>=n("phase_slots")?N(0):slice_sum(state.at("phase_table"),maxn(0,slot-window),minn(n("phase_slots"),slot+window+1));
        }
        if(name=="共同区重置"){common_reset();return 1;}
        if(name=="共同区设置严格模式"){set("common_enabled",int(a[0]==1));set("common_strict",n("common_enabled"));if(!n("common_enabled"))common_reset();return 1;}
        if(name=="共同区开始扫描"){
            if(n("common_enabled")){state["common_current"]=Json::array();set("common_bad_round",0);set("common_submitted",0);}return 1;
        }
        if(name=="共同区收集配对")return common_pair(a[0],a[1],a[2]);
        if(name=="共同区收集"){
            if(!n("common_enabled")||!has_seed)return 0;
            const N index=a[1]+a[2];
            const N maximum=number(tables.at("取Seed最大索引")(Json::array({integer(a[0])})));
            const N ms=number(tables.at("取MS")(Json::array({integer(a[0]),integer(index)})))+a[5];
            if(index<0||index>maximum){set("common_bad_round",1);return 0;}
            return common_pair(ms,a[3]+a[4],index);
        }
        if(name=="共同区提交")return common_submit();
        if(name=="共同区重算"){recompute_common();return 1;}
        if(name=="共同区选择本轮配对")return common_select();
        if(name=="共同区预测ADV")return n("common_enabled")!=0&&n("common_usable")!=0&&!n("common_bad_round")?N((n("common_best_adv_low")+n("common_best_adv_high"))/2-a[1]):N(a[0]-a[1]);
        if(name=="共同区取本轮索引"||name=="共同区取本轮ADV"){
            const auto& values=state.at("common_current");return number(values[index_of(values,a[0])][name=="共同区取本轮索引"?2:1]);
        }
        if(name=="共同区候选加权距离"){
            if(!n("common_enabled")||!n("common_usable")||n("common_bad_round"))return 0;
            return mse(maxn(0,maxn(n("common_envelope_index_low")-a[0],a[0]-n("common_envelope_index_high"))),
                maxn(0,maxn(n("common_envelope_adv_low")-a[1],a[1]-n("common_envelope_adv_high"))),a[2],a[3]);
        }
        // These six compatibility callbacks are also no-ops in the frozen Python
        // runtime. The actual region calculation is common_submit/recompute_common.
        if(name=="共同区排序"||name=="共同区记录解释包络"||name=="共同区评价矩形"||name=="共同区记录最优窗口"||name=="共同区打印"||name=="投票打印直方图")return 1;
        throw Error("METHOD_NOT_FOUND","Unknown vote callback: "+name);
    }
};
VoteSession::VoteSession(ScriptCallbacks tables,bool has_seed):impl_(std::make_shared<Impl>(std::move(tables),has_seed)){}
ScriptCallbacks VoteSession::callbacks() const {
    ScriptCallbacks result;std::map<std::string,size_t> arities{
        {"共同区重置",0},{"共同区开始扫描",0},{"共同区设置严格模式",1},{"共同区选择本轮配对",0},
        {"共同区取本轮索引",1},{"共同区取本轮ADV",1},{"共同区预测ADV",2},{"共同区收集",6},{"共同区收集配对",3},
        {"共同区提交",0},{"共同区重算",0},{"共同区排序",1},{"共同区记录解释包络",0},{"共同区评价矩形",0},{"共同区记录最优窗口",0},
        {"共同区候选加权距离",4},{"共同区打印",0},{"投票设置配置",11},{"投票重置",0},{"投票重置Seed校准",0},{"投票投候选",7},
        {"投票决策",3},{"投票更新停糖",0},{"投票记真值解",2},{"算相位绝对",3},{"投票查候选票堆",3},{"投票候选是否离群",3},
        {"投票TV帧候选是否离群",3},{"投票设置帧窗",3},{"投票设置Seed窗",2},{"投票设置Seed校准样本",2},{"投票Seed候选是否离群",2},
        {"投票设置圈窗",3},{"投票设置TV帧窗",3},{"投票打印直方图",1},{"投票取剩余帧中心",0},{"投票取圈动态窗",0},{"投票取TV帧动态窗",0}};
    for(const auto& [name,field]:getters)arities[name]=0;for(const auto& [name,field]:counts)arities[name]=0;
    for(const auto& [name,count]:arities)result[name]=[state=impl_,name,count](const Json& values){
        if(!values.is_array()||values.size()!=count)throw Error("INVALID_ARGUMENT","函数 "+name+" 参数数量不正确");
        std::vector<N> args;for(const auto& value:values)args.push_back(number(value));return integer(state->call(name,args));
    };
    return result;
}
Json VoteSession::snapshot() const{return impl_->state;}
Json VoteSession::vote_tables() const {Json result;for(auto key:provisional)result[key]=impl_->state.at(key);return result;}
void VoteSession::restore_vote_tables(const Json& tables){for(auto key:provisional)impl_->state[key]=tables.at(key);}
Json vote_command(const Json& params){
    const std::filesystem::path root(wide(params.at("root")));VoteSession vote(table_extern_functions(root),std::filesystem::is_regular_file(root/L"seed_tables.json"));
    const auto callbacks=vote.callbacks();Json calls=Json::array();
    for(const auto& call:params.at("calls")){
        try{calls.push_back({{"result",callbacks.at(call.at("name").get<std::string>())(call.at("args"))}});}
        catch(const Error& error){calls.push_back({{"error",{{"type",error.code},{"message",error.what()}}}});}
        catch(const ecs::ScriptError& error){calls.push_back({{"error",{{"type",error.type},{"message",error.what()}}}});}
    }
    // Keep integers above JavaScript's exact range lossless in this developer
    // check endpoint. Production ECS callbacks keep their existing value codec.
    auto safe=[](auto&& self,const Json& value)->Json{
        if(value.is_number_integer()) {const auto n=number(value);if(absn(n)>N(9007199254740991LL))return Json{{"integer",n.str()}};}
        if(value.is_array()){Json out=Json::array();for(const auto& item:value)out.push_back(self(self,item));return out;}
        if(value.is_object()){Json out=Json::object();for(const auto& [key,item]:value.items())out[key]=self(self,item);return out;}
        return value;
    };
    return safe(safe,Json{{"calls",calls},{"state",vote.snapshot()}});
}
}

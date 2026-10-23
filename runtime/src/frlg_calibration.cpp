#include "frlg_calibration.hpp"
#include <algorithm>
#include <cmath>
#include <map>
#include <set>
#include <tuple>

namespace poke::frlg {
namespace {
constexpr int phase_evidence_version=2;
void require(bool ok, const std::string& message) { if (!ok) throw Error("INVALID_ARGUMENT", "V2 校准: " + message); }
template<class T> int sign(T x) { return (x > 0) - (x < 0); }
int median(std::vector<int> values) {
    if (values.empty()) return 0;
    std::sort(values.begin(), values.end());
    const size_t m = values.size() / 2;
    return values.size() % 2 ? values[m] : int((int64_t(values[m-1]) + values[m]) / 2);
}
int even(int x) { return x / 2 * 2; }
bool same_frame_group(const CalibrationRequest& a, const CalibrationRequest& b) {
    return a.seed_ms == b.seed_ms && a.f1 == b.f1 && a.tv == b.tv && a.menu == b.menu;
}
bool same_seed_context(const CalibrationRequest& a,const CalibrationRequest& b) {
    return a.f1==b.f1&&a.tv==b.tv&&a.f2==b.f2&&a.menu==b.menu;
}
std::string group_key(CalibrationRequest r, int seed) { r.f2 = 0; return r.key() + "/" + std::to_string(seed); }
struct Sample { int seq, seed, error; bool exact; CalibrationRequest request; std::string id; };
// Full-ADV projection training needs repeated same-circle evidence. Local F2
// probe verification uses phase_response and its separate circle guard below.
std::vector<Sample> same_circle(const std::vector<Sample>& values,const std::vector<Sample>& baseline,bool tv,int period) {
    if(!tv)return values;
    std::map<int,int> counts;for(auto s:baseline)++counts[int(calibration_phase(s.error,period).q)];
    if(counts.empty())return {};
    int chosen=counts.begin()->first,best=0;
    for(auto [q,count]:counts)if(count>best||(count==best&&q==0)){chosen=q;best=count;}
    if(best<2)return {};
    std::vector<Sample> out;for(auto s:values)if(calibration_phase(s.error,period).q==chosen)out.push_back(s);return out;
}
struct Cluster { int centre = 0, span = 0; bool valid = false; };
struct CircleSample { int seq, low, high, phase_bound; bool unique; std::string id; };
// Unwrap around each observed phase, never average across the +/- half boundary.
Cluster cluster(const std::vector<Sample>& samples, bool tv, int period) {
    if (samples.empty()) return {};
    std::vector<int> phases;
    for (const auto& s : samples) phases.push_back(int(tv ? calibration_phase(s.error, period).r : s.error));
    if (!tv) {
        auto [lo, hi] = std::minmax_element(phases.begin(), phases.end());
        return {median(phases), *hi - *lo, true};
    }
    size_t support = 0; std::vector<Cluster> best;
    for (int anchor : phases) {
        std::vector<int> local;
        for (int p : phases) {
            int d = int(calibration_phase(int64_t(p) - anchor, period).r);
            if (std::abs(d) <= 4) local.push_back(anchor + d);
        }
        if (local.size() < support) continue;
        auto [lo, hi] = std::minmax_element(local.begin(), local.end());
        Cluster c{int(calibration_phase(median(local), period).r), *hi - *lo, true};
        if (local.size() > support) { best.clear(); support = local.size(); }
        best.push_back(c);
    }
    auto result = best.front();
    for (const auto& c : best)
        if (even(std::clamp(c.centre,-128,128)) != even(std::clamp(result.centre,-128,128))) result.valid = false;
    if (support * 2 < samples.size()) result.valid = false;
    return result;
}
// F2 identifies a local phase response. Whole-circle occupancy is checked
// separately, with one common observed circle and at most one circle of drift.
// Never unwrap an arbitrary whole-ADV shift into a confirmed F2 response.
std::vector<Sample> phase_samples(const std::vector<Sample>& samples,bool tv,int period) {
    const auto c=cluster(samples,tv,period);if(!c.valid||c.span>4)return {};
    std::vector<Sample> out;
    for(auto s:samples)if(std::abs(tv?calibration_phase(s.error-c.centre,period).r:s.error-c.centre)<=4)out.push_back(s);
    return out;
}
double precise_median(std::vector<int> values) {
    if(values.empty())return 0;
    std::sort(values.begin(),values.end());const size_t m=values.size()/2;
    return values.size()%2?values[m]:(int64_t(values[m-1])+values[m])/2.0;
}
double phase_distance(double value,bool tv,int period) {
    return tv?value-period*std::floor((value+period/2.0)/period):value;
}
struct PhaseResponse {
    bool ready=false, supported=false, circle_comparable=false;
    double residual=0, observed=0, baseline_centre=0, candidate_centre=0;
    bool noise_limited=false, near_improved=false, contrary=false;
};
bool seed_worsened(const std::vector<int>& baseline,const std::vector<int>& candidate) {
    if(baseline.size()<2||candidate.size()<3)return false;
    const int direction=sign(median(baseline));if(!direction)return false;
    int bound=0;for(int e:baseline){if(e&&sign(e)!=direction)return false;bound=std::max(bound,std::abs(e));}
    return std::all_of(candidate.begin(),candidate.end(),[&](int e){return sign(e)==direction&&std::abs(e)>=bound+2;});
}
PhaseResponse phase_response(const std::vector<Sample>& baseline,const std::vector<Sample>& candidate,int delta,bool tv,int period,bool controlled=false) {
    const auto a=phase_samples(baseline,tv,period),b=phase_samples(candidate,tv,period);
    if(a.size()<2||b.empty())return {};
    const auto ac=cluster(a,tv,period),bc=cluster(b,tv,period);
    const auto phases=[&](const std::vector<Sample>& samples,int anchor) {
        std::vector<int> out;
        for(auto s:samples)out.push_back(tv?anchor+int(calibration_phase(s.error-anchor,period).r):s.error);
        return out;
    };
    const auto av=phases(a,ac.centre),bv=phases(b,bc.centre);
    const double centre_a=phase_distance(precise_median(av),tv,period),centre_b=phase_distance(precise_median(bv),tv,period);
    const double observed=phase_distance(centre_b-centre_a,tv,period),residual=phase_distance(observed-delta,tv,period);
    bool comparable=!tv;
    if(tv) {
        std::set<int> aq,bq;std::vector<int> a_circles,b_circles;
        for(auto s:a){const int q=int(calibration_phase(s.error,period).q);aq.insert(q);a_circles.push_back(q);}
        for(auto s:b){const int q=int(calibration_phase(s.error-delta,period).q);bq.insert(q);b_circles.push_back(q);}
        comparable=std::any_of(aq.begin(),aq.end(),[&](int q){return bq.contains(q);})
            &&std::abs(median(a_circles)-median(b_circles))<=1&&*bq.begin()>=*aq.begin()-1&&*bq.rbegin()<=*aq.rbegin()+1;
    }
    const bool small=delta!=0&&std::abs(delta)<=2;
    const int tolerance=small?0:std::abs(delta)<=8?2:4;
    // A two-ADV command is inside the observed +/-1 to +/-2 ADV noise. Even
    // an exact-looking A/B shift cannot train a precise gain from two blocks.
    const bool identifiable=!small||(controlled&&a.size()>=4&&b.size()>=4&&ac.span==0&&bc.span==0);
    const bool supported=identifiable&&std::abs(residual)<=tolerance&&sign(observed)==sign(delta)
        &&std::abs(centre_b)<=std::abs(centre_a)+2;
    const auto max_abs=[](const std::vector<int>& values){int out=0;for(int v:values)out=std::max(out,std::abs(v));return out;};
    const auto min_abs=[](const std::vector<int>& values){int out=100000000;for(int v:values)out=std::min(out,std::abs(v));return out;};
    const bool near_improved=small&&a.size()>=3&&b.size()>=2&&comparable&&max_abs(bv)<=2
        &&std::all_of(av.begin(),av.end(),[&](int v){return sign(v)==sign(centre_a);})
        &&min_abs(av)-max_abs(bv)>=2&&std::abs(centre_a)-std::abs(centre_b)>=2
        &&sign(observed)==sign(delta)&&std::abs(residual)<=2;
    const bool contrary=b.size()>=2&&comparable&&!supported&&(small?
        min_abs(bv)>max_abs(av)+2:
        std::abs(residual)>std::max(tolerance+1,ac.span+bc.span+2)||(sign(observed)==-sign(delta)&&std::abs(observed)>=2));
    return {b.size()>=2,supported,comparable,residual,observed,centre_a,centre_b,small,near_improved,contrary};
}
}
CalibrationPhase calibration_phase(int64_t error, int period) {
    require(period >= 3 && period % 2 == 1, "TV 周期必须是正奇数");
    const int64_t shifted = error + period / 2;
    int64_t q = shifted / period;
    if (shifted < 0 && shifted % period) --q;
    return {q, error - q * period};
}
Json CalibrationRequest::json() const {
    return {{"seed_ms", seed_ms}, {"seed_correction", seed_correction}, {"seed_fine_ms", seed_fine_ms},
        {"f1", f1}, {"tv", tv}, {"f2", f2}, {"menu", menu},
        {"f1_ms", int64_t(f1)*100/6}, {"tv_ms", int64_t(tv)*100/6}, {"f2_ms", int64_t(f2)*100/12}};
}
CalibrationRequest CalibrationRequest::parse(const Json& j) {
    require(j.is_object(), "请求必须为对象");
    CalibrationRequest r;
    r.seed_ms = integer(j, "seed_ms", 1, 1, 21600000);
    r.seed_correction = integer(j, "seed_correction", 0, -100000, 100000);
    r.seed_fine_ms = integer(j, "seed_fine_ms", 0, -10000, 10000);
    r.f1 = integer(j, "f1", 0, 0, 1000000); r.tv = integer(j, "tv", 0, 0, 1000000);
    r.f2 = integer(j, "f2", 0, 0, 2000000);
    require(!j.contains("menu") || j.at("menu").is_boolean(), "menu 必须为布尔值"); r.menu = j.value("menu", false);
    const auto canonical = r.json();
    for (auto key : {"f1_ms", "tv_ms", "f2_ms"})
        require(!j.contains(key) || j.at(key) == canonical.at(key), "请求毫秒换算不一致");
    return r;
}
std::string CalibrationRequest::key() const {
    const auto j = json();
    return Json::array({seed_ms,j.at("f1_ms"),j.at("tv_ms"),j.at("f2_ms"),menu}).dump();
}

struct CalibrationSession::Impl {
    Json config, records = Json::array(), last_decision, probe = nullptr, cooldown = Json::object();
    Json projections = Json::object(), responses = Json::array(), success = nullptr, menu_cost = nullptr;
    Json rejections=Json::array(), seed_trials=Json::array(), phase_trials=Json::array(), phase_diagnostic=nullptr;
    Json f1_trials=Json::array(), parity_diagnostic=nullptr, reachability_prior=nullptr;
    Json tv_trials=Json::array(), tv_diagnostic=nullptr, seed_diagnostic=nullptr;
    int seed_epoch=0;
    CalibrationRequest current, last, incumbent;
    int attempts = 0, last_progress = 0, last_recovery = 0, recovery_failures = 0;
    int budget_base = 0, rebuild_since = -1, verification_until = 0;
    int hold_until = 0, frame_watermark = 0, seed_watermark = 0, model_conflicts = 0;
    int target, target_adv, period, active = -1, initial_seed_ms;
    bool tv, established_near = false, stopped = false;
    std::string state = "OBSERVE";
    std::set<std::string> hold_claims;
    std::set<int> conflict_actions;
    std::map<std::string,int> seed_indices;
    std::string seed_identity(int index) const {
        if(config.contains("seed_values")&&index>=0&&index<int(config.at("seed_values").size())&&config.at("seed_values").at(index).is_string())
            return "seed:"+std::to_string(std::stoul(config.at("seed_values").at(index).get<std::string>(),nullptr,16));
        return "index:"+std::to_string(index);
    }
    explicit Impl(Json c) : config(std::move(c)) {
        require(config.value("controller_version", 2) == 2 && config.value("policy_version", 3) == 3, "控制器或策略版本不支持");
        require(config.value("phase_evidence_version",phase_evidence_version)==phase_evidence_version,"相位证据协议不支持");
        period = integer(config, "tv_adv_per_frame", 313, 3, 10001); calibration_phase(0, period);
        target = integer(config, "target_seed_index", 0, 0, 100000);
        target_adv = integer(config, "target_adv", 0, 0, 100000000);
        if(config.contains("seed_values"))for(int i=0;i<int(config.at("seed_values").size());++i)
            if(config.at("seed_values").at(i).is_string())seed_indices.try_emplace(seed_identity(i),i);
        tv = config.value("tv_enabled", false);
        current = last = incumbent = CalibrationRequest::parse(config.at("initial_request"));
        initial_seed_ms = config.value("seed_base_ms", current.seed_ms);
        require(legal(current), "初始请求超出路线合法范围");
        decide("INITIAL", "原生 V2 已就绪，先观察实际落点", {});
    }
    bool legal(const CalibrationRequest& r) const {
        if(config.contains("seed_times")) {
            const auto& times=config.at("seed_times");const int index=target+r.seed_correction;
            if(!times.is_array()||index<0||index>=int(times.size())||!times.at(index).is_number_integer()||times.at(index).get<int>()<0)return false;
        }
        return r.seed_ms >= config.value("seed_min_ms", 1) && r.seed_ms <= config.value("seed_max_ms", 21600000)
            && r.f1 >= 0 && r.f1 <= config.value("f1_max", 3600) && r.tv >= 0 && r.tv <= config.value("tv_max", 100000)
            && r.f2 >= 0 && r.f2 <= config.value("f2_max", 2000000) && (tv || r.tv == 0);
    }
    void decide(const std::string& action, const std::string& reason, const std::vector<Sample>& evidence) {
        Json ids = Json::array(); for (const auto& s : evidence) ids.push_back(s.id);
        last_decision = {{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",period},{"state",state},
            {"phase_evidence_version",phase_evidence_version},{"evidence_epoch_start",budget_base},
            {"attempts",attempts},{"run_attempts",attempts-budget_base},{"action",action},{"reason",reason},{"evidence_round_ids",ids},
            {"last_executed_request", attempts ? last.json() : Json(nullptr)}, {"next_request",current.json()},
            {"incumbent",incumbent.json()},{"hold_remaining",std::max(0,hold_until-attempts)},
            {"probe_remaining",probe.is_null()?0:std::max(0,probe.value("limit",6)-(attempts-probe.value("start",0)))},
            {"stagnant_attempts",attempts-last_progress},{"projection_models",projections},{"model_conflicts",model_conflicts}};
        if (!records.empty()) {
            const auto& r = records.back();
            last_decision["observation"] = r.at("evidence");
            last_decision["round_id"] = r.at("id");
        }
        last_decision["before_after"] = {{"seed_ms",current.seed_ms-last.seed_ms},{"f1",current.f1-last.f1},
            {"tv",current.tv-last.tv},{"f2",current.f2-last.f2},{"menu_changed",current.menu!=last.menu}};
        last_decision["coverage"] = coverage(current);
        last_decision["target_species_id"]=config.value("target_species_id",0);
        last_decision["seed_trial_memory"]=Json::array();
        for(const auto& trial:seed_trials)if(attempts-trial.at("seq").get<int>()<48)last_decision["seed_trial_memory"].push_back(trial);
        last_decision["f1_trial_memory"]=f1_trials;
        last_decision["tv_trial_memory"]=tv_trials;
        last_decision["seed_search_epoch"]=seed_epoch;
        if(!tv_diagnostic.is_null())last_decision["tv_consideration"]=tv_diagnostic;
        if(!seed_diagnostic.is_null())last_decision["seed_consideration"]=seed_diagnostic;
        last_decision["reachability_prior"]=reachability_prior;
        if(!parity_diagnostic.is_null())last_decision["parity_consideration"]=parity_diagnostic;
        Json excluded=Json::array();
        for(const auto& row:records) {
            std::string why;
            const auto& e=row.at("evidence");
            if(row.at("seq").get<int>()<=budget_base)why="previous_run_not_calibration_evidence";
            else if(row.at("seq").get<int>()<=attempts-24)why="expired_24_attempt_window";
            else if(!e.at("joint_known").get<bool>())why="not_independent_joint_landing";
            else if(e.at("seed_index")!=target)why="different_actual_seed";
            else if(CalibrationRequest::parse(row.at("request")).key()!=current.key())why="other_request_requires_validated_projection";
            if(std::any_of(evidence.begin(),evidence.end(),[&](auto s){return row.at("id")==s.id;}))why.clear();
            if(!why.empty())excluded.push_back({{"round_id",row.at("id")},{"reason",why}});
        }
        last_decision["window_exclusions"]=excluded;
        last_decision["eligible_samples"]=evidence.size();
        if(probe.is_object()&&probe.contains("comparison"))last_decision["probe_comparison"]=probe.at("comparison");
        if(probe.is_object()&&probe.contains("evidence_seed_index"))last_decision["probe_evidence_seed_index"]=probe.at("evidence_seed_index");
        if(!phase_diagnostic.is_null())last_decision["frame_consideration"]=phase_diagnostic;
        if(probe.is_object()) {
            const std::string kind=probe.at("kind");
            const auto a=CalibrationRequest::parse(probe.at("baseline")),b=CalibrationRequest::parse(probe.at("candidate"));
            if(probe.contains("step_plan"))last_decision["frame_step"]=probe.at("step_plan");
            const int seed=probe.value("evidence_seed_index",target);
            const int count=int(kind=="F2"?frames(b,seed,false,probe.at("start"),8).size():0);
            last_decision["verification"]={{"axis",kind},{"evidence_seed_index",seed},{"matching_response_samples",count},
                {"required_response_samples",kind=="F2"?Json(2):Json(nullptr)},{"f2_delta",b.f2-a.f2},
                {"f2_deferred_reason",kind=="F2"?"awaiting_same_seed_response":"another_axis_under_test"}};
            if(kind=="F2"&&probe.contains("f2_evidence")) {
                last_decision["verification"]=probe.at("f2_evidence");
                last_decision["verification"]["matching_response_samples"]=count;
                last_decision["verification"]["required_response_samples"]=2;
            }
            if(kind=="F1"&&probe.contains("f1_evidence"))last_decision["verification"]=probe.at("f1_evidence");
            if(action=="PROBE_WAIT") {
                const auto label=kind.starts_with("SEED")?"Seed":kind.starts_with("TV")?"TV":kind=="MENU"?"菜单":kind;
                std::string suffix=kind=="F2"?"；正在验证 F2 "+std::to_string(b.f2-a.f2)+"，同一实际 Seed 响应 "+std::to_string(count)+"/2（足量后仍须通过响应守卫）":
                    "；正在验证 "+label+"，F2 保持，避免同时改变两轴";
                if(kind=="F2"&&probe.contains("f2_evidence")) {
                    const auto& detail=probe.at("f2_evidence");
                    suffix="；F2 "+std::to_string(b.f2-a.f2)+"：B 共 "+std::to_string(detail.value("all_candidate_unique",0))+" 份独立落点；发起 Seed 响应 "+std::to_string(count)+
                        " 份，目标 Seed 响应 "+std::to_string(detail.value("target_response_samples",0))+" 份；各实际 Seed 分组验收";
                    if(probe.contains("repair"))suffix+="；正在补 A 或验证返回 B，对照数 "+std::to_string(detail.value("control_samples",0))+"，返回数 "+std::to_string(detail.value("return_samples",0));
                }
                if(kind=="F2"&&probe.contains("step_plan"))suffix+="；依据："+probe.at("step_plan").at("basis").get<std::string>();
                if(kind=="F2"&&probe.contains("comparison")&&!probe.at("comparison").value("phase_response",true))suffix+="；响应尚未符合候选步长";
                if(kind=="F1"&&probe.contains("f1_evidence")) {
                    const auto& detail=probe.at("f1_evidence");
                    suffix+="；B 已执行 "+std::to_string(detail.value("candidate_attempts",0))+" 次，目标 Seed "+std::to_string(detail.value("target_seed_samples",0))+
                        " 份，目标圈 "+std::to_string(detail.value("target_circle_samples",0))+" 份；缺口 "+detail.value("missing",std::string());
                }
                last_decision["reason"]=reason+suffix;
            }
            if(kind!="F2"&&!phase_diagnostic.is_null())last_decision["reason"]=last_decision.at("reason").get<std::string>()+
                "；F2 暂缓："+phase_diagnostic.at("reason").get<std::string>();
        }
        if(!parity_diagnostic.is_null()&&(action=="OBSERVE"||action=="RECOVER_HOLD"||action=="COOLDOWN"))
            last_decision["reason"]=last_decision.at("reason").get<std::string>()+"；F1 暂缓："+parity_diagnostic.at("reason").get<std::string>();
        if(action=="OBSERVE"||action=="RECOVER_HOLD"||action=="COOLDOWN") {
            if(tv_diagnostic.is_object()&&tv_diagnostic.contains("reason"))last_decision["reason"]=last_decision.at("reason").get<std::string>()+"；"+tv_diagnostic.at("reason").get<std::string>();
            if(seed_diagnostic.is_object()&&seed_diagnostic.contains("reason"))last_decision["reason"]=last_decision.at("reason").get<std::string>()+"；"+seed_diagnostic.at("reason").get<std::string>();
        }
        last_decision["rejected_actions"]=rejections;
        if(!records.empty())last_decision["sent_waits"]=records.back().value("sent_waits",Json::array());
    }
    Json evidence(const Json& obs) const {
        std::map<std::pair<std::string,int>,std::set<int>> points;
        if (!obs.value("overflow",false) && obs.value("independent_candidates",true)) {
            for (const auto& c : obs.value("candidates",Json::array())) {
                if (!c.is_object() || !c.contains("seed_index") || !c.contains("adv")) continue;
                const int s = integer(c,"seed_index",-1,0,100000), a = integer(c,"adv",-1,0,100000000);
                points[{seed_identity(s),a}].insert(s);
            }
        }
        Json result = {{"confidence","unknown"},{"seed_known",false},{"joint_known",false},
            {"candidate_count",obs.value("candidate_count",int(obs.value("candidates",Json::array()).size()))},
            {"unique_landings",points.size()},{"basis",obs.value("source",std::string("no_reverse"))},
            {"seed_error",nullptr},{"adv_error",nullptr},{"q",nullptr},{"r",nullptr}};
        if (points.empty()) return result;
        const auto identity = points.begin()->first.first;
        if (std::all_of(points.begin(),points.end(),[&](const auto& p){return p.first.first==identity;})) {
            std::set<int> indices;for(const auto& [point,aliases]:points)indices.insert(aliases.begin(),aliases.end());
            const int seed=seed_indices.contains(identity)?seed_indices.at(identity):*indices.begin();
            result["seed_known"]=true;result["seed_identity"]=identity;result["seed_index"]=seed;
            result["seed_index_candidates"]=indices;result["seed_index_known"]=indices.size()==1;
            if(indices.size()==1)result["seed_error"]=*indices.begin()-target;
            result["confidence"]="seed_only";
        } else result["confidence"]="ambiguous";
        if (points.size()==1) {
            const int error = points.begin()->first.second-target_adv;
            result["joint_known"]=true; result["adv"]=points.begin()->first.second; result["adv_error"]=error;
            const auto p=tv?calibration_phase(error,period):CalibrationPhase{0,error};
            result["q"]=p.q; result["r"]=p.r; result["confidence"]="independent_landing";
        }
        // A complete candidate set can bound a circle without identifying an
        // ADV. Keep these bounds distinct from joint_known/q/r throughout.
        if(result.at("seed_known").get<bool>()) {
            int lo=100000000,hi=-100000000,ql=100000000,qh=-100000000,phase_bound=0;
            for(const auto& [point,aliases]:points) {
                const int error=point.second-target_adv;const auto p=tv?calibration_phase(error,period):CalibrationPhase{0,error};
                lo=std::min(lo,error);hi=std::max(hi,error);ql=std::min(ql,int(p.q));qh=std::max(qh,int(p.q));
                phase_bound=std::max(phase_bound,int(std::abs(p.r)));
            }
            result["frame_bounds"]={{"adv_error_min",lo},{"adv_error_max",hi},{"q_min",ql},{"q_max",qh},
                {"phase_abs_max",phase_bound},{"basis","complete_candidate_set"}};
        }
        return result;
    }
    std::vector<Sample> frames(const CalibrationRequest& ref, int seed, bool projected=true, int after=0, size_t limit=6) const {
        std::vector<Sample> out;
        const auto g=group_key(ref,seed);
        const bool allow=projected && projections.value(g,Json::object()).value("validated_actions",0)>=2
            && !projections.value(g,Json::object()).value("suspended",false);
        for (auto it=records.rbegin();it!=records.rend()&&out.size()<limit;++it) {
            const int seq=it->at("seq"); if (seq<=std::max(after,budget_base) || seq<=attempts-24) continue;
            const auto& e=it->at("evidence");
            if (!e.at("joint_known").get<bool>()||e.at("seed_index")!=seed) continue;
            auto r=CalibrationRequest::parse(it->at("request"));
            const bool exact=r.key()==ref.key(); int error=e.at("adv_error");
            if (!exact) {
                const int delta=ref.f2-r.f2;
                if (!allow||!same_frame_group(ref,r)||std::abs(delta)>8||delta%2) continue;
                error+=delta;
                if (tv && std::abs(calibration_phase(error,period).r)>=period/2-8) continue;
            }
            out.push_back({seq,seed,error,exact,r,it->at("id")});
        }
        std::reverse(out.begin(),out.end()); return out;
    }
    // Whole-ADV coarse recovery can use independently resolved non-target Seeds.
    // Keep the exact sent request; never promote seed-only/multiple landings.
    std::vector<Sample> independent_frames(const CalibrationRequest& ref,int after=0,size_t limit=6) const {
        std::vector<Sample> out;
        for(auto it=records.rbegin();it!=records.rend()&&out.size()<limit;++it) {
            const int seq=it->at("seq");const auto& e=it->at("evidence");
            if(seq<=std::max(after,budget_base)||seq<=attempts-24||!e.at("joint_known").get<bool>())continue;
            auto request=CalibrationRequest::parse(it->at("request"));if(request.key()!=ref.key())continue;
            out.push_back({seq,e.at("seed_index"),e.at("adv_error"),true,request,it->at("id")});
        }
        std::reverse(out.begin(),out.end());return out;
    }
    std::vector<CircleSample> circle_samples(const CalibrationRequest& ref,int after=0,size_t limit=8,int seed=-1) const {
        if(seed<0)seed=target;
        std::vector<CircleSample> out;
        for(auto it=records.rbegin();it!=records.rend()&&out.size()<limit;++it) {
            const int seq=it->at("seq");const auto& e=it->at("evidence");
            if(seq<=std::max(after,budget_base)||seq<=attempts-24||!e.contains("frame_bounds")||e.value("seed_identity",std::string())!=seed_identity(seed))continue;
            if(CalibrationRequest::parse(it->at("request")).key()!=ref.key())continue;
            const auto& b=e.at("frame_bounds");
            if(b.at("adv_error_max").get<int>()-b.at("adv_error_min").get<int>()>period/2)continue;
            out.push_back({seq,b.at("q_min"),b.at("q_max"),b.at("phase_abs_max"),e.at("joint_known"),it->at("id")});
        }
        std::reverse(out.begin(),out.end());return out;
    }
    using Cohorts=std::map<int,std::vector<Sample>>;
    Cohorts phase_groups(const CalibrationRequest& ref,int after=0) const {
        Cohorts out;for(auto s:independent_frames(ref,after,24))out[s.seed].push_back(s);return out;
    }
    std::vector<Sample> stable_phases(const std::vector<Sample>& raw,size_t minimum=2) const {
        auto out=phase_samples(raw,tv,period);
        if(out.size()<minimum||out.size()*4<raw.size()*3)return {};
        int latest_outlier=-1;
        for(auto s:raw)if(std::none_of(out.begin(),out.end(),[&](auto p){return p.seq==s.seq;}))latest_outlier=std::max(latest_outlier,s.seq);
        // A new outlier is a possible timing change. Require two subsequent
        // consistent observations rather than hiding it inside a majority.
        if(latest_outlier>=0&&std::count_if(out.begin(),out.end(),[&](auto s){return s.seq>latest_outlier;})<2)return {};
        return out;
    }
    Json sample_json(const std::vector<Sample>& samples) const {
        Json out=Json::array();for(auto s:samples)out.push_back({{"seq",s.seq},{"seed",s.seed},{"error",s.error},{"id",s.id}});return out;
    }
    std::vector<Sample> sample_values(const Json& values,const CalibrationRequest& ref) const {
        std::vector<Sample> out;
        for(const auto& s:values) {
            const int seq=s.at("seq");if(seq<=budget_base||seq<=attempts-24)continue;
            out.push_back({seq,s.at("seed"),s.at("error"),true,ref,s.value("id","attempt-"+std::to_string(seq))});
        }
        return out;
    }
    Cohorts frozen_cohorts(const Json& p,const CalibrationRequest& a) const {
        Cohorts out;
        if(p.contains("baseline_cohorts"))for(const auto& row:p.at("baseline_cohorts"))
            out[row.at("seed")]=sample_values(row.at("samples"),a);
        else for(auto s:sample_values(p.at("evidence"),a))out[s.seed].push_back(s);
        return out;
    }
    Json cohort_report(const Cohorts& groups) const {
        Json out=Json::array();
        for(const auto& [seed,raw]:groups) {
            const auto cluster_samples=phase_samples(raw,tv,period),usable=stable_phases(raw);
            Json excluded=Json::array();for(auto s:raw)if(std::none_of(cluster_samples.begin(),cluster_samples.end(),[&](auto p){return p.seq==s.seq;}))excluded.push_back(s.id);
            out.push_back({{"seed_index",seed},{"raw_unique",raw.size()},{"usable_unique",usable.size()},
                {"phase_outliers",excluded},{"observations",sample_json(raw)},
                {"quality",usable.size()>=2?"stable":raw.size()<2?"insufficient_repeat":"phase_split_or_recent_outlier"}});
        }
        return out;
    }
    bool same_phase(const std::vector<Sample>& a,const std::vector<Sample>& b) const {
        const auto ac=cluster(a,tv,period),bc=cluster(b,tv,period);
        return ac.valid&&bc.valid&&std::abs(tv?calibration_phase(ac.centre-bc.centre,period).r:ac.centre-bc.centre)<=4
            &&phase_response(a,b,0,tv,period).circle_comparable;
    }
    bool coarse_tv(bool recovery=false) {
        if(!tv)return false;
        const auto samples=independent_frames(current,frame_watermark);
        if(samples.size()<2)return false;
        std::vector<int> errors;for(auto s:samples)errors.push_back(s.error);
        const auto [low,high]=std::minmax_element(errors.begin(),errors.end());
        const int centre=median(errors);const auto p=calibration_phase(centre,period);
        if(std::abs(p.q)<3||*high-*low>2*period+128
            ||!std::all_of(errors.begin(),errors.end(),[&](int e){return sign(e)==sign(centre)&&std::abs(e)>2*period;}))return false;
        auto candidate=current;
        const int delta=-sign(centre)*int(std::min<int64_t>(4,std::abs(p.q)));
        candidate.tv+=delta;
        if(candidate.tv<0)return false;
        return tv_budget(candidate,8)&&launch(candidate,"TV_COARSE","独立完整 ADV 反复远离目标，优先有界 TV 粗探测 "+std::to_string(delta)+"；等待整段响应验证",samples,recovery);
    }
    std::vector<Sample> seeds(const CalibrationRequest& ref, int after=0) const {
        std::vector<Sample> out;
        for (auto it=records.rbegin();it!=records.rend()&&out.size()<6;++it) {
            const int seq=it->at("seq"); if (seq<=std::max(after,budget_base)||seq<=attempts-24) continue;
            const auto& e=it->at("evidence"); auto r=CalibrationRequest::parse(it->at("request"));
            if (seq>seed_epoch&&e.at("seed_known").get<bool>()&&e.at("seed_error").is_number_integer()
                &&r.seed_ms==ref.seed_ms&&same_seed_context(r,ref))
                out.push_back({seq,e.at("seed_index"),e.at("seed_error"),true,r,it->at("id")});
        }
        std::reverse(out.begin(),out.end()); return out;
    }
    Json coverage(const CalibrationRequest& r) const {
        int all=0,sk=0,jk=0,near_count=0,q0=0,hits=0;
        for (const auto& row:records) if (row.at("seq").get<int>()>std::max(attempts-24,budget_base) && CalibrationRequest::parse(row.at("request")).key()==r.key()) {
            ++all; const auto& e=row.at("evidence"); sk+=e.at("seed_known").get<bool>(); jk+=e.at("joint_known").get<bool>();
            hits+=row.at("observation").value("target_shiny",false);
            if(e.at("joint_known").get<bool>()&&e.at("seed_index")==target&&e.at("q")==0){++q0;if(std::abs(e.at("adv_error").get<int>())<=2)++near_count;}
        }
        int lower=0,upper=0;Json ranges=Json::array();std::set<std::string> bounded;
        for(auto s:circle_samples(r,0,64)) {
            lower+=s.low==0&&s.high==0;upper+=s.low<=0&&s.high>=0;
            bounded.insert(s.id);
            ranges.push_back({{"round_id",s.id},{"q_min",s.low},{"q_max",s.high},{"unique_adv",s.unique}});
        }
        for(const auto& row:records)if(row.at("seq").get<int>()>std::max(attempts-24,budget_base)&&CalibrationRequest::parse(row.at("request")).key()==r.key()&&!bounded.contains(row.at("id"))) {
            const auto& e=row.at("evidence");
            upper+=!e.at("seed_known").get<bool>()||e.value("seed_identity",std::string())==seed_identity(target);
        }
        return {{"attempts",all},{"successes",hits},{"seed_determined",sk},{"joint_determined",jk},{"target_circle",q0},{"near",near_count},
            {"near_lower_count",near_count},{"near_upper_count",near_count+all-jk},
            {"circle_evidence",ranges},{"target_circle_lower",lower},{"target_circle_upper",upper}};
    }
    bool is_near(const Sample& s) const { return s.seed==target&&std::abs(s.error)<=2; }
    bool parity_suspect() const {
        std::vector<Sample> circle;
        for(const auto& s:frames(current,target,false,0,24))if(!tv||calibration_phase(s.error,period).q==0)circle.push_back(s);
        if(circle.size()>6)circle.erase(circle.begin(),circle.end()-6);
        // An even error anywhere in the comparable target-circle window is counter-evidence.
        if (std::any_of(circle.begin(),circle.end(),[](const auto& s){return s.error%2==0;}))return false;
        const int required=reachability_prior.is_object()&&CalibrationRequest::parse(reachability_prior.at("request")).key()==current.key()?6:4;
        if(circle.size()<size_t(required))return false;
        return std::all_of(circle.end()-required,circle.end(),[](const auto& s){return std::abs(s.error)<=3&&s.error%2!=0;});
    }
    Json f1_retry_gate(const CalibrationRequest& candidate,const std::vector<Sample>& samples) const {
        int spent=0,failures=0;Json latest=nullptr;
        for(const auto& trial:f1_trials)if(attempts-trial.at("seq").get<int>()<48
            &&CalibrationRequest::parse(trial.at("baseline")).key()==current.key()
            &&CalibrationRequest::parse(trial.at("candidate")).key()==candidate.key()) {
            spent+=trial.at("candidate_attempts").get<int>();
            if(trial.at("outcome")!="supported"){++failures;latest=trial;}
        }
        const int remaining=std::max(0,12-spent);
        Json gate={{"status","eligible"},{"candidate",candidate.json()},{"recent_candidate_attempts",spent},
            {"exploration_budget",12},{"budget_window",48},{"remaining_budget",remaining},{"prior_failures",failures},
            {"retry",!latest.is_null()},{"allow_menu",false},{"reason","新鲜目标圈奇数支持一次有界 F1 探测"}};
        if(remaining<2){gate["status"]="deferred";gate["reason"]="同请求 F1 的 48 次窗口探索预算已用尽，等待窗口更新或参数变化";return gate;}
        if(latest.is_null())return gate;
        const int seq=latest.at("seq"),elapsed=attempts-seq;
        const int backoff=latest.value("retry_backoff",std::min(48,12*(1<<std::min(failures-1,2))));
        const bool contrary=latest.at("outcome")=="contrary";
        const int required=latest.at("target_circle_samples").get<int>()<2?6:4;
        const int fresh=int(std::count_if(samples.begin(),samples.end(),[&](auto s){return s.seq>seq
            &&(!tv||calibration_phase(s.error,period).q==0)&&std::abs(s.error)<=3&&s.error%2!=0;}));
        gate["last_trial_seq"]=seq;gate["last_information_gap"]=latest.at("missing");
        gate["fresh_odd_target_circle"]=fresh;gate["required_fresh_odd_target_circle"]=required;
        gate["backoff_attempts"]=backoff;gate["backoff_remaining"]=std::max(0,backoff-elapsed);
        if(contrary&&elapsed<24) {
            gate["status"]="deferred";gate["allow_menu"]=true;gate["reason"]="F1 已有目标圈反证，冷却期间可考虑独立菜单对照";return gate;
        }
        if(elapsed<backoff||fresh<required) {
            gate["status"]="deferred";
            gate["reason"]="上次 F1 未补齐 "+latest.at("missing").get<std::string>()+"；须等待退避并取得全新的完整奇数 A 基线，旧 A 票不能解除重试门槛";
        }
        return gate;
    }
    bool cooled(const CalibrationRequest& from,const CalibrationRequest& to) const {
        const auto k=from.key()+">"+to.key(); if(!cooldown.contains(k))return false;
        const auto& c=cooldown.at(k); const int seq=c.at("seq");
        if(attempts<c.value("retry_until",0))return true;
        if(attempts-seq>=12)return false;
        const auto kind=c.value("kind",std::string("FRAME"));
        return kind.starts_with("SEED")?seeds(from,seq).size()<2:
            kind=="TV_COARSE"?independent_frames(from,seq).size()<2:
            kind=="TV_NEIGHBOR"?circle_samples(from,seq,8,c.value("evidence_seed_index",target)).size()<2:
                frames(from,c.value("evidence_seed_index",target),false,seq).size()<2;
    }
    bool launch(CalibrationRequest candidate,const std::string& action,const std::string& reason,
                const std::vector<Sample>& samples,bool recovery=false,bool paired=false,const Json& step=Json::object()) {
        auto used=samples;
        if(action=="F2") {
            std::erase_if(used,[&](auto s){return !s.exact||s.seq<=std::max(frame_watermark,budget_base)||s.seq<=attempts-18;});
            if(used.empty())return false;
            const int floor=step.value("prompt_near",false)?step.at("evidence_after").get<int>():std::max(frame_watermark,attempts-18);
            auto raw=frames(current,used.front().seed,false,floor,24);
            used=stable_phases(raw);
            if(used.size()<2) {
                phase_diagnostic={{"status","baseline_unstable"},{"reason","本次同 Seed 基线分裂或刚出现离群，需补齐后续一致观察"}};
                return false;
            }
        }
        if(!legal(candidate)||candidate.key()==current.key()) {
            rejections.push_back({{"action",action},{"candidate",candidate.json()},{"reason","illegal_or_identical_sent_request"}});
            state="RECOVER"; decide("REJECT_ILLEGAL",reason+"：动作不可执行，保留合法请求",samples); return false;
        }
        if(cooled(current,candidate)){decide("COOLDOWN","候选处于共享冷却，等待新证据或完整停滞窗口",samples);return false;}
        int seed_budget=18;
        if(action.starts_with("SEED")) {
            for(const auto& t:seed_trials)seed_budget-=std::max(0,t.at("seq").get<int>()-std::max(t.at("start").get<int>(),attempts-48));
            if(seed_budget<(paired?8:3)) {
                seed_diagnostic={{"status","exploration_budget"},{"remaining",std::max(0,seed_budget)},{"reason","近四十八轮 Seed 探索预算已用，等待窗口更新并让其他轴观察"}};
                return false;
            }
        }
        if(action=="F2") require(candidate.f1==current.f1&&candidate.tv==current.tv&&candidate.menu==current.menu&&candidate.seed_ms==current.seed_ms
            &&(candidate.f2-current.f2)%2==0,"F2 动作改变了其他轴或使用奇数增量");
        Json before=Json::array(); for(const auto& s:used)before.push_back({{"seq",s.seq},{"error",s.error},{"seed",s.seed}});
        probe={{"kind",action},{"start",attempts},{"baseline",current.json()},{"candidate",candidate.json()},
            {"evidence",before},{"recovery",recovery},{"paired",paired},{"limit",action=="TV_NEIGHBOR"?12:paired||action=="TV_COARSE"||action=="F2"?8:6}};
        if(action.starts_with("SEED")&&!paired)probe["limit"]=std::min(6,seed_budget);
        if(action=="TV_NEIGHBOR"||action=="F2")probe["evidence_seed_index"]=used.front().seed;
        if(!step.empty())probe["step_plan"]=step;
        if(action=="F2") {
            auto groups=phase_groups(current);
            const int floor=step.value("prompt_near",false)?step.at("evidence_after").get<int>():attempts-18;
            for(auto& [seed,raw]:groups)std::erase_if(raw,[&](auto s){return s.seq<=floor;});
            groups[used.front().seed]=frames(current,used.front().seed,false,std::max(frame_watermark,floor),24);
            probe["baseline_cohorts"]=Json::array();
            for(const auto& [seed,raw]:groups)probe["baseline_cohorts"].push_back({{"seed",seed},{"samples",sample_json(raw)}});
            probe["baseline_report"]=cohort_report(groups);
        }
        if(action=="F2"&&std::abs(candidate.f2-current.f2)<=8) {
            std::vector<int> errors;for(auto s:used)errors.push_back(s.error);
            responses.push_back({{"baseline",current.json()},{"candidate",candidate.json()},{"start",attempts},
                {"seed",used.front().seed},{"before",errors},{"baseline_samples",sample_json(used)},
                {"done",false},{"local_only",!step.empty()&&used.front().seed!=target}});
        }
        if(action=="F2"||action=="F1"||action.starts_with("TV")||action=="MENU")frame_watermark=attempts;else seed_watermark=attempts;
        if(recovery){last_recovery=attempts;}
        current=paired?CalibrationRequest::parse(probe.at("baseline")):candidate;
        state="PROBE";decide(action,reason,used);return true;
    }
    bool degraded(const std::vector<Sample>& base,const std::vector<Sample>& after) const {
        if(base.size()<4||after.size()<2)return false;
        const auto& a=after[after.size()-2];const auto& b=after.back();
        auto phase=[&](int e){return tv?calibration_phase(e,period):CalibrationPhase{0,e};};
        const auto pa=phase(a.error),pb=phase(b.error);
        if(tv&&pa.q==pb.q&&pa.q!=0&&std::all_of(base.begin(),base.end(),[&](auto s){return phase(s.error).q==0;}))return true;
        if(pa.q!=pb.q)return false;
        std::vector<int> local;
        for(const auto& s:base)if(phase(s.error).q==pa.q)local.push_back(int(phase(s.error).r));
        if(local.size()<4)return false;
        const auto [lo,hi]=std::minmax_element(local.begin(),local.end());
        if(*hi-*lo>4)return false;
        return (pa.r>*hi+8&&pb.r>*hi+8)||(pa.r<*lo-8&&pb.r<*lo-8);
    }
    void finish_probe(bool accept,const std::string& reason,const std::vector<Sample>& used) {
        const auto p=probe;auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const std::string kind=p.at("kind");
        if(kind=="F2") {
            const auto result=p.value("f2_result",Json::object());
            const bool direct=result.value("direct",false);const int seed=result.value("seed",p.value("evidence_seed_index",target));
            const auto baseline=sample_values(result.value("before",Json::array()),a),after=sample_values(result.value("after",Json::array()),b);
            const auto response=phase_response(baseline,after,b.f2-a.f2,tv,period,result.value("controlled",false));
            int followup_failures=0;
            for(const auto& trial:phase_trials)if(trial.value("phase_followup_attempts",0)>0&&trial.at("outcome")=="inconclusive"
                &&CalibrationRequest::parse(trial.at("baseline")).key()==a.key()&&CalibrationRequest::parse(trial.at("candidate")).key()==b.key())++followup_failures;
            phase_trials.push_back({{"seq",attempts},{"seed",seed},{"baseline",a.json()},{"candidate",b.json()},
                {"outcome",result.value("outcome",std::string("inconclusive"))},{"basis",result.value("basis",std::string("unclassified"))},
                {"before_samples",direct?baseline.size():0},{"after_samples",after.size()},
                {"anchor_seed",result.value("anchor_seed",p.value("evidence_seed_index",target))},{"direct_same_seed",direct},
                {"all_candidate_unique",p.value("f2_evidence",Json::object()).value("all_candidate_unique",0)},
                {"target_candidate_unique",p.value("f2_evidence",Json::object()).value("target_response_samples",0)},
                {"start",p.at("start")},{"repair_parent_seq",p.value("repair",Json::object()).value("parent_seq",0)},
                {"phase_followup_attempts",p.contains("phase_followup")?attempts-p.at("phase_followup").at("start").get<int>():0},
                {"retry_backoff",p.contains("phase_followup")?std::min(48,12*(1<<std::min(followup_failures,2))):0},
                {"phase_residual",direct&&response.ready?Json(response.residual):Json(nullptr)},
                {"observed_phase_shift",direct&&response.ready?Json(response.observed):Json(nullptr)},
                {"noise_limited",response.noise_limited},{"gain_verified",result.value("outcome",std::string())!="retained"&&direct&&response.ready&&response.supported&&response.circle_comparable},
                {"evidence",p.value("f2_evidence",Json::object())}});
            if(phase_trials.size()>16)phase_trials.erase(phase_trials.begin());
        }
        if(kind.starts_with("SEED")) {
            std::vector<int> av,bv;for(const auto& s:p.at("evidence"))av.push_back(s.at("error"));
            for(auto s:seeds(b,p.at("start")))bv.push_back(s.error);
            const bool overshoot=bv.size()>=3&&av.size()>=2&&median(av)!=0&&sign(median(av))==-sign(median(bv))
                &&std::all_of(av.begin(),av.end(),[&](int e){return !e||sign(e)==sign(median(av));})
                &&std::all_of(bv.begin(),bv.end(),[&](int e){return e&&sign(e)==sign(median(bv));});
            int failures=0;for(const auto& t:seed_trials)if(CalibrationRequest::parse(t.at("baseline")).key()==a.key()
                &&CalibrationRequest::parse(t.at("candidate")).key()==b.key()&&t.at("outcome")!="supported")++failures;
            const bool unchanged=av.size()>=3&&bv.size()>=3&&median(av)==median(bv)&&std::none_of(bv.begin(),bv.end(),[](int e){return e==0;});
            seed_trials.push_back({{"seq",attempts},{"start",p.at("start")},{"baseline",a.json()},{"candidate",b.json()},
                {"baseline_seed_ms",a.seed_ms},{"candidate_seed_ms",b.seed_ms},{"cost",attempts-p.at("start").get<int>()},
                {"retry_backoff",std::min(48,12*(1<<std::min(failures,2)))},
                {"outcome",overshoot?"overshoot":seed_worsened(av,bv)?"worse":accept?"supported":unchanged?"no_response":"inconclusive"},
                {"missing",bv.size()<2?"repeated_seed_response":unchanged?"observable_seed_change":"distribution_improvement"},{"before",av},{"after",bv}});
            if(seed_trials.size()>16)seed_trials.erase(seed_trials.begin());
            // Frame samples and TV controls already require the complete sent
            // request, including Seed wait. Real B samples remain valid at B.
        }
        if(kind.starts_with("TV")) {
            int failures=0;for(const auto& t:tv_trials)if(CalibrationRequest::parse(t.at("baseline")).key()==a.key()
                &&CalibrationRequest::parse(t.at("candidate")).key()==b.key()&&t.at("outcome")=="inconclusive")++failures;
            const auto comparison=p.value("comparison",Json::object());
            tv_trials.push_back({{"seq",attempts},{"start",p.at("start")},{"comparison_start",p.value("comparison_start",p.at("start").get<int>())},
                {"kind",kind},{"baseline",a.json()},{"candidate",b.json()},{"cost",attempts-p.at("start").get<int>()},
                {"outcome",accept?comparison.value("intermediate_progress",false)?"intermediate_supported":"supported":comparison.value("contrary",false)?"contrary":"inconclusive"},
                {"missing",comparison.value("missing",std::string("whole_response"))},{"evidence_seed_index",p.value("evidence_seed_index",target)},
                {"repair_parent_seq",p.value("repair_parent_seq",0)},{"retry_backoff",std::min(48,12*(1<<std::min(failures,2)))},{"comparison",comparison}});
            if(tv_trials.size()>16)tv_trials.erase(tv_trials.begin());
            if(accept&&kind=="TV_NEIGHBOR")frame_watermark=attempts; // Require fresh B observations before another neighboring step.
        }
        if(kind=="F1") {
            const auto detail=p.value("f1_evidence",Json::object());
            f1_trials.push_back({{"seq",attempts},{"start",p.at("start")},{"baseline",a.json()},{"candidate",b.json()},
                {"outcome",accept?"supported":p.value("f1_outcome",std::string("inconclusive"))},
                {"candidate_attempts",detail.value("candidate_attempts",attempts-p.at("start").get<int>())},
                {"retry_backoff",p.value("f1_next_backoff",12)},
                {"target_seed_samples",detail.value("target_seed_samples",0)},{"target_circle_samples",detail.value("target_circle_samples",0)},
                {"missing",accept?"none":detail.value("missing",std::string("comparable_target_circle_response"))},
                {"baseline_samples",p.at("evidence")},{"evidence",detail}});
            if(f1_trials.size()>16)f1_trials.erase(f1_trials.begin());
        }
        current=accept?b:a;
        if(!accept)cooldown[a.key()+">"+b.key()]={{"seq",attempts},{"reason",reason},{"kind",kind},
            {"evidence_seed_index",p.value("evidence_seed_index",target)}};
        if(!accept&&kind=="F2"&&p.contains("phase_followup"))cooldown[a.key()+">"+b.key()]["retry_until"]=attempts+phase_trials.back().at("retry_backoff").get<int>();
        if(p.at("recovery").get<bool>()){if(accept)recovery_failures=0;else++recovery_failures;}
        if(accept) {
            // Acceptance of parity alone is not measurable convergence.
            bool improved=true;
            if(kind=="F2") {
                std::vector<Sample> baseline;
                if(p.value("f2_result",Json::object()).value("direct",false))baseline=sample_values(p.at("f2_result").at("before"),a);
                else for(const auto& e:p.at("evidence"))baseline.push_back({e.at("seq"),e.at("seed"),e.at("error"),true,a,"baseline"});
                auto bc=cluster(baseline,tv,period),ac=cluster(used,tv,period);
                improved=p.value("f2_result",Json::object()).value("outcome",std::string())=="retained"
                    ||(bc.valid&&ac.valid&&std::abs(ac.centre)<std::abs(bc.centre));
            }
            if(kind!="F1"&&kind!="MENU"&&improved){last_progress=attempts;incumbent=b;}
            else if((kind=="F1"||kind=="MENU")&&coverage(b).at("near").get<int>()>=2)incumbent=b;
            if(kind=="F2"&&p.at("recovery").get<bool>()&&p.value("f2_result",Json::object()).value("outcome",std::string())=="supported"
                &&p.value("f2_result",Json::object()).value("direct",false)
                &&p.at("f2_result").at("seed")==target){model_conflicts=0;rebuild_since=-1;}
        }
        probe=nullptr;state="OBSERVE";
        decide(accept?"ACCEPT":"ROLLBACK",reason,used);
        if(p.contains("comparison"))last_decision["probe_comparison"]=p.at("comparison");
        if(p.contains("evidence_seed_index"))last_decision["probe_evidence_seed_index"]=p.at("evidence_seed_index");
        if(p.contains("step_plan"))last_decision["frame_step"]=p.at("step_plan");
        if(p.contains("f2_evidence"))last_decision["verification"]=p.at("f2_evidence");
        if(p.contains("f1_evidence"))last_decision["verification"]=p.at("f1_evidence");
    }
    void conflict(int seq) {if(conflict_actions.insert(seq).second){++model_conflicts;if(model_conflicts>=2&&rebuild_since<0)rebuild_since=attempts;}}
    void validate_responses() {
        for(auto& response:responses) {
            if(response.value("done",false))continue;
            const auto a=CalibrationRequest::parse(response.at("baseline")),b=CalibrationRequest::parse(response.at("candidate"));
            const int start=response.at("start"),seed=response.at("seed");
            if(std::abs(b.f2-a.f2)<=2) {
                response["done"]=true;response["result"]="noise_limited_no_projection";continue;
            }
            if(attempts-start>8){response["done"]=true;response["result"]="expired_without_full_adv_response";continue;}
            auto after=frames(b,seed,false,start,24);
            auto reference=sample_values(response.at("baseline_samples"),a);
            // Do not manufacture a full-ADV comparison by discarding the
            // circles which made the complete same-Seed response incomparable.
            if(!phase_response(stable_phases(reference),stable_phases(after),b.f2-a.f2,tv,period).circle_comparable)continue;
            after=stable_phases(same_circle(after,reference,tv,period));reference=stable_phases(same_circle(reference,reference,tv,period));
            if(after.size()<2){if(attempts-start>=24)response["done"]=true;continue;}
            std::vector<int> before,av;for(auto s:reference)before.push_back(s.error);for(const auto& s:after)av.push_back(s.error);
            if(reference.size()<2)continue;
            const double residual=precise_median(av)-precise_median(before)-(b.f2-a.f2);const auto g=group_key(a,seed);
            auto model=projections.value(g,Json{{"validated_actions",0},{"suspended",false}});
            const bool direction=sign(precise_median(av)-precise_median(before))==sign(b.f2-a.f2);
            if(std::abs(residual)<=2 && direction && (!tv||std::abs(calibration_phase(median(av),period).r)<period/2-8)) {
                model["validated_actions"]=model.value("validated_actions",0)+1;
                if(model.at("validated_actions").get<int>()>=2)model["suspended"]=false;
            } else {model["suspended"]=true;model["validated_actions"]=0;if(!response.value("local_only",false))conflict(start);}
            model["last_residual"]=residual;model["model_version"]=1;projections[g]=model;response["done"]=true;
        }
    }
    Json phase_candidate(const Json& p,const std::vector<Sample>& before,const std::vector<Sample>& raw_after) const {
        Json result={{"eligible",false},{"ready",false},{"status","not_applicable"},{"gain_verified",false}};
        const auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const int delta=b.f2-a.f2,start=p.at("start");
        if(!tv||p.at("paired").get<bool>()||p.contains("repair")||std::abs(delta)<4||std::abs(delta)>8)return result;
        if(before.size()<2){result["status"]="missing_seed_baseline";return result;}
        if(raw_after.size()<3){result["status"]="missing_repeated_near_target_response";return result;}
        std::vector<Sample> recent(raw_after.end()-3,raw_after.end());
        result["candidate_samples"]=sample_json(recent);
        if(stable_phases(recent).size()!=recent.size()){result["status"]="phase_unstable";return result;}
        const auto response=phase_response(before,recent,delta,tv,period);
        int baseline_min=100000000,baseline_sign=0,candidate_max=0;
        std::vector<int> aq,bq;
        for(auto s:before) {
            const auto phase=calibration_phase(s.error,period);aq.push_back(int(phase.q));
            if(std::abs(phase.q)>1){result["status"]="circle_distribution_unbounded";return result;}
            if(std::abs(phase.r)>12||!phase.r||(baseline_sign&&baseline_sign!=sign(phase.r))){result["status"]="phase_response_mismatch";return result;}
            baseline_sign=sign(phase.r);baseline_min=std::min(baseline_min,int(std::abs(phase.r)));
        }
        for(auto s:recent) {
            const auto phase=calibration_phase(s.error,period);bq.push_back(int(phase.q));
            candidate_max=std::max(candidate_max,int(std::abs(phase.r)));
            if(std::abs(phase.q)>2){result["status"]="circle_distribution_unbounded";return result;}
        }
        const auto [lo,hi]=std::minmax_element(bq.begin(),bq.end());
        if(*hi-*lo>2||std::abs(median(aq)-median(bq))>2){result["status"]="circle_distribution_unbounded";return result;}
        if(!response.supported||baseline_min<5||candidate_max>3||baseline_min-candidate_max<2||std::abs(response.candidate_centre)>2) {
            result["status"]="phase_response_mismatch";return result;
        }
        // Unresolved candidates remain unresolved. Two later unique target
        // responses must clear any possible bad target landing; never select
        // the near-zero alternative from the earlier candidate set.
        int counter_after=0;
        for(const auto& row:records) {
            const int seq=row.at("seq");const auto& e=row.at("evidence");
            if(seq<=std::max({start,budget_base,attempts-24})||CalibrationRequest::parse(row.at("request")).key()!=b.key()||e.at("joint_known").get<bool>())continue;
            const auto& obs=row.at("observation");
            bool possible_bad=obs.value("overflow",false)||!obs.value("independent_candidates",true);
            for(const auto& c:obs.value("candidates",Json::array())) {
                if(!c.is_object()||!c.contains("seed_index")||!c.contains("adv")||seed_identity(c.at("seed_index").get<int>())!=seed_identity(target))continue;
                const auto phase=calibration_phase(c.at("adv").get<int>()-target_adv,period);
                possible_bad|=std::abs(phase.r)>3||std::abs(phase.q)>2;
            }
            if(possible_bad)counter_after=seq;
        }
        const int fresh=int(std::count_if(recent.begin(),recent.end(),[&](auto s){return s.seq>counter_after;}));
        result["eligible"]=true;result["ready"]=fresh>=2;
        result["counterevidence_after"]=counter_after;result["fresh_target_responses"]=fresh;
        result["circle_comparable"]=response.circle_comparable;
        result["status"]=fresh>=2?"phase_only_ready":"recent_candidate_counterevidence";
        return result;
    }
    void check_f2_probe() {
        const auto p=probe;const int start=p.at("start"),age=attempts-start;
        const auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const int delta=b.f2-a.f2,primary=p.value("evidence_seed_index",target);
        const bool paired=p.at("paired");
        auto baselines=paired?phase_groups(a,start):frozen_cohorts(p,a);
        const auto candidates=phase_groups(b,start);
        const auto values=[](const Cohorts& groups,int seed){const auto it=groups.find(seed);return it==groups.end()?std::vector<Sample>{}:it->second;};
        const auto target_after=stable_phases(values(candidates,target));
        size_t total_candidates=0;for(const auto& [seed,raw]:candidates)total_candidates+=raw.size();
        Json unresolved=Json::array();
        for(const auto& row:records)if(row.at("seq").get<int>()>std::max(start,budget_base)
            &&CalibrationRequest::parse(row.at("request")).key()==b.key()&&!row.at("evidence").at("joint_known").get<bool>())
            unresolved.push_back({{"round_id",row.at("id")},{"evidence",row.at("evidence")}});
        probe["f2_evidence"]={{"axis","F2"},{"mode",p.contains("repair")?"B_A_B_repair":paired?"paired_A_B_B_A":"candidate"},
            {"intent_seed_index",primary},{"primary_response_samples",values(candidates,primary).size()},
            {"all_candidate_unique",total_candidates},
            {"target_response_samples",values(candidates,target).size()},{"baseline_cohorts",cohort_report(baselines)},
            {"candidate_cohorts",cohort_report(candidates)},{"unresolved_candidate_rounds",unresolved},{"status","collecting"}};
        const auto controls=[&](int,const std::vector<Sample>& samples) {
            if(!paired)return true;
            std::vector<Sample> early,late;
            for(auto s:samples){if(s.seq<=start+2)early.push_back(s);if(s.seq>start+6)late.push_back(s);}
            const auto ac=cluster(early,tv,period),bc=cluster(late,tv,period);
            return !early.empty()&&!late.empty()&&ac.valid&&bc.valid
                &&std::abs(tv?calibration_phase(ac.centre-bc.centre,period).r:ac.centre-bc.centre)<=4;
        };
        probe["f2_evidence"]["information_gaps"]=Json::array();
        for(const auto& [seed,raw]:candidates)if(stable_phases(raw).size()>=2) {
            const auto base=stable_phases(values(baselines,seed));
            if(base.size()<2||!controls(seed,base))probe["f2_evidence"]["information_gaps"].push_back({
                {"seed_index",seed},{"candidate_samples",raw.size()},{"baseline_samples",base.size()},
                {"missing",paired?"matching_early_and_return_A":"matching_A"}});
        }
        const auto finish=[&](bool accept,const std::string& outcome,const std::string& basis,const std::string& reason,
                int seed,const std::vector<Sample>& before,const std::vector<Sample>& after,bool direct) {
            const bool controlled=direct&&paired&&controls(seed,before);
            const auto response=phase_response(before,after,delta,tv,period,controlled);
            const int anchor_seed=probe.value("handoff_anchor_seed",primary);
            probe["f2_result"]={{"outcome",outcome},{"basis",basis},{"seed",seed},{"direct",direct},{"controlled",controlled},
                {"anchor_seed",anchor_seed},
                {"before",sample_json(before)},{"after",sample_json(after)}};
            probe["comparison"]={{"basis",basis},{"provisional",outcome=="retained"||!direct||seed!=target},{"evidence_seed_index",seed},
                {"target_seed_samples",values(candidates,target).size()},{"anchor_seed_index",anchor_seed},
                {"anchor_samples",values(candidates,anchor_seed).size()},{"phase_response",direct&&response.supported},
                {"phase_residual",direct&&response.ready?Json(response.residual):Json(nullptr)},
                {"observed_phase_shift",direct&&response.ready?Json(response.observed):Json(nullptr)},
                {"baseline_phase_centre",direct&&response.ready?Json(response.baseline_centre):Json(nullptr)},
                {"candidate_phase_centre",direct&&response.ready?Json(response.candidate_centre):Json(nullptr)},
                {"noise_limited",response.noise_limited},{"controlled_comparison",controlled},{"near_phase_improved",direct&&response.near_improved},
                {"circle_comparable",response.circle_comparable},{"gain_verified",outcome!="retained"&&direct&&response.ready&&response.supported&&response.circle_comparable}};
            probe["f2_evidence"]["status"]=outcome;
            probe["f2_evidence"]["evaluated_seed_index"]=seed;
            if(basis=="target_phase_circle_unverified") {
                for(auto& pending_response:responses)if(pending_response.at("start")==start) {
                    pending_response["done"]=true;pending_response["result"]="phase_only_retained_no_projection";
                }
                const auto key=group_key(a,seed);if(projections.contains(key))projections[key]["suspended"]=true;
                frame_watermark=attempts;
            }
            auto used=after;
            if(outcome=="retained")for(auto s:values(candidates,anchor_seed))
                if(std::none_of(used.begin(),used.end(),[&](auto other){return other.seq==s.seq;}))used.push_back(s);
            std::sort(used.begin(),used.end(),[](auto x,auto y){return x.seq<y.seq;});
            finish_probe(accept,reason,used);
        };
        const auto contrary=[](const PhaseResponse& response) {return response.contrary;};
        if(p.contains("repair")) {
            const auto repair=p.at("repair");const int seed=repair.at("seed"),control_start=repair.at("start");
            const auto initial=sample_values(repair.at("initial_candidate"),b);
            probe["f2_evidence"]["repair_seed_index"]=seed;
            probe["f2_evidence"]["preserved_candidate_samples"]=initial.size();
            if(repair.at("phase")=="A") {
                const auto control=stable_phases(frames(a,seed,false,control_start,24));
                probe["f2_evidence"]["status"]="collecting_missing_A";
                probe["f2_evidence"]["control_samples"]=control.size();
                if(control.size()>=2) {
                    probe["repair"]["phase"]="B";probe["repair"]["return_start"]=attempts;
                    probe["repair"]["control"]=sample_json(control);current=b;
                    probe["f2_evidence"]["status"]="verifying_B_return";probe["f2_evidence"]["return_samples"]=0;
                    decide("PROBE_WAIT","已补齐同一实际 Seed 的 A 对照，回到 B 验证；不把不同 Seed 当作精确响应",control);return;
                }
                if(attempts-control_start>=3) {
                    finish(false,"inconclusive","missing_same_seed_A","A 补采三次仍缺少可比 Seed；保留 B 观察，未判定回退，不据此缩成噪声级 F2",seed,control,initial,false);return;
                }
                current=a;decide("PROBE_WAIT","补采缺少的同 Seed A 基线，最多三次；候选 B 数据保留",control);return;
            }
            const int return_start=repair.at("return_start");
            const auto control=sample_values(repair.at("control"),a),returned=stable_phases(frames(b,seed,false,return_start,24));
            const auto response=phase_response(control,returned,delta,tv,period);
            const bool sustained=returned.size()>=2&&same_phase(initial,returned);
            probe["f2_evidence"]["status"]="verifying_B_return";
            probe["f2_evidence"]["control_samples"]=control.size();probe["f2_evidence"]["return_samples"]=returned.size();
            if(response.ready&&response.supported&&response.circle_comparable&&sustained) {
                finish(true,"supported","matched_seed_B_A_B","同一实际 Seed 的 B/A/B 前后对照确认响应，保留候选；增益仅属于该 Seed 与请求链",seed,control,returned,true);return;
            }
            if(contrary(response)) {
                if(seed==target)conflict(start);
                finish(false,"contrary","matched_seed_B_A_B","同 Seed 返回 B 的响应方向或幅度不符，回退；不合并其他 Seed 掩盖反证",seed,control,returned,true);return;
            }
            if(attempts-return_start>=3||age>=p.at("limit").get<int>()) {
                const bool failed=contrary(response)&&sustained;
                if(seed==target&&failed)conflict(start);
                finish(false,failed?"contrary":"inconclusive","unconfirmed_B_A_B",
                    "B/A/B 有界对照未确认响应或出现漂移，保存分组证据并回退",seed,control,returned,response.ready&&sustained);return;
            }
            current=b;decide("PROBE_WAIT","验证返回 B 的同 Seed 响应，并核对前后 B 相位；最多三次",returned);return;
        }
        // A paired trial always completes its fresh return-A block. Neither a
        // later A observation nor an old-run sample becomes a frozen baseline.
        if(paired&&age<8) {
            current=(age<2||age>=6)?a:b;
            decide("PROBE_WAIT","有界 A、B、B、A 对照，按实际 Seed 分组保留各臂样本",values(candidates,primary));return;
        }
        std::vector<int> order{target};if(primary!=target)order.push_back(primary);
        for(const auto& [seed,raw]:baselines)if(seed!=target&&seed!=primary)order.push_back(seed);
        // Target-Seed counter-evidence has priority over an unrelated Seed's
        // apparently good response. Each comparison still has its own A/B.
        const auto target_before=stable_phases(values(baselines,target));
        const auto target_response=phase_response(target_before,target_after,delta,tv,period,paired&&controls(target,target_before));
        const auto response_status=[&](int seed) {
            const auto raw_before=values(baselines,seed),raw_after=values(candidates,seed);
            const auto before=stable_phases(raw_before),after=stable_phases(raw_after);
            if(raw_before.size()<2)return std::string("missing_seed_baseline");
            if(raw_after.size()<2)return std::string("missing_seed_response");
            if(before.empty()||after.empty())return std::string("phase_unstable");
            if(!controls(seed,before))return std::string("missing_return_control");
            const auto response=phase_response(before,after,delta,tv,period,paired);
            if(response.supported&&!response.circle_comparable)return std::string("circle_distribution_mismatch");
            if(!response.supported)return std::string(response.noise_limited?"noise_limited_response":"phase_response_mismatch");
            return std::string("comparable_response");
        };
        const int diagnostic_seed=values(candidates,target).size()>=2?target:primary;
        const auto limiting=response_status(diagnostic_seed);
        probe["f2_evidence"]["limiting_reason"]=limiting;
        probe["f2_evidence"]["cohort_comparisons"]=Json::array();
        for(int seed:order)probe["f2_evidence"]["cohort_comparisons"].push_back({{"seed_index",seed},{"status",response_status(seed)}});
        const bool target_unconfirmed=target_response.ready&&(!target_response.supported||!target_response.circle_comparable);
        int target_unknown=0;
        for(const auto& row:records)if(row.at("seq").get<int>()>std::max(start,budget_base)
            &&CalibrationRequest::parse(row.at("request")).key()==b.key()&&!row.at("evidence").at("joint_known").get<bool>()
            &&row.at("evidence").value("seed_identity",std::string())==seed_identity(target))++target_unknown;
        if(controls(target,target_before)&&contrary(target_response)) {
            conflict(start);
            finish(false,"contrary","target_seed_counterevidence","目标 Seed 的重复响应与候选动作相反或幅度不符，回退；其他 Seed 不能替它投票",target,target_before,target_after,true);return;
        }
        if(controls(target,target_before)&&target_response.near_improved&&!target_response.supported) {
            // This is a same-Seed phase comparison. A neighbouring TV circle
            // may contribute phase evidence, never a target-circle hit.
            const auto has_target_circle=[&](const std::vector<Sample>& samples) {
                return std::any_of(samples.begin(),samples.end(),[&](auto s){return !tv||calibration_phase(s.error,period).q==0;});
            };
            if(has_target_circle(target_before)&&has_target_circle(target_after)) {
                finish(true,"retained","near_phase_candidate",
                    "同一目标 Seed 的候选相位重复进入近区，有限暂用；小步处于自然波动量级，不验证增益或宣称目标圈覆盖提高",target,target_before,target_after,true);return;
            }
        }
        for(int seed:order) {
            const auto before=stable_phases(values(baselines,seed)),after=stable_phases(values(candidates,seed));
            if(!controls(seed,before))continue;
            const auto response=phase_response(before,after,delta,tv,period,paired&&controls(seed,before));
            const bool goal_unsettled=target_unconfirmed||((values(candidates,target).size()>=2||target_unknown>=2)&&target_after.empty());
            const bool goal_compatible=seed==target||(!goal_unsettled&&(target_after.empty()||same_phase(after,target_after)));
            if(response.ready&&response.supported&&response.circle_comparable&&goal_compatible) {
                finish(true,"supported",seed==target?"matched_target_seed":"matched_actual_seed",
                    "同一实际 Seed 的可比 A/B 观察确认圈内响应；仅复用该 Seed 的局部增益，仍待目标出闪",seed,before,after,true);return;
            }
            if(seed==primary&&contrary(response)&&target_before.empty()) {
                if(!p.contains("step_plan"))conflict(start);
                finish(false,"contrary","matched_actual_seed","同一实际 Seed 的 F2 响应重复偏离预测，回退并保留反证",seed,before,after,true);return;
            }
        }
        const auto phase_only=phase_candidate(p,target_before,values(candidates,target));
        probe["f2_evidence"]["phase_candidate"]=phase_only;
        if(!target_response.circle_comparable&&phase_only.at("eligible").get<bool>()) {
            probe["f2_evidence"]["limiting_reason"]=phase_only.at("ready").get<bool>()?limiting:phase_only.at("status").get<std::string>();
            if(phase_only.at("ready").get<bool>()) {
                const auto recent=sample_values(phase_only.at("candidate_samples"),b);
                finish(true,"retained","target_phase_circle_unverified",
                    "目标 Seed 三份独立近零相位支持有限暂用 F2；整圈分布尚不可比，不验证完整增益或增加目标圈命中",target,target_before,recent,true);return;
            }
            if(age>=p.at("limit").get<int>()&&!p.contains("phase_followup")) {
                probe["phase_followup"]={{"start",attempts},{"limit",3}};probe["limit"]=age+3;
                probe["f2_evidence"]["status"]="candidate_phase_followup";probe["f2_evidence"]["followup_remaining"]=3;
                current=b;decide("PROBE_WAIT","目标 Seed 已有三份近零相位，但近期多解仍含坏落点；保持候选最多补三次，须有两份更新的唯一目标响应消除疑点",values(candidates,target));return;
            }
        }
        // Symmetric handoff: one real response at an A-qualified Seed anchors
        // three stable B observations at another Seed, in either direction.
        // Retaining a useful candidate is not a two-sample gain validation.
        for(int source:order) {
            if(target_unconfirmed||(target_unknown>=2&&target_after.empty()))break;
            const auto before=stable_phases(values(baselines,source)),anchor=values(candidates,source);
            if(before.size()<2||anchor.size()!=1||!controls(source,before))continue;
            const auto exact=phase_response(before,anchor,delta,tv,period);
            if(!exact.supported||!exact.circle_comparable)continue;
            std::vector<int> recipients{target};for(const auto& [seed,raw]:candidates)if(seed!=target)recipients.push_back(seed);
            for(int seed:recipients)if(seed!=source) {
                const auto after=stable_phases(values(candidates,seed),3);
                const auto transferred=phase_response(before,after,delta,tv,period);
                const auto ac=cluster(anchor,tv,period),bc=cluster(after,tv,period);
                if(after.size()<3||!transferred.supported||!transferred.circle_comparable||!ac.valid||!bc.valid
                    ||std::abs(tv?calibration_phase(ac.centre-bc.centre,period).r:ac.centre-bc.centre)>4)continue;
                if(seed!=target&&!target_after.empty()&&!same_phase(after,target_after))continue;
                probe["handoff_anchor_seed"]=source;
                finish(true,"retained","phase_cohort_handoff",
                    "原 Seed 一份实际响应与另一 Seed 三份以上稳定相位相符，有限暂用候选；未验证精确增益，目标 Seed 数据独立保留",seed,before,after,false);return;
            }
        }
        // If the witness disappeared entirely, collect its replacement's A
        // under a finite B/A/B repair instead of pooling Seeds or trying -2.
        if(!paired&&std::abs(delta)>2&&age>=6) {
            std::vector<int> recipients{target};for(const auto& [seed,raw]:candidates)if(seed!=target)recipients.push_back(seed);
            for(int seed:recipients) {
                const auto after=stable_phases(values(candidates,seed),3);
                if(after.size()<3||stable_phases(values(baselines,seed)).size()>=2)continue;
                probe["repair"]={{"seed",seed},{"start",attempts},{"phase","A"},{"initial_candidate",sample_json(after)}};
                probe["limit"]=age+6;probe["f2_evidence"]["mode"]="B_A_B_repair";
                probe["f2_evidence"]["status"]="collecting_missing_A";current=a;
                decide("PROBE_WAIT","候选 B 已有稳定新 Seed，但缺少它的 A 基线；补采最多三次 A，再以最多三次 B 返回验证",after);return;
            }
        }
        if(age>=p.at("limit").get<int>()) {
            const auto before=stable_phases(values(baselines,primary)),after=stable_phases(values(candidates,primary));
            const auto response=phase_response(before,after,delta,tv,period,paired&&controls(primary,before));
            const bool failed=contrary(response)&&controls(primary,before);
            if(failed&&primary==target)conflict(start);
            const std::string missing=probe.at("f2_evidence").at("limiting_reason");
            finish(false,failed?"contrary":"inconclusive",failed?"contrary_response":missing,
                failed?"同 Seed 的足量响应未支持候选步长，回退并记录反证":
                    response.noise_limited?"小 F2 响应仍处于自然波动量级，未确认近区改善；未判定回退，不记增益或反证":
                    "有界 F2 验证结束："+missing+"；保存同 Seed 分组与未解候选，未判定回退，不训练增益",primary,before,after,response.ready&&controls(primary,before));return;
        }
        probe["f2_evidence"]["status"]=probe.at("f2_evidence").at("limiting_reason");
        if(p.contains("phase_followup"))probe["f2_evidence"]["followup_remaining"]=std::max(0,p.at("limit").get<int>()-age);
        current=b;decide("PROBE_WAIT","F2 验证缺口："+probe.at("f2_evidence").at("limiting_reason").get<std::string>()+"；保留实际 Seed 分组与未解候选",values(candidates,primary));
    }
    bool tv_budget(const CalibrationRequest& candidate,int cost,bool retry=false) {
        int spent=0;const Json* latest=nullptr;
        for(const auto& t:tv_trials) {
            spent+=std::max(0,t.at("seq").get<int>()-std::max(t.at("start").get<int>(),attempts-48));
            if(CalibrationRequest::parse(t.at("baseline")).key()==current.key()
                &&CalibrationRequest::parse(t.at("candidate")).key()==candidate.key())latest=&t;
        }
        if(probe.is_object()&&probe.at("kind").get<std::string>().starts_with("TV"))spent+=attempts-probe.at("start").get<int>();
        const int wait=latest&&latest->at("outcome")!="supported"&&latest->at("outcome")!="intermediate_supported"
            ?std::max(0,latest->at("seq").get<int>()+latest->at("retry_backoff").get<int>()-attempts):0;
        tv_diagnostic={{"spent_in_48",spent},{"budget",24},{"retry_remaining",wait},{"repair",retry}};
        if(spent+cost>24||(!retry&&wait>0)) {
            tv_diagnostic["reason"]="TV 探索预算或同请求信息缺口退避未结束；两张旧 A 票不能重开整段对照";return false;
        }
        return true;
    }
    Json tv_report(const Json& p,int seed) const {
        const auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const int start=p.value("comparison_start",p.at("start").get<int>()),repair=p.value("repair_start",0),delta=b.tv-a.tv;
        const auto aa=circle_samples(a,start,64,seed),bb=circle_samples(b,start,64,seed);
        const auto summary=[&](const CalibrationRequest& ref,const std::vector<CircleSample>& values,int block) {
            int known=0,lower=0,upper=0,safe=0,target_phase=0,total=0,raw=0;std::set<int> bounded;std::vector<bool> recent_safe;
            const auto in_block=[&](int seq){return seq>start&&(block!=1||seq<=start+3)&&(block!=2||seq>start+9);};
            for(auto s:values)if(in_block(s.seq)) {
                ++known;lower+=s.low==0&&s.high==0;upper+=s.low<=0&&s.high>=0;safe+=s.phase_bound<=8;
                target_phase+=s.low==0&&s.high==0&&s.phase_bound<=8;bounded.insert(s.seq);
                recent_safe.push_back(s.phase_bound<=8);
            }
            for(const auto& row:records) {
                const int seq=row.at("seq");if(seq<=std::max(budget_base,attempts-24)||!in_block(seq)
                    ||CalibrationRequest::parse(row.at("request")).key()!=ref.key())continue;
                ++raw;const auto& e=row.at("evidence");const bool possible=!e.at("seed_known").get<bool>()||e.value("seed_identity",std::string())==seed_identity(seed);
                if(seed==target||possible)++total;
                if(!bounded.contains(seq)&&possible)++upper;
            }
            return Json{{"attempts",total},{"raw_attempts",raw},{"known",known},{"target_lower",lower},{"target_upper",upper},{"phase_safe",safe},{"phase_target",target_phase},
                {"recent_phase_safe",recent_safe.size()>=2&&recent_safe.back()&&recent_safe[recent_safe.size()-2]}};
        };
        const auto ca=summary(a,aa,0),cb=summary(b,bb,0),early=summary(a,aa,1),late=summary(a,aa,2);
        std::vector<int> early_low,early_high,late_low,late_high;
        for(auto s:aa)if(s.seq<=start+3){early_low.push_back(s.low);early_high.push_back(s.high);}
            else if(s.seq>start+9){late_low.push_back(s.low);late_high.push_back(s.high);}
        const bool return_circle_stable=early_low.size()>=2&&late_low.size()>=2
            &&std::abs(precise_median(early_low)-precise_median(late_low))<=1
            &&std::abs(precise_median(early_high)-precise_median(late_high))<=1;
        const int bn=cb.at("attempts"),hits=cb.at("target_lower");
        const auto improves=[&](const Json& control){return control.at("known").get<int>()>0&&hits*control.at("attempts").get<int>()>control.at("target_upper").get<int>()*bn;};
        int low=100000000,high=-100000000;for(auto s:aa){low=std::min(low,s.low);high=std::max(high,s.high);}
        const bool circle_response=!aa.empty()&&!bb.empty()&&std::all_of(bb.begin(),bb.end(),[&](auto s){return s.low>=low+delta-1&&s.high<=high+delta+1;});
        bool counter=false;
        if(seed!=target) {
            const auto ta=circle_samples(a,start,64),tb=circle_samples(b,start,64);
            if(ta.size()>=2&&tb.size()>=2) {
                int tl=100000000,th=-100000000;for(auto s:ta){tl=std::min(tl,s.low);th=std::max(th,s.high);}
                counter=std::all_of(tb.begin(),tb.end(),[&](auto s){return s.high<tl+delta-1||s.low>th+delta+1;})
                    ||(std::any_of(ta.begin(),ta.end(),[](auto s){return s.low==0&&s.high==0;})&&std::all_of(tb.begin(),tb.end(),[](auto s){return s.high<0||s.low>0;}))
                    ||(std::all_of(ta.begin(),ta.end(),[](auto s){return s.phase_bound<=8;})&&std::all_of(tb.begin(),tb.end(),[](auto s){return s.phase_bound>8;}));
            }
        }
        auto before=frames(a,seed,false,start,24),after=frames(b,seed,false,start,24),returned=before;
        std::erase_if(before,[&](auto s){return s.seq>start+3;});std::erase_if(returned,[&](auto s){return s.seq<=start+9;});
        const auto ae=cluster(stable_phases(before),true,period),al=cluster(stable_phases(returned),true,period),bc=cluster(stable_phases(after),true,period);
        const bool phase_guard=ae.valid&&al.valid&&bc.valid&&ae.span<=4&&al.span<=4&&bc.span<=4
            &&std::abs(ae.centre)<=8&&std::abs(al.centre)<=8&&std::abs(bc.centre)<=8
            &&std::abs(calibration_phase(ae.centre-al.centre,period).r)<=4
            &&std::abs(calibration_phase(ae.centre-bc.centre,period).r)<=4;
        const auto errors=[](const auto& values){std::vector<int> out;for(auto s:values)out.push_back(s.error);return out;};
        const double em=precise_median(errors(before)),lm=precise_median(errors(returned)),bm=precise_median(errors(after));
        const bool stable_control=before.size()>=2&&returned.size()>=2&&phase_guard&&std::abs(em-lm)<=period/2.0;
        const double shift=bm-(em+lm)/2,expected=delta*period;
        const auto outside_towards=[&](const std::vector<Sample>& values){return std::all_of(values.begin(),values.end(),[&](auto s){return sign(calibration_phase(s.error,period).q)==-sign(delta);});};
        const bool no_overshoot=std::all_of(after.begin(),after.end(),[&](auto s){const auto q=calibration_phase(s.error,period).q;return q==0||sign(q)==-sign(delta);});
        int b_low=100000000,b_high=-100000000;for(auto s:bb){b_low=std::min(b_low,s.low);b_high=std::max(b_high,s.high);}
        const bool bounded_progress=circle_response&&high-low<=1&&b_high-b_low<=1
            &&std::all_of(aa.begin(),aa.end(),[&](auto s){return delta>0?s.high<0:s.low>0;})
            &&std::all_of(bb.begin(),bb.end(),[&](auto s){return delta>0?s.high<=0:s.low>=0;})
            &&ca.at("phase_safe").get<int>()*4>=ca.at("known").get<int>()*3&&cb.at("phase_safe").get<int>()*4>=cb.at("known").get<int>()*3;
        const bool intermediate=stable_control&&after.size()>=3&&std::abs(shift-expected)<=period/4.0+4
            &&bounded_progress&&outside_towards(before)&&outside_towards(returned)&&no_overshoot
            &&std::min(std::abs(em),std::abs(lm))-std::abs(bm)>=period-8&&std::abs(bm)>period/2.0&&!counter;
        const bool supported=ca.at("known").get<int>()>=2&&cb.at("known").get<int>()>=2&&hits>=2
            &&return_circle_stable
            &&ca.at("phase_safe").get<int>()>=2&&cb.at("phase_safe").get<int>()>=2
            &&early.at("phase_safe").get<int>()>=2&&late.at("phase_safe").get<int>()>=2
            &&early.at("recent_phase_safe").get<bool>()&&late.at("recent_phase_safe").get<bool>()&&cb.at("recent_phase_safe").get<bool>()
            &&(before.size()<2||returned.size()<2||(ae.valid&&al.valid&&std::abs(calibration_phase(ae.centre-al.centre,period).r)<=4))
            &&ca.at("phase_safe").get<int>()*2>=ca.at("known").get<int>()&&cb.at("phase_safe").get<int>()*2>=cb.at("known").get<int>()
            &&cb.at("phase_target").get<int>()>=2&&circle_response&&!counter&&improves(ca)&&improves(early)&&improves(late);
        const bool contrary=counter||(stable_control&&after.size()>=3&&(!no_overshoot||std::abs(shift-expected)>period/2.0));
        const int fresh_b=repair?int(std::count_if(bb.begin(),bb.end(),[&](auto s){return s.seq>repair&&s.phase_bound<=8;})):int(bb.size());
        const std::string missing=early.at("known").get<int>()<2?"before_same_seed":cb.at("known").get<int>()<2?"candidate_same_seed"
            :late.at("known").get<int>()<2?"return_same_seed":!early.at("recent_phase_safe").get<bool>()||!late.at("recent_phase_safe").get<bool>()||!cb.at("recent_phase_safe").get<bool>()?"safe_phase"
            :!return_circle_stable?"return_circle_drift":repair&&fresh_b<2?"fresh_candidate_return":"verified_response";
        return {{"baseline",ca},{"candidate",cb},{"baseline_early",early},{"baseline_return",late},
            {"basis",seed==target?"bounded_target_seed_candidate_sets":"bounded_same_actual_seed_candidate_sets"},{"evidence_seed_index",seed},{"provisional",seed!=target},
            {"target_counterevidence",counter},{"intermediate_progress",intermediate},{"coverage_improved",supported},
            {"supported",(supported||intermediate)&&(!repair||fresh_b>=2)},{"contrary",contrary},{"missing",missing},
            {"early_unique",before.size()},{"return_unique",returned.size()},{"candidate_unique",after.size()},
            {"phase_guard",phase_guard},{"return_circle_stable",return_circle_stable},{"candidate_towards_target",!bb.empty()&&std::all_of(bb.begin(),bb.end(),[&](auto s){return delta>0?s.high<=0:s.low>=0;})},
            {"observed_adv_shift",stable_control&&after.size()>=2?Json(shift):Json(nullptr)},
            {"expected_adv_shift",expected},{"fresh_candidate_return",fresh_b}};
    }
    void check_tv_probe() {
        const auto p=probe;const int start=p.at("start"),age=attempts-start;
        const auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const bool repair=p.contains("repair_start");
        std::vector<int> order{target};const int anchor=p.value("evidence_seed_index",target);if(anchor!=target)order.push_back(anchor);
        for(const auto& row:records)if(row.at("seq").get<int>()>p.value("comparison_start",start)&&row.at("evidence").at("seed_known").get<bool>()) {
            const int seed=row.at("evidence").at("seed_index");if(std::find(order.begin(),order.end(),seed)==order.end())order.push_back(seed);
        }
        Json groups=Json::array(),chosen=tv_report(p,anchor);bool can_extend=false;
        for(int seed:order) {
            auto report=tv_report(p,seed);groups.push_back(report);
            if(report.at("supported").get<bool>()&&(repair||age>=12)) {chosen=report;break;}
            can_extend|=report.at("baseline_early").at("known").get<int>()>=2
                &&report.at("candidate").at("phase_safe").get<int>()>=2&&report.at("baseline_return").at("known").get<int>()<2
                &&report.at("candidate_towards_target").get<bool>()&&!report.at("contrary").get<bool>();
        }
        chosen["cohorts"]=groups;probe["comparison"]=chosen;probe["evidence_seed_index"]=chosen.at("evidence_seed_index");
        const int seed=chosen.at("evidence_seed_index");const auto used=frames(b,seed,false,p.value("comparison_start",start),24);
        if((repair||age>=12)&&chosen.at("supported").get<bool>()) {
            finish_probe(true,chosen.at("intermediate_progress").get<bool>()?
                "同 Seed 完整圈响应与前后相位守卫已验证，保留逐圈中间进展；尚未覆盖目标圈":
                seed==target?"有界 TV 前后对照支持目标圈覆盖改善，保留 F2；仍待真实出闪":"同一实际 Seed 的 TV 对照支持圈位改善，暂用候选；目标 Seed 尚待验证",used);return;
        }
        if(!repair&&age==12&&can_extend&&tv_budget(b,3,true))probe["limit"]=15;
        if(age>=probe.at("limit").get<int>()) {
            const std::map<std::string,std::string> labels{{"before_same_seed","缺少同 Seed 前 A"},{"candidate_same_seed","缺少同 Seed 候选 B"},
                {"return_same_seed","缺少同 Seed 返回 A"},{"safe_phase","新相位尚未稳定"},{"return_circle_drift","前后 A 圈位分布已改变"},
                {"fresh_candidate_return","缺少新 B 返回验证"},{"verified_response","整圈响应或覆盖改善未验证"}};
            finish_probe(false,"TV 对照未确认："+labels.at(chosen.at("missing").get<std::string>())+"；记录缺口并退避，保留 F2",used);return;
        }
        current=repair?b:age<3||age>=9?a:b;state="PROBE";
        decide("PROBE_WAIT",repair?"补齐同 Seed A 后，最多三次返回 B 验证旧候选；不混 Seed":age>=12?
            "返回 A 缺少同 Seed 对照，最多补三次；未判定不记反证":"相邻 TV 三次一块 A/B/B/A 对照；独立验证中间进展和目标圈覆盖",used);
    }
    bool resume_tv_information() {
        for(auto it=tv_trials.rbegin();it!=tv_trials.rend();++it) {
            const int seq=it->at("seq");if(it->at("kind")!="TV_NEIGHBOR"||it->at("outcome")!="inconclusive"||attempts-seq>=12||it->value("repair_parent_seq",0))continue;
            const auto a=CalibrationRequest::parse(it->at("baseline")),b=CalibrationRequest::parse(it->at("candidate"));
            if(a.key()!=current.key()||std::any_of(tv_trials.begin(),tv_trials.end(),[&](const auto& t){return t.value("repair_parent_seq",0)==seq;})||!tv_budget(b,3,true))continue;
            const int seed=it->at("evidence_seed_index");const auto report=tv_report(*it,seed);
            if(report.at("baseline_early").at("known").get<int>()<2||report.at("baseline_return").at("known").get<int>()<2
                ||!report.at("baseline_early").at("recent_phase_safe").get<bool>()||!report.at("baseline_return").at("recent_phase_safe").get<bool>()
                ||!report.at("return_circle_stable").get<bool>()||report.at("candidate").at("phase_safe").get<int>()<2
                ||!report.at("candidate_towards_target").get<bool>()||report.at("contrary").get<bool>())continue;
            const auto control=frames(a,seed,false,it->at("seq"),24);if(control.size()<2)continue;
            const auto k=a.key()+">"+b.key();cooldown.erase(k);
            if(!launch(b,"TV_NEIGHBOR","同 Seed 返回 A 现已补齐，有限返回原 B 复核，不重做整段盲探测",control,true,false))continue;
            probe["comparison_start"]=it->at("comparison_start");probe["repair_parent_seq"]=seq;probe["repair_start"]=attempts;probe["limit"]=3;
            decide("TV_INFO_REPAIR","原 B 证据仍在窗口；最多三次新 B 响应复核，旧观察不当新票",control);return true;
        }
        return false;
    }
    void check_probe() {
        const auto p=probe;const int age=attempts-p.at("start").get<int>();
        auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const std::string kind=p.at("kind");const int start=p.at("start");
        if(kind=="F2"){check_f2_probe();return;}
        if(kind=="TV_NEIGHBOR"){check_tv_probe();return;}
        if(kind.starts_with("SEED")&&start<seed_epoch) {finish_probe(false,"同请求的相位分布已改变，停止使用旧 Seed 基线并重新采样",{});return;}
        auto before=frames(a,target,false,0),after=frames(b,target,false,start);
        // Freeze baseline at dispatch; never use a later A block as the causal baseline.
        before.clear();for(const auto& s:p.at("evidence"))before.push_back({s.at("seq"),s.at("seed"),s.at("error"),true,a,"baseline"});
        if(kind=="F1") {
            const auto circle=[&](auto s){return !tv||calibration_phase(s.error,period).q==0;};
            const auto target_circle=std::count_if(after.begin(),after.end(),circle);
            const int response_bound=std::max(3,std::abs(cluster(before,tv,period).centre)+2);
            const auto near_even=std::count_if(after.begin(),after.end(),[&](auto s){return circle(s)&&s.error%2==0&&std::abs(s.error)<=response_bound;});
            int candidate_attempts=0;
            for(const auto& row:records)candidate_attempts+=row.at("seq").get<int>()>std::max(start,budget_base)
                &&CalibrationRequest::parse(row.at("request")).key()==b.key();
            probe["f1_evidence"]={{"axis","F1"},{"candidate_attempts",candidate_attempts},{"target_seed_samples",after.size()},
                {"target_circle_samples",target_circle},{"near_even_samples",near_even},
                {"missing",target_circle==0?"target_circle_response":target_circle<2?"repeated_target_circle_response":near_even<2?"near_even_response":"none"},
                {"retry",p.value("f1_retry",false)},{"budget",p.at("limit")}};
            // An information-gap retry starts with three attempts. Extend only
            // when B really reaches the target circle, within its remaining cap.
            if(p.value("f1_retry",false)&&age>=3&&target_circle>0&&probe.at("limit").get<int>()<p.value("f1_max_limit",6))
                probe["limit"]=p.value("f1_max_limit",6);
            probe["f1_evidence"]["budget"]=probe.at("limit");
        }
        if(kind=="TV_COARSE") {
            after=independent_frames(b,start);
            if(after.size()>=2) {
                std::vector<int> av,bv;for(auto s:before)av.push_back(s.error);for(auto s:after)bv.push_back(s.error);
                const int expected=(b.tv-a.tv)*period,observed=median(bv)-median(av);
                // Near a half-circle boundary, a correct whole-circle step can
                // cross zero. Compare the expected distance improvement, not
                // the signed travel length (which would reject that response).
                const int expected_gain=std::abs(median(av))-std::abs(median(av)+expected);
                const auto [lo,hi]=std::minmax_element(bv.begin(),bv.end());
                const bool comparable=*hi-*lo<=2*period+128;
                const bool response=comparable&&sign(observed)==sign(expected)
                    &&std::abs(observed-expected)<=period+64
                    &&std::abs(observed)>=std::abs(expected)-period/2
                    &&std::abs(median(av))-std::abs(median(bv))>=std::max(period,expected_gain-period/2);
                if(response){finish_probe(true,"完整 ADV 响应支持有界 TV 粗调；圈内余差继续独立校准",after);return;}
                if(comparable&&sign(observed)==-sign(expected)&&std::abs(observed)>period) {
                    finish_probe(false,"TV 粗调两次独立落点方向相反，回退原请求",after);return;
                }
            }
            if(age>=p.at("limit").get<int>()){finish_probe(false,"TV 粗调验证预算耗尽，整段响应未确认，回退请求",after);return;}
            current=b;state="PROBE";decide("PROBE_WAIT","验证 TV 粗调的完整 ADV 响应；余差不要求先归零",after);return;
        }
        if(kind!="SEED"&&kind!="SEED_FINE"&&kind!="F2"&&degraded(before,after)) {
            // Coverage/phase degradation can end the candidate, but it does
            // not supply missing target-circle parity evidence or fund MENU.
            if(kind=="F1")probe["f1_evidence"]["status"]="degraded_without_verified_parity_response";
            finish_probe(false,"重复可信观察明显退化，回退基线请求",after);return;
        }
        if(p.at("paired").get<bool>()) {
            if(age<8){current=(age<2||age>=6)?a:b;decide("PROBE_WAIT","有界 A、B、B、A 对照，每块两次真实尝试",after);return;}
            const auto ca=coverage_since(a,start),cb=coverage_since(b,start);
            bool accept=false;
            if(ca.at("joint").get<int>()>=2&&cb.at("joint").get<int>()>=2&&std::abs(ca.at("joint").get<int>()-cb.at("joint").get<int>())<=1) {
                auto aa=frames(a,target,false,start); auto ac=cluster(aa,tv,period),bc=cluster(after,tv,period);
                accept=cb.at("near").get<int>()>ca.at("near").get<int>() || (cb.at("q0").get<int>()>ca.at("q0").get<int>());
                if(kind=="MENU"&&aa.size()>=2&&after.size()>=2&&ac.valid&&bc.valid) {
                    // Full ADV deltas only. Different TV rings leave the cost unknown.
                    const int aq=int(calibration_phase(aa.back().error,period).q),bq=int(calibration_phase(after.back().error,period).q);
                    if(!tv||aq==bq) {
                        std::vector<int> costs;for(auto x:aa)for(auto y:after)costs.push_back(y.error-x.error-(b.f2-a.f2));
                        auto [lo,hi]=std::minmax_element(costs.begin(),costs.end());
                        if(*hi-*lo<=4)menu_cost={{"estimate",median(costs)*(b.menu?1:-1)},
                            {"min",b.menu?*lo:-*hi},{"max",b.menu?*hi:-*lo},{"validated",true}};
                        accept=accept||(bc.valid&&std::abs(bc.centre)<=std::abs(ac.centre)+2&&after.size()>=2
                            &&std::count_if(after.begin(),after.end(),[](auto s){return s.error%2==0;})>=2);
                    }
                }
            }
            if(kind=="SEED_FINE") {
                auto sa=seeds_since(a,start),sb=seeds_since(b,start);
                if(sa.size()>=2&&sb.size()>=2&&std::abs(int(sa.size())-int(sb.size()))<=1) {
                    const auto hits=[](auto values){return std::count_if(values.begin(),values.end(),[](auto s){return s.error==0;});};
                    accept=hits(sb)>hits(sa);
                }
            }
            finish_probe(accept,accept?"有界对照支持局部改善，暂用候选":"对照未判定或未见改善，回退 incumbent",after);return;
        }
        if(kind=="SEED"||kind=="SEED_FINE") {
            auto observed=seeds(b,start);
            if(observed.size()>=2) {
                std::vector<int> now,old;for(auto s:observed)now.push_back(s.error);for(auto s:before)old.push_back(s.error);
                const bool crossed=!old.empty()&&sign(median(now))==-sign(median(old))&&median(now)!=0
                    &&std::all_of(old.begin(),old.end(),[&](int e){return !e||sign(e)==sign(median(old));})
                    &&std::all_of(now.begin(),now.end(),[&](int e){return e&&sign(e)==sign(median(now));});
                if(crossed&&observed.size()>=3){finish_probe(false,"连续 Seed 观察跨过目标但未命中，记录过冲并缩小后续步长",observed);return;}
                if(seed_worsened(old,now)){finish_probe(false,"连续 Seed 观察明显远离目标，记录恶化并缩小后续步长",observed);return;}
                const int centre=median(now);
                const bool improved=!crossed&&centre!=0&&std::abs(centre)<std::abs(median(old))
                    &&std::all_of(now.begin(),now.end(),[&](int e){return !e||sign(e)==sign(centre);});
                if(std::count(now.begin(),now.end(),0)>=2||improved){finish_probe(true,"两次可信 Seed 观察支持修正方向",observed);return;}
            }
        } else if(after.size()>=2) {
            const auto bc=cluster(before,tv,period),ac=cluster(after,tv,period);
            bool accept=false;
            if(kind=="F1")accept=std::count_if(after.begin(),after.end(),[&](auto s){return (!tv||calibration_phase(s.error,period).q==0)&&s.error%2==0&&std::abs(s.error)<=std::max(3,std::abs(bc.centre)+2);})>=2;
            if(kind=="TV") {
                std::vector<int> bq,aq;for(auto s:before)bq.push_back(int(calibration_phase(s.error,period).q));for(auto s:after)aq.push_back(int(calibration_phase(s.error,period).q));
                accept=std::abs(median(aq))<std::abs(median(bq))&&ac.valid&&std::abs(ac.centre)<=8;
            }
            if(accept){finish_probe(true,kind=="F1"?"目标圈两次观察支持 F1 奇偶响应，仍待真实出闪":"两次可比观察支持动作响应",after);return;}
        }
        if(age>=probe.at("limit").get<int>()){
            if(kind=="F1") {
                const auto odd=std::count_if(after.begin(),after.end(),[&](auto s){return (!tv||calibration_phase(s.error,period).q==0)&&std::abs(s.error)<=3&&s.error%2!=0;});
                const auto even_count=std::count_if(after.begin(),after.end(),[&](auto s){return (!tv||calibration_phase(s.error,period).q==0)&&s.error%2==0;});
                if(odd>=4&&even_count==0){probe["f1_outcome"]="contrary";finish_probe(false,"F1 目标圈重复观测未见预期奇偶响应，回退并允许独立菜单分支",after);return;}
            }
            finish_probe(false,"有界探测预算耗尽，证据不足标记未判定并回退",after);return;
        }
        current=b;state="PROBE";decide("PROBE_WAIT","等待新请求响应，未判定轮也消耗探测预算",after);
    }
    Json coverage_since(const CalibrationRequest& ref,int seq) const {
        int all=0,joint=0,near_count=0,q0=0;
        for(const auto& row:records)if(row.at("seq").get<int>()>std::max(seq,budget_base)&&CalibrationRequest::parse(row.at("request")).key()==ref.key()) {
            ++all;const auto& e=row.at("evidence");if(e.at("joint_known").get<bool>()){++joint;
                if(e.at("seed_index")==target&&e.at("q")==0){++q0;if(std::abs(e.at("adv_error").get<int>())<=2)++near_count;}}
        }
        return {{"attempts",all},{"joint",joint},{"near",near_count},{"q0",q0}};
    }
    std::vector<Sample> seeds_since(const CalibrationRequest& ref,int seq) const { return seeds(ref,seq); }
    std::optional<CalibrationRequest> seed_candidate_raw(int delta,bool fine) const {
        if(!config.contains("seed_times")||!config.at("seed_times").is_array())return {};
        const auto& times=config.at("seed_times");const int index=target+current.seed_correction;
        const auto valid=[&](int i){return i>=0&&i<int(times.size())&&times.at(i).is_number_integer()&&times.at(i).get<int>()>=0;};
        if(!valid(target)||!valid(index))return {};
        auto r=current;
        if(fine) {
            if(!valid(index+1)||!valid(index-1))return {};
            const int plus=times[index+1].get<int>()-times[index].get<int>(),minus=times[index].get<int>()-times[index-1].get<int>();
            if(!plus||!minus||sign(plus)!=sign(minus))return {};
            const int bound=std::min(std::abs(plus),std::abs(minus))/2;
            if(bound<1)return {};
            r.seed_fine_ms-=sign(delta)*sign(plus)*std::min(2,bound);
            if(std::abs(r.seed_fine_ms)>bound)return {};
        } else {
            r.seed_correction+=delta;if(!valid(target+r.seed_correction))return {};
            if(r.seed_fine_ms) {
                const int next=target+r.seed_correction;
                if(!valid(next-1)||!valid(next+1))return {};
                const int bound=std::min(std::abs(times[next+1].get<int>()-times[next].get<int>()),
                    std::abs(times[next].get<int>()-times[next-1].get<int>()))/2;
                if(std::abs(r.seed_fine_ms)>bound)return {}; // Preserve, never silently zero the fine offset.
            }
        }
        const int64_t ms=int64_t(initial_seed_ms)-(times[target+r.seed_correction].get<int64_t>()-times[target].get<int64_t>())+r.seed_fine_ms;
        if(ms<1||ms>21600000)return {};r.seed_ms=int(ms);return r;
    }
    // Map a desired millisecond wait back onto the legal table/fine lattice.
    // The stored correction and fine offset must describe the actual sent wait.
    std::optional<CalibrationRequest> seed_wait(int desired) const {
        if(!config.contains("seed_times"))return {};
        const auto& times=config.at("seed_times");const int at=target+current.seed_correction;
        const auto valid=[&](int i){return i>=0&&i<int(times.size())&&times.at(i).is_number_integer()&&times.at(i).get<int>()>=0;};
        std::optional<CalibrationRequest> best;
        for(int i=std::max(1,at-8);i<=std::min(int(times.size())-2,at+8);++i) {
            if(!valid(i-1)||!valid(i)||!valid(i+1)||!valid(target))continue;
            const int plus=times[i+1].get<int>()-times[i].get<int>(),minus=times[i].get<int>()-times[i-1].get<int>();
            if(!plus||!minus||sign(plus)!=sign(minus))continue;
            const int bound=std::min({10000,std::abs(plus)/2,std::abs(minus)/2});
            const int base=initial_seed_ms-(times[i].get<int>()-times[target].get<int>());
            auto r=current;r.seed_correction=i-target;r.seed_fine_ms=std::clamp(desired-base,-bound,bound);r.seed_ms=base+r.seed_fine_ms;
            if(legal(r)&&(!best||std::abs(r.seed_ms-desired)<std::abs(best->seed_ms-desired)))best=r;
        }
        return best;
    }
    bool seed_retry_blocked(const CalibrationRequest& candidate) const {
        int spent=0;
        for(auto it=seed_trials.rbegin();it!=seed_trials.rend();++it) {
            if(it->at("start").get<int>()<seed_epoch)continue;
            if(CalibrationRequest::parse(it->at("baseline")).key()!=current.key()
                ||CalibrationRequest::parse(it->at("candidate")).key()!=candidate.key())continue;
            const int seq=it->at("seq");
            if(attempts-seq<48)spent+=it->at("cost").get<int>();
            if(it->at("outcome")!="supported"&&attempts-seq<it->at("retry_backoff").get<int>())return true;
        }
        return spent>=12;
    }
    void refresh_seed_epoch() {
        if(records.empty())return;
        const auto seed_values=seeds(last);
        if(seed_values.size()==6) {
            std::vector<int> old_seed,new_seed;
            for(size_t i=0;i<seed_values.size();++i)(i<3?old_seed:new_seed).push_back(seed_values[i].error);
            const auto [ol,oh]=std::minmax_element(old_seed.begin(),old_seed.end());
            const auto [nl,nh]=std::minmax_element(new_seed.begin(),new_seed.end());
            if(*oh-*ol<=2&&*nh-*nl<=2&&(*oh<*nl||*nh<*ol)&&std::abs(median(old_seed)-median(new_seed))>=3) {
                seed_epoch=seed_values[3].seq-1;
                seed_diagnostic={{"status","seed_distribution_changed"},{"epoch",seed_epoch},{"previous_seed_error",median(old_seed)},
                    {"new_seed_error",median(new_seed)},{"reason","同请求前后三份 Seed 分布明确分离，旧等待区间与重试依据失效；不把自然正负一当漂移"}};
            }
        }
        if(!records.back().at("evidence").at("joint_known").get<bool>())return;
        const int seed=records.back().at("evidence").at("seed_index");
        auto values=frames(last,seed,false,seed_epoch,8);if(values.size()<4)return;
        std::vector<Sample> now(values.end()-2,values.end()),old(values.begin(),values.end()-2);
        const auto a=cluster(old,tv,period),b=cluster(now,tv,period);
        if(!a.valid||!b.valid||a.span>4||b.span>4||std::abs(tv?calibration_phase(b.centre-a.centre,period).r:b.centre-a.centre)<12)return;
        seed_epoch=now.front().seq-1;
        for(auto& model:projections)model["suspended"]=true;
        seed_diagnostic={{"status","distribution_changed"},{"epoch",seed_epoch},{"actual_seed",seed},
            {"previous_phase",a.centre},{"new_phase",b.centre},{"reason","同请求同 Seed 的新相位重复改变，旧过冲区间和候选重试依据失效；物理原因未知"}};
    }
    bool seed_starved() const {
        int last_target=budget_base;
        for(const auto& row:records)if(row.at("seq").get<int>()>budget_base
            &&row.at("evidence").value("seed_identity",std::string())==seed_identity(target))last_target=std::max(last_target,row.at("seq").get<int>());
        return attempts-last_target>=12;
    }
    std::optional<CalibrationRequest> seed_candidate(int delta,bool fine) {
        auto r=seed_candidate_raw(delta,fine);if(!r)return {};
        const int direction=sign(r->seed_ms-current.seed_ms);
        const auto fresh=seeds(current);
        std::vector<int> baseline;for(auto s:fresh)baseline.push_back(s.error);
        const int centre=median(baseline);
        // A recently measured opposite side brackets the next legal wait.
        // Never average different waits into a target Seed or use old timing contexts.
        std::map<int,std::vector<int>> points;
        for(const auto& row:records) {
            const int seq=row.at("seq");if(seq<=std::max({budget_base,seed_epoch,attempts-24}))continue;
            const auto sent=CalibrationRequest::parse(row.at("request"));const auto& e=row.at("evidence");
            if(same_seed_context(sent,current)&&e.at("seed_error").is_number_integer())points[sent.seed_ms].push_back(e.at("seed_error"));
        }
        if(baseline.size()>=2&&centre&&std::all_of(baseline.begin(),baseline.end(),[&](int e){return e&&sign(e)==sign(centre);})) {
            int opposite=0;
            for(const auto& [ms,raw]:points) {
                auto values=raw;if(values.size()>6)values.erase(values.begin(),values.end()-6);
                if(values.size()<3||sign(ms-current.seed_ms)!=direction||std::abs(ms-current.seed_ms)>128)continue;
                if(!std::all_of(values.begin(),values.end(),[&](int e){return e&&sign(e)==-sign(centre);}))continue;
                const auto [lo,hi]=std::minmax_element(values.begin(),values.end());if(*hi-*lo>3)continue;
                if(!opposite||std::abs(ms-current.seed_ms)<std::abs(opposite-current.seed_ms))opposite=ms;
            }
            if(opposite) {
                auto middle=seed_wait((current.seed_ms+opposite)/2);
                if(middle&&middle->seed_ms>std::min(opposite,current.seed_ms)&&middle->seed_ms<std::max(opposite,current.seed_ms)
                    &&!seed_retry_blocked(*middle)) {
                    seed_diagnostic={{"status","measured_bracket"},{"baseline_seed_ms",current.seed_ms},{"opposite_seed_ms",opposite},
                        {"candidate_seed_ms",middle->seed_ms},{"reason","近期同场景两侧实测夹住目标，在合法等待集合内二分；不沿用固定两毫秒候选"}};
                    return middle;
                }
            }
        }
        int bound=21600000,ceiling=21600001;
        for(const auto& trial:seed_trials) {
            const auto prior=CalibrationRequest::parse(trial.at("baseline"));
            if(attempts-trial.at("seq").get<int>()>=24||trial.at("start").get<int>()<seed_epoch
                ||prior.key()!=current.key()
                ||(trial.at("outcome")!="overshoot"&&trial.at("outcome")!="worse"))continue;
            const auto old=trial.at("before").get<std::vector<int>>();
            if(sign(median(old))!=sign(centre)||std::abs(median(old)-centre)>1)continue;
            const int previous=trial.at("candidate_seed_ms").get<int>()-current.seed_ms;
            if(sign(previous)==sign(r->seed_ms-current.seed_ms)) {
                bound=std::min(bound,std::max(1,std::abs(previous)/2));ceiling=std::min(ceiling,std::abs(previous));
            }
        }
        if(std::abs(r->seed_ms-current.seed_ms)<=bound&&!seed_retry_blocked(*r))return r;
        if(!fine)for(int step=std::abs(delta)-1;step>=1;--step) {
            auto smaller=seed_candidate_raw(sign(delta)*step,false);
            if(smaller&&std::abs(smaller->seed_ms-current.seed_ms)<=bound&&!seed_retry_blocked(*smaller))return smaller;
        }
        // Sparse table steps may have no half-size point. Still prefer a
        // strictly smaller table step before a bounded millisecond comparison.
        if(!fine)for(int step=1;step<std::abs(delta);++step) {
            auto smaller=seed_candidate_raw(sign(delta)*step,false);
            if(smaller&&std::abs(smaller->seed_ms-current.seed_ms)<ceiling&&!seed_retry_blocked(*smaller))return smaller;
        }
        auto smaller=seed_candidate_raw(delta,true);
        if(smaller&&std::abs(smaller->seed_ms-current.seed_ms)<=bound&&!seed_retry_blocked(*smaller))return smaller;
        // A noise-scale/unknown result does not prove that the direction is bad.
        // Try a different, bounded legal wait instead of repeating the same 2 ms.
        for(int step:{4,6,8}) {
            auto other=seed_wait(current.seed_ms+direction*step);
            if(other&&sign(other->seed_ms-current.seed_ms)==direction&&std::abs(other->seed_ms-current.seed_ms)<=std::min(bound,8)
                &&!seed_retry_blocked(*other)) {
                seed_diagnostic={{"status","different_candidate"},{"candidate_seed_ms",other->seed_ms},
                    {"reason","上一候选缺信息或无可辨响应，有限探索另一合法等待；原候选继续退避"}};
                return other;
            }
        }
        seed_diagnostic={{"status","retry_backoff"},{"reason","可执行 Seed 候选仍在退避或缺少新的同场景分布，保留请求"}};
        return {};
    }
    bool adjust_seed(const std::vector<Sample>& ss,bool urgent=false) {
        if(ss.size()<2||ss.back().seq<=seed_watermark)return false;
        if(std::count_if(ss.begin(),ss.end(),[&](auto s){return s.seq>seed_watermark;})<2)return false;
        if(std::count_if(ss.begin(),ss.end(),[](auto s){return s.error==0;})>=2)return false;
        if(urgent&&ss.size()>=3&&std::none_of(ss.begin(),ss.end(),[](auto s){return s.error==0;})
            &&std::all_of(ss.begin(),ss.end(),[&](auto s){return sign(s.error)==sign(ss.back().error);})) {
            const int centre=median([&]{std::vector<int> out;for(auto s:ss)out.push_back(s.error);return out;}());
            auto r=seed_candidate(std::clamp(centre,-4,4),std::abs(centre)==1);
            if(r&&launch(*r,std::abs(centre)==1?"SEED_FINE":"SEED","目标 Seed 连续缺失，给 Seed 搜索恢复机会；帧参数保持",ss))return true;
        }
        const int a=ss[ss.size()-2].error,b=ss.back().error;
        if(std::abs(a)>=2&&std::abs(b)>=2&&sign(a)==sign(b)) {
            auto r=seed_candidate(std::clamp(median({a,b}),-4,4),false);
            if(r&&launch(*r,"SEED","同向 Seed 偏移；按近期过冲缩步，最多四索引修正",ss))return true;
        }
        if(ss.size()==6&&std::none_of(ss.begin(),ss.end(),[](auto s){return s.error==0;})) {
            int pos=0,neg=0;std::vector<int> vals;for(auto s:ss){pos+=s.error>0;neg+=s.error<0;vals.push_back(s.error);}
            const int centre=median(vals);
            if(pos>=5||neg>=5) {
                const bool small=std::all_of(ss.begin(),ss.end(),[](auto s){return std::abs(s.error)<=1;});
                auto r=seed_candidate(small?sign(centre):std::clamp(centre,-1,1),small);
                if(r&&launch(*r,small?"SEED_FINE":"SEED","Seed 持续偏一侧，结合近期试探进行有界精调",ss))return true;
            } else if(pos&&neg) {
                auto r=seed_candidate(1,true);
                if(r&&launch(*r,"SEED_FINE","Seed 两侧都有但没有目标值，有界配对比较毫秒候选",ss,false,true))return true;
            }
        }
        return false;
    }
    // This authorizes a bounded trial, not an A/B gain or a predicted landing.
    // Two strong target observations can dispatch now; weaker margins also
    // need repeats within another actual Seed, never pooled cross-Seed votes.
    bool prompt_near_f2() {
        if(!probe.is_null()||model_conflicts>=2)return false;
        for(const auto& trial:phase_trials)if(trial.at("seed")==target&&trial.at("outcome")=="contrary"
            &&attempts-trial.at("seq").get<int>()<24&&same_frame_group(CalibrationRequest::parse(trial.at("baseline")),current)
            &&std::abs(CalibrationRequest::parse(trial.at("baseline")).f2-current.f2)<=8)return false;
        const int floor=std::max({budget_base,frame_watermark,seed_epoch,attempts-6});
        const auto raw=frames(current,target,false,floor,24),samples=stable_phases(raw);
        if(samples.size()<2||raw.size()!=samples.size())return false;
        const auto c=cluster(samples,tv,period);
        const double centre=precise_median([&]{std::vector<int> out;for(auto s:samples)out.push_back(int(tv?calibration_phase(s.error,period).r:s.error));return out;}());
        if(!c.valid||c.span>4||std::abs(centre)<4||std::abs(centre)>8)return false;
        const int delta=-even(int(centre));if(std::abs(delta)<4||std::abs(delta)>8)return false;
        int min_abs=100000000;
        for(auto s:samples) {
            const auto p=tv?calibration_phase(s.error,period):CalibrationPhase{0,s.error};
            if(std::abs(p.q)>1)return false; // Preserve whole-ADV coarse recovery priority.
            const int r=int(p.r);min_abs=std::min(min_abs,std::abs(r));
            if(sign(r)!=sign(centre)||std::abs(r)<=2||std::abs(r+delta)>std::abs(r)-2)return false;
        }
        // A recent possible zero/crossing/outlier is counter-evidence to this
        // fast dispatch, even when its candidate set cannot identify an ADV.
        for(const auto& row:records) {
            if(row.at("seq").get<int>()<=floor||CalibrationRequest::parse(row.at("request")).key()!=current.key())continue;
            const auto& e=row.at("evidence");const auto& obs=row.at("observation");
            if(e.at("joint_known").get<bool>()) {
                const int r=int(e.at("r"));if(std::abs(r)<=2||sign(r)!=sign(centre)||std::abs(phase_distance(r-centre,tv,period))>4)return false;
            } else if(obs.value("overflow",false)||!obs.value("independent_candidates",true))return false;
            else for(const auto& candidate:obs.value("candidates",Json::array()))if(candidate.is_object()&&candidate.contains("seed_index")&&candidate.contains("adv")) {
                const int error=candidate.at("adv").get<int>()-target_adv;
                const int r=int(tv?calibration_phase(error,period).r:error);
                if(std::abs(r)<=2||sign(r)!=sign(centre)||std::abs(phase_distance(r-centre,tv,period))>4)return false;
            }
        }
        Json corroborating=Json::array();
        for(const auto& [seed,values]:phase_groups(current,floor))if(seed!=target) {
            const auto stable=stable_phases(values);const auto sc=cluster(stable,tv,period);
            if(stable.size()>=2&&stable.size()==values.size()&&sc.valid&&sc.span<=4&&sign(sc.centre)==sign(centre)
                &&std::abs(phase_distance(sc.centre-centre,tv,period))<=4)corroborating.push_back({{"seed_index",seed},{"observations",sample_json(stable)}});
        }
        if(min_abs<5&&corroborating.empty())return false;
        Json step={{"scope","target_seed"},{"prompt_near",true},{"evidence_after",floor},{"step_limit",8},{"delta",delta},
            {"target_samples",sample_json(samples)},{"target_phase_centre",centre},{"target_phase_min_abs",min_abs},
            {"corroborating_cohorts",corroborating},{"gain_verified",false},
            {"basis",min_abs>=5?"同请求目标 Seed 至少两份同向落点明确在噪声区外，有限小修正不再等待第三份目标落点":
                "目标 Seed 两份同向近区偏差，另一个实际 Seed 各自重复支持；仅发起有界修正，不混票验证增益"}};
        auto r=current;r.f2+=delta;
        if(!legal(r)||cooled(current,r))return false;
        return launch(r,"F2","目标圈内偏差持续超出正负二，立即派发有界 F2 "+std::to_string(delta)+"；实际响应另行验收",samples,false,false,step);
    }
    struct LocalPhasePlan { std::vector<Sample> samples; Json details; int delta=0, score=0; bool priority=false; };
    std::optional<LocalPhasePlan> local_phase_plan(const std::vector<Sample>& ss) {
        std::map<int,std::vector<Sample>> groups;
        for(auto s:independent_frames(current,frame_watermark,24))if(s.seq>attempts-18)groups[s.seed].push_back(s);
        const auto target_frames=frames(current,target,false,budget_base,8);
        if(std::count_if(target_frames.begin(),target_frames.end(),[&](auto s){return s.seq>attempts-18;})>=2)return {};
        std::vector<int> seed_errors;for(auto s:ss)if(s.seq>budget_base)seed_errors.push_back(s.error);
        const int seed_distance=std::abs(median(seed_errors));
        const bool urgent_seed=ss.size()>=2&&ss[ss.size()-2].seq>budget_base&&std::abs(ss.back().error)>=4&&std::abs(ss[ss.size()-2].error)>=4
            &&sign(ss.back().error)==sign(ss[ss.size()-2].error);
        int seed_failures=0;
        for(const auto& trial:seed_trials)if(attempts-trial.at("seq").get<int>()<48
            &&std::abs(current.seed_ms-trial.at("baseline_seed_ms").get<int>())<=8
            &&(trial.at("outcome")=="overshoot"||trial.at("outcome")=="worse"))++seed_failures;
        std::optional<LocalPhasePlan> best;
        for(const auto& [seed,raw]:groups) {
            if(seed==target||raw.back().seq<=attempts-6)continue;
            const auto samples=stable_phases(raw);const auto c=cluster(samples,tv,period);
            if(samples.size()<2||samples.size()*4<raw.size()*3||!c.valid) {
                if(raw.size()>=2)phase_diagnostic={{"status","phase_unstable"},{"reason","同一实际 Seed 相位分裂或刚出现离群；保留全部落点，等待后续一致观察"},
                    {"cohorts",cohort_report(Cohorts{{seed,raw}})}};
                continue;
            }
            if(std::abs(c.centre)<=8)continue;
            bool target_conflict=false;
            for(auto s:target_frames)if(s.seq>attempts-18) {
                const int p=tv?int(calibration_phase(s.error,period).r):s.error;
                if(std::abs(p)<=8||sign(p)!=sign(c.centre)||std::abs(tv?calibration_phase(p-c.centre,period).r:p-c.centre)>4)target_conflict=true;
            }
            for(auto s:circle_samples(current))if(s.seq>std::max(attempts-18,budget_base)&&s.phase_bound<=8)target_conflict=true;
            if(target_conflict)continue;
            const auto key=group_key(current,seed);int validated=0,contrary=0,consecutive=0,cursor=current.f2;
            for(auto it=phase_trials.rbegin();it!=phase_trials.rend();++it) {
                if(attempts-it->at("seq").get<int>()>=24||it->at("seed")!=seed)continue;
                const auto a=CalibrationRequest::parse(it->at("baseline")),b=CalibrationRequest::parse(it->at("candidate"));
                if(group_key(a,seed)!=key||sign(b.f2-a.f2)!=-sign(c.centre))continue;
                if(it->at("outcome")=="contrary"&&std::abs(a.f2-current.f2)<=8)++contrary;
                if(it->at("outcome")=="supported") {
                    consecutive+=it->at("seq").get<int>()>seed_watermark;
                    if(b.f2==cursor){++validated;cursor=a.f2;}
                }
            }
            if(contrary>=2) {
                phase_diagnostic={{"status","local_response_paused"},{"evidence_seed_index",seed},
                    {"reason","同一实际 Seed 的两次 F2 响应不符，暂停该局部试探，等待新分布或 Seed 调整"}};
                continue;
            }
            Json corroborating=Json::array();
            for(const auto& [other,values]:groups)if(other!=seed) {
                const auto repeats=stable_phases(values);const auto oc=cluster(repeats,tv,period);
                if(repeats.size()>=2&&repeats.size()*4>=values.size()*3&&oc.valid&&sign(oc.centre)==sign(c.centre)
                    &&std::abs(tv?calibration_phase(oc.centre-c.centre,period).r:oc.centre-c.centre)<=4)corroborating.push_back(other);
            }
            int cap=samples.size()>=4&&c.span<=2?24:16;
            std::string basis=cap==24?"四次同实际 Seed 稳定相位，尚未验证局部增益":"两次同实际 Seed 稳定相位，尚未验证局部增益";
            if(!corroborating.empty()){cap=32;basis="不同实际 Seed 分别重复支持一致相位；验收仍限定发起 Seed";}
            if(validated>0){cap=validated>=2?64:32;basis="当前请求链已验证 "+std::to_string(validated)+" 次同实际 Seed 局部响应";}
            if(!validated&&corroborating.empty()&&samples.size()<4&&samples.back().seq-samples.front().seq>6) {
                cap=8;basis="相位基线跨越多轮，先用八 ADV 验证局部响应";
            }
            if(contrary){cap=4;basis="已有同一基线的 F2 反证，缩步并优先重查 Seed";}
            const int room=c.centre>0?current.f2:config.value("f2_max",2000000)-current.f2;
            const int delta=-sign(c.centre)*even(std::min({std::abs(c.centre),cap,room}));
            if(!delta)continue;
            const bool close_seed=(!urgent_seed&&seed_distance<=3)||(seed_failures>0&&seed_distance<=5
                &&(samples.size()>=3||!corroborating.empty()||validated>0));
            const bool priority=close_seed&&!contrary&&consecutive<3;
            Json details={{"scope","non_target_seed"},{"evidence_seed_index",seed},{"phase_centre",c.centre},
                {"same_seed_samples",samples.size()},{"corroborating_seed_indices",corroborating},{"validated_local_actions",validated},
                {"recent_contrary",contrary},{"recent_seed_failures",seed_failures},{"step_limit",cap},{"delta",delta},
                {"basis",basis},{"priority_before_seed",priority}};
            const int score=(priority?1000:0)+validated*100+int(corroborating.size())*10+int(samples.size());
            if(!best||score>best->score)best=LocalPhasePlan{samples,details,delta,score,priority};
        }
        if(best)phase_diagnostic={{"status",best->priority?"ready":"seed_priority"},{"candidate",best->details},
            {"reason",best->priority?"稳定大相位证据支持先验证 F2":best->details.at("recent_contrary").get<int>()?
                "F2 已有反证，先验证 Seed":"Seed 偏差较大或已连续验证三次 F2，先给 Seed 调整机会"}};
        return best;
    }
    bool provisional_f2(const std::vector<Sample>& ss,bool recovery=false,bool priority_only=false) {
        const auto plan=local_phase_plan(ss);if(!plan||(priority_only&&!plan->priority))return false;
        auto r=current;r.f2+=plan->delta;
        const auto reason="同一非目标 Seed 的稳定圈内偏移，F2 单轴 "+std::to_string(plan->delta)+
            "（上限 "+std::to_string(plan->details.at("step_limit").get<int>())+"；"+plan->details.at("basis").get<std::string>()+"）";
        if(launch(r,"F2",reason,plan->samples,recovery,false,plan->details))return true;
        phase_diagnostic={{"status","cooldown"},{"candidate",plan->details},{"reason","F2 候选处于冷却，等待同一实际 Seed 的新证据"}};return false;
    }
    bool parity_probe(const std::vector<Sample>& samples,bool recovery=false) {
        auto r=current;auto c=cluster(samples,tv,period);if(!c.valid)c.centre=0;int delta=c.centre>0?-1:1;
        if(c.centre==0)delta=current.f1>0?-1:1;if(current.f1+delta<0)delta=1;
        r.f1+=delta;
        if(config.value("f1_probe_enabled",true)&&legal(r)) {
            auto exact=frames(current,target,false,0,24);
            parity_diagnostic=f1_retry_gate(r,exact);
            if(parity_diagnostic.at("status")=="eligible") {
                const bool retry=parity_diagnostic.at("retry");
                if(retry)std::erase_if(exact,[&](auto s){return s.seq<=parity_diagnostic.at("last_trial_seq").get<int>();});
                std::vector<int> circle_seqs;for(auto s:exact)if(!tv||calibration_phase(s.error,period).q==0)circle_seqs.push_back(s.seq);
                if(!circle_seqs.empty()) {
                    const int first=circle_seqs[circle_seqs.size()>6?circle_seqs.size()-6:0];
                    std::erase_if(exact,[&](auto s){return s.seq<first;});
                }
                const auto reason="新鲜目标圈近区持续奇数，"+std::string(retry?"退避后以短预算复核 F1 ":"有界探测 F1 ")+std::to_string(delta);
                if(!launch(r,"F1",reason,exact,recovery))return false;
                const int limit=std::min(6,parity_diagnostic.at("remaining_budget").get<int>());
                probe["f1_retry"]=retry;probe["f1_max_limit"]=limit;probe["limit"]=retry?std::min(3,limit):limit;
                probe["f1_next_backoff"]=std::min(48,12*(1<<std::min(2,parity_diagnostic.at("prior_failures").get<int>())));
                decide("F1",reason,exact);return true;
            }
            // Missing target-circle B data is an information gap, not a parity
            // failure that licenses replacing it with another long menu trial.
            if(!parity_diagnostic.at("allow_menu").get<bool>())return false;
        }
        if(!config.value("menu_probe_enabled",true))return false;
        r=current;r.menu=!r.menu;
        int cost=114;
        if(!menu_cost.is_null()&&menu_cost.value("validated",false))cost=menu_cost.at("estimate");
        r.f2+=r.menu?-even(cost):even(cost);
        return launch(r,"MENU","菜单独立分支配对探测；显式偶数 F2 成本补偿",samples,recovery,true);
    }
    bool neighbor_tv_seed(const std::vector<Sample>& fs,int seed,bool recovery) {
        if(!tv)return false;
        auto exact=fs;std::erase_if(exact,[&](auto s){return !s.exact||s.seq<=attempts-18;});
        const auto unique=phase_samples(exact,true,period);const auto c=cluster(unique,true,period);
        if(unique.size()<2||!c.valid||std::abs(c.centre)>4)return false;
        const auto bounds=circle_samples(current,0,8,seed);
        if(bounds.size()<3||bounds.back().seq<=attempts-6)return false;
        int low=100000000,high=-100000000,fresh=0;
        for(auto s:bounds){low=std::min(low,s.low);high=std::max(high,s.high);fresh+=s.seq>frame_watermark;}
        if(fresh<2||high-low>2)return false;
        int delta=high<0?1:low>0?-1:0;
        if(!delta&&recovery&&((low==0&&high==1)||(low==-1&&high==0))) {
            const int possible=int(std::count_if(bounds.begin(),bounds.end(),[](auto s){return s.low<=0&&s.high>=0;}));
            if(possible*2<=int(bounds.size()))delta=high>0?-1:1;
        }
        if(!delta)return false;
        if(seed!=target) {
            // This is a provisional same-actual-Seed comparison, not target
            // coverage. Preserve any observed target-circle reachability and
            // do not transfer a conflicting phase across actual Seeds.
            for(auto s:circle_samples(current))if(s.seq>attempts-18) {
                if((delta<0&&s.low<=0)||(delta>0&&s.high>=0)||s.phase_bound>8)return false;
            }
            for(auto s:frames(current,target,false,0,8))if(s.seq>attempts-18) {
                const auto p=calibration_phase(s.error,period);
                if(p.q==0||sign(p.q)==sign(delta)||std::abs(calibration_phase(p.r-c.centre,period).r)>4)return false;
            }
        }
        auto r=current;r.tv+=delta;
        return tv_budget(r,12)&&launch(r,"TV_NEIGHBOR",seed==target?"近期目标圈覆盖不足，保持 F2 并有界比较相邻 TV":
            "同一实际 Seed 的圈位持续偏同侧，保持 F2 并有界对照相邻 TV；不视为目标 Seed 覆盖",unique,recovery,true);
    }
    bool neighbor_tv(const std::vector<Sample>& fs,bool recovery=false) {
        if(!tv)return false;
        if(neighbor_tv_seed(fs,target,recovery))return true;
        std::map<int,std::vector<Sample>> groups;
        for(auto s:independent_frames(current,0,12))if(s.seed!=target)groups[s.seed].push_back(s);
        for(const auto& [seed,values]:groups)if(neighbor_tv_seed(values,seed,recovery))return true;
        return false;
    }
    bool resume_phase_information() {
        for(auto it=phase_trials.rbegin();it!=phase_trials.rend();++it) {
            const int seq=it->at("seq");if(attempts-seq>=24||it->at("outcome")!="inconclusive")continue;
            const auto a=CalibrationRequest::parse(it->at("baseline")),b=CalibrationRequest::parse(it->at("candidate"));
            if(std::abs(b.f2-a.f2)<=2)continue; // A two-ADV signal cannot fund a sparse-witness repair.
            if(a.key()!=current.key()||std::any_of(phase_trials.begin(),phase_trials.end(),[&](const auto& trial){
                return trial.value("repair_parent_seq",0)==seq||(trial.at("seq").template get<int>()>seq&&trial.at("outcome")=="contrary"
                    &&CalibrationRequest::parse(trial.at("baseline")).key()==a.key()&&CalibrationRequest::parse(trial.at("candidate")).key()==b.key());}))continue;
            auto old=phase_groups(b,it->value("start",seq));
            std::vector<int> order{target};for(const auto& [seed,raw]:old)if(seed!=target)order.push_back(seed);
            for(int seed:order) {
                if(model_conflicts>=2&&seed!=target)continue;
                const auto candidate=stable_phases(old[seed],3);if(candidate.size()<3)continue;
                const auto control=stable_phases(frames(a,seed,false,candidate.back().seq,24));
                if(control.size()<2)continue;
                const auto key=a.key()+">"+b.key();
                if(cooldown.contains(key)&&attempts<cooldown.at(key).value("retry_until",0))continue;
                if(cooldown.contains(key)&&cooldown.at(key).at("seq")==seq)cooldown.erase(key);
                Json step={{"scope",seed==target?"target_seed":"non_target_seed"},{"basis","旧候选 B 数据保留，现已补齐同 Seed A 基线"},
                    {"evidence_repair",true},{"delta",b.f2-a.f2},{"step_limit",std::abs(b.f2-a.f2)}};
                if(!launch(b,"F2","信息补齐：恢复原候选对照，验证同 Seed 返回 B；不另开噪声级小步",control,true,false,step))continue;
                probe["repair"]={{"seed",seed},{"start",attempts},{"phase","B"},{"return_start",attempts},
                    {"control",sample_json(control)},{"initial_candidate",sample_json(candidate)},{"parent_seq",seq}};
                probe["limit"]=3;
                decide("F2_INFO_REPAIR","先前 B 观察未丢弃；已有同 Seed A 对照，最多三次返回 B 验证该请求",control);return true;
            }
        }
        return false;
    }
    void recover(const std::vector<Sample>& fs,const std::vector<Sample>& ss) {
        state="RECOVER";last_recovery=attempts;
        if(seed_starved()) {
            if(model_conflicts<2&&provisional_f2(ss,true,true))return;
            if(adjust_seed(ss,true))return;
        }
        if(coarse_tv(true))return;
        if(resume_tv_information())return;
        if(neighbor_tv(fs,true))return;
        if(resume_phase_information())return;
        const auto exact=stable_phases(frames(current,target,false,frame_watermark,24));
        const auto exact_phase=cluster(exact,tv,period);
        if(model_conflicts>=2){
            if(exact.size()>=2&&exact_phase.valid&&std::abs(exact_phase.centre)>2
                &&(std::abs(exact_phase.centre)>8||(exact.size()>=4&&exact_phase.span==0))) {
                auto r=current;r.f2+=std::abs(exact_phase.centre)>8?-even(std::clamp(exact_phase.centre,-16,16)):(exact_phase.centre>0?-2:2);
                if(launch(r,"F2","重复响应反证后，用可辨识步长重新比较；各臂按同一实际 Seed 验收",exact,true,true))return;
            }
            current=incumbent;decide("MODEL_REBUILD","局部响应冲突，缺少重新验证依据，保留检查点",fs);return;
        }
        if(fs.size()<2&&ss.size()<2){++recovery_failures;decide("OBSERVATION_BOTTLENECK","停滞：独立证据不足，仅保留候选共同界限，不猜选实际 ADV",fs);return;}
        if(parity_suspect()&&parity_probe(fs,true))return;
        if(provisional_f2(ss,true,true))return;
        if(ss.size()>=2&&std::count_if(ss.begin(),ss.end(),[&](auto s){return s.seq>seed_watermark;})>=2
            &&std::none_of(ss.begin(),ss.end(),[](auto s){return s.error==0;})) {
            std::vector<int> e;for(auto s:ss)e.push_back(s.error);int direction=sign(median(e));if(!direction)direction=1;
            auto r=seed_candidate(direction,true);if(r&&launch(*r,"SEED_FINE","停滞恢复：比较一个合法毫秒级 Seed 候选",ss,true,true))return;
        }
        if(exact.size()>=2&&exact_phase.valid&&std::abs(exact_phase.centre)>2
            &&(std::abs(exact_phase.centre)>8||(exact.size()>=4&&exact_phase.span==0))) {
            const bool small=std::abs(exact_phase.centre)<=8;
            auto r=current;r.f2+=small?(exact_phase.centre>=0?-2:2):-even(std::clamp(exact_phase.centre,-16,16));
            if(launch(r,"F2",small?"同 Seed 四次零跨度相位支持小步配对":"大相位停滞恢复使用有界可辨识步长，不退成噪声级小步",exact,true,small))return;
        }
        if(provisional_f2(ss,true))return;
        ++recovery_failures;current=incumbent;decide("RECOVER_HOLD","没有可执行且有依据的候选，保持 incumbent 并降低探索频率",fs);
    }
    void evaluate() {
        refresh_seed_epoch();
        validate_responses();
        auto fs=frames(current,target),ss=seeds(current);
        const auto coverage_now=coverage(current);
        if(!established_near&&coverage_now.at("near").get<int>()>=2) {established_near=true;last_progress=attempts;incumbent=current;}
        if(!probe.is_null()) {
            const std::string completed_axis=probe.at("kind");check_probe();
            if(probe.is_null()&&last_decision.at("action")=="ACCEPT"&&completed_axis!="F2") {
                const auto completed=last_decision;
                if(prompt_near_f2())last_decision["completed_probe"]={{"axis",completed_axis},{"action","ACCEPT"},
                    {"reason",completed.at("reason")},{"request",completed.at("next_request")},{"round_id",completed.at("round_id")}};
            }
            return;
        }
        if(prompt_near_f2())return;
        // Do not interrupt an axis in flight. At a completed probe boundary,
        // twelve missing target Seeds give fresh Seed evidence a turn first.
        if(seed_starved()) {
            if(model_conflicts<2&&provisional_f2(ss,false,true))return;
            if(adjust_seed(ss,true))return;
        }
        if(coarse_tv())return;
        if(resume_tv_information())return;
        if(resume_phase_information())return;
        if(model_conflicts>=2){
            state="RECOVER";current=incumbent;
            if(rebuild_since>=0&&attempts-rebuild_since>=12&&attempts-last_recovery>=24){recover(frames(current,target),seeds(current));return;}
            decide("MODEL_REBUILD","局部响应两次冲突，冻结积分；冷却后有界重建当前路线响应",fs);return;
        }
        const int interval=recovery_failures>=2?24:12;
        if(attempts-last_progress>=12&&attempts-last_recovery>=interval){recover(fs,ss);return;}
        if(attempts<verification_until) {
            state="VERIFY";decide("RESTORE_VERIFY","恢复后收集新的独立观察，尚未确认目标近区",fs);return;
        }
        if(state=="HOLD"&&attempts<hold_until&&!parity_suspect()) {
            const auto recent=frames(current,target,false,hold_until-2);
            bool drifted=recent.size()>=2&&std::all_of(recent.end()-2,recent.end(),[&](auto s){auto p=tv?calibration_phase(s.error,period):CalibrationPhase{0,s.error};return std::abs(p.r)>8||std::abs(p.q)>1;});
            if(!drifted){decide("HOLD","目标圈近区，保持剩余真实尝试；相邻圈不打断",fs);return;}
        }
        state="OBSERVE";
        const bool new_near=!fs.empty()&&fs.back().seq==attempts&&is_near(fs.back());
        if(new_near&&!hold_claims.contains(current.key())) {
            hold_claims.insert(current.key());hold_until=attempts+2;state="HOLD";decide("HOLD","目标圈可达，保持接下来两次真实尝试",fs);return;
        }
        if(parity_suspect()&&parity_probe(fs))return;
        auto c=cluster(fs,tv,period);
        // Every dispatch requires fresh evidence after the previous frame action.
        const int fresh=int(std::count_if(fs.begin(),fs.end(),[&](auto s){return s.seq>frame_watermark&&s.exact;}));
        // Boundary clusters still permit bounded exact-request F2 actions.
        // Only cross-request projection is suspended there; otherwise a stable
        // +/-156 centre would become an artificial dead zone.
        if(c.valid&&fresh>=2) {
            int delta=0;
            if(fs.size()>=2) {
                std::vector<Sample> pair(fs.end()-2,fs.end());auto pc=cluster(pair,tv,period);
                if(pc.valid&&pc.span<=4&&std::abs(pc.centre)>8)delta=-even(std::clamp(pc.centre,-128,128));
            }
            if(!delta&&fs.size()>=3&&std::abs(c.centre)>2)delta=-even(std::clamp(c.centre,-8,8));
            if(!delta&&fs.size()>=4&&std::abs(c.centre)==2&&attempts>=hold_until) {
                bool stable=std::all_of(fs.end()-4,fs.end(),[&](auto s){return s.error!=0&&sign(s.error)==sign(c.centre)&&(!tv||calibration_phase(s.error,period).q==0);});
                if(stable)delta=-even(c.centre);
            }
            if(delta) {
                Json step=Json::object();
                int target_failures=0;
                for(const auto& trial:phase_trials)if(trial.at("seed")==target&&trial.at("outcome")=="contrary"
                    &&attempts-trial.at("seq").get<int>()<24&&same_frame_group(CalibrationRequest::parse(trial.at("baseline")),current)
                    &&std::abs(CalibrationRequest::parse(trial.at("baseline")).f2-current.f2)<=8)++target_failures;
                if(target_failures) {
                    delta=std::clamp(delta,-8,8);step={{"scope","target_seed"},{"step_limit",8},{"delta",delta},
                        {"basis","目标 Seed 已有可比响应反证，缩为可辨识的八 ADV；不继续大步积分"}};
                }
                const bool retained=std::any_of(phase_trials.rbegin(),phase_trials.rend(),[&](const auto& trial){return trial.at("outcome")=="retained"
                    &&attempts-trial.at("seq").template get<int>()<=12&&CalibrationRequest::parse(trial.at("candidate")).key()==current.key();});
                if(retained&&!target_failures){delta=std::clamp(delta,-32,32);step={{"scope","target_seed"},{"step_limit",32},{"delta",delta},
                    {"basis","目标 Seed 的新稳定基线；前一步仅相位暂用，下一步限制为三十二"}};}
                auto r=current;r.f2+=delta;
                if(launch(r,"F2","稳定圈内偏移，F2 单轴偶数步 "+std::to_string(delta),fs,false,false,step)) {
                    return;
                }
            }
        }
        if(neighbor_tv(fs))return;
        if(provisional_f2(ss,false,true))return;
        if(adjust_seed(ss))return;
        if(provisional_f2(ss))return;
        decide("OBSERVE",phase_diagnostic.is_null()?"保持请求，等待独立证据；未知落点不计零误差":phase_diagnostic.at("reason").get<std::string>(),fs);
    }
};

CalibrationSession::CalibrationSession(Json config):impl_(std::make_shared<Impl>(std::move(config))){}
bool CalibrationSession::begin() {
    auto& s=*impl_;
    if(s.stopped||!s.success.is_null())return false;
    if(s.active>=0&&!s.records.at(s.active).value("completed",false))complete({{"source","unfinished_attempt"}});
    const int budget=s.config.value("max_attempts",0);
    if(budget>0&&s.attempts-s.budget_base>=budget){s.stopped=true;s.decide("STOP_BUDGET","已达到本次运行真实尝试上限，保存未成功检查点",{});return false;}
    require(s.legal(s.current),"拒绝发送非法等待");
    s.rejections=Json::array();s.phase_diagnostic=nullptr;s.parity_diagnostic=nullptr;s.tv_diagnostic=nullptr;s.seed_diagnostic=nullptr;
    ++s.attempts;s.last=s.current;s.active=int(s.records.size());
    if(s.records.size()>=64){s.records.erase(s.records.begin(),s.records.begin()+32);s.active=int(s.records.size());}
    s.records.push_back({{"id","attempt-"+std::to_string(s.attempts)},{"seq",s.attempts},{"run_seq",s.attempts-s.budget_base},{"request",s.last.json()},
        {"observation",{{"source","executing"}}},{"evidence",s.evidence(Json::object())},{"sent_waits",Json::array()},{"completed",false}});
    return true;
}
Json CalibrationSession::complete(const Json& observation) {
    auto& s=*impl_;require(s.active>=0,"尚无实际执行请求");require(observation.is_object(),"观察必须为对象");
    auto& row=s.records.at(s.active);
    if(observation.contains("round_id"))require(observation.at("round_id")==row.at("id"),"观察 round_id 与当前尝试不符");
    // A confirmed target result always wins, including after an ambiguous read.
    if(observation.value("target_shiny",false)) {
        s.success={{"kind","target_shiny"},{"source",observation.value("source",std::string("target_detector"))},
            {"round_id",row.at("id")},{"executed_request",row.at("request")},{"sent_waits",row.value("sent_waits",Json::array())}};
        row["observation"]=observation;row["evidence"]=s.evidence(Json::object());row["completed"]=true;
        s.current=s.incumbent=s.last;s.probe=nullptr;s.state="SUCCESS";s.decide("SUCCESS","已确认目标出闪，保存实际请求，无需反查",{});return s.last_decision;
    }
    if(!s.success.is_null())return s.last_decision;
    const bool duplicate=row.at("completed").get<bool>();
    row["observation"]=observation;row["evidence"]=s.evidence(observation);row["completed"]=true;
    if(duplicate){s.last_decision["evidence_updated"]=true;return s.last_decision;}
    s.evaluate();return s.last_decision;
}
CalibrationRequest CalibrationSession::next_request() const{return impl_->current;}
Json CalibrationSession::decision() const{return impl_->last_decision;}
Json CalibrationSession::last_round() const {return impl_->records.empty()?Json(nullptr):impl_->records.back();}
Json CalibrationSession::search_prediction() const {
    const auto& s=*impl_;std::vector<int> centres;Json ids=Json::array();
    // This translates a search hint, never an observed landing or calibration
    // sample. The reverse scanner also searches the original target window.
    for(auto it=s.records.rbegin();it!=s.records.rend()&&centres.size()<6;++it) {
        const auto& e=it->at("evidence");
        if(it->at("seq").get<int>()<=s.attempts-24||!e.at("joint_known").get<bool>())continue;
        const auto r=CalibrationRequest::parse(it->at("request"));
        if(r.f1!=s.current.f1||r.menu!=s.current.menu||std::abs(r.tv-s.current.tv)>4||std::abs(r.f2-s.current.f2)>128)continue;
        const int delta=(s.current.tv-r.tv)*s.period+s.current.f2-r.f2;
        const int centre=e.at("adv").get<int>()+delta;
        if(centre<0||centre>100000000)continue;
        centres.push_back(centre);ids.push_back(it->at("id"));
    }
    if(centres.empty())return nullptr;
    return {{"centre",median(centres)},{"target_adv",s.target_adv},{"source","independent_landing_wait_translation_search_only"},
        {"evidence_round_ids",ids},{"request",s.current.json()}};
}
void CalibrationSession::record_wait(const std::string& axis,int milliseconds) {
    auto& s=*impl_;require(milliseconds>=0&&milliseconds<=21600000,"实际发送了非法等待");
    if(s.active<0||s.records.at(s.active).at("completed").get<bool>())return;
    s.records.at(s.active)["sent_waits"].push_back({{"axis",axis},{"milliseconds",milliseconds}});
}
Json CalibrationSession::snapshot() const {
    const auto& s=*impl_;
    return {{"schema",2},{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",s.period},
        {"phase_evidence_version",phase_evidence_version},{"evidence_epoch_start",s.budget_base},
        {"target_seed_index",s.target},{"target_adv",s.target_adv},{"tv_enabled",s.tv},{"context",s.config.value("context",Json::object())},
        {"state",s.state},{"attempts",s.attempts},{"run_attempts",s.attempts-s.budget_base},{"last_executed_request",s.attempts?s.last.json():Json(nullptr)},
        {"next_request",s.current.json()},{"incumbent",s.incumbent.json()},{"success",s.success},{"records",s.records},
        {"probe",s.probe},{"hold_claims",s.hold_claims},{"hold_until",s.hold_until},{"cooldown",s.cooldown},
        {"frame_watermark",s.frame_watermark},{"seed_watermark",s.seed_watermark},{"projections",s.projections},
        {"responses",s.responses},{"seed_trials",s.seed_trials},{"phase_trials",s.phase_trials},{"menu_cost",s.menu_cost},{"model_conflicts",s.model_conflicts},
        {"f1_trials",s.f1_trials},{"reachability_prior",s.reachability_prior},
        {"tv_trials",s.tv_trials},{"seed_search_epoch",s.seed_epoch},
        {"last_progress",s.last_progress},{"last_recovery",s.last_recovery},{"recovery_failures",s.recovery_failures},
        {"established_near",s.established_near},{"decision",s.last_decision}};
}
void CalibrationSession::restore(const Json& c) {
    auto& s=*impl_;
    require(c.value("schema",0)==2&&c.value("controller_version",0)==2&&c.value("policy_version",0)==3&&c.value("tv_adv_per_frame",0)==s.period,"旧缓存版本隔离，不能恢复");
    require(c.value("phase_evidence_version",0)<=phase_evidence_version,"检查点相位证据协议较新，不能恢复");
    require(c.at("target_seed_index")==s.target&&c.at("target_adv")==s.target_adv&&c.at("tv_enabled")==s.tv
        &&c.at("context")==s.config.value("context",Json::object()),"检查点不属于当前目标或场景");
    // Pending actions were never executed. Resume the supported incumbent, not next_request.
    auto r=CalibrationRequest::parse(c.at("incumbent"));require(s.legal(r),"检查点请求非法");
    s.current=s.incumbent=r;s.last=c.at("last_executed_request").is_null()?r:CalibrationRequest::parse(c.at("last_executed_request"));
    s.attempts=integer(c,"attempts",0,0,100000000);s.budget_base=s.attempts;s.records=c.value("records",Json::array());
    s.hold_claims.clear();s.cooldown=Json::object();
    s.projections=c.value("projections",Json::object());s.responses=Json::array();s.probe=nullptr;s.active=-1;
    s.seed_trials=Json::array();s.phase_trials=Json::array();s.phase_diagnostic=nullptr;s.conflict_actions.clear();s.model_conflicts=0;s.rebuild_since=-1;
    s.f1_trials=Json::array();s.parity_diagnostic=nullptr;s.success=nullptr;
    s.tv_trials=Json::array();s.tv_diagnostic=nullptr;s.seed_diagnostic=nullptr;s.seed_epoch=s.attempts;
    s.reachability_prior=c.value("reachability_prior",Json(nullptr));
    if(c.value("success",Json(nullptr)).is_object()&&c.at("success").value("kind",std::string())=="target_shiny")
        s.reachability_prior={{"request",c.at("success").at("executed_request")},{"source","confirmed_target_shiny_previous_run"}};
    if(s.reachability_prior.is_object())require(s.legal(CalibrationRequest::parse(s.reachability_prior.at("request"))),"历史可达请求非法");
    s.last_progress=s.attempts;s.last_recovery=s.attempts;s.hold_until=s.attempts;s.verification_until=s.attempts+2;s.state="VERIFY";
    s.frame_watermark=s.seed_watermark=s.attempts;s.established_near=false;
    s.recovery_failures=c.value("recovery_failures",0);s.menu_cost=c.value("menu_cost",Json(nullptr));
    // Restored local gains require fresh validation after process/timing reinitialization.
    for(auto& model:s.projections){model["suspended"]=true;model["validated_actions"]=0;}
    s.decide("RESTORE_VERIFY","仅恢复请求先验；旧轮次保留供审计，不作本次校准、恢复或覆盖证据",{});
}
}

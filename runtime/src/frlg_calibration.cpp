#include "frlg_calibration.hpp"
#include <algorithm>
#include <cmath>
#include <map>
#include <set>
#include <tuple>

namespace poke::frlg {
namespace {
void require(bool ok, const std::string& message) { if (!ok) throw Error("INVALID_ARGUMENT", "V2 校准: " + message); }
int sign(int64_t x) { return (x > 0) - (x < 0); }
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
struct PhaseResponse { bool ready=false, supported=false, circle_comparable=false; int residual=0; };
bool seed_worsened(const std::vector<int>& baseline,const std::vector<int>& candidate) {
    if(baseline.size()<2||candidate.size()<3)return false;
    const int direction=sign(median(baseline));if(!direction)return false;
    int bound=0;for(int e:baseline){if(e&&sign(e)!=direction)return false;bound=std::max(bound,std::abs(e));}
    return std::all_of(candidate.begin(),candidate.end(),[&](int e){return sign(e)==direction&&std::abs(e)>=bound+2;});
}
PhaseResponse phase_response(const std::vector<Sample>& baseline,const std::vector<Sample>& candidate,int delta,bool tv,int period) {
    const auto a=phase_samples(baseline,tv,period),b=phase_samples(candidate,tv,period);
    if(a.size()<2||b.empty())return {};
    const auto ac=cluster(a,tv,period),bc=cluster(b,tv,period);
    const int observed=tv?int(calibration_phase(bc.centre-ac.centre,period).r):bc.centre-ac.centre;
    const int residual=tv?int(calibration_phase(observed-delta,period).r):observed-delta;
    bool comparable=!tv;
    if(tv) {
        std::set<int> aq,bq;std::vector<int> av,bv;
        for(auto s:a){const int q=int(calibration_phase(s.error,period).q);aq.insert(q);av.push_back(q);}
        for(auto s:b){const int q=int(calibration_phase(s.error-delta,period).q);bq.insert(q);bv.push_back(q);}
        comparable=std::any_of(aq.begin(),aq.end(),[&](int q){return bq.contains(q);})
            &&std::abs(median(av)-median(bv))<=1&&*bq.begin()>=*aq.begin()-1&&*bq.rbegin()<=*aq.rbegin()+1;
    }
    const int tolerance=std::abs(delta)<=2?0:std::abs(delta)<=8?2:4;
    return {b.size()>=2,std::abs(residual)<=tolerance&&sign(observed)==sign(delta)&&std::abs(bc.centre)<=std::abs(ac.centre)+2,comparable,residual};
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
        Json excluded=Json::array();
        for(const auto& row:records) {
            std::string why;
            const auto& e=row.at("evidence");
            if(row.at("seq").get<int>()<=attempts-24)why="expired_24_attempt_window";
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
            if(action=="PROBE_WAIT") {
                const auto label=kind.starts_with("SEED")?"Seed":kind.starts_with("TV")?"TV":kind=="MENU"?"菜单":kind;
                std::string suffix=kind=="F2"?"；正在验证 F2 "+std::to_string(b.f2-a.f2)+"，同一实际 Seed 响应 "+std::to_string(count)+"/2（足量后仍须通过响应守卫）":
                    "；正在验证 "+label+"，F2 保持，避免同时改变两轴";
                if(kind=="F2"&&probe.contains("step_plan"))suffix+="；依据："+probe.at("step_plan").at("basis").get<std::string>();
                if(kind=="F2"&&probe.contains("comparison")&&!probe.at("comparison").value("phase_response",true))suffix+="；响应尚未符合候选步长";
                last_decision["reason"]=reason+suffix;
            }
            if(kind!="F2"&&!phase_diagnostic.is_null())last_decision["reason"]=last_decision.at("reason").get<std::string>()+
                "；F2 暂缓："+phase_diagnostic.at("reason").get<std::string>();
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
            const int seq=it->at("seq"); if (seq<=after || seq<=attempts-24) continue;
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
            if(seq<=after||seq<=attempts-24||!e.at("joint_known").get<bool>())continue;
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
            if(seq<=after||seq<=attempts-24||!e.contains("frame_bounds")||e.value("seed_identity",std::string())!=seed_identity(seed))continue;
            if(CalibrationRequest::parse(it->at("request")).key()!=ref.key())continue;
            const auto& b=e.at("frame_bounds");
            if(b.at("adv_error_max").get<int>()-b.at("adv_error_min").get<int>()>period/2)continue;
            out.push_back({seq,b.at("q_min"),b.at("q_max"),b.at("phase_abs_max"),e.at("joint_known"),it->at("id")});
        }
        std::reverse(out.begin(),out.end());return out;
    }
    // A single actual target-Seed response can anchor repeated phase agreement
    // at another actual Seed under the SAME candidate request. This only lets
    // us retain a provisional F2; it never trains a full-ADV projection.
    std::vector<Sample> phase_bridge(const CalibrationRequest& ref,int start,const std::vector<Sample>& before,const std::vector<Sample>& anchor) const {
        if(!tv||anchor.size()!=1||anchor.front().seed!=target)return {};
        const auto response=phase_response(before,anchor,ref.f2-before.front().request.f2,tv,period);
        if(!response.supported||!response.circle_comparable)return {};
        const auto all=independent_frames(ref,start,12);
        if(!std::all_of(all.begin(),all.end(),[&](auto s){return std::abs(calibration_phase(s.error-anchor.front().error,period).r)<=2;}))return {};
        std::map<int,std::vector<Sample>> groups;
        for(auto s:all)if(s.seed!=target)groups[s.seed].push_back(s);
        for(const auto& [seed,values]:groups)if(values.size()>=3) {
            auto out=anchor;out.insert(out.end(),values.begin(),values.end());
            std::sort(out.begin(),out.end(),[](auto a,auto b){return a.seq<b.seq;});return out;
        }
        return {};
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
        return launch(candidate,"TV_COARSE","独立完整 ADV 反复远离目标，优先有界 TV 粗探测 "+std::to_string(delta)+"；等待整段响应验证",samples,recovery);
    }
    std::vector<Sample> seeds(const CalibrationRequest& ref, int after=0) const {
        std::vector<Sample> out;
        for (auto it=records.rbegin();it!=records.rend()&&out.size()<6;++it) {
            const int seq=it->at("seq"); if (seq<=after||seq<=attempts-24) continue;
            const auto& e=it->at("evidence"); auto r=CalibrationRequest::parse(it->at("request"));
            if (e.at("seed_known").get<bool>()&&e.at("seed_error").is_number_integer()&&r.seed_ms==ref.seed_ms)
                out.push_back({seq,e.at("seed_index"),e.at("seed_error"),true,r,it->at("id")});
        }
        std::reverse(out.begin(),out.end()); return out;
    }
    Json coverage(const CalibrationRequest& r) const {
        int all=0,sk=0,jk=0,near_count=0,q0=0,hits=0;
        for (const auto& row:records) if (row.at("seq").get<int>()>attempts-24 && CalibrationRequest::parse(row.at("request")).key()==r.key()) {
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
        for(const auto& row:records)if(row.at("seq").get<int>()>attempts-24&&CalibrationRequest::parse(row.at("request")).key()==r.key()&&!bounded.contains(row.at("id"))) {
            const auto& e=row.at("evidence");
            upper+=!e.at("seed_known").get<bool>()||e.value("seed_identity",std::string())==seed_identity(target);
        }
        return {{"attempts",all},{"successes",hits},{"seed_determined",sk},{"joint_determined",jk},{"target_circle",q0},{"near",near_count},
            {"near_lower_count",near_count},{"near_upper_count",near_count+all-jk},
            {"circle_evidence",ranges},{"target_circle_lower",lower},{"target_circle_upper",upper}};
    }
    bool is_near(const Sample& s) const { return s.seed==target&&std::abs(s.error)<=2; }
    bool parity_suspect(const std::vector<Sample>& samples) const {
        std::vector<Sample> circle;
        for (const auto& s:samples) if(!tv||calibration_phase(s.error,period).q==0)circle.push_back(s);
        // An even error anywhere in the comparable target-circle window is counter-evidence.
        if (std::any_of(circle.begin(),circle.end(),[](const auto& s){return s.error%2==0;}))return false;
        if(circle.size()<4)return false;
        return std::all_of(circle.end()-4,circle.end(),[](const auto& s){return std::abs(s.error)<=3&&s.error%2!=0;});
    }
    bool cooled(const CalibrationRequest& from,const CalibrationRequest& to) const {
        const auto k=from.key()+">"+to.key(); if(!cooldown.contains(k))return false;
        const auto& c=cooldown.at(k); const int seq=c.at("seq");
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
            std::erase_if(used,[&](auto s){return !s.exact||s.seq<=attempts-18;});
            used=phase_samples(used,tv,period);
            if(used.size()<2)return false; // Dispatch and validation share the same baseline contract.
        }
        if(!legal(candidate)||candidate.key()==current.key()) {
            rejections.push_back({{"action",action},{"candidate",candidate.json()},{"reason","illegal_or_identical_sent_request"}});
            state="RECOVER"; decide("REJECT_ILLEGAL",reason+"：动作不可执行，保留合法请求",samples); return false;
        }
        if(cooled(current,candidate)){decide("COOLDOWN","候选处于共享冷却，等待新证据或完整停滞窗口",samples);return false;}
        if(action=="F2") require(candidate.f1==current.f1&&candidate.tv==current.tv&&candidate.menu==current.menu&&candidate.seed_ms==current.seed_ms
            &&(candidate.f2-current.f2)%2==0,"F2 动作改变了其他轴或使用奇数增量");
        Json before=Json::array(); for(const auto& s:used)before.push_back({{"seq",s.seq},{"error",s.error},{"seed",s.seed}});
        probe={{"kind",action},{"start",attempts},{"baseline",current.json()},{"candidate",candidate.json()},
            {"evidence",before},{"recovery",recovery},{"paired",paired},{"limit",action=="TV_NEIGHBOR"?12:paired||action=="TV_COARSE"||action=="F2"?8:6}};
        if(action=="TV_NEIGHBOR"||action=="F2")probe["evidence_seed_index"]=used.front().seed;
        if(!step.empty())probe["step_plan"]=step;
        if(action=="F2"&&std::abs(candidate.f2-current.f2)<=8) {
            std::vector<int> errors;for(auto s:used)errors.push_back(s.error);
            responses.push_back({{"baseline",current.json()},{"candidate",candidate.json()},{"start",attempts},
                {"seed",used.front().seed},{"before",errors},{"done",false},{"local_only",!step.empty()&&used.front().seed!=target}});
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
        if(kind=="F2"&&p.contains("step_plan")&&!p.at("paired").get<bool>()) {
            const int seed=p.value("evidence_seed_index",target);
            std::vector<Sample> baseline;for(const auto& e:p.at("evidence"))baseline.push_back({e.at("seq"),e.at("seed"),e.at("error"),true,a,"baseline"});
            const auto after=frames(b,seed,false,p.at("start"),8);
            const auto response=phase_response(baseline,after,b.f2-a.f2,tv,period);
            phase_trials.push_back({{"seq",attempts},{"seed",seed},{"baseline",a.json()},{"candidate",b.json()},
                {"outcome",accept&&response.ready&&response.supported&&response.circle_comparable?"supported":
                    response.ready&&!response.supported?"contrary":"inconclusive"},
                {"before_samples",baseline.size()},{"after_samples",after.size()},
                {"phase_residual",response.ready?Json(response.residual):Json(nullptr)}});
            if(phase_trials.size()>16)phase_trials.erase(phase_trials.begin());
        }
        if(kind.starts_with("SEED")) {
            std::vector<int> av,bv;for(const auto& s:p.at("evidence"))av.push_back(s.at("error"));
            for(auto s:seeds(b,p.at("start")))bv.push_back(s.error);
            const bool overshoot=bv.size()>=3&&av.size()>=2&&median(av)!=0&&sign(median(av))==-sign(median(bv))
                &&std::all_of(av.begin(),av.end(),[&](int e){return !e||sign(e)==sign(median(av));})
                &&std::all_of(bv.begin(),bv.end(),[&](int e){return e&&sign(e)==sign(median(bv));});
            seed_trials.push_back({{"seq",attempts},{"baseline_seed_ms",a.seed_ms},{"candidate_seed_ms",b.seed_ms},
                {"outcome",overshoot?"overshoot":seed_worsened(av,bv)?"worse":accept?"supported":"inconclusive"},{"before",av},{"after",bv}});
            if(seed_trials.size()>16)seed_trials.erase(seed_trials.begin());
        }
        current=accept?b:a;
        if(!accept)cooldown[a.key()+">"+b.key()]={{"seq",attempts},{"reason",reason},{"kind",kind},
            {"evidence_seed_index",p.value("evidence_seed_index",target)}};
        if(p.at("recovery").get<bool>()){if(accept)recovery_failures=0;else++recovery_failures;}
        if(accept) {
            // Acceptance of parity alone is not measurable convergence.
            bool improved=true;
            if(kind=="F2") {
                std::vector<Sample> baseline;
                for(const auto& e:p.at("evidence"))baseline.push_back({e.at("seq"),e.at("seed"),e.at("error"),true,a,"baseline"});
                auto bc=cluster(baseline,tv,period),ac=cluster(used,tv,period);
                improved=bc.valid&&ac.valid&&std::abs(ac.centre)<std::abs(bc.centre);
            }
            if(kind!="F1"&&kind!="MENU"&&improved){last_progress=attempts;incumbent=b;}
            else if((kind=="F1"||kind=="MENU")&&coverage(b).at("near").get<int>()>=2)incumbent=b;
            if(kind=="F2"&&p.at("recovery").get<bool>()){model_conflicts=0;rebuild_since=-1;}
        }
        probe=nullptr;state="OBSERVE";
        decide(accept?"ACCEPT":"ROLLBACK",reason,used);
        if(p.contains("comparison"))last_decision["probe_comparison"]=p.at("comparison");
        if(p.contains("evidence_seed_index"))last_decision["probe_evidence_seed_index"]=p.at("evidence_seed_index");
        if(p.contains("step_plan"))last_decision["frame_step"]=p.at("step_plan");
    }
    void conflict(int seq) {if(conflict_actions.insert(seq).second){++model_conflicts;if(model_conflicts>=2&&rebuild_since<0)rebuild_since=attempts;}}
    void validate_responses() {
        for(auto& response:responses) {
            if(response.value("done",false))continue;
            const auto a=CalibrationRequest::parse(response.at("baseline")),b=CalibrationRequest::parse(response.at("candidate"));
            const int start=response.at("start"),seed=response.at("seed");
            if(attempts-start>8){response["done"]=true;response["result"]="expired_without_full_adv_response";continue;}
            auto after=frames(b,seed,false,start);
            std::vector<Sample> reference;
            for(const auto& error:response.at("before"))reference.push_back({0,seed,error.get<int>(),true,a,"baseline"});
            after=same_circle(after,reference,tv,period);reference=same_circle(reference,reference,tv,period);
            if(after.size()<2){if(attempts-start>=24)response["done"]=true;continue;}
            std::vector<int> before,av;for(auto s:reference)before.push_back(s.error);for(const auto& s:after)av.push_back(s.error);
            const int residual=median(av)-median(before)-(b.f2-a.f2);const auto g=group_key(a,seed);
            auto model=projections.value(g,Json{{"validated_actions",0},{"suspended",false}});
            const bool direction=sign(median(av)-median(before))==sign(b.f2-a.f2);
            if(std::abs(residual)<=2 && direction && (!tv||std::abs(calibration_phase(median(av),period).r)<period/2-8)) {
                model["validated_actions"]=model.value("validated_actions",0)+1;
                if(model.at("validated_actions").get<int>()>=2)model["suspended"]=false;
            } else {model["suspended"]=true;model["validated_actions"]=0;if(!response.value("local_only",false))conflict(start);}
            model["last_residual"]=residual;model["model_version"]=1;projections[g]=model;response["done"]=true;
        }
    }
    void check_probe() {
        const auto p=probe;const int age=attempts-p.at("start").get<int>();
        auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
        const std::string kind=p.at("kind");const int start=p.at("start");
        auto before=frames(a,target,false,0),after=frames(b,target,false,start);
        // Freeze baseline at dispatch; never use a later A block as the causal baseline.
        before.clear();for(const auto& s:p.at("evidence"))before.push_back({s.at("seq"),s.at("seed"),s.at("error"),true,a,"baseline"});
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
        if(kind=="TV_NEIGHBOR") {
            // Three-attempt A/B/B/A blocks provide a fresh return control.
            // Count a multi-ADV round once; compare guaranteed B coverage with
            // possible A coverage. Missing/ambiguous coverage is never a miss.
            const int seed=p.value("evidence_seed_index",target);
            if(seed!=target)after=frames(b,seed,false,start);
            const auto aa=circle_samples(a,start,8,seed),bb=circle_samples(b,start,8,seed);
            const auto summary=[&](const CalibrationRequest& ref,const std::vector<CircleSample>& values,int block) {
                int known=0,lower=0,upper=0,phase_safe=0,phase_target=0,total=0,raw=0;
                std::set<int> bounded;
                for(auto s:values) {
                    if(block==1&&s.seq>start+3)continue;
                    if(block==2&&s.seq<=start+9)continue;
                    ++known;lower+=s.low==0&&s.high==0;upper+=s.low<=0&&s.high>=0;phase_safe+=s.phase_bound<=8;
                    phase_target+=s.low==0&&s.high==0&&s.phase_bound<=8;
                    bounded.insert(s.seq);
                }
                for(const auto& row:records) {
                    const int seq=row.at("seq");if(seq<=start||(block==1&&seq>start+3)||(block==2&&seq<=start+9))continue;
                    if(CalibrationRequest::parse(row.at("request")).key()!=ref.key())continue;
                    ++raw;const auto& e=row.at("evidence");
                    // Provisional frame comparisons are conditional on the
                    // SAME actual Seed. Its frequency alone cannot prove a
                    // TV response. Unknowns retain conservative rate bounds.
                    if(seed==target||!e.at("seed_known").get<bool>()||e.value("seed_identity",std::string())==seed_identity(seed))++total;
                    if(!bounded.contains(seq)&&(!e.at("seed_known").get<bool>()||e.value("seed_identity",std::string())==seed_identity(seed)))++upper;
                }
                return Json{{"attempts",total},{"raw_attempts",raw},{"known",known},{"target_lower",lower},{"target_upper",upper},{"phase_safe",phase_safe},{"phase_target",phase_target}};
            };
            const auto ca=summary(a,aa,0),cb=summary(b,bb,0),early=summary(a,aa,1),late=summary(a,aa,2);
            probe["comparison"]={{"baseline",ca},{"candidate",cb},{"baseline_early",early},{"baseline_return",late},
                {"basis",seed==target?"bounded_target_seed_candidate_sets":"bounded_same_actual_seed_candidate_sets"},
                {"evidence_seed_index",seed},{"provisional",seed!=target}};
            if(age<12){current=(age<3||age>=9)?a:b;state="PROBE";decide("PROBE_WAIT","相邻 TV 三次一块 A/B/B/A 对照，保留 F2；未知不计失败",after);return;}
            const int bn=cb.at("attempts"),hits=cb.at("target_lower");
            const auto improves=[&](const Json& control){return control.at("known").get<int>()>0&&hits*control.at("attempts").get<int>()>control.at("target_upper").get<int>()*bn;};
            int low=100000000,high=-100000000;for(auto s:aa){low=std::min(low,s.low);high=std::max(high,s.high);}
            const int delta=b.tv-a.tv;
            const bool circle_response=std::all_of(bb.begin(),bb.end(),[&](auto s){return s.low>=low+delta-1&&s.high<=high+delta+1;});
            bool target_counterevidence=false;
            if(seed!=target) {
                const auto ta=circle_samples(a,start),tb=circle_samples(b,start);
                if(ta.size()>=2&&tb.size()>=2) {
                    int tl=100000000,th=-100000000;for(auto s:ta){tl=std::min(tl,s.low);th=std::max(th,s.high);}
                    target_counterevidence=std::all_of(tb.begin(),tb.end(),[&](auto s){return s.high<tl+delta-1||s.low>th+delta+1;})
                        ||(tl==0&&th==0&&std::all_of(tb.begin(),tb.end(),[](auto s){return s.high<0||s.low>0;}))
                        ||(std::all_of(ta.begin(),ta.end(),[](auto s){return s.phase_bound<=8;})
                            &&std::all_of(tb.begin(),tb.end(),[](auto s){return s.phase_bound>8;}));
                }
            }
            probe["comparison"]["target_counterevidence"]=target_counterevidence;
            const bool support=ca.at("known").get<int>()>=2&&cb.at("known").get<int>()>=2&&hits>=2
                &&ca.at("phase_safe").get<int>()>=2&&cb.at("phase_safe").get<int>()>=2
                &&ca.at("phase_safe").get<int>()*2>=ca.at("known").get<int>()&&cb.at("phase_safe").get<int>()*2>=cb.at("known").get<int>()
                &&cb.at("phase_target").get<int>()>=2&&circle_response&&!target_counterevidence
                &&improves(ca)&&improves(early)&&improves(late);
            finish_probe(support,support?(seed==target?"有界 TV 对照在前后基线间增加目标圈覆盖，保留 F2；仍待目标出闪":
                "同一实际 Seed 的前后 TV 对照支持圈位改善，暂用候选并保留 F2；目标 Seed 尚待验证"):
                "TV 对照未确认覆盖改善，标记未判定并回退；保留 F2",seed==target?after:frames(b,seed,false,start));return;
        }
        if(kind=="F2"&&!before.empty()&&before.front().seed!=target)after=frames(b,before.front().seed,false,start);
        bool bridged=false;
        if(kind=="F2"&&!p.at("paired").get<bool>()&&!before.empty()&&before.front().seed==target&&after.size()==1) {
            const auto bridge=phase_bridge(b,start,before,after);
            if(!bridge.empty()){after=bridge;bridged=true;}
        }
        if(kind!="SEED"&&kind!="SEED_FINE"&&kind!="F2"&&degraded(before,after)) {finish_probe(false,"重复可信观察明显退化，回退基线请求",after);return;}
        if(p.at("paired").get<bool>()) {
            if(age<8){current=(age<2||age>=6)?a:b;decide("PROBE_WAIT","有界 A、B、B、A 对照，每块两次真实尝试",after);return;}
            const auto ca=coverage_since(a,start),cb=coverage_since(b,start);
            bool accept=false;
            if(ca.at("joint").get<int>()>=2&&cb.at("joint").get<int>()>=2&&std::abs(ca.at("joint").get<int>()-cb.at("joint").get<int>())<=1) {
                auto aa=frames(a,target,false,start); auto ac=cluster(aa,tv,period),bc=cluster(after,tv,period);
                accept=cb.at("near").get<int>()>ca.at("near").get<int>() || (cb.at("q0").get<int>()>ca.at("q0").get<int>());
                if(kind=="F2") {
                    const auto response=phase_response(aa,after,b.f2-a.f2,tv,period);
                    accept=response.ready&&response.supported&&response.circle_comparable;
                }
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
                if(std::count(now.begin(),now.end(),0)>=2||(!crossed&&std::abs(median(now))<std::abs(median(old)))){finish_probe(true,"两次可信 Seed 观察支持修正方向",observed);return;}
            }
        } else if(after.size()>=2) {
            const auto bc=cluster(before,tv,period),ac=cluster(after,tv,period);
            bool accept=false;
            if(kind=="F1")accept=std::count_if(after.begin(),after.end(),[&](auto s){return (!tv||calibration_phase(s.error,period).q==0)&&s.error%2==0&&std::abs(s.error)<=std::max(3,std::abs(bc.centre)+2);})>=2;
            if(kind=="TV") {
                std::vector<int> bq,aq;for(auto s:before)bq.push_back(int(calibration_phase(s.error,period).q));for(auto s:after)aq.push_back(int(calibration_phase(s.error,period).q));
                accept=std::abs(median(aq))<std::abs(median(bq))&&ac.valid&&std::abs(ac.centre)<=8;
            }
            if(kind=="F2") {
                const auto response=phase_response(before,after,b.f2-a.f2,tv,period);
                probe["comparison"]={{"phase_response",response.supported},{"phase_residual",response.residual},
                    {"circle_comparable",response.circle_comparable},{"basis",bridged?"target_seed_anchor_with_repeated_same_request_phase":"two_recent_unique_phase_samples_per_request"},
                    {"provisional",bridged||p.contains("step_plan")},{"evidence_seed_index",p.value("evidence_seed_index",target)},
                    {"target_seed_samples",std::count_if(after.begin(),after.end(),[&](auto s){return s.seed==target;})}};
                accept=response.ready&&response.supported&&response.circle_comparable;
                if(!bridged&&response.ready&&!response.supported&&std::abs(response.residual)>8){
                    if(!p.contains("step_plan"))conflict(start);
                    finish_probe(false,"F2 圈内响应重复偏离预测，停止积分并回退",after);return;}
            }
            if(accept){finish_probe(true,kind=="F1"?"目标圈两次观察支持 F1 奇偶响应，仍待真实出闪":kind=="F2"?(bridged?
                "目标 Seed 实际响应与另一 Seed 的重复相位一致，暂用 F2；未训练整段 ADV 投影":
                p.contains("step_plan")?"同一实际 Seed 的两次圈内响应支持暂用 F2；目标 Seed 尚待验证":
                "两次独立圈内响应支持 F2；圈位覆盖另行比较，仍待真实出闪"):"两次可比观察支持动作响应",after);return;}
        }
        if(age>=p.at("limit").get<int>()){
            if(kind=="F1") {
                const auto odd=std::count_if(after.begin(),after.end(),[&](auto s){return (!tv||calibration_phase(s.error,period).q==0)&&std::abs(s.error)<=3&&s.error%2!=0;});
                const auto even_count=std::count_if(after.begin(),after.end(),[&](auto s){return (!tv||calibration_phase(s.error,period).q==0)&&s.error%2==0;});
                if(odd>=4&&even_count==0){finish_probe(false,"F1 目标圈重复观测未见预期奇偶响应，回退并允许独立菜单分支",after);return;}
            }
            finish_probe(false,"有界探测预算耗尽，证据不足标记未判定并回退",after);return;
        }
        current=b;state="PROBE";decide("PROBE_WAIT","等待新请求响应，未判定轮也消耗探测预算",after);
    }
    Json coverage_since(const CalibrationRequest& ref,int seq) const {
        int all=0,joint=0,near_count=0,q0=0;
        for(const auto& row:records)if(row.at("seq").get<int>()>seq&&CalibrationRequest::parse(row.at("request")).key()==ref.key()) {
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
    std::optional<CalibrationRequest> seed_candidate(int delta,bool fine) const {
        auto r=seed_candidate_raw(delta,fine);if(!r)return {};
        int bound=21600000,ceiling=21600001;
        for(const auto& trial:seed_trials) {
            if(attempts-trial.at("seq").get<int>()>=48||std::abs(trial.at("baseline_seed_ms").get<int>()-current.seed_ms)>8
                ||(trial.at("outcome")!="overshoot"&&trial.at("outcome")!="worse"))continue;
            const int previous=trial.at("candidate_seed_ms").get<int>()-current.seed_ms;
            if(sign(previous)==sign(r->seed_ms-current.seed_ms)) {
                bound=std::min(bound,std::max(1,std::abs(previous)/2));ceiling=std::min(ceiling,std::abs(previous));
            }
        }
        if(std::abs(r->seed_ms-current.seed_ms)<=bound)return r;
        if(!fine)for(int step=std::abs(delta)-1;step>=1;--step) {
            auto smaller=seed_candidate_raw(sign(delta)*step,false);
            if(smaller&&std::abs(smaller->seed_ms-current.seed_ms)<=bound)return smaller;
        }
        // Sparse table steps may have no half-size point. Still prefer a
        // strictly smaller table step before a bounded millisecond comparison.
        if(!fine)for(int step=1;step<std::abs(delta);++step) {
            auto smaller=seed_candidate_raw(sign(delta)*step,false);
            if(smaller&&std::abs(smaller->seed_ms-current.seed_ms)<ceiling)return smaller;
        }
        auto smaller=seed_candidate_raw(delta,true);
        return smaller&&std::abs(smaller->seed_ms-current.seed_ms)<=bound?smaller:std::optional<CalibrationRequest>{};
    }
    bool adjust_seed(const std::vector<Sample>& ss) {
        if(ss.size()<2||ss.back().seq<=seed_watermark)return false;
        if(std::count_if(ss.begin(),ss.end(),[&](auto s){return s.seq>seed_watermark;})<2)return false;
        if(std::count_if(ss.begin(),ss.end(),[](auto s){return s.error==0;})>=2)return false;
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
    struct LocalPhasePlan { std::vector<Sample> samples; Json details; int delta=0, score=0; bool priority=false; };
    std::optional<LocalPhasePlan> local_phase_plan(const std::vector<Sample>& ss) {
        std::map<int,std::vector<Sample>> groups;
        for(auto s:independent_frames(current,frame_watermark,12))if(s.seq>attempts-18)groups[s.seed].push_back(s);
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
            const auto samples=phase_samples(raw,tv,period);const auto c=cluster(samples,tv,period);
            if(samples.size()<2||samples.size()*4<raw.size()*3||!c.valid||std::abs(c.centre)<=8)continue;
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
                const auto repeats=phase_samples(values,tv,period);const auto oc=cluster(repeats,tv,period);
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
        const auto f1key=current.key()+">"+r.key();
        const bool previous_conflict=cooldown.contains(f1key)&&attempts-cooldown.at(f1key).at("seq").get<int>()<24
            &&cooldown.at(f1key).value("reason",std::string()).find("未判定")==std::string::npos;
        if(config.value("f1_probe_enabled",true)&&legal(r)&&!previous_conflict)
            return launch(r,"F1","目标圈近区连续四次奇数，探测 F1 "+std::to_string(delta),samples,recovery);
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
        return launch(r,"TV_NEIGHBOR",seed==target?"近期目标圈覆盖不足，保持 F2 并有界比较相邻 TV":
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
    void recover(const std::vector<Sample>& fs,const std::vector<Sample>& ss) {
        state="RECOVER";last_recovery=attempts;
        if(coarse_tv(true))return;
        if(neighbor_tv(fs,true))return;
        if(model_conflicts>=2){
            const auto c=cluster(fs,tv,period);
            if(fs.size()>=2&&c.valid&&std::abs(c.centre)>2){auto r=current;r.f2+=c.centre>0?-2:2;
                if(launch(r,"F2","冻结积分后的有界小步配对，重新验证当前路线响应",fs,true,true))return;}
            current=incumbent;decide("MODEL_REBUILD","局部响应冲突，缺少重新验证依据，保留检查点",fs);return;
        }
        if(fs.size()<2&&ss.size()<2){++recovery_failures;decide("OBSERVATION_BOTTLENECK","停滞：独立证据不足，仅保留候选共同界限，不猜选实际 ADV",fs);return;}
        if(parity_suspect(fs)&&parity_probe(fs,true))return;
        if(provisional_f2(ss,true,true))return;
        if(ss.size()>=2&&std::none_of(ss.begin(),ss.end(),[](auto s){return s.error==0;})) {
            std::vector<int> e;for(auto s:ss)e.push_back(s.error);int direction=sign(median(e));if(!direction)direction=1;
            auto r=seed_candidate(direction,true);if(r&&launch(*r,"SEED_FINE","停滞恢复：比较一个合法毫秒级 Seed 候选",ss,true,true))return;
        }
        const auto c=cluster(fs,tv,period);
        if(fs.size()>=2&&c.valid&&std::abs(c.centre)>2) {
            auto r=current;r.f2+=c.centre>=0?-2:2;
            if(launch(r,"F2","停滞恢复：比较一个 F2 偶数邻点",fs,true,true))return;
        }
        if(provisional_f2(ss,true))return;
        ++recovery_failures;current=incumbent;decide("RECOVER_HOLD","没有可执行且有依据的候选，保持 incumbent 并降低探索频率",fs);
    }
    void evaluate() {
        validate_responses();
        auto fs=frames(current,target),ss=seeds(current);
        const auto coverage_now=coverage(current);
        if(!established_near&&coverage_now.at("near").get<int>()>=2) {established_near=true;last_progress=attempts;incumbent=current;}
        if(!probe.is_null()){check_probe();return;}
        if(coarse_tv())return;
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
        if(state=="HOLD"&&attempts<hold_until&&!parity_suspect(fs)) {
            const auto recent=frames(current,target,false,hold_until-2);
            bool drifted=recent.size()>=2&&std::all_of(recent.end()-2,recent.end(),[&](auto s){auto p=tv?calibration_phase(s.error,period):CalibrationPhase{0,s.error};return std::abs(p.r)>8||std::abs(p.q)>1;});
            if(!drifted){decide("HOLD","目标圈近区，保持剩余真实尝试；相邻圈不打断",fs);return;}
        }
        state="OBSERVE";
        const bool new_near=!fs.empty()&&fs.back().seq==attempts&&is_near(fs.back());
        if(new_near&&!hold_claims.contains(current.key())) {
            hold_claims.insert(current.key());hold_until=attempts+2;state="HOLD";decide("HOLD","目标圈可达，保持接下来两次真实尝试",fs);return;
        }
        if(parity_suspect(fs)&&parity_probe(fs))return;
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
                if(pc.valid&&pc.span<=4&&std::abs(pc.centre)>8&&sign(pair[0].error)==sign(pair[1].error))delta=-even(std::clamp(pc.centre,-128,128));
            }
            if(!delta&&fs.size()>=3&&std::abs(c.centre)>2)delta=-even(std::clamp(c.centre,-8,8));
            if(!delta&&fs.size()>=4&&std::abs(c.centre)==2&&attempts>=hold_until) {
                bool stable=std::all_of(fs.end()-4,fs.end(),[&](auto s){return s.error!=0&&sign(s.error)==sign(c.centre)&&(!tv||calibration_phase(s.error,period).q==0);});
                if(stable)delta=-even(c.centre);
            }
            if(delta) {
                auto r=current;r.f2+=delta;
                if(launch(r,"F2","稳定圈内偏移，F2 单轴偶数步 "+std::to_string(delta),fs)) {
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
    s.rejections=Json::array();s.phase_diagnostic=nullptr;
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
        {"target_seed_index",s.target},{"target_adv",s.target_adv},{"tv_enabled",s.tv},{"context",s.config.value("context",Json::object())},
        {"state",s.state},{"attempts",s.attempts},{"run_attempts",s.attempts-s.budget_base},{"last_executed_request",s.attempts?s.last.json():Json(nullptr)},
        {"next_request",s.current.json()},{"incumbent",s.incumbent.json()},{"success",s.success},{"records",s.records},
        {"probe",s.probe},{"hold_claims",s.hold_claims},{"hold_until",s.hold_until},{"cooldown",s.cooldown},
        {"frame_watermark",s.frame_watermark},{"seed_watermark",s.seed_watermark},{"projections",s.projections},
        {"responses",s.responses},{"seed_trials",s.seed_trials},{"phase_trials",s.phase_trials},{"menu_cost",s.menu_cost},{"model_conflicts",s.model_conflicts},
        {"last_progress",s.last_progress},{"last_recovery",s.last_recovery},{"recovery_failures",s.recovery_failures},
        {"established_near",s.established_near},{"decision",s.last_decision}};
}
void CalibrationSession::restore(const Json& c) {
    auto& s=*impl_;
    require(c.value("schema",0)==2&&c.value("controller_version",0)==2&&c.value("policy_version",0)==3&&c.value("tv_adv_per_frame",0)==s.period,"旧缓存版本隔离，不能恢复");
    require(c.at("target_seed_index")==s.target&&c.at("target_adv")==s.target_adv&&c.at("tv_enabled")==s.tv
        &&c.at("context")==s.config.value("context",Json::object()),"检查点不属于当前目标或场景");
    // Pending actions were never executed. Resume the supported incumbent, not next_request.
    auto r=CalibrationRequest::parse(c.at("incumbent"));require(s.legal(r),"检查点请求非法");
    s.current=s.incumbent=r;s.last=c.at("last_executed_request").is_null()?r:CalibrationRequest::parse(c.at("last_executed_request"));
    s.attempts=integer(c,"attempts",0,0,100000000);s.budget_base=s.attempts;s.records=c.value("records",Json::array());
    s.hold_claims=c.value("hold_claims",std::set<std::string>{});s.cooldown=c.value("cooldown",Json::object());
    s.projections=c.value("projections",Json::object());s.responses=Json::array();s.probe=nullptr;s.active=-1;
    s.seed_trials=Json::array();s.phase_trials=Json::array();s.phase_diagnostic=nullptr;s.conflict_actions.clear();s.model_conflicts=0;s.rebuild_since=-1;
    s.last_progress=s.attempts;s.last_recovery=s.attempts;s.hold_until=s.attempts;s.verification_until=s.attempts+2;s.state="VERIFY";
    s.frame_watermark=s.seed_watermark=s.attempts;s.established_near=false;
    s.recovery_failures=c.value("recovery_failures",0);s.menu_cost=c.value("menu_cost",Json(nullptr));
    // Restored local gains require fresh validation after process/timing reinitialization.
    for(auto& model:s.projections){model["suspended"]=true;model["validated_actions"]=0;}
    s.decide("RESTORE_VERIFY","恢复 incumbent；清除未执行动作，短期验证实际检查点",{});
}
}

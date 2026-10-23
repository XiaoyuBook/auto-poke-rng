#include "frlg_calibration.hpp"
#include "frlg_precalibration.hpp"
#include <filesystem>
#include <algorithm>
#include <fstream>
#include <iostream>
#include <set>
#include <stdexcept>

using namespace poke;
using namespace poke::frlg;
namespace {
int assertions=0;
std::string last_check;
void check(bool ok,const std::string& message){++assertions;last_check=message;if(std::getenv("FRLG_CALIBRATION_TRACE"))std::cerr<<assertions<<": "<<message<<'\n';if(!ok)throw std::runtime_error(message);}
template<class F> void rejects(F f,const char* message){bool rejected=false;try{f();}catch(const std::exception&){rejected=true;}check(rejected,message);}
Json config(bool tv=false,int f2=200) {
    Json times=Json::array();for(int i=0;i<50;++i)times.push_back(1000+i*17);
    return {{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",313},{"tv_enabled",tv},
        {"target_seed_index",20},{"target_adv",10000},{"seed_base_ms",5000},{"seed_times",times},
        {"initial_request",{{"seed_ms",5000},{"f1",0},{"tv",tv?10:0},{"f2",f2},{"menu",false}}}};
}
Json landing(int error,int seed=20){return {{"candidates",Json::array({{{"seed_index",seed},{"adv",10000+error},{"method",101}}})},{"source","synthetic_independent"}};}
Json round(CalibrationSession& s,Json observation){check(s.begin(),"attempt starts");return s.complete(observation);}
std::string action(const Json& d){return d.at("action").get<std::string>();}
void no_axis_changes(const CalibrationRequest& a,const CalibrationRequest& b){check(a.key()==b.key(),"request held exactly");}
CalibrationSession paired_rebuild() {
    CalibrationSession s(config(true));for(int i=0;i<3;++i)round(s,landing(319));
    for(int e:{339,339,319,319,339,339})round(s,landing(e));
    for(int i=0;i<40;++i) {
        const auto p=s.snapshot().at("probe");if(p.is_object()&&p.value("paired",false))break;
        round(s,landing(319));
    }
    check(s.snapshot().at("probe").is_object()&&s.snapshot().at("probe").at("paired")==true,"actual repeated target contradictions reach a bounded paired rebuild");
    return s;
}
CalibrationSession parity_information_gap(bool menu=false) {
    auto c=config(true);c.erase("seed_times");c["menu_probe_enabled"]=menu;CalibrationSession s(c);
    for(int e:{1,-312,1,1,1})round(s,landing(e));
    check(action(s.decision())=="F1","fresh synthetic odd quartet starts the first F1 trial");
    for(int i=0;i<6;++i)round(s,i%3==0?landing(-313):Json::object());
    check(action(s.decision())=="ROLLBACK","the first information-gap trial has a finite six-attempt budget");
    const auto memory=s.snapshot().at("f1_trials").back();
    check(memory.at("outcome")=="inconclusive"&&memory.at("target_circle_samples")==0
        &&memory.at("target_seed_samples")==2&&memory.at("missing")=="target_circle_response","adjacent-circle target Seeds do not fill the parity information gap");
    return s;
}
void await_parity_retry(CalibrationSession& s,int expected_backoff) {
    const int failed=s.snapshot().at("f1_trials").back().at("seq");
    for(int i=1;i<=expected_backoff;++i) {
        round(s,landing(1));
        if(i<expected_backoff)check(s.snapshot().at("probe").is_null(),"old A votes and short cooldowns cannot reopen an information-gap F1 trial");
    }
    check(s.snapshot().at("attempts").get<int>()-failed==expected_backoff&&action(s.decision())=="F1","persistent fresh parity bias eventually gets a bounded retry after backoff");
    check(s.snapshot().at("probe").at("limit")==3&&s.snapshot().at("probe").at("f1_retry")==true,"a retry first tests B information availability with a three-attempt budget");
}
CalibrationSession circle_phase_trial(int direction=1) {
    auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
    round(s,landing(0,21));for(int e:{6,319,7})round(s,landing(direction*e));
    check(action(s.decision())=="F2"&&s.next_request().f2==200-direction*6,"the circle regression starts a real same-target six-ADV trial");
    return s;
}
void circle_phase_regressions() {
    const auto ambiguous=[](){return Json{{"candidates",Json::array({{{"seed_index",20},{"adv",9982}},{{"seed_index",20},{"adv",10002}}})}};};
    for(int direction:{-1,1}) {
        auto s=circle_phase_trial(direction);
        for(int e:{-627,-3,-2})round(s,landing(direction*e));
        check(action(s.decision())=="ACCEPT"&&s.next_request().f2==200-direction*6,"one two-circle extreme no longer forces a near-zero candidate back to its measured bias");
        const auto d=s.decision(),trial=s.snapshot().at("phase_trials").back();
        check(trial.at("outcome")=="retained"&&trial.at("basis")=="target_phase_circle_unverified"
            &&d.at("probe_comparison").at("provisional")==true,"same-target phase retention is explicit and provisional");
        check(trial.at("gain_verified")==false&&d.at("probe_comparison").at("circle_comparable")==false
            &&s.snapshot().at("projections").empty()&&s.snapshot().at("model_conflicts")==0,"unmatched circle distributions neither train a full-ADV model nor invent its failure");
        for(int e:{-1,0,1,0,-1,0,1,0})round(s,landing(e));
        check(s.next_request().f2==200-direction*6&&s.snapshot().at("phase_trials").size()==1,"actual near-zero continuation stays on B rather than reopening the same correction/rollback loop");
    }
    {
        auto c=config(true);c.erase("seed_times");CalibrationSession shifted(c);round(shifted,landing(0,21));
        for(int e:{5,-305,-307})round(shifted,landing(e));
        for(int e:{312,316,314})round(shifted,landing(e));
        check(action(shifted.decision())=="ACCEPT"&&shifted.snapshot().at("phase_trials").back().at("outcome")=="retained"
            &&shifted.decision().at("coverage").at("target_circle")==0,"three stable near-zero phases can be provisionally retained across a bounded distribution shift without claiming target-circle coverage");
        auto subset=circle_phase_trial();for(int e:{-627,-1,-1})round(subset,landing(e));
        check(action(subset.decision())=="ACCEPT"&&subset.snapshot().at("projections").empty()
            &&subset.snapshot().at("phase_trials").back().at("gain_verified")==false,"discarding the extreme and keeping only matching q-zero samples cannot manufacture a positive full-ADV gain");
    }
    for(const std::vector<int> bad:std::vector<std::vector<int>>{{-627,-3,9},{-616,-616,-616},{939,939,939}}) {
        auto s=circle_phase_trial();for(int e:bad)round(s,landing(e));
        for(int i=3;i<8&&!s.snapshot().at("probe").is_null();++i)round(s,landing(bad.back()));
        check(action(s.decision())=="ROLLBACK"&&s.next_request().f2==200,"true phase drift, reversed response and unrelated whole-circle shifts cannot use phase-only retention");
        check(s.snapshot().at("phase_trials").back().at("gain_verified")==false,"rejected circle/phase evidence never trains a gain");
    }
    for(bool clears:{false,true}) {
        auto s=circle_phase_trial();round(s,landing(-627));round(s,landing(-3));round(s,ambiguous());round(s,landing(-2));
        check(action(s.decision())=="PROBE_WAIT"&&s.decision().at("verification").at("limiting_reason")=="recent_candidate_counterevidence",
            "a recent possible minus-eighteen landing vetoes retention despite a plus-two alternative");
        for(int i=4;i<8;++i)round(s,Json::object());
        check(s.snapshot().at("probe").at("limit")==11&&s.decision().at("verification").at("status")=="candidate_phase_followup",
            "three actual near-zero phases with unresolved counter-evidence fund one bounded three-attempt B continuation");
        if(clears) {
            round(s,landing(-1));
            check(action(s.decision())=="ACCEPT"&&s.snapshot().at("phase_trials").back().at("outcome")=="retained",
                "two new unique target responses after the ambiguous counter-evidence can retain the candidate");
            const auto records=s.snapshot().at("records");
            check(!records.at(6).at("evidence").at("joint_known").get<bool>()&&records.at(6).at("evidence").at("r").is_null(),
                "later confirmation never turns an old ambiguous observation into a near-zero vote");
        } else {
            for(int i=0;i<3;++i)round(s,Json::object());
            check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("phase_trials").back().at("phase_followup_attempts")==3,
                "the phase followup cannot repeatedly extend an unknown candidate");
            round(s,landing(6));round(s,landing(6));
            check(s.next_request().f2!=194,"two fresh A samples cannot immediately reopen the same exhausted near-phase candidate");
        }
    }
    auto missing=circle_phase_trial();for(int i=0;i<8;++i)round(missing,Json::object());
    check(missing.decision().at("verification").at("limiting_reason")=="missing_seed_response","no target responses are reported as a missing Seed, not a circle mismatch");
}
void near_latency_regressions() {
    for(int direction:{-1,1}) {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
        round(s,landing(direction*5));round(s,landing(-direction*304));
        const auto d=s.decision(),p=s.snapshot().at("probe");
        check(action(d)=="F2"&&s.next_request().f2==200-direction*6,"two actual target +5/+9 phases dispatch a bounded correction in either direction without a third target round");
        check(d.at("frame_step").at("target_samples").size()==2&&d.at("frame_step").at("target_phase_min_abs")==5
            &&d.at("frame_step").at("corroborating_cohorts").empty(),"strong direct target evidence is explicit and does not pretend other Seeds repeated");
        check(d.at("frame_step").at("gain_verified")==false&&s.snapshot().at("phase_trials").empty(),"earlier dispatch is not an observed A/B response or a trained gain");
        round(s,landing(direction));check(action(s.decision())=="PROBE_WAIT","one B response still waits for actual verification");
        round(s,landing(direction));check(action(s.decision())=="ACCEPT","real repeated B responses can validate the earlier bounded request");
        CalibrationSession coarse_session(c);round(coarse_session,landing(direction*(3*313+5)));round(coarse_session,landing(direction*(3*313+9)));
        check(action(coarse_session.decision())=="TV_COARSE"&&coarse_session.next_request().tv==10-direction*3,
            "small wrapped phase at a far target circle cannot preempt the existing whole-ADV coarse recovery");
    }
    for(const std::vector<int> values:std::vector<std::vector<int>>{{2,2},{1,5},{-5,9},{5,12}}) {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);for(int e:values)round(s,landing(e));
        check(s.next_request().f2==200&&s.snapshot().at("probe").is_null(),"natural noise, near zero, crossing and a split pair cannot use the two-target fast path");
    }
    {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
        round(s,landing(3));round(s,landing(7));round(s,landing(5,21));round(s,landing(5,22));
        check(s.snapshot().at("probe").is_null(),"weaker target margins cannot pool single observations at two other Seeds as repeated corroboration");
        round(s,landing(6,21));
        check(action(s.decision())=="F2"&&s.next_request().f2==196,"a weaker target pair can dispatch once another actual Seed has its own repeat");
        const auto step=s.decision().at("frame_step");
        check(step.at("target_samples").size()==2&&step.at("corroborating_cohorts").size()==1
            &&step.at("corroborating_cohorts").front().at("seed_index")==21,"corroboration records its Seed and actual observation IDs separately from target A/B gain");
    }
    {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
        round(s,landing(5,21));round(s,landing(9,21));
        check(s.snapshot().at("probe").is_null(),"the near fast path does not invent a target baseline from non-target Seeds");
        CalibrationSession duplicate(c);round(duplicate,landing(5));duplicate.complete(landing(5));duplicate.complete(landing(5));
        check(duplicate.snapshot().at("attempts")==1&&duplicate.snapshot().at("probe").is_null(),"duplicate completions of one physical round cannot fill the two-target requirement");
        round(duplicate,{{"candidates",Json::array({{{"seed_index",20},{"adv",10005}},{{"seed_index",20},{"adv",10009}}})}});
        check(duplicate.snapshot().at("probe").is_null()&&!duplicate.last_round().at("evidence").at("joint_known").get<bool>(),"multiple candidates within a round are not extra unique target observations");
    }
    for(const std::string mode:{"zero","opposite","recent_outlier","possible_zero","overflow"}) {
        CalibrationSession s(config(true));round(s,landing(0,23));round(s,landing(0,23));
        check(s.snapshot().at("probe").at("kind")=="SEED","the boundary case first holds a real Seed trial in flight");
        round(s,landing(5));
        Json obs=mode=="opposite"?landing(-5,21):mode=="recent_outlier"?landing(20,21):landing(0,21);
        if(mode=="possible_zero")obs={{"candidates",Json::array({{{"seed_index",21},{"adv",10000}},{{"seed_index",21},{"adv",10007}}})}};
        if(mode=="overflow")obs={{"overflow",true},{"candidates",Json::array({{{"seed_index",21},{"adv",10007}}})}};
        round(s,obs);round(s,landing(9));
        check(s.snapshot().at("probe").is_null()&&s.next_request().f2==200,"a completed Seed trial cannot hide near-zero, contrary, late-outlier or uncertain-candidate evidence: "+mode);
    }
    {
        CalibrationSession limited(config(true,2));round(limited,landing(0,23));round(limited,landing(0,23));
        round(limited,landing(5));round(limited,landing(9));
        check(action(limited.decision())=="ACCEPT"&&limited.next_request().f2==2&&limited.snapshot().at("probe").is_null(),
            "an illegal prompt F2 candidate cannot erase the completed Seed acceptance or send a negative wait");
        auto c=config(true);c.erase("seed_times");CalibrationSession stale(c);round(stale,landing(5));
        for(int i=0;i<6;++i)round(stale,Json::object());round(stale,landing(9));
        check(stale.snapshot().at("probe").is_null(),"a target observation outside the six-attempt fast window cannot complete its pair");
        CalibrationSession resumed(c);round(resumed,landing(5));resumed.restore(resumed.snapshot());round(resumed,landing(9));
        check(resumed.snapshot().at("probe").is_null(),"the prompt path cannot combine a pre-restart observation with a new target observation");
    }
    {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);round(s,landing(5));round(s,landing(-304));
        for(int i=0;i<8;++i)round(s,Json::object());
        check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("phase_trials").back().at("outcome")=="inconclusive","early dispatch still spends a finite B budget and cannot fabricate an unknown response");
        CalibrationSession contrary(c);round(contrary,landing(5));round(contrary,landing(-304));round(contrary,landing(20));round(contrary,landing(20));
        check(action(contrary.decision())=="ROLLBACK","a contrary B response still rolls back instead of training the prompt step");
        round(contrary,landing(5));round(contrary,landing(-304));
        check(!contrary.decision().value("frame_step",Json::object()).value("prompt_near",false),"a recent target response conflict cannot reopen the fast path on only two new A observations");
    }
}
void tv_seed_regressions() {
    for(int direction:{-1,1}) {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
        for(int i=0;i<3;++i)round(s,landing(direction*626));
        for(int stage=0;stage<2;++stage) {
            const auto p=s.snapshot().at("probe");check(p.is_object()&&p.at("kind")=="TV_NEIGHBOR","a fresh same-Seed circle baseline launches one TV step");
            const auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
            for(int i=0;i<12;++i) {
                const auto sent=s.next_request();check(sent.seed_ms==a.seed_ms&&sent.f1==a.f1&&sent.f2==a.f2&&sent.menu==a.menu,"TV progress never integrates another axis");
                round(s,landing(direction*(2-stage-(sent.tv==b.tv))*313));
            }
            check(action(s.decision())=="ACCEPT"&&s.next_request().tv==b.tv,"a complete same-Seed A/B/A sequence retains measured circle progress");
            check(s.decision().at("probe_comparison").at("intermediate_progress")==bool(stage==0),"intermediate response is distinct from target-circle coverage");
            if(!stage) {
                check(s.decision().at("coverage").at("target_circle")==0&&s.snapshot().at("success").is_null(),"q two to one is progress without target coverage or success");
                round(s,landing(direction*313));round(s,landing(direction*313));
            }
        }
        const auto sent=s.next_request();round(s,{{"target_shiny",true}});
        check(action(s.decision())=="SUCCESS"&&s.snapshot().at("success").at("executed_request")==sent.json(),"the full q two to one to zero loop still stops only on real target shiny evidence");
        check(s.last_round().at("evidence").at("adv_error").is_null(),"direct success does not require or invent a reverse landing");
    }
    for(const std::string mode:{"no_response","reverse","overshoot","phase_changed","return_drift","bounded_only","coverage_return_drift","latest_candidate_outlier","mixed_bound_conflict","return_circle_drift"}) {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);for(int i=0;i<3;++i)round(s,landing(-626));
        const auto b=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
        for(int i=0;i<12;++i) {
            const bool candidate=s.next_request().tv==b.tv;
            Json obs=landing(candidate?(mode=="no_response"?-626:mode=="reverse"?-939:mode=="overshoot"?313:mode=="phase_changed"?-293:-313):mode=="return_drift"&&i>=9?-606:-626);
            if(mode=="coverage_return_drift")obs=landing(candidate?0:i>=9?-606:-626);
            if(mode=="latest_candidate_outlier")obs=landing(candidate?i==8?20:0:-626);
            if(mode=="return_circle_drift")obs=landing(candidate?0:i>=9?-1252:-626);
            if(candidate&&mode=="mixed_bound_conflict"&&i>=6)obs={{"candidates",Json::array({{{"seed_index",20},{"adv",9059}},{{"seed_index",20},{"adv",9061}}})}};
            if(candidate&&mode=="bounded_only")obs={{"candidates",Json::array({{{"seed_index",20},{"adv",9686}},{{"seed_index",20},{"adv",9688}}})}};
            round(s,obs);
        }
        check(action(s.decision())=="ROLLBACK"&&s.next_request().tv==10,"intermediate TV rejects no response, reverse, overshoot, timing regime changes and unresolved ADV: "+mode);
        check(s.snapshot().at("success").is_null(),"an unverified intermediate trial cannot become a success");
    }
    for(bool drift:{false,true}) {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);for(int i=0;i<3;++i)round(s,landing(-626,21));
        const auto b=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
        for(int i=0;i<15;++i) {
            const bool candidate=s.next_request().tv==b.tv;
            round(s,landing(candidate?-313:-626,!candidate&&i>=9?22:21));
            if(i==11)check(action(s.decision())=="PROBE_WAIT"&&s.snapshot().at("probe").at("limit")==15,"a missing return Seed gets at most three extra A attempts");
        }
        check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("tv_trials").back().at("missing")=="return_same_seed","the unresolved return identity is retained rather than mixed into a response");
        round(s,landing(drift?-606:-626,21));round(s,landing(drift?-606:-626,21));
        if(drift) {
            check(action(s.decision())!="TV_INFO_REPAIR"&&s.next_request().tv==10,"matching Seed identity with a changed return phase cannot reactivate old B data");continue;
        }
        check(action(s.decision())=="TV_INFO_REPAIR"&&s.snapshot().at("probe").at("limit")==3,"new matching return A repairs the retained B evidence with a short B revisit");
        round(s,landing(-313,21));round(s,landing(-313,21));
        check(action(s.decision())=="ACCEPT"&&s.next_request().tv==b.tv,"a fresh B return closes the same-Seed repair without a new twelve-attempt blind trial");
        check(s.snapshot().at("tv_trials").back().at("repair_parent_seq").get<int>()>0&&s.decision().at("coverage").at("target_circle")==0,"repair identity and non-target provisional scope remain explicit");
        CalibrationSession resumed(c);resumed.restore(s.snapshot());
        check(resumed.snapshot().at("tv_trials").empty()&&resumed.decision().at("coverage").at("attempts")==0,"restart restores the incumbent but no old TV votes, retries or repair budget");
    }
    {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);for(int i=0;i<3;++i)round(s,landing(-626,21));
        const auto b=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
        for(int i=0;i<12;++i)round(s,landing(s.next_request().tv==b.tv?-313:-626,i<3?22:21));
        check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("tv_trials").back().at("missing")=="before_same_seed","missing early A is not supplied by a different actual Seed");
        for(int i=0;i<11;++i) {round(s,landing(-626,21));check(s.snapshot().at("probe").is_null(),"two new A votes do not erase the TV information-gap backoff");}
        round(s,landing(-626,21));check(action(s.decision())=="TV_NEIGHBOR","fresh persistent evidence eventually permits a bounded TV retry after backoff");
        for(int i=0;i<12;++i)round(s,landing(s.next_request().tv==b.tv?-313:-626,i<3?22:21));
        check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("tv_trials").back().at("retry_backoff")==24,"the repeated same-request TV gap increases its backoff");
        for(int i=0;i<23;++i){round(s,landing(-626,21));check(s.snapshot().at("probe").is_null(),"fresh A cannot bypass the longer TV backoff or rolling exploration budget");}
        round(s,landing(-626,21));check(action(s.decision())=="TV_NEIGHBOR","TV retry resumes when both backoff and the exploration window permit it");
    }
    {
        auto c=config(true);c.erase("seed_times");CalibrationSession s(c);for(int i=0;i<3;++i)round(s,landing(-626,21));
        const auto b=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
        for(int i=0;i<12;++i)round(s,landing(s.next_request().tv==b.tv?-313:-626,22));
        check(action(s.decision())=="ACCEPT"&&s.decision().at("probe_evidence_seed_index")==22,"a complete new same-Seed cohort may replace the dispatch witness without mixing identities");
    }
    for(int direction:{-1,1}) {
        CalibrationSession s(config());round(s,landing(0,20+3*direction));round(s,landing(0,20+3*direction));
        const int endpoint=s.next_request().seed_ms;
        for(int i=0;i<3;++i)round(s,landing(0,20-3*direction));
        check(action(s.decision())=="ROLLBACK","an actual opposite-side Seed response is an overshoot, never a hit");
        round(s,landing(0,20+3*direction));round(s,landing(0,20+3*direction));
        const auto middle=s.next_request();check(middle.seed_ms>std::min(endpoint,5000)&&middle.seed_ms<std::max(endpoint,5000),"recent opposite sides choose a legal interior Seed wait in both directions");
        check(middle.seed_ms==5000-17*middle.seed_correction+middle.seed_fine_ms&&std::abs(middle.seed_fine_ms)<=8,"the selected millisecond wait is represented by its legal table index and bounded fine offset");
        check(s.decision().at("seed_consideration").at("status")=="measured_bracket"&&middle.f2==200&&middle.f1==0,"bracket search keeps other axes fixed and explains its evidence");
        round(s,landing(0));round(s,landing(0));check(action(s.decision())=="ACCEPT","two actual target Seeds validate the interior candidate");
    }
    for(bool unknown:{false,true}) {
        CalibrationSession s(config());for(int i=0;i<6;++i)round(s,landing(0,19));
        check(s.next_request().seed_ms==5002,"the original neighboring Seed fine wait remains the initial legal candidate");
        for(int i=0;i<6;++i)round(s,unknown?Json::object():landing(0,19));
        check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("seed_trials").back().at("outcome")== (unknown?"inconclusive":"no_response"),"unknown and observed unchanged Seed responses remain distinct");
        round(s,landing(0,19));round(s,landing(0,19));
        check(s.next_request().seed_ms==5004&&s.next_request().f2==200,"the same two-millisecond information gap does not reopen; another bounded legal wait gets the next trial");
        CalibrationSession resumed(config());resumed.restore(s.snapshot());
        check(resumed.snapshot().at("seed_trials").empty()&&resumed.snapshot().at("seed_search_epoch")==resumed.snapshot().at("attempts"),"restart isolates old Seed brackets, no-response memory and retry budgets");
    }
    {
        CalibrationSession s(config());std::set<int> candidates;
        for(int i=0;i<120;++i) {
            const auto sent=s.next_request();if(sent.seed_ms!=5000)candidates.insert(sent.seed_ms);
            round(s,sent.seed_ms==5000?landing(0,19):Json::object());
            const auto snap=s.snapshot();const int now=snap.at("attempts");int spent=0;
            for(const auto& t:snap.at("seed_trials"))spent+=std::max(0,t.at("seq").get<int>()-std::max(t.at("start").get<int>(),now-48));
            if(snap.at("probe").is_object()&&snap.at("probe").at("kind").get<std::string>().starts_with("SEED"))spent+=now-snap.at("probe").at("start").get<int>();
            check(spent<=18,"all Seed retries share a rolling eighteen-of-forty-eight exploration budget");
        }
        check(candidates.size()>=3&&s.snapshot().at("seed_trials").size()>=4,"information gaps explore other legal waits and regain a later retry as the window advances");
    }
    {
        CalibrationSession s(config());for(int i=0;i<6;++i)round(s,landing(0,19));
        for(int i=0;i<6;++i)round(s,landing(0,i%2?21:19));
        check(action(s.decision())=="ROLLBACK"&&s.next_request().seed_ms==5000,"natural minus/plus one Seed fluctuations cannot average into a target hit or supported response");
        check(s.decision().at("coverage").at("near")==0,"symmetric neighboring Seed observations do not create target coverage");
    }
    {
        auto c=config(true,0);c.erase("seed_times");CalibrationSession s(c);
        for(int error:{0,0,20,20,0,0})round(s,landing(error));
        check(s.snapshot().at("seed_search_epoch")==4,"both directions of a repeated same-request phase regime change invalidate old Seed search evidence");
        check(s.snapshot().at("projections").empty(),"timing regime detection never invents a full-ADV gain");
        CalibrationSession mixed(c);round(mixed,landing(0,21));round(mixed,landing(0,21));round(mixed,landing(20,22));round(mixed,landing(20,22));
        check(mixed.snapshot().at("seed_search_epoch")==0,"different actual Seeds cannot manufacture same-Seed drift");
    }
    {
        auto c=config();c.erase("seed_times");CalibrationSession s(c);
        for(int seed:{23,23,23,19,19,19,23,23,23})round(s,landing(0,seed));
        check(s.snapshot().at("seed_search_epoch")==6,"two separated three-sample Seed distribution changes invalidate old brackets even when phase stays constant");
        CalibrationSession noise(c);for(int seed:{21,21,21,19,19,19})round(noise,landing(0,seed));
        check(noise.snapshot().at("seed_search_epoch")==0,"ordinary plus/minus one Seed variation cannot invalidate a bracket as a large distribution shift");
    }
    {
        CalibrationSession s(config(true));for(int i=0;i<3;++i)round(s,landing(-313,19));
        const auto b=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
        for(int i=0;i<12;++i)round(s,landing(s.next_request().tv==b.tv?0:-313,19));
        check(action(s.decision())=="ACCEPT","a provisional TV comparison can finish before Seed scheduling changes axis");
        round(s,landing(0,19));
        check(s.snapshot().at("probe").is_object()&&s.snapshot().at("probe").at("kind").get<std::string>().starts_with("SEED"),"twelve missing target Seeds give Seed recovery a turn instead of another TV block");
        check(s.next_request().tv==b.tv&&s.next_request().f2==200,"Seed recovery holds the newly supported TV and F2 requests");
        const int new_wait=s.next_request().seed_ms;round(s,landing(-313));round(s,landing(-313));
        check(action(s.decision())=="ACCEPT"&&s.decision().at("coverage").at("attempts")==2&&s.decision().at("coverage").at("target_circle")==0,"a changed Seed wait imports no old TV coverage from the prior complete request");
        round(s,landing(-313));check(action(s.decision())=="TV_NEIGHBOR"&&s.next_request().seed_ms==new_wait,"the changed request needs its own fresh TV baseline");
        const auto next_b=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
        for(int i=0;i<12;++i)round(s,landing(s.next_request().tv==next_b.tv?0:-313));
        check(action(s.decision())=="ACCEPT"&&s.decision().at("probe_comparison").at("baseline").at("raw_attempts")==6,"new Seed request TV controls count exactly the new A rounds and preserve single-axis closure");
    }
}
}
int main(int argc,char** argv) {
    try {
        if(argc!=2)throw std::runtime_error("Pass frlg-policy3-real.json to include real-request regressions");
        Json real;std::ifstream real_file(argv[1]);real_file>>real;
        near_latency_regressions();
        circle_phase_regressions();
        tv_seed_regressions();
        {
            Json fixture;std::ifstream file(std::filesystem::path(argv[1]).parent_path()/"frlg-policy3-circle-20261023.json");file>>fixture;
            auto c=fixture.at("config");c["seed_times"]=Json::array();c["seed_values"]=Json::array();
            const auto table=fixture.at("seed_table");const int first=table.at("first_index");
            for(int i=0;i<first+int(table.at("ms").size());++i){c["seed_times"].push_back(nullptr);c["seed_values"].push_back(nullptr);}
            for(size_t i=0;i<table.at("ms").size();++i){c["seed_times"][first+i]=table.at("ms").at(i);c["seed_values"][first+i]=table.at("values").at(i);}
            CalibrationSession s(c);
            for(const auto& row:fixture.at("rows")) {
                check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"Machoke replay consumes only the actual complete sent request at round "+row.at("seq").dump());
                round(s,row.at("observation"));const int n=row.at("seq");
                if(n==43)check(s.decision().at("verification").at("status")=="circle_distribution_mismatch","the first sufficient numeric phase response reports its actual circle-distribution gap");
                if(n==48)check(action(s.decision())=="ROLLBACK"&&s.decision().at("verification").at("limiting_reason")=="phase_unstable",
                    "the first real trial's subsequent phase split remains a legitimate bounded rollback");
                if(n==58)check(!s.last_round().at("evidence").at("joint_known").get<bool>()&&s.last_round().at("evidence").at("r").is_null(),
                    "real minus-eighteen/plus-two candidates remain unresolved");
                if(n==59)check(s.decision().at("verification").at("limiting_reason")=="recent_candidate_counterevidence",
                    "real repeated near-zero phases do not hide the most recent ambiguous target counter-evidence");
            }
            check(action(s.decision())=="PROBE_WAIT"&&s.next_request().f2==81&&s.snapshot().at("probe").at("limit")==11,
                "at the real round-sixty budget boundary keep B for at most three more attempts instead of automatically restoring the plus-six A bias");
            check(s.snapshot().at("model_conflicts")==0&&s.snapshot().at("projections").empty(),"the full real mixed-circle response cannot manufacture the old projection-training conflict");
            check(s.next_request().key()!=CalibrationRequest::parse(fixture.at("stop_before").at("request")).key(),"stop before real round sixty-one; its old F2 87 result is not a response to the new F2 81 continuation");
            for(const auto& row:fixture.at("rows")) {
                auto one=c;one["initial_request"]=row.at("request");CalibrationSession audit(one);round(audit,row.at("observation"));
                for(const auto key:{"joint_known","seed_known","seed_index","seed_identity","adv_error","q","r","frame_bounds"})
                    check(audit.last_round().at("evidence").at(key)==row.at("evidence").at(key),"Machoke per-round evidence retains its exact ambiguity, identity and bounds");
            }
            std::cout<<"Machoke circle replay: actual requests matched through 60, divergence before 61; first unstable phase trial still rolls back at 48, second B gets one bounded followup at 60, no gain or shiny claim.\n";
        }
        {
            Json fixture;std::ifstream file(std::filesystem::path(argv[1]).parent_path()/"frlg-policy3-latency-20261022.json");file>>fixture;
            auto c=config(true);c["target_seed_index"]=fixture.at("target_seed_index");c["target_adv"]=fixture.at("target_adv");
            c["initial_request"]=fixture.at("rows").front().at("request");c["seed_base_ms"]=fixture.at("seed_base_ms");
            c["seed_times"]=Json::array();c["seed_values"]=Json::array();for(int i=0;i<1502;++i){c["seed_times"].push_back(nullptr);c["seed_values"].push_back(nullptr);}
            const auto table=fixture.at("seed_table_window");for(size_t i=0;i<table.at("ms").size();++i)c["seed_times"][table.at("first_index").get<int>()+i]=table.at("ms").at(i);
            for(const auto& [index,value]:fixture.at("seed_values").items())c["seed_values"][std::stoi(index)]=value;
            CalibrationSession s(c);auto cp=s.snapshot();cp["attempts"]=fixture.at("restored_attempts");s.restore(cp);
            for(int i=0;i<14;++i) {
                const auto row=fixture.at("rows").at(i);check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"near-latency replay consumes only the actual sent request");
                round(s,row.at("observation"));
                if(i==2)check(action(s.decision())=="F2"&&s.next_request().f2==78,"first dispatch stays at round three; the unverified initial cap is not globally increased");
                if(i==5||i==6)check(!s.last_round().at("evidence").at("joint_known").get<bool>(),"the initial trial's multi-ADV rounds remain unresolved, not early gain votes");
                if(i==8)check(action(s.decision())=="ACCEPT","the original first step still validates at round nine after six actual B attempts");
            }
            const auto d=s.decision();
            check(action(d)=="F2"&&s.next_request().f2==72&&s.next_request().seed_ms==55800,"real target +5/+9 dispatches at the round-fourteen Seed acceptance boundary");
            check(d.at("completed_probe").at("axis")=="SEED"&&d.at("frame_step").at("target_samples").size()==2
                &&d.at("frame_step").at("corroborating_cohorts").empty(),"the actual boundary uses strong same-target evidence; its two other Seeds are singletons and never presented as repeats");
            check(s.snapshot().at("seed_trials").back().at("outcome")=="supported"&&s.snapshot().at("phase_trials").size()==1,"Seed acceptance and the preceding F2 result are retained while the next F2 remains unverified");
            check(s.next_request().key()!=CalibrationRequest::parse(fixture.at("rows").at(14).at("request")).key(),"stop before old round fifteen; its F2 78 response cannot be reused under the new F2 72 request");
            check(s.snapshot().at("success").is_null()&&fixture.at("interval_seconds").at("14-18")==544.0,"the observed four-round/544-second dispatch gap is measured, not a promise of earlier success");
            std::cout<<"Near latency: request-matched through round 14, divergence before 15; dispatch 14 vs old 18, deferred rounds 0 vs 4 (old observed gap 544 s). Initial B validation: rounds 4-9, 800.552 s, not counted as no adjustment.\n";
            for(const auto& row:fixture.at("rows")) {
                auto one=c;one.erase("seed_times");one["initial_request"]=row.at("request");CalibrationSession audit(one);round(audit,row.at("observation"));
                const auto actual=audit.last_round().at("evidence"),expected=row.at("evidence");
                for(const auto key:{"joint_known","seed_known","seed_index","adv_error","q","r"})check(actual.at(key)==expected.at(key),"all twenty real rounds retain their evidence after the first request divergence");
            }
            auto hold_config=c;hold_config.erase("seed_times");hold_config["initial_request"]=fixture.at("rows").at(18).at("request");CalibrationSession hold{hold_config};
            round(hold,fixture.at("rows").at(18).at("observation"));round(hold,fixture.at("rows").at(19).at("observation"));
            check(hold.next_request().f2==72&&hold.snapshot().at("probe").is_null(),"the observed minus-one target and near non-target continuation stays put instead of chasing noise");
        }
        {
            Json fixture;std::ifstream file(std::filesystem::path(argv[1]).parent_path()/"frlg-policy3-tvseed-20261020.json");file>>fixture;
            auto c=config(true);c["target_seed_index"]=fixture.at("target_seed_index");c["target_adv"]=fixture.at("target_adv");
            c["initial_request"]=fixture.at("rows").front().at("request");c["seed_base_ms"]=fixture.at("seed_base_ms");
            c["seed_times"]=Json::array();c["seed_values"]=Json::array();
            for(int i=0;i<1502;++i){c["seed_times"].push_back(nullptr);c["seed_values"].push_back(nullptr);}
            const auto table=fixture.at("seed_table_window");
            for(size_t i=0;i<table.at("ms").size();++i)c["seed_times"][table.at("first_index").get<int>()+i]=table.at("ms").at(i);
            for(const auto& [index,value]:fixture.at("seed_values").items())c["seed_values"][std::stoi(index)]=value;
            CalibrationSession s(c);auto cp=s.snapshot();cp["attempts"]=fixture.at("restored_attempts");s.restore(cp);
            int matched=0;
            for(const auto& row:fixture.at("rows")) {
                if(s.next_request().key()!=CalibrationRequest::parse(row.at("request")).key())break;
                round(s,row.at("observation"));++matched;
            }
            check(matched==36,"the frozen request-matched prefix stops at its first changed request before round 37, never reuses the remaining old responses");
            check(s.snapshot().at("success").is_null(),"a changed historical decision is not a claim of an earlier shiny");
            std::cout<<"Frozen 164-round prefix: "<<matched<<" requests matched, stopped before local round "<<matched+1<<"; no counterfactual replay.\nNext request: "<<s.next_request().json().dump()<<'\n';
            for(const auto& row:fixture.at("rows")) {
                auto one=c;one.erase("seed_times");one["initial_request"]=row.at("request");CalibrationSession audit(one);round(audit,row.at("observation"));
                const auto actual=audit.last_round().at("evidence"),expected=row.at("evidence");
                for(const auto key:{"confidence","joint_known","seed_known","seed_index","seed_error","adv_error","q","r","frame_bounds"})
                    check(actual.at(key)==expected.at(key),"all 164 actual request observations retain their independent evidence meaning");
            }
        }
        for(int64_t e=-1000000;e<=1000000;++e){auto p=calibration_phase(e);if(p.q*313+p.r!=e||p.r<-156||p.r>156||((e%2+2)%2)!=(((p.q+p.r)%2+2)%2))throw std::runtime_error("signed phase identity");}
        check(calibration_phase(-314).q==-1&&calibration_phase(-314).r==-1,"negative boundary");
        {
            Json fixture;std::ifstream file(std::filesystem::path(argv[1]).parent_path()/"frlg-policy3-success-20261020.json");file>>fixture;
            auto c=config(true);c.erase("seed_times");c["target_seed_index"]=fixture.at("target_seed_index");c["target_adv"]=fixture.at("target_adv");
            c["initial_request"]=fixture.at("rounds").front().at("request");c["seed_values"]=Json::array();
            for(int i=0;i<1502;++i)c["seed_values"].push_back(nullptr);
            for(const auto& [index,value]:fixture.at("seed_values").items())c["seed_values"][std::stoi(index)]=value;
            CalibrationSession s(c);auto saved=s.snapshot();saved["attempts"]=fixture.at("restored_attempts");s.restore(saved);
            for(const auto& row:fixture.at("rounds")) {
                if(row.at("run_seq").get<int>()>14)break;
                check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"the successful run's first fourteen observations are used only at their actual sent requests");
                round(s,row.at("observation"));
            }
            check(action(s.decision())=="ACCEPT"&&s.next_request().f2==74&&s.next_request().seed_ms==55790,"real +3/+4/+3 to +1/0 is retained as a near-phase candidate");
            const auto comparison=s.decision().at("probe_comparison"),trial=s.snapshot().at("phase_trials").back();
            check(trial.at("outcome")=="retained"&&trial.at("basis")=="near_phase_candidate"&&trial.at("direct_same_seed")==true,"same-Seed near improvement remains separate from gain support");
            check(comparison.at("baseline_phase_centre")==3.0&&comparison.at("candidate_phase_centre")==0.5
                &&comparison.at("observed_phase_shift")==-2.5&&comparison.at("phase_residual")==-0.5,"response medians preserve half-ADV information instead of truncating toward zero");
            check(comparison.at("gain_verified")==false&&comparison.at("near_phase_improved")==true
                &&s.snapshot().at("projections").empty()&&s.snapshot().at("model_conflicts")==0,"noise-scale retention neither trains projections nor records a model conflict");
            check(s.decision().at("coverage").at("target_circle")==1&&s.decision().at("coverage").at("near")==1,"one B target circle and one adjacent circle remain one measured near hit, not two");
            check(CalibrationRequest::parse(fixture.at("rounds").at(14).at("request")).key()!=s.next_request().key(),"stop before the original fifteenth request; later old responses are not replayed under F2 74");
            check(s.snapshot().at("success").is_null(),"this historical prefix proves the revised decision, not an earlier shiny result");
            int measured_cost=0;
            for(const auto& segment:fixture.at("rollback_segments"))measured_cost+=segment.at("count").get<int>();
            check(measured_cost==20&&fixture.at("rounds").size()==53,"twenty of the observed fifty-three rounds are rollback cost, not promised savings");
            for(const auto& row:fixture.at("rounds")) {
                auto one=c;one["initial_request"]=row.at("request");CalibrationSession audit(one);round(audit,row.at("observation"));
                const auto actual=audit.last_round().at("evidence"),original=row.at("original_evidence");
                check(actual.at("joint_known")==original.at("joint_known")&&actual.at("seed_known")==original.at("seed_known")
                    &&actual.at("adv_error")==original.at("adv_error")&&actual.at("q")==original.at("q")&&actual.at("r")==original.at("r"),"all fifty-three frozen observations keep their original evidence meaning");
                if(row.at("run_seq")==53) {
                    check(action(audit.decision())=="SUCCESS"&&!actual.at("joint_known").get<bool>()&&actual.at("adv_error").is_null(),"the actual successful round ends directly without inventing reverse data");
                    check(audit.snapshot().at("success").at("executed_request")==fixture.at("success").at("executed_request"),"actual success persists 55805 ms / F2 74, separately from the early 55790 ms candidate");
                    CalibrationSession resumed(c);resumed.restore(audit.snapshot());
                    check(resumed.next_request().json()==fixture.at("success").at("executed_request")&&resumed.snapshot().at("success").is_null(),"the latest successful request restores exactly as a prior and does not claim a new success");
                    check(resumed.decision().at("coverage").at("attempts")==0&&resumed.snapshot().at("f1_trials").empty(),"restoring a successful request imports no old coverage or parity votes");
                }
            }
            // Independent F1 branch diagnosis. Fresh synthetic A samples make
            // the branch reachable; only its real matching B/A rows are used.
            auto branch=c;branch["initial_request"]=fixture.at("rounds").at(18).at("request");branch["menu_probe_enabled"]=false;
            CalibrationSession f1(branch);for(int error:{1,-312,1,1,1})round(f1,{{"candidates",Json::array({{{"seed_index",1491},{"adv",22905+error}}})}});
            check(action(f1.decision())=="F1","independent F1 branch starts from an explicitly synthetic fresh A quartet");
            for(int i=19;i<=24;++i) {
                const auto row=fixture.at("rounds").at(i);
                check(f1.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"F1 diagnosis uses real B data only at the matching 55790/TV44/F2 76 request");
                round(f1,row.at("observation"));
            }
            const auto gap=f1.snapshot().at("f1_trials").back();
            check(gap.at("candidate_attempts")==6&&gap.at("target_seed_samples")==2&&gap.at("target_circle_samples")==0
                &&gap.at("outcome")=="inconclusive","the real first F1 segment records the missing target-circle B response");
            for(int i=25;i<=27;++i) {
                const auto row=fixture.at("rounds").at(i);
                check(f1.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"post-rollback diagnosis still consumes only matching real A requests");
                round(f1,row.at("observation"));
            }
            check(f1.next_request().f1==0&&f1.snapshot().at("probe").is_null(),"the original second F1 dispatch is suppressed when its B information gap has not been repaired");
            check(f1.decision().at("parity_consideration").at("fresh_odd_target_circle")==2
                &&f1.decision().at("parity_consideration").at("required_fresh_odd_target_circle")==6,"two fresh A votes cannot recycle the earlier quartet to authorize another six-round trial");
            check(CalibrationRequest::parse(fixture.at("rounds").at(28).at("request")).key()!=f1.next_request().key(),"stop the independent branch before the original second B block diverges");
        }
        {
            for(int direction:{-1,1}) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
                for(int e:{3,4,3})round(s,landing(direction*e));
                check(action(s.decision())=="F2","a signed stable near baseline dispatches an even F2 probe");
                round(s,landing(direction));round(s,landing(0));
                const auto detail=s.decision().at("probe_comparison");
                check(action(s.decision())=="ACCEPT"&&s.snapshot().at("phase_trials").back().at("outcome")=="retained","near-phase improvement works symmetrically on both sides of zero");
                check(detail.at("candidate_phase_centre")==direction*0.5&&detail.at("phase_residual")==direction*-0.5,"signed fractional medians do not truncate toward zero");
                check(detail.at("gain_verified")==false&&s.snapshot().at("projections").empty(),"a retained two-ADV candidate cannot become precise gain or full-ADV projection evidence");
                CalibrationSession fractional(config(true));for(int e:{2,3,2,3})round(fractional,landing(direction*e));
                check(action(fractional.decision())=="F2","an even baseline sample count can identify a bounded near probe after HOLD");
                round(fractional,landing(0));round(fractional,landing(0));
                check(action(fractional.decision())=="ACCEPT"&&fractional.decision().at("probe_comparison").at("baseline_phase_centre")==direction*2.5
                    &&fractional.decision().at("probe_comparison").at("gain_verified")==false,"fractional baseline medians are retained without inventing precise gain");
            }
            struct Case {std::string name;std::vector<int> baseline,candidate;int seed;std::string outcome;};
            const std::vector<Case> cases={
                {"same_parameters_plus_minus_one",{3,4,3},{2,4,3,2,4,3,2,4},20,"inconclusive"},
                {"same_parameters_plus_minus_two",{2,4,3},{1,5,2,4,1,5,2,4},20,"inconclusive"},
                {"unchanged",{3,4,3},{3,4,3,3,4,3,3,4},20,"inconclusive"},
                {"noise_size_reverse",{3,4,3},{5,5,5,5,5,5,5,5},20,"inconclusive"},
                {"reverse_worsening",{3,4,3},{7,8},20,"contrary"},
                {"overshoot_worsening",{3,4,3},{-7,-8},20,"contrary"},
                {"different_seed_bias",{3,4,3},{1,0,1,0,1,0,1,0},21,"inconclusive"},
                {"unrelated_whole_circles",{3,4,3},{940,939,940,939,940,939,940,939},20,"inconclusive"},
                {"phase_only_without_B_target_circle",{3,-309,3},{-312,-313,-312,-313,-312,-313,-312,-313},20,"inconclusive"}
            };
            for(const auto& test:cases) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
                for(int e:test.baseline)round(s,landing(e));
                check(action(s.decision())=="F2","noise counterexample starts at an actual two-ADV request: "+test.name);
                for(int e:test.candidate){if(s.snapshot().at("probe").is_null())break;round(s,landing(e,test.seed));}
                const auto trial=s.snapshot().at("phase_trials").back();
                check(action(s.decision())=="ROLLBACK"&&trial.at("outcome")==test.outcome,"near response, uncertainty and real worsening remain distinct: "+test.name);
                check(s.snapshot().at("projections").empty()&&s.snapshot().at("model_conflicts")== (test.outcome=="contrary"?1:0),"natural jitter, Seed bias and circle uncertainty cannot train or disprove a precise gain: "+test.name);
            }
            CalibrationSession exact(config());for(int i=0;i<3;++i)round(exact,landing(3));
            round(exact,landing(1));round(exact,landing(1));
            check(action(exact.decision())=="ACCEPT"&&exact.decision().at("probe_comparison").at("gain_verified")==false,"even an exact-looking small A/B shift is only a retained candidate at the timing noise floor");
        }
        {
            auto s=parity_information_gap();await_parity_retry(s,12);
            for(int i=0;i<3;++i)round(s,Json::object());
            check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("f1_trials").back().at("candidate_attempts")==3,"a retry with no target-circle B information stops after three attempts");
            check(s.snapshot().at("f1_trials").back().at("retry_backoff")==24,"repeated information gaps increase backoff instead of clearing it with two A votes");
            await_parity_retry(s,24);for(int i=0;i<3;++i)round(s,Json::object());
            const auto trials=s.snapshot().at("f1_trials");int spent=0;
            for(const auto& trial:trials)spent+=trial.at("candidate_attempts").get<int>();
            check(spent==12&&trials.back().at("retry_backoff")==48,"same-request F1 exploration is capped and backs off to a full information window");
            for(int i=0;i<4;++i){round(s,landing(1));check(s.snapshot().at("probe").is_null(),"the exhausted F1 exploration budget cannot be bypassed by recovery or old odd votes");}
            check(s.decision().at("parity_consideration").at("remaining_budget")==0,"the reason for suppressed repeated exploration is visible in the decision");
            const int last_failure=trials.back().at("seq");
            while(s.snapshot().at("attempts").get<int>()-last_failure<48) {
                round(s,landing(1));
                if(s.snapshot().at("attempts").get<int>()-last_failure<48)check(s.snapshot().at("probe").is_null(),"backoff is not shortened when an older failure leaves the budget window");
            }
            check(action(s.decision())=="F1","a full new information window can reopen exploration; information-gap memory is bounded, not a permanent F1 ban");
        }
        {
            auto s=parity_information_gap();await_parity_retry(s,12);
            round(s,Json::object());round(s,landing(0));round(s,Json::object());
            check(action(s.decision())=="PROBE_WAIT"&&s.snapshot().at("probe").at("limit")==6,"a retry extends only after B actually supplies target-circle information");
            round(s,landing(2));
            check(action(s.decision())=="ACCEPT"&&s.next_request().f1==1,"a real persistent parity bias remains verifiable after information-gap backoff");
            check(s.snapshot().at("f1_trials").back().at("candidate_attempts")==4&&s.snapshot().at("f1_trials").back().at("outcome")=="supported","a successful retry records its actual cost and target-circle response");
        }
        {
            auto s=parity_information_gap();await_parity_retry(s,12);
            auto ambiguous=landing(0);ambiguous["candidates"].push_back({{"seed_index",20},{"adv",10002}});
            for(int i=0;i<3;++i)round(s,ambiguous);
            check(action(s.decision())=="ROLLBACK"&&s.decision().at("verification").at("target_circle_samples")==0,"bounded q=0 candidate sets cannot supply known parity or extend an F1 retry");
            auto adjacent=parity_information_gap(true);await_parity_retry(adjacent,12);
            round(adjacent,landing(-313));round(adjacent,landing(-313));
            check(action(adjacent.decision())=="ROLLBACK"&&adjacent.snapshot().at("f1_trials").back().at("outcome")=="inconclusive"
                &&adjacent.decision().at("verification").at("target_circle_samples")==0,"a narrowed A circle can trigger protective rollback without inventing parity counter-evidence");
            round(adjacent,landing(1));
            check(adjacent.snapshot().at("probe").is_null()&&!adjacent.next_request().menu,"an adjacent-only B information gap cannot fund a long MENU trial even when the branch is enabled");
            auto changed=parity_information_gap();
            for(int i=0;i<8&&action(changed.decision())!="F2";++i)round(changed,landing(20));
            check(action(changed.decision())=="F2"&&changed.next_request().f2==180,"a different frame request can still be reached while an old F1 information gap is remembered");
            round(changed,landing(0));round(changed,landing(0));
            check(action(changed.decision())=="ACCEPT","the changed request has its own verified actual F2 response");
            for(int i=0;i<6;++i)round(changed,landing(1));
            check(action(changed.decision())=="F1"&&changed.decision().at("parity_consideration").at("prior_failures")==0
                &&changed.snapshot().at("f1_trials").size()==1,"F1 information-gap memory is scoped to the exact sent request, not a global parity blacklist");
        }
        {
            auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
            for(int e:{3,4,3})round(s,landing(e));const auto executed=s.next_request();
            check(s.begin(),"success probe begins at the pending candidate");s.record_wait("seed",executed.seed_ms);s.record_wait("f2",executed.json().at("f2_ms"));
            s.complete({{"target_shiny",true},{"source","confirmed_target_shiny"}});
            check(s.snapshot().at("success").at("executed_request")==executed.json()&&!s.last_round().at("evidence").at("joint_known").get<bool>(),"success inside a small F2 trial immediately saves the actual request without reverse data");
            CalibrationSession restored(c);restored.restore(s.snapshot());
            for(int i=0;i<5;++i){round(restored,landing(1));check(restored.next_request().f1==0,"a historically reachable request requires stronger fresh parity evidence, never old success votes");}
            round(restored,landing(1));
            check(action(restored.decision())=="F1"&&restored.snapshot().at("f1_trials").empty(),"six new target-circle odd observations can probe genuine post-restart drift despite a success prior");
            CalibrationSession mixed(c);mixed.restore(s.snapshot());
            for(int i=0;i<6;++i){round(mixed,landing(1));if(i<5)round(mixed,landing(i%2?-312:314));}
            check(action(mixed.decision())=="F1","adjacent-circle occupancy does not hide six fresh target-circle odd observations within the independent window");
        }
        {
            const auto fixture=real.at("cohort_handoff");auto c=config(true);c.erase("seed_times");
            c["target_seed_index"]=fixture.at("target_seed_index");c["target_adv"]=fixture.at("target_adv");
            c["initial_request"]=fixture.at("rounds").front().at("request");
            c["seed_values"]=Json::array();for(int i=0;i<1502;++i)c["seed_values"].push_back(nullptr);
            for(const auto& [index,value]:fixture.at("seed_values").items())c["seed_values"][std::stoi(index)]=value;
            CalibrationSession s(c);auto checkpoint=s.snapshot();checkpoint["attempts"]=60;checkpoint["records"]=fixture.at("historical_records");
            checkpoint.erase("phase_evidence_version");checkpoint.erase("evidence_epoch_start");
            s.restore(checkpoint);
            auto future=checkpoint;future["phase_evidence_version"]=3;CalibrationSession incompatible(c);
            rejects([&]{incompatible.restore(future);},"future evidence protocols cannot silently enter the current controller");
            check(s.decision().at("phase_evidence_version")==2&&s.decision().at("evidence_epoch_start")==60,"restored requests start an explicit new evidence epoch");
            for(const auto& row:fixture.at("rounds")) {
                if(row.at("seq").get<int>()>70)break;
                check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"current handoff log is replayed only at its actual sent request");
                round(s,row.at("observation"));
                check(s.last_round().at("seq")==row.at("seq")&&s.last_round().at("run_seq")==row.at("run_seq"),"current rounds remain seq minus sixty");
                for(const auto& id:s.decision().at("evidence_round_ids"))check(id!="attempt-55"&&id!="attempt-59","old-run target samples never vote in current calibration or recovery");
                if(row.at("seq")==69) {
                    check(action(s.decision())=="ACCEPT"&&s.next_request().f2==122,"one real C66D response and three stable actual target responses retain F2 122");
                    const auto trial=s.snapshot().at("phase_trials").back();
                    check(trial.at("outcome")=="retained"&&trial.at("seed")==1491&&trial.at("anchor_seed")==1492,"actual target and anchor Seed identities remain distinct");
                    check(trial.at("direct_same_seed")==false&&trial.at("before_samples")==0&&trial.at("after_samples")==3&&trial.at("phase_residual").is_null(),"retention does not invent a target A baseline or precise gain");
                    check(s.decision().at("probe_comparison").at("gain_verified")==false,"cohort handoff never trains a universal gain");
                    const auto ids=s.decision().at("evidence_round_ids");
                    check(std::find(ids.begin(),ids.end(),Json("attempt-67"))!=ids.end(),"the original Seed's single real anchor is part of the explicit proof");
                }
            }
            check(s.next_request().f2==90&&s.next_request().seed_ms==55813&&s.next_request().tv==44,"fresh target samples continue with a capped F2 step instead of rolling back to 138");
            check(s.snapshot().at("success").is_null(),"the matched historical prefix proves decisions, not real shiny success");
            // The next real request is F2=138. Stop here; it is not a response
            // to the new F2=90 request.
            int spent=0;
            for(const auto& row:fixture.at("rounds")) {
                auto one=c;one["initial_request"]=row.at("request");CalibrationSession audit(one);round(audit,row.at("observation"));
                const auto actual=audit.last_round().at("evidence"),original=row.at("original_evidence");
                check(actual.at("joint_known")==original.at("joint_known")&&actual.at("adv_error")==original.at("adv_error")
                    &&actual.at("q")==original.at("q")&&actual.at("r")==original.at("r"),"all twenty-one original observations retain their independent evidence meaning");
                spent+=row.at("original_action")=="PROBE_WAIT"||row.at("original_action")=="ROLLBACK";
                if(row.at("seq")==68)check(!actual.at("joint_known").get<bool>()&&actual.at("adv_error").is_null()
                    &&actual.at("frame_bounds").at("adv_error_min")==361&&actual.at("frame_bounds").at("adv_error_max")==385,"real multi-ADV 361/385 remains unresolved");
                if(row.at("seq")==71)check(actual.at("r")==127,"real 127 outlier is never hidden or recast as a stable phase");
            }
            check(spent==16&&fixture.at("rounds").size()==21,"sixteen of the original twenty-one rounds were spent in two rolled-back probes");
            // Explicit restart diagnostic using the original historical rows.
            // Old target samples must not authorize the old -2 recovery.
            auto saved=checkpoint;saved["attempts"]=70;
            for(const auto& row:fixture.at("rounds"))if(row.at("seq").get<int>()<=70)saved["records"].push_back({
                {"seq",row.at("seq")},{"run_seq",row.at("run_seq")},{"id","attempt-"+std::to_string(row.at("seq").get<int>())},
                {"request",row.at("request")},{"observation",row.at("observation")},{"evidence",row.at("original_evidence")},{"completed",true}});
            CalibrationSession resumed(c);resumed.restore(saved);
            round(resumed,fixture.at("rounds").at(10).at("observation"));round(resumed,fixture.at("rounds").at(11).at("observation"));
            check(resumed.next_request().f2==138&&resumed.snapshot().at("probe").is_null(),"127/62 phase split and stale target rows cannot launch a noise-level recovery");
            check(resumed.decision().at("frame_consideration").at("status")=="phase_unstable","the real phase split is explicit in recovery diagnostics");
        }
        {
            for(const std::string mode:{"supported","bias_without_response","opposite_target","late_drift","missing_A"}) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
                round(s,landing(63,21));round(s,landing(63,21));
                for(int i=0;i<6;++i)round(s,landing(mode=="supported"?30:47));
                check(s.snapshot().at("probe").at("repair").at("phase")=="A"&&s.next_request().f2==200,"missing witness triggers a finite target A repair, not pooled gain");
                if(mode=="missing_A") {
                    for(int i=0;i<3;++i)round(s,landing(63,22+i));
                    check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("phase_trials").back().at("outcome")=="inconclusive","B without comparable A remains information-limited");
                    round(s,landing(63));round(s,landing(63));
                    check(action(s.decision())=="F2_INFO_REPAIR"&&s.next_request().f2==184,"later matched A information reuses preserved B evidence");
                    round(s,landing(47));round(s,landing(47));
                    check(action(s.decision())=="ACCEPT"&&s.snapshot().at("phase_trials").back().at("outcome")=="supported","fresh returned B completes the delayed same-target comparison");
                    continue;
                }
                const int control=mode=="supported"?46:mode=="opposite_target"?30:mode=="late_drift"?79:47;
                round(s,landing(control));round(s,landing(control));
                check(s.next_request().f2==184,"two real target A controls are required before returning B");
                const int returned=mode=="supported"?30:mode=="late_drift"?63:47;
                for(int i=0;i<3&&!s.snapshot().at("probe").is_null();++i)round(s,landing(returned));
                const bool accepted=mode=="supported";
                check(action(s.decision())==(accepted?"ACCEPT":"ROLLBACK"),"B/A/B accepts exact target response and rejects true bias, opposite response and drift");
                const auto trial=s.snapshot().at("phase_trials").back();
                check(trial.at("outcome")== (accepted?"supported":mode=="late_drift"?"inconclusive":"contrary"),"information gaps, drift and response failure remain distinct");
                if(accepted)check(trial.at("seed")==20&&trial.at("before_samples")==2&&trial.at("after_samples")==2,"reconstructed target gain uses its own A/B, never the other Seed's offset");
            }
        }
        {
            for(const std::string mode:{"supported_target","supported_other","missing_A","opposite_target","late_drift","missing_early_A"}) {
                auto s=paired_rebuild();const auto initial=s.snapshot().at("probe");
                const int av=initial.at("baseline").at("f2"),bv=initial.at("candidate").at("f2"),delta=bv-av;
                for(int i=0;i<8;++i) {
                    const bool b=s.next_request().f2==bv;int seed=20,phase=6;
                    if(mode=="supported_other")seed=21;
                    if(mode=="missing_A"&&b)seed=21;
                    if(mode=="missing_early_A"&&(b||i>=6))seed=21;
                    if(mode=="opposite_target")seed=i%2?21:20;
                    if(b)phase=mode=="opposite_target"&&seed==20?6-delta:6+delta;
                    else if(mode=="late_drift"&&i>=6)phase=20;
                    round(s,landing(phase,seed));
                    if(i<7)check(!s.snapshot().at("probe").is_null(),"paired F2 waits for its actual return-A controls");
                }
                const bool accepted=mode.starts_with("supported");
                check(action(s.decision())==(accepted?"ACCEPT":"ROLLBACK"),"paired F2 matches actual Seed cohorts and cannot let another Seed mask target counter-evidence");
                const auto trial=s.snapshot().at("phase_trials").back();
                if(mode=="supported_other")check(trial.at("seed")==21&&s.snapshot().at("model_conflicts").get<int>()>=2,"another Seed's gain cannot clear the target's failed model");
                if(mode=="supported_target")check(s.snapshot().at("model_conflicts")==0,"fresh target response can rebuild its own model");
                if(accepted)check(s.decision().at("probe_comparison").at("controlled_comparison")==true
                    &&trial.at("before_samples")==4&&trial.at("after_samples")==4,"a small local gain needs four stable samples per arm plus fresh early and return-A controls");
                if(mode=="missing_A"||mode=="missing_early_A")check(trial.at("outcome")=="inconclusive"&&trial.at("phase_residual").is_null(),"only-B or one-sided A data cannot invent a precise gain");
                if(mode=="missing_A")check(trial.at("all_candidate_unique")==4,"paired diagnostics preserve four real B samples even when the intent Seed has zero matching responses");
            }
            for(int jitter:{1,2}) {
                auto s=paired_rebuild();const auto initial=s.snapshot().at("probe");
                const int bv=initial.at("candidate").at("f2"),delta=bv-initial.at("baseline").at("f2").get<int>();
                for(int i=0;i<8;++i) {
                    const bool b=s.next_request().f2==bv;
                    round(s,landing(6+(b?delta:0)+(i%2?jitter:-jitter)));
                }
                check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("phase_trials").back().at("outcome")=="inconclusive"
                    &&s.decision().at("probe_comparison").at("gain_verified")==false,"natural +/-1/2 noise cannot validate a small gain even inside a returned-control trial");
            }
        }
        {
            CalibrationSession s(config(true));for(int i=0;i<2;++i)round(s,landing(6));
            check(action(s.decision())=="F2","the outlier regression starts candidate observations at the actual earlier dispatch boundary");
            round(s,landing(0));round(s,landing(127));round(s,landing(0));
            check(action(s.decision())=="PROBE_WAIT"&&s.snapshot().at("model_conflicts")==0,"one new outlier is not a repeated response failure or a hidden success");
            round(s,landing(0));check(action(s.decision())=="ACCEPT","two consistent observations after the outlier restore a verifiable phase cohort");
            const auto report=s.decision().at("verification").at("candidate_cohorts");
            check(!report.front().at("phase_outliers").empty(),"accepted cohort still explicitly reports its outlier");
            auto c=config(true);c.erase("seed_times");CalibrationSession ambiguous(c);
            round(ambiguous,landing(63,21));round(ambiguous,landing(63,21));
            Json points={{"candidates",Json::array({{{"seed_index",20},{"adv",10047}},{{"seed_index",20},{"adv",10072}}})}};
            for(int i=0;i<8;++i)round(ambiguous,points);
            check(action(ambiguous.decision())=="ROLLBACK"&&ambiguous.snapshot().at("phase_trials").back().at("outcome")=="inconclusive","ambiguous target candidate sets remain unknown, not aligned phase votes");
        }
        {
            const auto fixture=real.at("non_target_phase"),table=real.at("seed_table_window");
            check(fixture.at("seed_table_sha256")==table.at("source_sha256"),"new run uses the frozen actual Seed table");
            auto c=config(true);c["target_seed_index"]=fixture.at("target_seed_index");c["target_adv"]=fixture.at("target_adv");
            c["initial_request"]=fixture.at("rounds").front().at("request");c["seed_base_ms"]=fixture.at("seed_base_ms");
            c["seed_times"]=Json::array();for(int i=0;i<1502;++i)c["seed_times"].push_back(nullptr);
            for(size_t i=0;i<table.at("ms").size();++i)c["seed_times"][table.at("first_index").get<int>()+i]=table.at("ms").at(i);
            CalibrationSession s(c);auto checkpoint=s.snapshot();checkpoint["attempts"]=fixture.at("initial_counter");s.restore(checkpoint);
            for(const auto& row:fixture.at("rounds")) {
                check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"real phase-priority prefix uses exactly the recorded request");
                round(s,row.at("observation"));
                check(s.last_round().at("run_seq")==row.at("run_seq")&&s.last_round().at("seq")==row.at("seq"),"run rounds and restored cumulative sequence remain distinct");
            }
            const auto p=s.snapshot().at("probe");
            check(p.at("kind")=="F2"&&s.next_request().f2==122,"real 34/36 stable +63 evidence gets a bounded F2 trial before the old Seed detour: "+s.decision().value("action",std::string())+" "+s.decision().value("reason",std::string()));
            check(s.next_request().seed_ms==55828&&s.next_request().tv==44,"real phase-priority dispatch changes only F2");
            check(p.at("step_plan").at("step_limit")==16&&p.at("evidence_seed_index")==1493,"real two-sample evidence gets sixteen ADV, not an unconditional sixty");
            check(s.decision().at("evidence_round_ids")==Json::array({"attempt-34","attempt-36"}),"real phase witnesses remain auditable by cumulative sequence");
            check(s.snapshot().at("success").is_null(),"real dispatch is not a real response or shiny success");
            // Stop here: subsequent real rows used a different Seed wait or
            // F2=130, neither is a response to this new F2=122 request.
        }
        {
            CalibrationSession s(config(true));round(s,landing(63,22));round(s,landing(-250,22));
            check(s.next_request().f2==184&&s.snapshot().at("probe").at("kind")=="F2","cross-313 stable phase gets a bounded frame-first trial");
            round(s,landing(47,22));
            check(action(s.decision())=="PROBE_WAIT"&&s.decision().at("verification").at("matching_response_samples")==1,"one matching response remains under verification");
            check(s.next_request().f2==184&&s.snapshot().at("phase_trials").empty(),"one response cannot change F2 again or validate a gain");
            round(s,landing(-266,22));check(action(s.decision())=="ACCEPT","two same-Seed responses across circles verify the local step");
            check(s.decision().at("probe_comparison").at("provisional")==true&&s.decision().at("probe_evidence_seed_index")==22,"non-target response remains explicitly provisional and keeps its actual Seed identity");
            check(s.snapshot().at("phase_trials").back().at("outcome")=="supported","phase response is retained separately from full-ADV projections");
            round(s,landing(47,22));
            check(s.next_request().f2==152&&s.decision().at("frame_step").at("step_limit")==32,"a verified contiguous local response permits a larger second step");
            round(s,landing(15,23));
            check(s.decision().at("verification").at("matching_response_samples")==0&&action(s.decision())=="PROBE_WAIT","another actual Seed cannot validate the selected Seed's response");
            round(s,landing(15,22));round(s,landing(328,22));check(action(s.decision())=="ACCEPT","same-Seed response verifies the larger second action");
            round(s,landing(15,22));
            check(s.next_request().f2==138&&s.decision().at("frame_step").at("step_limit")==64,"two validated linked responses expand the bound while clipping to the remaining phase error");
            round(s,landing(1,22));round(s,landing(1,22));
            check(action(s.decision())=="ACCEPT"&&s.snapshot().at("success").is_null(),"adaptive phase convergence stays provisional until actual target success");
            check(s.decision().at("coverage").at("target_circle")==0,"non-target local calibration never increases target-Seed coverage");
            CalibrationSession restored(config(true));restored.restore(s.snapshot());
            check(restored.snapshot().at("phase_trials").empty(),"process restart requires fresh local gain validation");
            auto fresh_config=config(true);fresh_config.erase("seed_times");CalibrationSession prior(fresh_config);
            round(prior,landing(0));round(prior,landing(0));CalibrationSession resumed(fresh_config);resumed.restore(prior.snapshot());
            round(resumed,landing(63,22));round(resumed,landing(63,22));
            check(resumed.snapshot().at("probe").at("kind")=="F2"&&resumed.next_request().f2==184,"pre-restart near evidence cannot suppress a fresh same-Seed phase baseline after verification");
        }
        {
            CalibrationSession s(config(true));round(s,landing(63,22));round(s,landing(63,22));
            round(s,landing(47,22));round(s,landing(47,22));
            round(s,landing(1));round(s,landing(1,25));round(s,landing(1,25));
            check(s.snapshot().at("probe").at("kind")=="SEED","observed target reachability and a large Seed miss preserve normal Seed priority");
            const int changed_seed=s.next_request().seed_ms;
            const Json seed_only={{"candidates",Json::array({{{"seed_index",20},{"adv",10010}},{{"seed_index",20},{"adv",10080}}})}};
            round(s,seed_only);round(s,seed_only);check(action(s.decision())=="ACCEPT","new Seed request has its own actual evidence");
            round(s,landing(63,22));round(s,landing(63,22));
            check(s.next_request().seed_ms==changed_seed&&s.next_request().f2==168,"F2 at a new Seed wait keeps the Seed request fixed");
            check(s.decision().at("frame_step").at("validated_local_actions")==0&&s.decision().at("frame_step").at("step_limit")==16,"old Seed-wait evidence and gain do not transfer to the changed request");
        }
        {
            for(int phase:{0,63}) {
                CalibrationSession s(config(true));round(s,landing(phase,25));round(s,landing(phase,25));
                check(s.snapshot().at("probe").at("kind")=="SEED"&&s.next_request().f2==200,"a repeated distant Seed miss keeps priority over unvalidated frame correction");
                check(s.decision().at("verification").at("axis")=="SEED","state names the axis actually under verification");
            }
            CalibrationSession unstable(config(true));round(unstable,landing(63,22));round(unstable,landing(91,22));
            check(unstable.snapshot().at("probe").at("kind")=="SEED","inconsistent frame samples do not preempt valid Seed evidence");
            auto c=config(true);c.erase("seed_times");CalibrationSession mixed(c);
            round(mixed,landing(63,21));round(mixed,landing(63,22));check(mixed.snapshot().at("probe").is_null(),"different actual Seeds with one sample each cannot be pooled into a phase baseline");
            CalibrationSession expired(c);round(expired,landing(63,22));for(int i=0;i<19;++i)round(expired,Json::object());round(expired,landing(63,22));
            check(expired.snapshot().at("probe").is_null(),"expired phase witnesses cannot dispatch an unverifiable action");
            for(const std::string mode:{"multiple","overflow","dependent"}) {
                CalibrationSession unknown(c);auto observation=landing(63,22);
                if(mode=="multiple")observation["candidates"].push_back({{"seed_index",22},{"adv",10065}});
                if(mode=="overflow")observation["overflow"]=true;if(mode=="dependent")observation["independent_candidates"]=false;
                round(unknown,observation);round(unknown,observation);
                check(unknown.snapshot().at("probe").is_null(),"non-unique or dependent observations cannot establish the local phase response");
            }
        }
        {
            for(bool consistent:{false,true}) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);round(s,landing(0));
                for(int i=0;i<18;++i)round(s,landing(i%2?(consistent?65:-63):63,i%2?23:22));
                const auto plan=s.snapshot().at("probe").at("step_plan");
                check(plan.at("step_limit")== (consistent?32:24),"only separately repeated, agreeing actual-Seed cohorts raise an unvalidated step bound");
                check(plan.at("corroborating_seed_indices").size()==size_t(consistent?1:0),"different-Seed disagreement is not averaged into corroboration");
            }
        }
        {
            auto c=config(true);c.erase("seed_times");CalibrationSession bad(c);
            round(bad,landing(63,22));round(bad,landing(63,22));round(bad,landing(63,22));round(bad,landing(63,22));
            check(action(bad.decision())=="ROLLBACK"&&bad.snapshot().at("phase_trials").back().at("outcome")=="contrary","repeated unchanged responses reject a sixteen-ADV command");
            round(bad,landing(63,22));round(bad,landing(63,22));
            check(bad.next_request().f2==196&&bad.decision().at("frame_step").at("step_limit")==4,"local contrary evidence shrinks the next bounded probe");
            round(bad,landing(63,22));round(bad,landing(63,22));for(int i=0;i<6;++i)round(bad,Json::object());
            round(bad,landing(63,22));round(bad,landing(63,22));
            check(bad.snapshot().at("probe").is_null()&&bad.snapshot().at("model_conflicts")==0,"two contrary local responses pause the witness instead of repeatedly integrating or freezing all Seeds");
            check(bad.decision().at("frame_consideration").at("status")=="local_response_paused","paused local evidence is explicit in decision diagnostics");
            CalibrationSession unknown(c);round(unknown,landing(63,22));round(unknown,landing(63,22));
            for(int i=0;i<8;++i)round(unknown,Json::object());
            check(unknown.snapshot().at("phase_trials").back().at("outcome")=="inconclusive","unknown response is not negative gain evidence");
            round(unknown,landing(63,22));round(unknown,landing(63,22));
            check(unknown.next_request().f2==184,"two fresh same-Seed baseline samples release the correctly scoped cooldown");
        }
        {
            CalibrationSession s(config(true,400));int phase=140;
            round(s,landing(phase,22));round(s,landing(phase,22));
            for(int step=0;step<3;++step) {
                const auto p=s.snapshot().at("probe");phase+=p.at("candidate").at("f2").get<int>()-p.at("baseline").at("f2").get<int>();
                round(s,landing(phase,22));round(s,landing(phase,22));check(action(s.decision())=="ACCEPT","fairness control uses actual repeated responses to each distinct request");
                if(step<2)round(s,landing(phase,22));
            }
            round(s,landing(phase,22));
            check(s.snapshot().at("probe").at("kind")=="SEED"&&s.next_request().f2==288,"three consecutive supported F2 trials give pending Seed correction a turn");
            check(s.decision().at("reason").get<std::string>().find("F2 暂缓")!=std::string::npos,"status explains why the next F2 candidate is deferred");
        }
        {
            const auto fixture=real.at("seed_starvation"),table=real.at("seed_table_window");
            check(fixture.at("seed_table_sha256")==table.at("source_sha256"),"current run uses the frozen actual Seed table");
            auto c=config(true);c["target_seed_index"]=fixture.at("target_seed_index");c["target_adv"]=fixture.at("target_adv");
            c["initial_request"]=fixture.at("rounds").front().at("request");c["seed_base_ms"]=fixture.at("seed_base_ms");
            c["seed_times"]=Json::array();for(int i=0;i<1502;++i)c["seed_times"].push_back(nullptr);
            for(size_t i=0;i<table.at("ms").size();++i)c["seed_times"][table.at("first_index").get<int>()+i]=table.at("ms").at(i);
            CalibrationSession s(c);
            for(const auto& row:fixture.at("rounds")) {
                check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"current real log is replayed only at its actual sent request");
                round(s,row.at("observation"));
                if(row.at("seq")==10) {
                    check(action(s.decision())=="ACCEPT"&&s.next_request().f2==92,"one actual target response anchors repeated candidate phases instead of discarding effective F2");
                    const auto comparison=s.decision().at("probe_comparison");
                    check(comparison.at("provisional")==true&&comparison.at("target_seed_samples")==1,"phase bridge explicitly remains provisional with one target response");
                    check(s.snapshot().at("projections").empty(),"bridged phase evidence does not train full-ADV projections");
                }
                if(row.at("seq")==11) {
                    const auto p=s.snapshot().at("probe");
                    check(p.at("kind")=="TV_NEIGHBOR"&&p.at("evidence_seed_index")==1492,"actual repeated +313/+626 observations launch a same-actual-Seed TV comparison");
                    check(p.at("candidate").at("tv")==46&&p.at("candidate").at("f2")==92,"one TV step preserves the effective real F2");
                }
            }
            check(s.next_request().f2==92&&s.snapshot().at("success").is_null(),"real prefix retains phase improvement without claiming a shiny result");
            check(s.decision().at("coverage").at("target_circle")==0,"non-target Seed evidence never becomes target-Seed coverage");
            // Round 14 in the real log used F2=138. Do not borrow its response
            // for the new request: all continuation observations are synthetic.
        }
        {
            for(const std::string mode:{"supported","no_target_anchor","few_repeats","phase_conflict","distant_circle","ambiguous","overflow"}) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
                round(s,landing(360));round(s,landing(360));
                for(int i=0;i<14;++i) {
                    Json observation;
                    if(i==3&&mode!="no_target_anchor")observation=landing(314);
                    else if(i<3||mode=="no_target_anchor") {
                        if(mode=="few_repeats"&&i==2)observation=Json::object();
                        else if(mode=="phase_conflict"&&i==2)observation=landing(340,22);
                        else if(mode=="distant_circle")observation=landing(940,21);
                        else if(mode=="ambiguous")observation={{"candidates",Json::array({{{"seed_index",21},{"adv",10313}},{{"seed_index",21},{"adv",10315}}})}};
                        else {observation=landing(313+i%2,21);if(mode=="overflow")observation["overflow"]=true;}
                    } else observation=Json::object();
                    round(s,observation);
                    if(s.snapshot().at("probe").is_null())break;
                }
                check(action(s.decision())==(mode=="supported"?"ACCEPT":"ROLLBACK"),"phase bridge needs a real target anchor, three same-Seed unique repeats, matching phase and comparable circles");
                check(s.snapshot().at("model_conflicts")==0,"unconfirmed cross-Seed support never becomes a model conflict");
            }
            auto c=config(true);c.erase("seed_times");CalibrationSession tiny(c);
            for(int i=0;i<4;++i)round(tiny,landing(2));
            for(int i=0;i<3;++i)round(tiny,landing(0,21));round(tiny,landing(1));
            for(int i=0;i<4;++i)round(tiny,Json::object());
            check(action(tiny.decision())=="ROLLBACK","repeated other-Seed phases cannot mask a target anchor that failed the exact two-ADV response");
        }
        {
            for(const std::string mode:{"bounded_gain","late_drift","unknown","other_candidate_seed","other_control_seed","seed_frequency_only","target_opposes","target_phase_lost","target_circle_lost"}) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);
                for(int e:{313,626,314})round(s,landing(e,21));
                const auto p=s.snapshot().at("probe");
                check(p.at("kind")=="TV_NEIGHBOR"&&p.at("evidence_seed_index")==21,"repeated non-target actual Seed can propose a finite local TV comparison");
                const auto a=CalibrationRequest::parse(p.at("baseline")),b=CalibrationRequest::parse(p.at("candidate"));
                check(b.tv==a.tv-1&&b.f2==a.f2&&b.seed_ms==a.seed_ms,"provisional TV changes only one TV frame");
                for(int i=0;i<12;++i) {
                    const bool candidate=s.next_request().tv==b.tv;Json observation;
                    if(candidate) {
                        if(mode=="unknown")observation=Json::object();
                        else if(mode=="other_candidate_seed")observation=landing(0,22);
                        else if(mode.starts_with("target_")&&i>=7)observation=landing(mode=="target_opposes"?626:mode=="target_phase_lost"?50:-313);
                        else observation={{"candidates",Json::array({{{"seed_index",21},{"adv",9999}},{{"seed_index",21},{"adv",10001}}})}};
                    } else if(mode=="seed_frequency_only")observation=landing(0,i%3==0?21:22);
                    else if(mode.starts_with("target_")&&i%3==1)observation=landing(mode=="target_circle_lost"?0:313);
                    else observation=landing(mode=="late_drift"&&i>=9?0:i%2?313:626,mode=="other_control_seed"?22:21);
                    round(s,observation);
                    if(i<11)check(!s.snapshot().at("probe").is_null(),"same-Seed TV comparison waits for its fresh return controls");
                }
                const bool gain=mode=="bounded_gain";
                check(action(s.decision())==(gain?"ACCEPT":"ROLLBACK"),"same-Seed TV comparison rejects missing matches, late drift and target counter-evidence");
                check(s.next_request().tv==(gain?b.tv:a.tv)&&s.next_request().f2==a.f2,"TV comparison preserves F2 on acceptance and rollback");
                check(s.decision().at("probe_comparison").at("provisional")==true,"non-target TV result explicitly remains provisional");
                check(s.snapshot().at("success").is_null()&&s.decision().at("coverage").at("target_circle")==
                    (mode=="target_circle_lost"?2:0),"same-actual-Seed circle gain cannot invent target reachability or success");
                if(mode.starts_with("target_"))check(s.decision().at("probe_comparison").at("target_counterevidence")==true,"fresh target-Seed evidence vetoes a contrary provisional comparison");
                if(mode=="seed_frequency_only")check(s.decision().at("probe_comparison").at("baseline").at("attempts")==2
                    &&s.decision().at("probe_comparison").at("baseline").at("raw_attempts")==6,"a higher frequency of the supporting Seed cannot masquerade as a conditional circle improvement");
            }
            for(int target_error:{0,-313,340}) {
                auto c=config(true);c.erase("seed_times");CalibrationSession s(c);round(s,landing(target_error));
                for(int e:{313,626,314})round(s,landing(e,21));
                check(s.snapshot().at("probe").is_null(),"target reachability, opposite circle or conflicting phase blocks non-target TV transfer");
            }
            auto c=config(true);c.erase("seed_times");CalibrationSession mixed(c);
            for(int seed:{21,22,23})round(mixed,landing(313,seed));
            check(mixed.snapshot().at("probe").is_null(),"three different actual Seeds cannot masquerade as three same-Seed TV samples");
            CalibrationSession bounded_target(c);
            round(bounded_target,{{"candidates",Json::array({{{"seed_index",20},{"adv",9999}},{{"seed_index",20},{"adv",10001}}})}});
            for(int e:{313,626,314})round(bounded_target,landing(e,21));
            check(bounded_target.snapshot().at("probe").is_null(),"complete target-Seed candidate bounds also preserve observed target-circle reachability");
        }
        {
            const auto actual_config=[&](const Json& request) {
                auto c=config(true);c.erase("seed_times");c["initial_request"]=request;
                c["target_seed_index"]=real.at("target_seed_index");c["target_adv"]=real.at("target_adv");
                c["seed_base_ms"]=request.at("seed_ms");return c;
            };
            for(const auto& test:real.at("f2_cases")) {
                const auto baseline=test.at("baseline");CalibrationSession s(actual_config(baseline.back().at("request")));
                for(int seq=1;seq<=test.at("dispatch").get<int>();++seq) {
                    Json obs=Json::object();for(const auto& row:baseline)if(row.at("seq")==seq)obs=row.at("observation");
                    round(s,obs);
                }
                check(action(s.decision())=="F2","real split-circle phase baseline can dispatch a verifiable F2 probe");
                check(s.next_request().f2==baseline.back().at("request").at("f2").get<int>()+test.at("delta").get<int>(),"real F2 request delta preserved");
                for(const auto& row:test.at("response")) {
                    check(s.next_request().key()==CalibrationRequest::parse(row.at("request")).key(),"never replay a different historical request as a response");
                    round(s,row.at("observation"));
                }
                if(test.at("delta")==-8) {
                    // A=39/39, B=34/33: the real residual is +2.5, not the
                    // truncated +2. Keep collecting; do not invent gain/failure.
                    check(action(s.decision())=="PROBE_WAIT"&&s.snapshot().at("model_conflicts")==0
                        &&s.snapshot().at("phase_trials").empty(),"fractional residual at the old large-step tolerance edge remains unconfirmed, not gain or counter-evidence");
                } else check(action(s.decision())=="ACCEPT","actual matching-request observations verify the local phase response despite q changes");
                check(s.snapshot().at("success").is_null(),"phase verification never claims real shiny success");
            }
            const auto rows=real.at("circle_baseline");CalibrationSession s(actual_config(rows.front().at("request")));
            for(const auto& row:rows)round(s,row.at("observation"));
            check(action(s.decision())=="TV_NEIGHBOR","real candidate bounds and two unique phases allow a bounded neighboring TV comparison");
            const auto p=s.snapshot().at("probe");
            check(p.at("candidate").at("tv")==p.at("baseline").at("tv").get<int>()+1,"real negative-circle evidence proposes one adjacent TV step");
            check(p.at("candidate").at("f2")==p.at("baseline").at("f2"),"validated real F2 baseline preserved");
            check(p.at("limit")==12&&p.at("paired")==true,"neighbor trial has finite return-control blocks");
            const auto mixed=real.at("mixed_circles");CalibrationSession varying(actual_config(mixed.front().at("request")));
            for(const auto& row:mixed) {
                if(!varying.snapshot().at("probe").is_null())break;
                round(varying,row.at("observation"));
            }
            check(varying.snapshot().at("probe").at("kind")=="TV_NEIGHBOR","real -1/-2 circle variation can propose a finite distribution comparison");
            check(varying.snapshot().at("probe").at("candidate").at("f2")==mixed.front().at("request").at("f2"),"real multi-circle noise does not undo the effective F2 baseline");
            for(const auto& row:real.at("partial")) {
                CalibrationSession bounded(actual_config(row.at("request")));round(bounded,row.at("observation"));
                const auto e=bounded.last_round().at("evidence");
                check(!e.at("joint_known").get<bool>()&&e.at("adv_error").is_null()&&e.at("q").is_null(),"real multi-ADV individual remains unresolved");
                check(e.at("frame_bounds").at("q_min")==-1&&e.at("frame_bounds").at("q_max")==-1,"all real candidates establish the same non-target circle");
                check(bounded.decision().at("coverage").at("circle_evidence").size()==1,"one candidate set is one bounded round");
            }
        }
        {
            CalibrationSession s(config());round(s,landing(6));round(s,landing(6));
            check(action(s.decision())=="F2","F2 probe dispatched");const auto executed=s.snapshot().at("last_executed_request");
            // Success enriches the just-executed round after a decision was computed.
            auto d=s.complete({{"target_shiny",true},{"source","target_detector"}});
            check(action(d)=="SUCCESS","success wins without reverse");
            check(s.snapshot().at("success").at("executed_request")==executed,"success saves last executed not pending correction");
            check(!s.snapshot().at("records").back().at("evidence").at("joint_known").get<bool>(),"no invented seed/adv");check(!s.begin(),"success stops");
        }
        {
            // Frozen Electrode diagnosis: the same request can land one circle
            // away. Neither an isolated jump nor its sign licenses a correction.
            for(const auto& errors:std::vector<std::vector<int>>{{1,1,311},{-1,649}}) {
                CalibrationSession s(config(true));const auto initial=s.next_request();
                for(const int e:errors){round(s,landing(e));no_axis_changes(initial,s.next_request());}
            }
        }
        {
            CalibrationSession s(config());const auto initial=s.next_request();
            for(int e:{-2,2,-2,2}){auto d=round(s,landing(e));no_axis_changes(initial,s.next_request());check(action(d)!="F2","near fluctuation not chased");}
            check(s.snapshot().at("hold_claims").size()==1,"one hold allocation per request");
            CalibrationSession stable(config());for(int i=0;i<4;++i)round(stable,landing(2));
            check(action(stable.decision())=="F2"&&stable.next_request().f2==198,"stable +2 escapes dead zone after hold");
        }
        {
            CalibrationSession s(config(true));for(int e:{1,314,1,314,1,1})round(s,landing(e));
            check(action(s.decision())=="F1"&&s.next_request().f1==1,"target-circle odd errors probe F1");
            check(s.next_request().f2==200&&s.next_request().tv==10&&!s.next_request().menu,"F1 probe never compensates other axes");
            round(s,landing(0));round(s,landing(2));check(action(s.decision())=="ACCEPT","two target-circle even samples validate F1");
            CalibrationSession even_elsewhere(config(true));for(int e:{314,314,314,314,314,314})round(even_elsewhere,landing(e));
            check(even_elsewhere.snapshot().at("probe").at("kind")=="TV_NEIGHBOR"&&even_elsewhere.next_request().f1==0,"adjacent-circle parity cannot prove target-circle parity");
        }
        {
            CalibrationSession s(config(true));const auto initial=s.next_request();
            for(int e:{0,313,0,313,0,313,0,313,0,313}){round(s,landing(e));no_axis_changes(initial,s.next_request());}
            for(int q:{-2,-1,1,2}){CalibrationSession fixed(config(true));for(int i=0;i<6;++i)round(fixed,landing(q*313));
                check(fixed.snapshot().at("probe").at("kind")=="TV_NEIGHBOR"&&fixed.next_request().tv==10-(q>0?1:-1),"persistent q +/-1 and +/-2 covered by finite return comparison");
                check(fixed.next_request().f2==200,"TV movement not undone by F2");}
            CalibrationSession boundary(config(true));for(int i=0;i<6;++i)round(boundary,landing(i%2?156:-156));
            check(boundary.next_request().f2==200,"circular boundary never creates false zero or opposite correction");
            CalibrationSession stable_boundary(config(true));round(stable_boundary,landing(156));round(stable_boundary,landing(156));
            check(stable_boundary.next_request().f2==72&&stable_boundary.next_request().tv==10,"stable exact boundary centre is not a dead zone and never becomes a whole-circle action");
            auto tied_config=config(true,0);tied_config["f2_max"]=0;CalibrationSession tied(tied_config);
            for(int e:{6,6,6,20,20,20})round(tied,landing(e));
            check(tied.decision().at("rejected_actions").empty(),"equal-support circular clusters with different same-sign actions hold rather than select by order");
        }
        {
            // Exact first two requests/observations of 6abd271d on 2026-10-18.
            // Neither landing is the target Seed. Stop at the first changed
            // request: later historical observations are not its response.
            auto c=config(true,87);c.erase("seed_times");c["target_seed_index"]=1491;c["target_adv"]=22905;
            c["initial_request"].update({{"seed_ms",55799},{"seed_correction",5},{"tv",67}});
            CalibrationSession s(c);
            round(s,{{"candidates",Json::array({{{"seed_index",1490},{"adv",30141},{"method",101}}})}});
            check(s.next_request().tv==67,"one far observation alone does not move TV");
            round(s,{{"candidates",Json::array({{{"seed_index",1494},{"adv",30142},{"method",101}}})}});
            check(action(s.decision())=="TV_COARSE"&&s.next_request().tv==63,"two independently resolved far points escape the real q23/r37 dead zone");
            check(s.next_request().f2==87&&s.next_request().seed_ms==55799,"far coarse step changes only TV");
            check(s.decision().at("evidence_round_ids").size()==2,"coarse evidence is auditable");
            check(s.search_prediction().at("centre")==30141-4*313,"prediction translates the search window only");
            check(s.last_round().at("evidence").at("adv")==30142,"prediction does not rewrite actual evidence");
            const auto checkpoint=s.snapshot();CalibrationSession restored(c);restored.restore(checkpoint);
            check(restored.decision().at("state")=="VERIFY"&&restored.next_request().tv==67,"far checkpoint is verified, not described as near or pending next request");
            round(restored,{{"candidates",Json::array({{{"seed_index",1490},{"adv",30141}}})}});
            check(action(restored.decision())=="RESTORE_VERIFY","first fresh observation cannot reuse old coarse votes");
            round(restored,{{"candidates",Json::array({{{"seed_index",1494},{"adv",30142}}})}});
            check(action(restored.decision())=="TV_COARSE","two fresh far observations also recover after restore");
        }
        {
            // Explicitly synthetic responses, including correct zero crossings.
            for(int direction:{-1,1})for(int offset:{-156,37,156}) {
                CalibrationSession s(config(true));const int before=direction*(3*313+offset);
                round(s,landing(before,19));round(s,landing(before,21));
                check(action(s.decision())=="TV_COARSE","far nonzero phase permits bounded coarse probe");
                const int after=before+(s.next_request().tv-10)*313;
                round(s,landing(after,19));round(s,landing(after,21));
                check(action(s.decision())=="ACCEPT","correct whole-ADV response accepted even across zero");
            }
            // A two-circle random jump at q=3/r=-156 used to pass the coarse
            // response check despite a requested three-circle action.
            for(int direction:{-1,1})for(int jumps:{1,2}) {
                CalibrationSession s(config(true));const int before=direction*(3*313-156);
                round(s,landing(before,19));round(s,landing(before,21));
                check(action(s.decision())=="TV_COARSE","boundary starts a three-circle probe");
                for(int i=0;i<8;++i) {
                    round(s,landing(before-direction*jumps*313,i%2?19:21));
                    check(action(s.decision())!="ACCEPT","one/two-circle jump is not a three-circle response");
                }
                check(action(s.decision())=="ROLLBACK"&&s.next_request().tv==10,"unvalidated jump rolls back at its real-attempt budget");
            }
            for(const std::string mode:{"unknown","unchanged","opposite"}) {
                CalibrationSession s(config(true));round(s,landing(7236,19));round(s,landing(7237,21));
                for(int i=0;i<(mode=="opposite"?2:8);++i)
                    round(s,mode=="unknown"?Json::object():landing(mode=="opposite"?8500:7236,19));
                check(action(s.decision())=="ROLLBACK"&&s.next_request().tv==10,"unverified or contrary coarse response rolls back: "+mode);
            }
            CalibrationSession ambiguity(config(true));
            auto two=landing(7236);two["candidates"].push_back({{"seed_index",20},{"adv",17274}});
            for(int i=0;i<8;++i)round(ambiguity,two);
            check(ambiguity.next_request().tv==10&&ambiguity.search_prediction().is_null(),"seed-only evidence cannot drive coarse adjustment or search prediction");
            CalibrationSession broad(config(true));round(broad,landing(6000,19));round(broad,landing(8000,21));
            check(broad.next_request().tv==10,"inconsistent far observations do not license a coarse response");
            CalibrationSession nearby(config(true));
            for(int e:{0,313,-313,626,-626,0,313,-313})round(nearby,landing(e));
            check(nearby.next_request().tv==10,"natural one/two circle fluctuations are not treated as far drift");
        }
        {
            CalibrationSession s(config(true));for(int i=0;i<2;++i)round(s,landing(6));
            const auto b=s.next_request();check(b.f2==194,"fine delta is even");
            for(int i=0;i<4;++i){s.complete(landing(6));no_axis_changes(b,s.next_request());}
            check(s.snapshot().at("attempts")==2&&s.snapshot().at("records").size()==2,"candidate/reading updates deduplicate one round");
            round(s,landing(0));round(s,landing(313));check(action(s.decision())=="ACCEPT","two consistent phases with a shared circle verify F2 without chasing adjacent-ring noise");
            check(s.snapshot().at("records").size()==4,"raw history retained across F2");
        }
        {
            CalibrationSession s(config());for(int i=0;i<4;++i)round(s,landing(1));check(action(s.decision())=="F1","odd quartet triggers");
            for(int i=0;i<6;++i)round(s,Json::object());
            check(action(s.decision())=="ROLLBACK"&&s.next_request().f1==0,"unknown attempts expire and roll back F1");
            check(!s.snapshot().at("cooldown").empty(),"shared cooldown recorded");
            round(s,landing(1));check(s.next_request().f1==0,"old odd votes cannot immediately retry");
        }
        {
            CalibrationSession s(config());for(int i=0;i<12;++i)round(s,Json::object());
            check(action(s.decision())=="OBSERVATION_BOTTLENECK","unknown attempts trigger bounded stagnation diagnosis");
            check(s.snapshot().at("records").back().at("evidence").at("adv_error").is_null(),"unknown is not zero");
            auto c=config();c["max_attempts"]=2;CalibrationSession budget(c);round(budget,Json::object());round(budget,Json::object());check(!budget.begin(),"real attempt budget respected");
        }
        {
            CalibrationSession s(config());round(s,landing(0,23));auto d=round(s,landing(0,23));
            check(action(d)=="SEED"&&s.next_request().seed_correction==3&&s.next_request().seed_ms==4949,"Seed uses table index and existing sign convention");
            check(s.next_request().f2==200,"Seed changes one axis");
            CalibrationSession adjacent(config());for(int i=0;i<6;++i)round(adjacent,landing(0,21));
            check(action(adjacent.decision())=="SEED_FINE"&&adjacent.next_request().seed_fine_ms==-2,"persistent neighbor uses durable milliseconds");
            auto cc=config();cc["seed_times"][21]=cc["seed_times"][20];CalibrationSession repeated(cc);for(int i=0;i<6;++i)round(repeated,landing(0,21));
            check(repeated.next_request().seed_ms==5000,"repeated table ms not extrapolated");
            CalibrationSession both(config());for(int i=0;i<6;++i)round(both,landing(0,i%2?19:21));
            check(both.snapshot().at("probe").at("kind")=="SEED_FINE"&&both.snapshot().at("probe").at("paired")==true,"two-sided Seed without zero is compared, never averaged into a hit");
        }
        {
            CalibrationSession s(config());
            Json ambiguous={{"candidates",Json::array({{{"seed_index",20},{"adv",10004}},{{"seed_index",20},{"adv",10008}}})},{"selected",{{"seed_index",20},{"adv",10004}}}};
            for(int i=0;i<6;++i)round(s,ambiguous);
            check(s.next_request().f2==200,"scored winner not independent joint truth");
            auto e=s.snapshot().at("records").back().at("evidence");check(e.at("seed_known")==true&&e.at("joint_known")==false,"Seed-only independent evidence retained");
            ambiguous["overflow"]=true;round(s,ambiguous);check(s.snapshot().at("records").back().at("evidence").at("seed_known")==false,"truncated candidates not truth");
            rejects([&]{s.complete({{"round_id","old-round"}});},"stale round id rejected");
        }
        {
            auto c=config();Json seeds=Json::array();for(int i=0;i<50;++i)seeds.push_back(std::to_string(1000+i));
            seeds[21]=seeds[20];c["seed_values"]=seeds;CalibrationSession alias(c);
            auto obs=landing(2);obs["candidates"].push_back({{"seed_index",21},{"adv",10002}});round(alias,obs);
            const auto evidence=alias.last_round().at("evidence");
            check(evidence.at("joint_known")==true&&evidence.at("seed_known")==true,"same actual Seed and ADV across aliased table rows is one landing");
            check(evidence.at("seed_error").is_null(),"ambiguous table index never fabricated as zero Seed error");
            check(action(alias.decision())=="HOLD","aliased target Seed can still support frame hold");
        }
        {
            auto c=config();c["initial_request"]["f2"]=-1;rejects([&]{CalibrationSession invalid(c);},"negative waits refused");
            c=config();c["initial_request"]["f2_ms"]=99;rejects([&]{CalibrationSession invalid(c);},"actual milliseconds checked");
            CalibrationSession limited(config(false,0));for(int i=0;i<4;++i)round(limited,landing(2));
            check(limited.next_request().f2==0&&limited.next_request().tv==0&&!limited.next_request().menu,"invalid F2 cannot borrow TV or menu");
        }
        {
            CalibrationSession s(config());for(int i=0;i<2;++i)round(s,landing(6));const auto checkpoint=s.snapshot();
            CalibrationSession resumed(config());resumed.restore(checkpoint);
            check(resumed.next_request().f2==200,"pending correction cleared on restore");
            check(resumed.snapshot().at("state")=="VERIFY","restored incumbent verified first without near claim");
            auto legacy=checkpoint;legacy["tv_adv_per_frame"]=314;rejects([&]{resumed.restore(legacy);},"314 cache isolated");
            legacy=checkpoint;legacy["policy_version"]=1;rejects([&]{resumed.restore(legacy);},"faulty policy 1 checkpoint isolated");
            legacy=checkpoint;legacy["policy_version"]=2;rejects([&]{resumed.restore(legacy);},"policy 2 checkpoint cannot import unverified policy 3 trials");
            legacy=checkpoint;legacy["schema"]=1;rejects([&]{resumed.restore(legacy);},"legacy scalar schema isolated");
            auto other=config();other["target_adv"]=10002;CalibrationSession target(other);rejects([&]{target.restore(checkpoint);},"full target cache isolation");
            auto bounded=config();bounded["max_attempts"]=1;CalibrationSession new_run(bounded);new_run.restore(checkpoint);
            round(new_run,Json::object());check(!new_run.begin(),"restored lifetime evidence does not spend new run budget");
        }
        {
            CalibrationSession s(config());for(int i=0;i<2;++i)round(s,landing(6));
            round(s,landing(0));round(s,landing(0));
            for(int i=0;i<3;++i)round(s,landing(4));
            check(s.next_request().f2==190,"second independently identifiable F2 action stays above the timing noise floor");
            round(s,landing(0));round(s,landing(0));
            auto models=s.snapshot().at("projections");check(models.size()==1&&models.begin().value().at("validated_actions")==2,"projection requires two verified actions");
            check(models.begin().value().at("suspended")==false,"verified projection enabled");
            round(s,landing(0));
            const auto ids=s.decision().at("evidence_round_ids").get<std::vector<std::string>>();
            check(std::set<std::string>(ids.begin(),ids.end()).size()==ids.size(),"projected and exact samples deduplicate by round");
            check(s.snapshot().at("records").front().at("request").at("f2")==200,"original F2 evidence never rewritten by projection");
        }
        {
            CalibrationSession s(config());for(int i=0;i<4;++i)round(s,landing(2));
            for(int i=0;i<8;++i)round(s,landing(2));
            check(action(s.decision())=="ROLLBACK"&&s.next_request().f2==200,"unchanged +2 cannot masquerade as a verified -2 response");
            check(s.snapshot().at("model_conflicts")==0&&s.snapshot().at("phase_trials").back().at("outcome")=="inconclusive","an unchanged noise-scale action is unconfirmed, not a disproved response model");
            for(int i=0;i<3;++i)round(s,Json::object());
            check(s.snapshot().at("last_progress")==2,"mere acceptance or unchanged near points cannot renew progress clock");
        }
        {
            CalibrationSession s(config(true));
            for(int i=0;i<15;++i)round(s,landing(i%2?313:0));
            check(s.snapshot().at("probe").at("paired")==true&&s.snapshot().at("probe").at("recovery")==true,"stagnation starts bounded paired recovery");
            std::vector<int> requests;
            for(int i=0;i<12;++i){const int tv=s.next_request().tv;requests.push_back(tv);round(s,landing(tv==10?313:0));}
            check(requests==std::vector<int>({10,10,10,9,9,9,9,9,9,10,10,10}),"A B B A blocks each use three actual attempts");
            check(action(s.decision())=="ACCEPT"&&s.next_request().tv==9,"paired comparison uses target-circle opportunities");
        }
        {
            auto c=config();c["f1_probe_enabled"]=false;CalibrationSession menu(c);
            for(int i=0;i<4;++i)round(menu,landing(1));
            check(menu.snapshot().at("probe").at("kind")=="MENU","unavailable F1 permits independent menu branch");
            check(menu.snapshot().at("probe").at("candidate").at("f2")==86,"menu uses explicit 114 hypothesis, not historical 131");
            for(int i=0;i<8;++i)round(menu,landing(menu.next_request().menu?0:1));
            check(action(menu.decision())=="ACCEPT"&&menu.next_request().menu,"paired menu parity evidence accepted provisionally");
            check(menu.snapshot().at("menu_cost").at("estimate")==113,"repeated full-ADV paired differences estimate menu cost");
            auto low=config(false,100);low["f1_probe_enabled"]=false;CalibrationSession unavailable(low);
            for(int i=0;i<4;++i)round(unavailable,landing(1));check(!unavailable.next_request().menu&&unavailable.next_request().f2==100,"insufficient F2 does not borrow TV for menu");
            CalibrationSession unresponsive(config());for(int i=0;i<4;++i)round(unresponsive,landing(1));
            for(int i=0;i<6;++i)round(unresponsive,landing(1));round(unresponsive,landing(1));
            check(unresponsive.snapshot().at("probe").at("kind")=="MENU","repeated contrary F1 response can reach menu fallback without a permanent blacklist");
        }
        {
            CalibrationSession s(config(true));for(int i=0;i<4;++i)round(s,landing(1));
            round(s,landing(626));round(s,landing(626));
            check(action(s.decision())=="ROLLBACK"&&s.next_request().f1==0,"two unseen circles against narrow baseline trigger rollback");
            CalibrationSession broad(config(true));for(int e:{1,314,1,314,1,1})round(broad,landing(e));
            round(broad,landing(314));round(broad,landing(314));
            check(action(broad.decision())=="PROBE_WAIT","already-observed adjacent circle does not trigger narrow-baseline rollback");
        }
        {
            CalibrationSession s(config());check(s.begin(),"begin wait recording");s.record_wait("seed",5000);s.record_wait("f1",0);s.record_wait("f2",1666);
            s.complete({{"target_shiny",true}});auto saved=s.snapshot();
            check(saved.at("success").at("sent_waits").size()==3,"actual command waits saved with success");
            check(saved.at("incumbent")==saved.at("success").at("executed_request"),"confirmed success replaces incumbent even inside an unverified probe");
            rejects([&]{s.record_wait("f2",-1);},"illegal transmitted wait rejected");
        }
        {
            // Circle validation is separate from the phase estimate, not removed.
            CalibrationSession shifted(config(true));round(shifted,landing(39));round(shifted,landing(352));
            check(action(shifted.decision())=="F2","matching phases across q=0/1 form a usable frozen baseline");
            for(int i=0;i<8;++i)round(shifted,landing(i%2?1253:940));
            check(action(shifted.decision())=="ROLLBACK"&&shifted.next_request().f2==200,"correct wrapped phase cannot conceal an unrelated multi-circle shift");
            check(shifted.snapshot().at("model_conflicts")==0,"circle uncertainty is not a disproved phase model");
            CalibrationSession stale(config(true));round(stale,landing(39));
            for(int i=0;i<20;++i)round(stale,Json::object());round(stale,landing(39));
            check(stale.next_request().f2==200&&stale.snapshot().at("probe").is_null(),"an expired phase baseline cannot dispatch an impossible probe");
            CalibrationSession tiny(config());for(int i=0;i<4;++i)round(tiny,landing(2));
            round(tiny,landing(1));round(tiny,landing(1));
            check(action(tiny.decision())!="ACCEPT","one ADV of natural jitter cannot validate a two ADV command");
            for(int i=0;i<6;++i)round(tiny,Json::object());
            check(action(tiny.decision())=="ROLLBACK"&&tiny.snapshot().at("success").is_null(),"unknown response spends finite budget without inventing a success");
        }
        {
            for(const std::string mode:{"bounded_gain","late_drift","unknown","distant_outliers","uncertain_control"}) {
                CalibrationSession s(config(true));for(int e:{-310,-312,-627})round(s,landing(e));
                check(action(s.decision())=="TV_NEIGHBOR","mixed neighboring circles dispatch without requiring five same-circle votes");
                const auto baseline=s.next_request();const auto candidate=CalibrationRequest::parse(s.snapshot().at("probe").at("candidate"));
                check(candidate.tv==baseline.tv+1&&candidate.f2==baseline.f2&&candidate.seed_ms==baseline.seed_ms,"neighbor comparison changes only TV");
                for(int i=0;i<12;++i) {
                    const bool b=s.next_request().tv==candidate.tv;Json obs;
                    if(b) {
                        if(mode=="unknown")obs=Json::object();
                        else if(mode=="uncertain_control"&&i>=5)obs=landing(0,21);
                        else if(mode=="distant_outliers"&&i>=5)obs=landing(939);
                        else obs={{"candidates",Json::array({{{"seed_index",20},{"adv",9999}},{{"seed_index",20},{"adv",10001}}})}};
                    } else if(mode=="uncertain_control"&&i%3)obs=Json::object();
                    else obs=landing(mode=="late_drift"&&i>=9?0:i%2?-313:-626);
                    round(s,obs);
                    if(i<11)check(!s.snapshot().at("probe").is_null(),"return block is required before accepting a TV distribution change");
                }
                const bool gain=mode=="bounded_gain";
                check(action(s.decision())==(gain?"ACCEPT":"ROLLBACK"),"TV coverage is conservative about late drift, unknowns and outliers");
                check(s.next_request().tv==(gain?candidate.tv:baseline.tv)&&s.next_request().f2==baseline.f2,"failed coverage comparison restores TV while preserving F2");
                check(s.snapshot().at("success").is_null(),"even guaranteed candidate-set target-circle coverage is not a shiny result");
                if(gain)check(s.snapshot().at("records").at(6).at("evidence").at("joint_known")==false,"partial coverage never becomes unique ADV evidence");
                if(mode=="uncertain_control")check(s.decision().at("probe_comparison").at("baseline").at("target_upper")==4,"unknown baseline rounds retain their possible target coverage");
            }
            CalibrationSession conflicting(config(true));
            Json ambiguous={{"candidates",Json::array({{{"seed_index",20},{"adv",9687}},{{"seed_index",20},{"adv",10000}}})}};
            for(int i=0;i<8;++i)round(conflicting,ambiguous);
            check(conflicting.snapshot().at("probe").is_null()&&conflicting.next_request().tv==10,"candidate sets disagreeing about target coverage cannot license a TV direction");
            ambiguous["overflow"]=true;round(conflicting,ambiguous);
            check(!conflicting.last_round().at("evidence").contains("frame_bounds"),"truncated candidate sets cannot provide conservative bounds");
        }
        {
            CalibrationSession s(config());round(s,landing(0,23));round(s,landing(0,23));
            check(s.next_request().seed_ms==4949,"first Seed step follows the existing table sign");
            for(int seed:{18,17,18})round(s,landing(0,seed));
            check(action(s.decision())=="ROLLBACK"&&s.next_request().seed_ms==5000,"repeated reverse Seed observations stop an overshoot early");
            check(s.snapshot().at("seed_trials").back().at("outcome")=="overshoot","overshoot remains explicit evidence");
            const auto checkpoint=s.snapshot();CalibrationSession restored(config());restored.restore(checkpoint);
            check(restored.snapshot().at("seed_trials").empty(),"a fresh process revalidates distribution rather than retaining an old overshoot veto");
            round(s,landing(0,23));round(s,landing(0,23));
            check(s.next_request().seed_ms==4974&&s.next_request().f2==200,"same-context opposite sides select the nearest legal midpoint and leave frame calibration alone");
            for(int i=0;i<6;++i)round(s,Json::object());
            check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("seed_trials").back().at("outcome")=="inconclusive","unknown Seed response does not become negative evidence");
            while(s.snapshot().at("attempts").get<int>()<54)round(s,Json::object());
            round(s,landing(0,23));round(s,landing(0,23));
            check(s.next_request().seed_ms==4949,"old overshoot memory expires and permits rechecking a changed distribution");
        }
        {
            // Real Seed table cells and matching-request observations from the
            // first overshoot. This is a component check, not a full-run replay.
            const auto rows=real.at("seed_overshoot"),table=real.at("seed_table_window");
            auto c=config(true);c["target_seed_index"]=real.at("target_seed_index");c["target_adv"]=real.at("target_adv");
            c["initial_request"]=rows.front().at("request");c["seed_base_ms"]=table.at("initial_seed_ms");
            c["seed_times"]=Json::array();for(int i=0;i<1502;++i)c["seed_times"].push_back(nullptr);
            for(size_t i=0;i<table.at("ms").size();++i)c["seed_times"][table.at("first_index").get<int>()+i]=table.at("ms").at(i);
            CalibrationSession s(c);
            // Synthetic target-circle reachability keeps this a Seed-component
            // regression after the new frame-first scheduling change. The
            // following actual request/response rows remain exactly matched.
            round(s,{{"candidates",Json::array({{{"seed_index",1491},{"adv",22905}}})}});
            round(s,rows.at(0).at("observation"));round(s,rows.at(1).at("observation"));
            check(s.next_request().seed_ms==55753,"actual sparse table reproduces the 50 ms candidate");
            for(size_t i=2;i<5;++i) {
                check(s.next_request().key()==CalibrationRequest::parse(rows.at(i).at("request")).key(),"real Seed response is used only for its exact sent request");
                round(s,rows.at(i).at("observation"));
            }
            check(action(s.decision())=="ROLLBACK"&&s.next_request().seed_ms==55803,"three actual negative Seed observations retain an overshoot result");
            // The next observations are explicitly synthetic at the restored
            // request. Never reuse old 55753 ms rounds as a new response.
            // Preserve the measured A phase (+41); changing it to zero would
            // correctly invalidate this overshoot bracket as a new regime.
            const Json positive={{"candidates",Json::array({{{"seed_index",1493},{"adv",22946}}})}};
            round(s,positive);round(s,positive);
            check(s.snapshot().at("probe").at("kind")=="SEED"&&s.next_request().seed_ms>55753,"observed target reachability preserves Seed priority and shrinks the real overshoot retry: "+s.decision().value("action",std::string())+" "+std::to_string(s.next_request().seed_ms)+" "+s.decision().value("reason",std::string()));
        }
        {
            for(int direction:{-1,1}) {
                CalibrationSession s(config());round(s,landing(0,20+3*direction));round(s,landing(0,20+3*direction));
                for(int i=0;i<3;++i)round(s,landing(0,20+5*direction));
                check(action(s.decision())=="ROLLBACK"&&s.snapshot().at("seed_trials").back().at("outcome")=="worse","repeated worse Seed distribution is explicit failure evidence in either direction");
                round(s,landing(0,20+3*direction));round(s,landing(0,20+3*direction));
                check(s.next_request().seed_ms==5000-17*direction,"a worse Seed response shrinks the next table step rather than repeating it");
            }
        }
        {
            CalibrationSession s(config(true));for(int i=0;i<3;++i)round(s,landing(319));
            round(s,landing(339));round(s,landing(339));
            round(s,landing(319));round(s,landing(319));
            round(s,landing(339));round(s,landing(339));
            for(int i=0;i<40;++i) {
                const auto p=s.snapshot().at("probe");if(p.is_object()&&p.value("paired",false))break;
                round(s,landing(319));
            }
            check(!s.snapshot().at("probe").is_null()&&s.snapshot().at("probe").at("kind")=="F2","two contradictory responses eventually permit a finite paired model rebuild");
            const int baseline=s.next_request().f2;
            for(int i=0;i<8;++i)round(s,landing(s.next_request().f2==baseline?319:6));
            check(action(s.decision())=="ROLLBACK","a paired F2 probe cannot use an unrelated target-circle improvement to bypass phase response validation");
        }
        {
            const auto directory=std::filesystem::temp_directory_path()/wide("frlg-v2-store-"+uuid());std::filesystem::create_directories(directory);
            const auto path=directory/L"v2.json";
            try {
                Json context={{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",313},{"seed_key","seed-scene"},{"frame_key","route-scene"}};
                auto c=config();c["context"]=context;CalibrationSession s(c);round(s,landing(0));
                precalibration::write_v2_record(path,context,s.snapshot());
                check(!precalibration::read_v2_record(path,context).is_null(),"compatible unfinished checkpoint loads");
                s.complete({{"target_shiny",true}});precalibration::write_v2_record(path,context,s.snapshot());
                auto other=context;other["frame_key"]="leafgreen-other-route";
                check(precalibration::read_v2_record(path,other).is_null(),"route and game evidence isolated");
                other=context;other["tv_adv_per_frame"]=314;check(precalibration::read_v2_record(path,other).is_null(),"314 exact model cannot load into 313");
                CalibrationSession unfinished(c);round(unfinished,Json::object());precalibration::write_v2_record(path,context,unfinished.snapshot());
                std::ifstream file(path);Json store;file>>store;
                check(store.at("successes").size()==1&&store.at("checkpoints").size()==1,"interrupted checkpoint cannot overwrite success evidence");
                file.close();
                auto on=c;on["initial_request"]["menu"]=true;CalibrationSession menu_on(on);round(menu_on,{{"target_shiny",true}});
                precalibration::write_v2_record(path,context,menu_on.snapshot());
                std::ifstream both_file(path);Json both_store;both_file>>both_store;
                check(both_store.at("successes").size()==2,"menu branches preserve their separate successful requests");
            }catch(...){std::filesystem::remove_all(directory);throw;}
            std::filesystem::remove_all(directory);
        }
        std::cout<<"FRLG V2: "<<assertions<<" checks + 2,000,001 signed decompositions passed\n";return 0;
    }catch(const std::exception& e){std::cerr<<"After check "<<assertions<<" ("<<last_check<<"): "<<e.what()<<'\n';return 1;}
}

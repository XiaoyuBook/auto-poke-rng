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
void check(bool ok,const std::string& message){++assertions;if(!ok)throw std::runtime_error(message);}
template<class F> void rejects(F f,const char* message){bool rejected=false;try{f();}catch(const std::exception&){rejected=true;}check(rejected,message);}
Json config(bool tv=false,int f2=200) {
    Json times=Json::array();for(int i=0;i<50;++i)times.push_back(1000+i*17);
    return {{"controller_version",2},{"policy_version",2},{"tv_adv_per_frame",313},{"tv_enabled",tv},
        {"target_seed_index",20},{"target_adv",10000},{"seed_base_ms",5000},{"seed_times",times},
        {"initial_request",{{"seed_ms",5000},{"f1",0},{"tv",tv?10:0},{"f2",f2},{"menu",false}}}};
}
Json landing(int error,int seed=20){return {{"candidates",Json::array({{{"seed_index",seed},{"adv",10000+error},{"method",101}}})},{"source","synthetic_independent"}};}
Json round(CalibrationSession& s,Json observation){check(s.begin(),"attempt starts");return s.complete(observation);}
std::string action(const Json& d){return d.at("action").get<std::string>();}
void no_axis_changes(const CalibrationRequest& a,const CalibrationRequest& b){check(a.key()==b.key(),"request held exactly");}
}
int main() {
    try {
        for(int64_t e=-1000000;e<=1000000;++e){auto p=calibration_phase(e);if(p.q*313+p.r!=e||p.r<-156||p.r>156||((e%2+2)%2)!=(((p.q+p.r)%2+2)%2))throw std::runtime_error("signed phase identity");}
        check(calibration_phase(-314).q==-1&&calibration_phase(-314).r==-1,"negative boundary");
        {
            CalibrationSession s(config());round(s,landing(6));round(s,landing(6));round(s,landing(6));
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
            check(action(even_elsewhere.decision())=="TV","adjacent-circle parity cannot prove target-circle parity");
        }
        {
            CalibrationSession s(config(true));const auto initial=s.next_request();
            for(int e:{0,313,0,313,0,313,0,313,0,313}){round(s,landing(e));no_axis_changes(initial,s.next_request());}
            for(int q:{-2,-1,1,2}){CalibrationSession fixed(config(true));for(int i=0;i<6;++i)round(fixed,landing(q*313));
                check(action(fixed.decision())=="TV"&&fixed.next_request().tv==10-(q>0?1:-1),"persistent q +/-1 and +/-2 covered");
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
            CalibrationSession s(config(true));for(int i=0;i<3;++i)round(s,landing(6));
            const auto b=s.next_request();check(b.f2==194,"fine delta is even");
            for(int i=0;i<4;++i){s.complete(landing(6));no_axis_changes(b,s.next_request());}
            check(s.snapshot().at("attempts")==3&&s.snapshot().at("records").size()==3,"candidate/reading updates deduplicate one round");
            round(s,landing(0));round(s,landing(313));check(action(s.decision())=="PROBE_WAIT","one adjacent ring does not invalidate F2 response");
            round(s,landing(0));check(action(s.decision())=="ACCEPT","same-circle F2 response validated");
            check(s.snapshot().at("records").size()==6,"raw history retained across F2");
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
            CalibrationSession s(config());for(int i=0;i<3;++i)round(s,landing(6));const auto checkpoint=s.snapshot();
            CalibrationSession resumed(config());resumed.restore(checkpoint);
            check(resumed.next_request().f2==200,"pending correction cleared on restore");
            check(resumed.snapshot().at("state")=="VERIFY","restored incumbent verified first without near claim");
            auto legacy=checkpoint;legacy["tv_adv_per_frame"]=314;rejects([&]{resumed.restore(legacy);},"314 cache isolated");
            legacy=checkpoint;legacy["policy_version"]=1;rejects([&]{resumed.restore(legacy);},"faulty policy 1 checkpoint isolated");
            legacy=checkpoint;legacy["schema"]=1;rejects([&]{resumed.restore(legacy);},"legacy scalar schema isolated");
            auto other=config();other["target_adv"]=10002;CalibrationSession target(other);rejects([&]{target.restore(checkpoint);},"full target cache isolation");
            auto bounded=config();bounded["max_attempts"]=1;CalibrationSession new_run(bounded);new_run.restore(checkpoint);
            round(new_run,Json::object());check(!new_run.begin(),"restored lifetime evidence does not spend new run budget");
        }
        {
            CalibrationSession s(config());for(int i=0;i<3;++i)round(s,landing(6));
            for(int i=0;i<5;++i)round(s,landing(2));
            check(s.next_request().f2==192,"second independent F2 action");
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
            for(int i=0;i<6;++i)round(s,landing(2));
            check(action(s.decision())=="ROLLBACK"&&s.next_request().f2==200,"unchanged +2 cannot masquerade as a verified -2 response");
            check(s.snapshot().at("model_conflicts")==1,"one failed action counts one model conflict");
            for(int i=0;i<3;++i)round(s,Json::object());
            check(s.snapshot().at("last_progress")==2,"mere acceptance or unchanged near points cannot renew progress clock");
        }
        {
            CalibrationSession s(config(true));
            for(int i=0;i<15;++i)round(s,landing(i%2?313:0));
            check(s.snapshot().at("probe").at("paired")==true&&s.snapshot().at("probe").at("recovery")==true,"stagnation starts bounded paired recovery");
            std::vector<int> requests;
            for(int i=0;i<8;++i){const int tv=s.next_request().tv;requests.push_back(tv);round(s,landing(tv==10?313:0));}
            check(requests==std::vector<int>({10,10,9,9,9,9,10,10}),"A B B A blocks each use two actual attempts");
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
            const auto directory=std::filesystem::temp_directory_path()/wide("frlg-v2-store-"+uuid());std::filesystem::create_directories(directory);
            const auto path=directory/L"v2.json";
            try {
                Json context={{"controller_version",2},{"policy_version",2},{"tv_adv_per_frame",313},{"seed_key","seed-scene"},{"frame_key","route-scene"}};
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
    }catch(const std::exception& e){std::cerr<<e.what()<<'\n';return 1;}
}

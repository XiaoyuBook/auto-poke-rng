#include "bdsp_static.hpp"
#include "bdsp_starter.hpp"
#include "automation_utilities.hpp"
#include <boost/regex.hpp>
#include <cmath>
#include <format>
#include <set>

namespace poke::automation {
namespace {
const std::string idle="空闲", capture_phase="捕获Seed", search_phase="搜索目标", seed_phase="运行测种脚本", decide_phase="决策过帧";
const std::string advance_phase="运行过帧脚本", reidentify_phase="校正位置", exit_phase="运行过场脚本", calibrate_phase="最终校准";
const std::string wait_phase="等待触发", adjust_phase="动态调整闪帧", hit_phase="运行撞闪脚本", escape_phase="运行逃跑脚本";
const std::string reverse_phase="反查个体", loop_phase="循环检查", complete_phase="已完成", failed_phase="失败";
int64_t integer(const Json& value) {return ecs::integer(value).convert_to<int64_t>();}
std::string string(const Json& value) {return ecs::python_string(value);}
int64_t number(const Json& object, const char* key, int64_t fallback=0) {return integer(object.value(key, Json(fallback)));}
[[noreturn]] void fail(const std::string& message) {throw Error("RuntimeError", message);}
Json initial_progress() {
    Json result={{"phase",idle},{"loop_index",0},{"activity_id",0},{"activity_kind",""},{"attempt_index",0},{"seed_text",""},{"log_message",""}};
    for(const auto name:{"requested_advances","planned_next_phase","result_kind","recording_status","locked_target","raw_target_advances","fixed_delay","trigger_advances","current_advances","remaining_to_trigger","final_flash_frames","last_script_path","starter_stage"})result[name]=nullptr;
    return result;
}
Json initial_state(int64_t delay) {
    Json result={{"_active_delay",std::max(int64_t(0),delay)},{"_all_candidates",Json::array()}};
    for(const auto name:{"_stop_requested","_last_search_was_missed","_cycle_started","_is_sync_active","_sync_initial","_need_sync_switch","_reserved_exit_reseed_pending","_exit_reseed_done"})result[name]=false;
    for(const auto name:{"_seed_result","_locked_target","_missed_target_advance","_last_shiny_interval","_last_used_delay","_last_no_candidate_seed_key"})result[name]=nullptr;
    for(const auto name:{"_requested_advances","_seed_capture_failures","_completed_loops","_attempt_index","_later_candidate_count","_repeated_no_candidate_seed_count"})result[name]=0;
    return result;
}
Json empty_target_fields(bool current=false) {
    Json result=Json::object();
    for(const auto name:{"locked_target","raw_target_advances","fixed_delay","trigger_advances","remaining_to_trigger","final_flash_frames","last_script_path"})result[name]=nullptr;
    if(current){result["current_advances"]=nullptr;result["seed_text"]="";}return result;
}
Json nature_index(const std::string& name) {
    static const std::vector<std::string> names={"勤奋","怕寂寞","勇敢","固执","顽皮","大胆","坦率","悠闲","淘气","乐天","胆小","急躁","认真","爽朗","天真","内敛","慢吞吞","冷静","害羞","马虎","温和","温顺","自大","慎重","浮躁"};
    const auto found=std::find(names.begin(),names.end(),name);return found==names.end()?Json(nullptr):Json(found-names.begin());
}
}
StaticRunner::StaticRunner(Json config,StaticIo io):parameters_(config.at("parameters")),scripts_(config.at("scripts")),io_(std::move(io)),progress(initial_progress()) {
    state_=initial_state(setting("fixed_delay",100));
}
int64_t StaticRunner::setting(const char* name,int64_t fallback)const{return number(parameters_,name,fallback);}
int64_t StaticRunner::value(const char* name)const{return integer(state_.at(name));}
bool StaticRunner::flag(const char* name)const{return state_.at(name).get<bool>();}
bool StaticRunner::option(const char* name,bool fallback)const{return parameters_.value(name,fallback);}
std::string StaticRunner::text_option(const char* name,const std::string& fallback)const{return parameters_.value(name,fallback);}
Json StaticRunner::script(const char* kind)const{return scripts_.value(kind,Json(nullptr));}
Json StaticRunner::seed()const{if(state_.at("_seed_result").is_null())fail("seed 尚未捕获");return state_.at("_seed_result");}
Json StaticRunner::target()const{if(state_.at("_locked_target").is_null())fail("目标尚未锁定");return state_.at("_locked_target");}
Json StaticRunner::flash()const{if(option("starter_automation"))return nullptr;const auto hit=script("hit");return hit.is_null()?Json(setting("fixed_flash_frames",60)):optional_script_integer(hit,hit_parameter);}
int64_t StaticRunner::delay(const Json& item)const{const auto candidate=item.is_null()?state_.at("_locked_target"):item;return !candidate.is_null()&&!candidate.at("used_delay").is_null()?integer(candidate.at("used_delay")):value("_active_delay");}
double StaticRunner::measured_at(const Json& captured)const{return captured.at("measured_at").is_null()?io_.monotonic():captured.at("measured_at").get<double>();}
Json StaticRunner::measured(Json captured){if(captured.at("measured_at").is_null())captured["measured_at"]=io_.monotonic();return captured;}
void StaticRunner::emit_progress(const Json& published){const auto message=published.at("log_message").get<std::string>();if(io_.log&&!message.empty())io_.log(message);if(io_.progress)io_.progress(published);}
void StaticRunner::history(const std::string& name,Json args){if(io_.history)io_.history(name,args);}
void StaticRunner::set_progress(const std::string& phase,const std::string& message,Json updates){
    if(flag("_stop_requested")&&phase!=idle)return;
    const bool changed=progress.at("phase")!=phase;const auto loop=updates.value("loop_index",progress.at("loop_index"));
    const bool clear=loop>progress.at("loop_index")||(changed&&phase==seed_phase);
    auto next=progress;next.update({{"phase",phase},{"loop_index",loop},{"activity_id",number(progress,"activity_id")+int(changed)},{"attempt_index",value("_attempt_index")},{"log_message",message}});
    for(const auto name:{"activity_kind","requested_advances","planned_next_phase","recording_status","starter_stage"})if(changed)next[name]=std::string(name)=="activity_kind"?Json(""):Json(nullptr);
    if(clear)next["result_kind"]=nullptr;
    next.update(updates);progress=next;emit_progress(next);
}
void StaticRunner::stop(){state_["_stop_requested"]=true;if(io_.stop_script)io_.stop_script();set_progress(idle,"已请求停止自动流程");}
bool StaticRunner::should_stop(){if(!flag("_stop_requested")&&io_.external_stop&&io_.external_stop())stop();return flag("_stop_requested");}
void StaticRunner::freeze_delay(){
    auto delay=setting("fixed_delay",100);
    if(io_.delay)try{delay=io_.delay();}catch(const std::exception& e){std::throw_with_nested(Error("RuntimeError","读取 delay 策略失败: "+std::string(e.what())));}
    if(delay<0)fail("delay 不能为负数: "+std::to_string(delay));
    if(option("starter_automation"))validate_starter_delay(delay);
    state_["_active_delay"]=delay;
}
void StaticRunner::begin_cycle(){
    freeze_delay();state_["_completed_loops"]=value("_completed_loops")+1;state_["_cycle_started"]=true;
    state_["_sync_initial"]=state_["_is_sync_active"]=setting("sync_mode")>=2;
    state_["_reserved_exit_reseed_pending"]=state_["_exit_reseed_done"]=false;state_["_attempt_index"]=state_["_later_candidate_count"]=0;
}
const Json& StaticRunner::run(int64_t max_steps){
    if(progress.at("phase")==idle){
        const auto start=text_option("start","script");
        if(start=="capture"||start=="reidentify"){
            if(start=="reidentify"&&!io_.current_seed)fail("从校正开始需要当前 Seed");
            begin_cycle();
            if(start=="reidentify")state_["_seed_result"]=measured(io_.current_seed());
            history("cycle_start",{value("_completed_loops")});Json updates={{"loop_index",value("_completed_loops")}};
            if(start=="reidentify"){updates["seed_text"]=seed().at("seed_text");updates["current_advances"]=seed().at("current_advances");}
            set_progress(start=="capture"?capture_phase:reidentify_phase,start=="capture"?"开始自动流程，从捕获 seed 开始":"开始自动流程，从校正开始",updates);
        }else set_progress(seed_phase,"开始自动流程，运行测种脚本");
    }
    for(int64_t step=0;!should_stop()&&step<max_steps;++step){
        const auto phase=progress.at("phase").get<std::string>();
        if(phase==capture_phase)capture();else if(phase==search_phase)search();else if(phase==seed_phase)seed_script();
        else if(phase==decide_phase)decide_advance();else if(phase==advance_phase)advance_script();
        else if(phase==reidentify_phase)reidentify(state_.at("_locked_target").is_null()?search_phase:decide_phase);
        else if(phase==exit_phase)exit_reseed();else if(phase==calibrate_phase)from_decision(final_decision(seed(),target(),io_.monotonic()));
        else if(phase==wait_phase)final_wait();else if(phase==adjust_phase)final_adjust();else if(phase==hit_phase)hit_script();
        else if(phase==escape_phase)escape_script();else if(phase==reverse_phase)reverse();else if(phase==loop_phase)loop_check();else break;
    }return progress;
}
void StaticRunner::reset_counter(const Json& captured){
    if(captured.at("advance_mode")=="timeline"){
        auto timing=captured.at("timing_seed").is_null()?captured.at("seed"):captured.at("timing_seed");
        if(!timing.is_object()||!timing.contains("words"))fail("timeline advance requires a SeedState32 timing seed");
        timeline_=std::make_unique<StaticTimelineCounter>();timeline_->reset(number(captured,"current_advances"),seed_words(timing.at("words")),measured_at(captured),captured);
    }else{timeline_.reset();linear_.reset(ecs::integer(captured.at("current_advances")),ecs::integer(captured.at("npc")),measured_at(captured));}
}
void StaticRunner::clear_cycle(){
    for(const auto name:{"_seed_result","_locked_target","_missed_target_advance","_last_shiny_interval","_last_used_delay"})state_[name]=nullptr;
    for(const auto name:{"_last_search_was_missed","_reserved_exit_reseed_pending","_exit_reseed_done","_need_sync_switch","_cycle_started"})state_[name]=false;
    state_["_requested_advances"]=state_["_later_candidate_count"]=0;state_["_all_candidates"]=Json::array();
}
void StaticRunner::restart(const std::string& message){if(should_stop())return;if(flag("_cycle_started"))history("cycle_restart",{message});clear_cycle();set_progress(seed_phase,message,empty_target_fields(true));}
void StaticRunner::adopt(Json captured,const std::string& message){
    state_["_seed_capture_failures"]=0;state_["_seed_result"]=captured;
    for(const auto name:{"_locked_target","_missed_target_advance","_last_shiny_interval","_last_used_delay"})state_[name]=nullptr;
    for(const auto name:{"_last_search_was_missed","_reserved_exit_reseed_pending","_exit_reseed_done","_need_sync_switch"})state_[name]=false;
    state_["_requested_advances"]=state_["_later_candidate_count"]=0;state_["_all_candidates"]=Json::array();reset_counter(captured);
    history("seed_captured",{captured.at("seed_text"),captured.at("current_advances"),captured.at("npc"),setting("max_advances",100000)});
    auto updates=empty_target_fields();updates.update({{"current_advances",captured.at("current_advances")},{"seed_text",captured.at("seed_text")}});set_progress(search_phase,message,updates);
}
void StaticRunner::capture(){
    Json captured;try{captured=measured(io_.capture());}catch(const std::exception& e){
        if(should_stop())return;const auto failures=value("_seed_capture_failures")+1;state_["_seed_capture_failures"]=failures;
        if(failures>=5)std::throw_with_nested(Error("RuntimeError","连续 5 次 seed 捕获失败，自动流程停止: "+std::string(e.what())));
        restart("seed 捕获失败（连续 "+std::to_string(failures)+"/5）: "+e.what()+"，进入下一轮测种");return;
    }if(!should_stop())adopt(captured,"seed 捕获完成");
}
bool StaticRunner::next_loop()const{return text_option("loop_mode","single")=="infinite"||(text_option("loop_mode","single")=="count"&&value("_completed_loops")<setting("loop_count",1));}
void StaticRunner::search(){
    const auto captured=seed();const bool sync=setting("sync_mode")>=1,was_missed=!state_.at("_missed_target_advance").is_null();
    const bool overrun=captured.at("after_exit_reseed").get<bool>()&&!state_.at("_locked_target").is_null()&&number(captured,"current_advances")>=number(target(),"raw_target_advances");
    const auto nature=sync&&!text_option("sync_nature").empty()?nature_index(text_option("sync_nature")):Json(nullptr);
    const auto primary=flag("_is_sync_active")&&!nature.is_null()?nature:Json(255);
    Json secondary=255,first=Json::array(),second=Json::array();
    if(sync&&io_.search_sync){first=io_.search_sync(captured,primary,flag("_is_sync_active")?nature:Json(nullptr));if(option("has_body_filters")){
        secondary=!flag("_is_sync_active")&&!nature.is_null()?nature:Json(255);second=io_.search_sync(captured,secondary,!flag("_is_sync_active")?nature:Json(nullptr));
    }}else first=io_.search(captured,nullptr,nullptr);
    auto source=[](const Json& lead){return integer(lead)>=0&&integer(lead)<=24?"sync":"no_sync";};
    std::vector<std::pair<Json,std::string>> rows;for(const auto& row:first)rows.emplace_back(row,source(primary));for(const auto& row:second)rows.emplace_back(row,source(secondary));
    std::stable_sort(rows.begin(),rows.end(),[](const auto& a,const auto& b){return number(a.first,"advances")<number(b.first,"advances");});
    const auto fixed=flash();const auto round_delay=value("_active_delay");Integer minimum=ecs::integer(captured.at("current_advances"))+round_delay+(fixed.is_null()?Integer(0):ecs::integer(fixed));
    if(was_missed)minimum=std::max(minimum,Integer(ecs::integer(state_.at("_missed_target_advance"))+1));
    Json reachable=Json::array(),flags=Json::array();std::set<std::string> seen;
    for(const auto& [row,from]:rows){
        const auto raw=number(row,"advances");bool reaches;
        if(option("starter_automation")){
            const auto elapsed=std::max(0.0,io_.monotonic()-measured_at(captured));const Integer step=ecs::integer(captured.at("npc"))+1;
            if(!step)throw Error("ZeroDivisionError","integer modulo by zero");
            const Integer current=ecs::integer(captured.at("current_advances"))+Integer(elapsed/1.018)*step,anchor=Integer(raw)-200;
            reaches=anchor>current&&(anchor-ecs::integer(captured.at("current_advances")))%step==0;
        }else reaches=raw>=minimum&&(captured.at("advance_mode")!="linear"||linear_trigger_reachable(raw,number(captured,"current_advances"),number(captured,"npc"),round_delay,fixed));
        if(!reaches)continue;
        const auto key=from+":"+std::to_string(number(row,"pid"))+":"+std::to_string(number(row,"ec"));
        if(seen.insert(key).second){reachable.push_back(row);flags.push_back(from);}
    }
    const auto decision=decide_static_search(reachable);
    if(decision.at("kind")=="run_seed_script"){
        auto key=captured.at("seed_text").get<std::string>();
        if(key.empty()){for(const auto& word:captured.at("seed").at("words")){if(!key.empty())key+=' ';key+=word.get<std::string>();}}
        state_["_repeated_no_candidate_seed_count"]=state_.at("_last_no_candidate_seed_key")==key?value("_repeated_no_candidate_seed_count")+1:1;state_["_last_no_candidate_seed_key"]=key;
        if(value("_repeated_no_candidate_seed_count")>=3)fail("连续 3 次捕获到相同 seed 且无候选，可能眼睛 ROI 或眼睛模板不正确，请停止后重新框选眼睛区域再开始");
        state_["_last_search_was_missed"]=was_missed;history("cycle_no_candidate");state_["_cycle_started"]=false;
        auto exhausted=decision.at("message").get<std::string>();if(value("_attempt_index")>0)exhausted="第 "+std::to_string(value("_completed_loops"))+" 轮共尝试 "+std::to_string(value("_attempt_index"))+" 个目标，校正后搜索范围内已无可达候选";
        if(next_loop())set_progress(seed_phase,exhausted);else set_progress(complete_phase,value("_attempt_index")>0?exhausted+"，自动流程已完成":"无候选，自动流程已完成",{{"loop_index",value("_completed_loops")},{"result_kind","no_candidates"}});return;
    }
    state_["_last_no_candidate_seed_key"]=nullptr;state_["_repeated_no_candidate_seed_count"]=0;state_["_locked_target"]=decision.at("target");state_["_missed_target_advance"]=nullptr;state_["_last_search_was_missed"]=was_missed||overrun;
    const auto locked=number(target(),"raw_target_advances");state_["_later_candidate_count"]=std::count_if(reachable.begin(),reachable.end(),[&](const auto& row){return number(row,"advances")>locked;});
    const auto selected=sync&&io_.search_sync?flags[0].get<std::string>():"no_sync";const auto current_source=flag("_is_sync_active")&&!nature.is_null()?"sync":"no_sync";
    state_["_need_sync_switch"]=sync&&io_.search_sync&&selected!=current_source;
    state_["_locked_target"].update({{"sync_source",selected},{"sync_nature",selected=="sync"?nature:Json(nullptr)},{"used_delay",round_delay}});
    history(was_missed?"candidates_refiltered":"candidates_found",{reachable,0,flags});const auto next_flash=flash();const Integer trigger=ecs::integer(decision.at("raw_target_advances"))-round_delay-(next_flash.is_null()?Integer(0):ecs::integer(next_flash));
    Json updates={{"locked_target",target()},{"raw_target_advances",decision.at("raw_target_advances")},{"fixed_delay",round_delay},{"trigger_advances",ecs::integer_value(trigger)},{"current_advances",captured.at("current_advances")}};
    if(option("starter_automation")){updates["trigger_advances"]=number(decision,"raw_target_advances")-round_delay;updates["starter_stage"]="start";set_progress(hit_phase,"目标已锁定，开始御三家自动接管",updates);return;}
    const auto timing=next_flash.is_null()?std::string("软件等待模式"):"撞闪_闪帧 "+string(next_flash);
    set_progress(decide_phase,attempt(true)+" 锁定原始目标帧 "+string(decision.at("raw_target_advances"))+"，delay "+std::to_string(round_delay)+"，"+timing+"，脚本启动帧 "+trigger.str(),updates);
}
void StaticRunner::seed_script(){
    const auto file=script("seed");if(file.is_null())fail("测种脚本未配置");const auto path=file.at("path").get<std::string>();
    if(value("_completed_loops")>0&&io_.zoom){const bool recovered=io_.zoom();if(should_stop())return;if(recovered)set_progress(seed_phase,"检测到缩放模式，已执行双 HOME 恢复",{{"loop_index",value("_completed_loops")}});}
    if(should_stop())return;state_["_missed_target_advance"]=nullptr;begin_cycle();history("cycle_start",{value("_completed_loops")});
    set_progress(seed_phase,"第 "+std::to_string(value("_completed_loops"))+" 轮开始，执行测种脚本——"+path,{{"loop_index",value("_completed_loops")},{"last_script_path",path}});
    if(should_stop())return;io_.script(file.at("text"),path);if(should_stop())return;set_progress(capture_phase,"测种脚本完成——"+path,{{"loop_index",value("_completed_loops")},{"last_script_path",path}});
}
void StaticRunner::from_decision(const Json& decision,Json path){
    Json locked;
    if(decision.at("kind")=="target_missed"||decision.at("kind")=="target_too_close"){
        if(!decision.at("raw_target_advances").is_null())state_["_missed_target_advance"]=decision.at("raw_target_advances");state_["_locked_target"]=nullptr;history("target_missed",{decision.at("raw_target_advances"),decision.at("current_advances")});
    }else locked=decision.at("target").is_null()?state_.at("_locked_target"):decision.at("target");
    Json planned;const auto phase=decision.at("phase").get<std::string>();
    if(phase==advance_phase)planned=!decision.at("requested_advances").is_null()&&integer(decision.at("requested_advances"))>setting("reseed_threshold_frames",900000)?capture_phase:reidentify_phase;
    else if(phase==wait_phase)planned=hit_phase;else if(phase==exit_phase)planned=search_phase;
    Json updates={{"locked_target",locked},{"final_flash_frames",decision.at("flash_frames")},{"last_script_path",path},{"planned_next_phase",planned}};
    for(const auto name:{"raw_target_advances","fixed_delay","trigger_advances","current_advances","remaining_to_trigger","requested_advances"})updates[name]=decision.at(name);
    set_progress(phase,decision.at("message"),updates);
}
Json StaticRunner::exit_strategy(Json decision){
    if(script("exit").is_null())return decision;const auto reserve=std::max(int64_t(0),setting("reseeding_threshold",10000));if(reserve<=0)return decision;
    const auto remaining=decision.at("remaining_to_trigger");
    if(!flag("_exit_reseed_done")&&!remaining.is_null()&&integer(remaining)>0&&integer(remaining)<=reserve){state_["_reserved_exit_reseed_pending"]=false;decision.update({{"kind","reidentify"},{"phase",exit_phase},{"requested_advances",0},{"message","剩余 "+string(remaining)+" 帧不超过预留帧数 "+std::to_string(reserve)+"，进入过场校正流程"}});return decision;}
    if(flag("_exit_reseed_done"))return decision;if(flag("_reserved_exit_reseed_pending")){state_["_reserved_exit_reseed_pending"]=false;return decision;}
    if(decision.at("kind")!="run_advance_script")return decision;const Integer requested=decision.at("requested_advances").is_null()?Integer(0):ecs::integer(decision.at("requested_advances"));if(requested<=reserve)return decision;
    state_["_reserved_exit_reseed_pending"]=true;decision["requested_advances"]=ecs::integer_value(requested-reserve);decision["message"]=decision.at("message").get<std::string>()+"；已提前预留 "+std::to_string(reserve)+" 帧，本次过帧 "+Integer(requested-reserve).str()+" 帧";return decision;
}
void StaticRunner::decide_advance(){
    const auto locked=target(),captured=seed();auto decision=decide_static_advance(locked,{{"current_advances",captured.at("current_advances")},{"fixed_delay",delay(locked)},{"fixed_flash_frames",flash()},{"max_wait_frames",setting("max_wait_frames",300)}});
    if((captured.at("after_exit_reseed").get<bool>()||flag("_exit_reseed_done"))&&decision.at("kind")=="run_advance_script"&&!decision.at("requested_advances").is_null()&&integer(decision.at("requested_advances"))>setting("reseed_threshold_frames",900000)){
        restart("过场后新目标需过 "+string(decision.at("requested_advances"))+" 帧，超过重测阈值 "+std::to_string(setting("reseed_threshold_frames",900000))+"，不直接重测 Seed，进入下一轮测种");return;
    }decision=exit_strategy(decision);state_["_requested_advances"]=decision.at("requested_advances").is_null()?Json(0):decision.at("requested_advances");from_decision(decision);
}
void StaticRunner::advance_script(){
    const auto file=script("advance");if(file.is_null())fail("过帧脚本未配置");auto text=file.at("text").get<std::string>();const auto path=file.at("path").get<std::string>();
    if(flag("_exit_reseed_done"))text=zero_underground_advance(text);
    if(flag("_need_sync_switch")&&setting("sync_mode")>=1){static const boost::regex pattern("\\$精灵切换开关"+ecs::regex_classes().first+"*="+ecs::regex_classes().first+"*"+ecs::regex_classes().second+"+");text=boost::regex_replace(text,pattern,"$$精灵切换开关 = 1");}
    const auto requested=ecs::integer(state_.at("_requested_advances"));
    text=replace_script_parameter(text,advance_parameter,requested);set_progress(advance_phase,"启动过帧脚本——"+path+"，本次过帧 "+requested.str()+" 帧",{{"last_script_path",path}});
    try{io_.script(text,path);}catch(const std::exception& e){set_progress(advance_phase,"过帧脚本启动失败——"+path+": "+e.what(),{{"last_script_path",path}});throw;}
    if(flag("_need_sync_switch")){state_["_is_sync_active"]=!flag("_is_sync_active");state_["_need_sync_switch"]=false;}
    const auto decision=decide_after_static_advance(requested,setting("reseed_threshold_frames",900000));const auto captured=seed();
    if(decision.at("kind")=="capture_seed"&&(captured.at("after_exit_reseed").get<bool>()||flag("_exit_reseed_done"))){restart("过场后本次过帧 "+requested.str()+" 帧，超过重测阈值 "+std::to_string(setting("reseed_threshold_frames",900000))+"，不直接重测 Seed，进入下一轮测种");return;}from_decision(decision,path);
}
Json StaticRunner::retry(const std::function<Json(const Json&)>& service,const Json& captured,const std::string& label,int64_t attempts){
    attempts=std::max(int64_t(1),attempts);
    for(int64_t attempt=1;;++attempt){if(should_stop())fail(label+"已取消");try{return service(captured);}catch(const std::exception& e){if(should_stop()||attempt>=attempts)throw;auto update=progress;update["log_message"]=label+" 第 "+std::to_string(attempt)+" 次失败（"+std::to_string(attempt)+"/"+std::to_string(attempts)+"）: "+e.what()+"，继续尝试";emit_progress(update);}}
}
void StaticRunner::reidentify(const std::string& next){
    auto captured=seed();const auto previous=number(captured,"current_advances");const bool after=captured.at("after_exit_reseed").get<bool>()||flag("_exit_reseed_done");const auto attempts=after?2:std::max(int64_t(1),setting("reidentify_max_attempts",2));const std::string label=after?"过场后校正":"校正";
    if(ecs::truth(state_.at("_requested_advances")))captured["expected_advances_hint"]=ecs::integer_value(Integer(previous)+ecs::integer(state_.at("_requested_advances")));
    try{state_["_seed_result"]=measured(retry(io_.reidentify,captured,label,attempts));}catch(const std::exception& e){if(should_stop())return;if(!after&&text_option("reidentify_failure_policy","next_round")=="recapture_seed")recover(e.what(),attempts);else restart(label+"连续 "+std::to_string(attempts)+" 次失败: "+e.what()+"，进入下一轮测种");return;}
    if(should_stop())return;captured=seed();reset_counter(captured);const auto current=number(captured,"current_advances");set_progress(next,"校正完成——目前帧数 "+std::to_string(current)+" 帧，上次实际过帧 "+std::to_string(current-previous)+" 帧",{{"current_advances",current},{"seed_text",captured.at("seed_text")}});
}
void StaticRunner::exit_reseed(){
    const auto file=script("exit");if(file.is_null()){state_["_reserved_exit_reseed_pending"]=false;set_progress(search_phase,"未配置过场脚本，跳过过场校正流程");return;}if(!io_.exit_reidentify)fail("过场校正服务未配置");const auto captured=seed();const auto path=file.at("path").get<std::string>();
    try{io_.script(file.at("text"),path);}catch(...){if(should_stop())return;throw;}if(should_stop())return;
    try{state_["_seed_result"]=measured(retry(io_.exit_reidentify,captured,"过场校正",2));state_["_seed_result"]["after_exit_reseed"]=true;}catch(const std::exception& e){if(should_stop())return;restart("过场校正连续 2 次失败: "+std::string(e.what())+"，进入下一轮测种");return;}
    if(should_stop())return;reset_counter(seed());state_["_reserved_exit_reseed_pending"]=false;state_["_exit_reseed_done"]=true;
    set_progress(search_phase,"过场校正完成——"+path+"，目前帧数 "+string(seed().at("current_advances"))+" 帧",{{"current_advances",seed().at("current_advances")},{"seed_text",seed().at("seed_text")},{"last_script_path",path}});
}
void StaticRunner::recover(const std::string& error,int64_t attempts){
    const auto recovery=std::max(int64_t(1),setting("reidentify_seed_max_attempts",1));auto updates=empty_target_fields();updates["activity_kind"]="recovery_capture";
    set_progress(capture_phase,"校正连续 "+std::to_string(attempts)+" 次失败: "+error+"，开始补救测 Seed（最多 "+std::to_string(recovery)+" 次）",updates);
    std::string last;std::exception_ptr failure;
    for(int64_t i=1;i<=recovery;++i){if(should_stop())return;Json captured;try{captured=measured(io_.capture());}catch(const std::exception& e){last=e.what();failure=std::current_exception();if(should_stop())return;if(i<recovery)set_progress(capture_phase,"补救测 Seed 第 "+std::to_string(i)+" 次失败（"+std::to_string(i)+"/"+std::to_string(recovery)+"）: "+last+"，继续尝试");continue;}if(should_stop())return;adopt(captured,"补救测 Seed 第 "+std::to_string(i)+"/"+std::to_string(recovery)+" 次成功，已清除旧目标并重新搜索");return;}
    state_["_seed_capture_failures"]=value("_seed_capture_failures")+1;
    if(value("_seed_capture_failures")>=5){const auto message="连续 5 次 seed 捕获失败，自动流程停止: 补救测 Seed 连续 "+std::to_string(recovery)+" 次失败: "+last;clear_cycle();set_progress(failed_phase,message,empty_target_fields(true));try{std::rethrow_exception(failure);}catch(...){std::throw_with_nested(Error("RuntimeError",message));}}
    restart("校正连续 "+std::to_string(attempts)+" 次失败；补救测 Seed 连续 "+std::to_string(recovery)+" 次失败（全局连续 "+std::to_string(value("_seed_capture_failures"))+"/5）: "+last+"，进入下一轮测种");
}
Json StaticRunner::final_decision(const Json& captured,const Json& locked,double now)const{return finalize_static_flash(locked,{{"fixed_delay",delay(locked)},{"fixed_flash_frames",flash()},{"current_advances_at_ref",captured.at("current_advances")},{"ref_time",measured_at(captured)},{"now_monotonic",now},{"npc",captured.at("npc")},{"min_final_flash_frames",setting("min_final_flash_frames",5)}});}
std::string StaticRunner::attempt(bool next)const{return "[第 "+std::to_string(value("_completed_loops"))+" 轮 / 第 "+std::to_string(value("_attempt_index")+int(next))+" 次]";}
std::string StaticRunner::debug(const std::string& message)const{return option("debug_output")?"["+io_.debug_time()+"] "+message:message;}
void StaticRunner::final_wait(){
    const auto captured=seed();const auto remaining=progress.at("remaining_to_trigger"),fixed=flash();
    if(remaining.is_null()||integer(remaining)<=0){set_progress(hit_phase,"等待量 ≤ 0，跳过，直接启动撞闪脚本");return;}
    const Integer trigger=progress.at("trigger_advances").is_null()?ecs::integer(target().at("raw_target_advances"))-delay(target())-(fixed.is_null()?Integer(0):ecs::integer(fixed)):ecs::integer(progress.at("trigger_advances"));
    const auto seconds=ecs::integer(remaining).convert_to<double>()*1.018/std::max(Integer(1),Integer(ecs::integer(captured.at("npc"))+1)).convert_to<double>();
    set_progress(wait_phase,"设置活帧触发——还需过 "+string(remaining)+" 帧（约 "+std::format("{:.0f}",seconds)+" 秒），到脚本启动帧 "+trigger.str()+" 时自动运行撞闪脚本",{{"planned_next_phase",hit_phase},{"current_advances",captured.at("current_advances")},{"remaining_to_trigger",remaining}});
    reset_counter(captured);std::optional<Integer> target_current;CounterIo io;io.monotonic=io_.monotonic;io.sleep=io_.sleep;io.should_stop=[&]{return should_stop();};
    io.on_frame=[&](const Integer& advance){const auto current=ecs::integer_value(advance);auto updated=captured;updated.update({{"current_advances",current},{"measured_at",io_.monotonic()}});state_["_seed_result"]=updated;set_progress(wait_phase,"",{{"current_advances",current},{"remaining_to_trigger",ecs::integer_value(std::max(Integer(0),Integer(trigger-advance)))}});};
    io.on_target=[&](const Integer& advance){target_current=advance;};
    if(timeline_)timeline_->run_until(trigger,io);else linear_.run_until(trigger,io);if(flag("_stop_requested"))return;
    const auto current=target_current.value_or(timeline_?timeline_->current():linear_.current);auto updated=captured;updated.update({{"current_advances",ecs::integer_value(current)},{"measured_at",io_.monotonic()}});state_["_seed_result"]=updated;
    const auto label=fixed.is_null()?std::string("软件等待模式"):"撞闪_闪帧 "+string(fixed);
    set_progress(hit_phase,debug("活帧触发——目前帧数 "+current.str()+" 帧，启动撞闪脚本（"+label+"）"),{{"current_advances",ecs::integer_value(current)},{"final_flash_frames",fixed}});
}
std::string StaticRunner::teleport(const std::string& text)const{return setting("sync_mode")<1?text:prepare_teleport_script(text,flag("_is_sync_active")?1:2,parameters_.value("target_species",Json(nullptr)));}
Json StaticRunner::run_hit(const std::string& text,const std::string& name){const auto threshold=parameters_.value("shiny_threshold_seconds",Json(nullptr));if(!threshold.is_null()&&io_.shiny)return io_.shiny(text,name,threshold);io_.script(text,name);return nullptr;}
void StaticRunner::final_adjust(){
    const auto captured=seed(),remaining=progress.at("remaining_to_trigger");if(flash().is_null()){set_progress(wait_phase,"脚本未声明 _闪帧，改由软件等待到启动点");return;}
    if(remaining.is_null()||integer(remaining)<6){state_["_locked_target"]=nullptr;set_progress(search_phase,"还需过 "+string(remaining)+" 帧，不足 6 帧，无法动态调整闪帧");return;}
    const auto adjusted=integer(remaining)-1,current=number(captured,"current_advances")+1;auto updated=captured;updated.update({{"current_advances",current},{"measured_at",io_.monotonic()}});state_["_seed_result"]=updated;
    const auto file=script("hit");if(file.is_null())fail("撞闪脚本未配置");const auto path=file.at("path").get<std::string>();const auto text=teleport(replace_script_parameter(file.at("text"),hit_parameter,adjusted));
    Json updates={{"final_flash_frames",adjusted},{"current_advances",current},{"remaining_to_trigger",remaining}};
    set_progress(hit_phase,"动态调整——将撞闪_闪帧改为 "+std::to_string(adjusted)+"（原还需过 "+string(remaining)+" 帧），等待 1 帧后启动",updates);
    state_["_attempt_index"]=value("_attempt_index")+1;set_progress(hit_phase,attempt()+" 启动撞闪脚本——"+path+"（动态闪帧 "+std::to_string(adjusted)+"）",updates);
    Json shiny;try{shiny=run_hit(text,path);}catch(...){if(should_stop())return;throw;}
    if(!shiny.is_null()){handle_shiny(shiny,path);return;}if(option("escape_continue")){unknown_shiny(path);return;}
    if(option("auto_reverse")&&!script("reverse").is_null()){state_["_last_shiny_interval"]=nullptr;state_["_last_used_delay"]=delay();set_progress(reverse_phase,"未出闪(无OCR检测)，启动自动反查",{{"loop_index",value("_completed_loops")},{"last_script_path",path}});return;}
    updates["last_script_path"]=path;set_progress(loop_phase,"撞闪脚本完成——"+path+"（动态闪帧 "+std::to_string(adjusted)+"）",updates);
}
void StaticRunner::hit_script(){
    if(option("starter_automation")){
        if(!io_.starter)fail("御三家自动接管服务不可用");state_["_attempt_index"]=value("_attempt_index")+1;Json result;
        try{result=io_.starter(seed(),target(),delay());}catch(const Error& e){if(e.code!="StarterTargetMissed")throw;history("target_missed",{target().at("raw_target_advances"),progress.at("current_advances")});history("starter_missed",{e.what(),delay()});state_["_cycle_started"]=false;state_["_locked_target"]=nullptr;set_progress(loop_phase,e.what(),{{"result_kind","missed"},{"starter_stage",nullptr}});return;}
        if(!should_stop())handle_shiny(result,"御三家全自动");return;
    }
    const auto file=script("hit");if(file.is_null())fail("撞闪脚本未配置");const auto fixed=flash();if(!fixed.is_null()&&progress.at("final_flash_frames").is_null())fail("最终撞闪帧未计算");
    const auto captured=seed(),locked=target();const auto now=io_.monotonic(),ref=measured_at(captured);const auto frames=int64_t(std::max(0.0,now-ref)/1.018)*(number(captured,"npc")+1);
    const auto decision=final_decision(captured,locked,now);const auto path=file.at("path").get<std::string>();if(decision.at("kind")!="run_hit_script"){from_decision(decision,path);return;}
    const auto text=teleport(file.at("text"));io_.monotonic();state_["_attempt_index"]=value("_attempt_index")+1;
    const auto label=decision.at("flash_frames").is_null()?std::string("软件等待模式"):"撞闪_闪帧 "+string(decision.at("flash_frames"));
    set_progress(hit_phase,debug(attempt()+" 启动撞闪脚本——估算帧数 "+std::to_string(number(decision,"current_advances")+frames)+" 帧（基准 "+string(decision.at("current_advances"))+" + 已过 "+std::to_string(frames)+" 帧），"+label),{{"current_advances",decision.at("current_advances")},{"remaining_to_trigger",decision.at("remaining_to_trigger")},{"final_flash_frames",decision.at("flash_frames")},{"trigger_advances",decision.at("trigger_advances")}});
    const auto shiny=run_hit(text,path);io_.monotonic();if(!shiny.is_null()){handle_shiny(shiny,path);return;}if(option("escape_continue")){unknown_shiny(path);return;}
    if(option("auto_reverse")&&!script("reverse").is_null()){state_["_last_shiny_interval"]=nullptr;state_["_last_used_delay"]=delay(locked);set_progress(reverse_phase,"未出闪(无OCR检测)，启动自动反查",{{"loop_index",value("_completed_loops")},{"last_script_path",path}});return;}
    set_progress(loop_phase,debug("撞闪脚本完成——"+path),{{"last_script_path",path},{"current_advances",decision.at("current_advances")},{"remaining_to_trigger",decision.at("remaining_to_trigger")},{"final_flash_frames",decision.at("flash_frames")}});
}
void StaticRunner::unknown_shiny(const Json& path){state_["_cycle_started"]=false;set_progress(failed_phase,attempt()+" OCR 判闪结果未知，已停止自动流程，请人工确认当前战斗",{{"loop_index",value("_completed_loops")},{"last_script_path",path},{"result_kind","unknown"}});}
void StaticRunner::handle_shiny(const Json& result,const Json& path){
    const auto species=parameters_.value("target_species",Json(nullptr)),interval=result.value("interval_seconds",Json(nullptr));if(interval.is_null()&&(roamer_species(species)||starter_species(species))){unknown_shiny(path);return;}
    const auto interval_text=interval.is_null()?std::string("-"):std::format("{:.3f}s",interval.get<double>()),non_shiny=interval.is_null()?std::string("OCR 超时，按未出闪继续"):"未出闪，间隔 "+interval_text;
    const auto trigger=progress.at("trigger_advances");const auto locked=target();const auto used=delay(locked);const auto label=attempt();
    if(result.at("is_shiny").get<bool>()){
        state_["_locked_target"]=nullptr;history("cycle_result",{true,interval,trigger,used});state_["_cycle_started"]=false;std::string recording;Json status;
        if(option("record_shiny",true)){set_progress(loop_phase,label+" 已判定出闪，正在自动录像",{{"result_kind","shiny"},{"activity_kind","recording"},{"recording_status","running"}});try{io_.script("CAPTURE 5000\n","auto_capture");recording="，已录像";status="saved";}catch(const std::exception& e){recording="，录像失败："+std::string(e.what());status="failed";}}
        set_progress(complete_phase,label+" 出闪，间隔 "+interval_text+recording+"，已停止自动流程",{{"loop_index",value("_completed_loops")},{"last_script_path",path},{"result_kind","shiny"},{"recording_status",status}});return;
    }
    const Json updates={{"loop_index",value("_completed_loops")},{"last_script_path",path},{"result_kind",interval.is_null()?"unknown":"non_shiny"}};
    if(option("escape_continue")&&value("_later_candidate_count")>0){state_["_missed_target_advance"]=target().at("raw_target_advances");history("attempt_result",{value("_completed_loops"),value("_attempt_index"),false,interval,trigger,used});auto extra=updates;extra["planned_next_phase"]=reidentify_phase;set_progress(escape_phase,label+" "+non_shiny+"；当前搜索仍有 "+std::to_string(value("_later_candidate_count"))+" 个更晚候选，准备逃跑续搜",extra);return;}
    if(option("auto_reverse")&&!script("reverse").is_null()){state_["_last_shiny_interval"]=interval;state_["_last_used_delay"]=used;set_progress(reverse_phase,label+" "+non_shiny+"，启动自动反查",updates);return;}
    state_["_locked_target"]=nullptr;history("cycle_result",{false,interval,trigger,used});state_["_cycle_started"]=false;
    set_progress(next_loop()?seed_phase:complete_phase,label+" "+non_shiny+(next_loop()?"，进入下一轮测种":"，自动流程完成"),updates);
}
void StaticRunner::escape_script(){
    const auto file=script("escape");if(file.is_null())fail("逃跑续搜已启用，但未配置逃跑脚本");const auto label=attempt(),path=file.at("path").get<std::string>();set_progress(escape_phase,label+" 启动逃跑脚本——"+path,{{"last_script_path",path}});if(should_stop())return;
    try{io_.script(file.at("text"),path);}catch(...){if(should_stop())return;throw;}if(should_stop())return;const auto captured=seed();auto updated=captured;
    updated.update({{"expected_advances_hint",nullptr},{"after_exit_reseed",false},{"advance_mode","linear"},{"timing_seed",nullptr},{"timeline_npc",0},{"pokemon_npc",0},{"white_delay",0.0},{"advance_delay",0},{"advance_delay_2",0}});state_["_seed_result"]=updated;
    state_["_locked_target"]=nullptr;state_["_requested_advances"]=state_["_later_candidate_count"]=0;state_["_reserved_exit_reseed_pending"]=state_["_exit_reseed_done"]=state_["_need_sync_switch"]=false;
    set_progress(reidentify_phase,label+" 逃跑脚本完成——"+path+"，开始普通校正",{{"activity_kind","escape_reidentify"},{"locked_target",nullptr},{"raw_target_advances",nullptr},{"trigger_advances",nullptr},{"remaining_to_trigger",nullptr},{"final_flash_frames",nullptr},{"current_advances",captured.at("current_advances")},{"last_script_path",path}});
}
void StaticRunner::reverse(){
    const auto captured=seed(),locked=state_.at("_locked_target");if(locked.is_null()){set_progress(loop_phase,"目标尚未锁定，跳过反查");return;}
    const auto interval=state_.at("_last_shiny_interval");const auto used=state_.at("_last_used_delay").is_null()?delay(locked):value("_last_used_delay");
    auto finish=[&]{history("cycle_result",{false,interval,nullptr,used});state_["_cycle_started"]=false;};
    if(!io_.reverse){finish();set_progress(loop_phase,"无反查服务，跳过反查");return;}if(script("reverse").is_null()){finish();set_progress(loop_phase,"未配置反查脚本，跳过反查");return;}
    Json observed;try{observed=io_.reverse(captured,locked);}catch(const std::exception& e){state_["_locked_target"]=nullptr;finish();set_progress(loop_phase,"反查失败: "+std::string(e.what()));return;}
    const auto normalized=normalize_delay_candidates(observed);
    if(!normalized.empty()&&io_.record)try{io_.record(normalized);}catch(const std::exception& e){auto published=progress;published["log_message"]="delay 样本保存失败，本轮继续使用原策略: "+std::string(e.what());emit_progress(published);}
    state_["_locked_target"]=nullptr;finish();loop_check();
}
void StaticRunner::loop_check(){
    if(next_loop()){state_["_locked_target"]=nullptr;set_progress(seed_phase,text_option("loop_mode")=="infinite"?"进入下一轮无限循环，运行测种脚本":"进入下一轮循环，运行测种脚本",{{"loop_index",value("_completed_loops")}});return;}
    const auto message=progress.at("result_kind")=="missed"?progress.at("log_message").get<std::string>()+"；自动流程已结束":"自动流程完成";
    set_progress(complete_phase,message,{{"loop_index",value("_completed_loops")},{"result_kind",ecs::truth(progress.at("result_kind"))?progress.at("result_kind"):Json("normal")}});
}
Json StaticRunner::snapshot()const{auto result=state_;result["_advance_counter"]={{"kind",timeline_?"timeline":"linear"},{"state",timeline_?timeline_->snapshot():linear_.snapshot()}};return result;}
}

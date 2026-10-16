#include "bdsp_static.hpp"
#include "bdsp_capture.hpp"
#include "automation_utilities.hpp"
#include <iostream>
#include <map>

using namespace poke;
using namespace poke::automation;
namespace {
[[noreturn]] void failure(const Json& spec) {
    const Error error(spec.value("type", std::string("RuntimeError")), spec.at("message"));
    if (spec.contains("cause")) try { failure(spec.at("cause")); } catch (...) {std::throw_with_nested(error);}
    throw error;
}
Json replay(const Json& data) {
    const auto config = data.at("config");
    Json events=Json::array(),calls=Json::array(),returns=Json::array();
    std::map<std::string,int> indices;double now=data.value("now",100.0);bool stop_used=false;StaticRunner* runner=nullptr;
    auto stop=[&]{if(!stop_used){stop_used=true;runner->stop();}};
    auto call=[&](const std::string& name,Json payload=Json::object()){
        ++indices[name];payload.update({{"method",name},{"clock",now}});calls.push_back(payload);now+=data.value(name+"_seconds",0.0);
        if(data.value("stop_service",std::string())==name&&indices[name]>=data.value("stop_service_index",1))stop();
        const auto errors=data.value("service_errors",Json::object());
        if(errors.contains(name)&&indices[name]>=errors.at(name).value("at",1))failure(errors.at(name));
    };
    auto batch=[&](const std::string& name,Json fallback){const auto values=data.value(name+"_batches",Json::array({fallback}));return values.at(std::min(size_t(std::max(0,indices[name]-1)),values.size()-1));};
    const Json words={"12345678","87654321","87654321","12345678"};
    auto capture=[&](const std::string& name,Json previous=Json(nullptr)){
        call(name,previous.is_null()?Json::object():Json({{"seed",previous}}));auto entry=batch(name,Json::object());now+=entry.value("seconds",0.0);
        if(entry.value("stop",false))stop();if(entry.contains("error"))failure(entry.at("error"));
        auto advance=entry.value("current_advances",int64_t(0));
        if(entry.value("use_hint",false))advance=ecs::integer(ecs::truth(previous.at("expected_advances_hint"))?previous.at("expected_advances_hint"):previous.at("current_advances")).convert_to<int64_t>()+entry.value("offset",int64_t(0));
        auto result=static_seed(BlinkRng(seed_words(entry.value("words",words))).payload(),advance,entry.value("npc",0),entry.value("seed_text",std::string()),now);
        result["measured_at"]=nullptr;
        for(auto it=entry.begin();it!=entry.end();++it)if(result.contains(it.key())&&it.key()!="seed"&&it.key()!="current_advances"&&it.key()!="timing_seed")result[it.key()]=it.value();
        if(entry.contains("timing_words"))result["timing_seed"]=BlinkRng(seed_words(entry.at("timing_words"))).payload();return result;
    };
    StaticIo io;
    io.monotonic=[&]{return now;};io.debug_time=[]{return "12:34:56";};
    if(!data.value("no_current",false))io.current_seed=[&]{return capture("current");};
    io.capture=[&]{return capture("capture");};io.reidentify=[&](const Json& seed){return capture("reidentify",seed);};
    if(!data.value("no_exit",false))io.exit_reidentify=[&](const Json& seed){return capture("exit",seed);};
    io.search=[&](const Json& seed,const Json& lead,const Json& nature){
        const auto name=lead.is_null()?"search":"search_sync";call(name,{{"seed",seed},{"lead",lead},{"nature",nature}});
        return batch(name,Json::array({{{"advances",103},{"pid",1},{"ec",2},{"nature",3}},{{"advances",110},{"pid",4},{"ec",5},{"nature",6}}}));
    };
    if(!data.value("no_sync",false))io.search_sync=io.search;
    io.script=[&](const std::string& text,const std::string& name){call("script",{{"text",text},{"name",name}});};
    // The frozen oracle represents this built-in operation as a script call.
    io.record_video=[&]{io.script("CAPTURE 5000\n","auto_capture");};
    auto shiny_defaults=[](Json item){if(!item.is_null()){if(!item.contains("interval_seconds"))item["interval_seconds"]=nullptr;if(!item.contains("first_event_text"))item["first_event_text"]="出现了";if(!item.contains("second_event_text"))item["second_event_text"]="去吧";}return item;};
    if(!data.value("no_shiny",false))io.shiny=[&](const std::string& text,const std::string& name,double threshold){call("shiny",{{"text",text},{"name",name},{"threshold",threshold}});return shiny_defaults(batch("shiny",{{"is_shiny",false},{"interval_seconds",1.25}}));};
    if(!data.value("no_starter",false))io.starter=[&](const Json& seed,const Json& target,int64_t delay){call("starter",{{"seed",seed},{"target",target},{"delay",delay}});return shiny_defaults(batch("starter",{{"is_shiny",true},{"interval_seconds",3.1}}));};
    if(!data.value("no_reverse",false))io.reverse=[&](const Json& seed,const Json& target){call("reverse",{{"seed",seed},{"target",target}});return batch("reverse",{102,101,102,99});};
    if(!data.value("no_delay",false))io.delay=[&]{call("delay");return batch("delay",config.at("parameters").value("fixed_delay",100)).get<int64_t>();};
    if(!data.value("no_record",false))io.record=[&](const Json& values){call("record",{{"candidates",values}});};
    if(!data.value("no_zoom",false))io.zoom=[&]{call("zoom");return batch("zoom",false).get<bool>();};
    if(!data.value("no_stop",false))io.stop_script=[&]{call("stop_script");};
    io.sleep=[&](double seconds){call("sleep",{{"seconds",seconds}});now+=seconds+data.value("sleep_lag",0.0);};
    io.log=[&](const std::string& message){events.push_back({{"event","log"},{"message",message}});};
    io.history=[&](const std::string& name,const Json& args){events.push_back({{"event","history"},{"name",name},{"args",args}});};
    io.progress=[&](const Json& value){
        ++indices["progress"];events.push_back({{"event","progress"},{"progress",value},{"clock",now}});const auto condition=data.value("stop_progress",Json::object());
        if(!condition.empty()&&(!condition.contains("phase")||condition.at("phase").is_null()||condition.at("phase")==value.at("phase"))&&value.at("loop_index").get<int64_t>()>=condition.value("loop",int64_t(0))&&indices["progress"]>=condition.value("index",0))stop();
    };
    StaticRunner instance(config,io);runner=&instance;
    for(const auto& action:data.value("actions",Json::array({{{"method","run"},{"max_steps",40}}}))){
        try{
            Json result;const auto method=action.at("method").get<std::string>();
            if(method=="run")result=runner->run(action.value("max_steps",int64_t(10000)));
            else if(method=="stop")runner->stop();else if(method=="advance_clock")now+=action.at("seconds").get<double>();
            else if(method=="set_phase"){runner->progress["phase"]=action.at("phase");runner->progress.update(action.value("updates",Json::object()));}else throw Error("AssertionError",method);
            returns.push_back({{"result",result}});
        }catch(const Error& e){returns.push_back({{"error",{{"type",e.code},{"message",e.what()}}}});}
        catch(const ecs::ScriptError& e){returns.push_back({{"error",{{"type",e.type},{"message",e.what()}}}});}
    }
    return {{"events",events},{"calls",calls},{"returns",returns},{"state",runner->snapshot()},{"progress",runner->progress},{"clock",now}};
}
Json wire(Json value){
    if(ecs::is_integer(value)){const auto number=ecs::integer(value);if(number>9007199254740991LL||number < -9007199254740991LL)return ecs::integer_literal(number);}
    if(value.is_object()||value.is_array())for(auto& item:value)item=wire(std::move(item));return value;
}
}
int main(){
    std::cout<<Json({{"event","runtime.ready"},{"protocol",1},{"role","bdsp-static-replay"}}).dump()<<std::endl;std::string line;
    while(std::getline(std::cin,line)){Json id;try{const auto message=Json::parse(line);id=message.at("id");std::cout<<Json({{"id",id},{"ok",true},{"result",wire(replay(message.at("params")))}}).dump()<<std::endl;}
        catch(const std::exception& e){std::cout<<Json({{"id",id},{"ok",false},{"error",{{"message",e.what()}}}}).dump()<<std::endl;}}
}

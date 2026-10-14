#include "bdsp_shiny.hpp"
#include <iostream>
#include <map>

using namespace poke;
using namespace poke::automation;
namespace {
struct ScheduledScript final:ShinyScript {
    bool alive=false,finished=false;std::exception_ptr error;
    std::function<void(const std::string&)> act;
    std::function<void()> body;
    Emit emit;Json& trace;double& clock;
    ScheduledScript(Json& trace,double& clock):trace(trace),clock(clock){}
    void start()override{trace.push_back({{"event","start"},{"clock",clock}});alive=true;act("start");}
    void complete(){if(!alive)return;try{body();}catch(...){error=std::current_exception();}
        emit({{"event","shiny"},{"scriptId","fixed-script-id"},{"kind","script"},{"status",error?"failed":"done"}});finished=true;alive=false;}
    bool done()const override{return finished;}
    bool failed()const override{return bool(error);}
    void rethrow()const override{if(error)std::rethrow_exception(error);}
    std::function<bool(double)> wait_callback;
    bool wait(double seconds)override{return wait_callback(seconds);}
    bool join(double seconds)override{trace.push_back({{"event","join"},{"seconds",seconds},{"clock",clock}});act("join");if(alive)clock+=seconds;return !alive;}
    void join()override{}
};
Json replay(const Json& data){
    double clock=100;Json trace=Json::array(),result;std::map<std::string,int> counts;int reads=0;bool cancelled=false,battle=false;
    ScheduledScript script(trace,clock);ShinyIo io;
    auto check=[&]{if(cancelled)throw Error("Cancelled","自动流程已停止");};
    auto act=[&](const std::string& name){const auto count=++counts[name];
        if(data.value("finish",std::string())==name&&count==data.value("finish_at",1))script.complete();
        if(data.value("battle",std::string())==name&&count==data.value("battle_at",1)&&data.value("battle_id",std::string("fixed-script-id"))=="fixed-script-id")battle=true;
        if(data.value("cancel",std::string())==name&&count==data.value("cancel_at",1))cancelled=true;
    };
    io.emit=[&](const Json& event){trace.push_back({{"event","emit"},{"value",event}});};script.emit=io.emit;script.act=act;
    script.body=[&]{const bool action=data.value("run_action",false);
        trace.push_back({{"event","script"},{"text",action?"select":"A 100\nWAIT 10000\nX 100"},{"name",action?"starter_action":"中文 空格/撞闪.ecs"},{"scriptId","fixed-script-id"},{"clock",clock}});
        check();if(data.value("script_error",false))throw Error("RuntimeError","模拟撞闪脚本失败");
    };
    auto wait=[&](const std::string& name,double seconds){trace.push_back({{"event","wait"},{"name",name},{"seconds",seconds},{"clock",clock}});
        if(!(name=="done"?script.done():battle)){clock+=data.value(name+"_wait_seconds",seconds);act(name);}return name=="done"?script.done():battle;
    };
    script.wait_callback=[&](double seconds){return wait("done",seconds);};io.battle_wait=[&](double seconds){return wait("battle",seconds);};
    io.check=check;io.dialog.monotonic=[&]{return clock;};io.dialog.stopped=[&]{return cancelled;};
    io.stop_script=[&]{check();trace.push_back({{"event","request"},{"method","stop_script"},{"params",{{"scriptId","fixed-script-id"}}},{"clock",clock}});act("stop_script");if(data.value("stop_error",false))throw Error("RuntimeError","模拟停止脚本失败");};
    io.dialog.capture=[&]{check();trace.push_back({{"event","frame"},{"index",++reads},{"clock",clock}});act("frame");if(reads==data.value("frame_error",0))throw Error("RuntimeError","公共视频源没有可用的新画面");return cv::Mat();};
    auto read=[&](const std::string& field){trace.push_back({{"event","ocr"},{"index",reads},{"options",{{"field",field}}},{"clock",clock}});
        const auto& frames=data.at("frames");const auto& entry=frames[std::min(size_t(reads-1),frames.size()-1)];clock+=entry.value("seconds",0.0);act("ocr");
        if(entry.contains("error"))throw Error("RuntimeError",entry.at("error").get<std::string>());return entry.value("text",Json(""));
    };
    io.dialog.read=[&](const cv::Mat&){return read("shiny_dialog");};io.dialog.second_read=[&](const cv::Mat&){return read("starter_battle");};
    io.dialog.sleep=[&](double seconds){trace.push_back({{"event","sleep"},{"seconds",seconds},{"clock",clock}});clock+=seconds+data.value("sleep_lag",0.0);act("sleep");check();};
    try{result={{"result",monitor_shiny(data.at("species"),data.at("threshold"),"fixed-script-id",script,io)}};}
    catch(const std::exception& e){const auto typed=dynamic_cast<const Error*>(&e);result={{"error",{{"type",typed?typed->code:"RuntimeError"},{"message",e.what()}}}};}
    result.update({{"trace",trace},{"clock",clock},{"reads",reads},{"cancelled",cancelled},{"battle",battle},{"battle_script_id",nullptr},{"script_alive",script.alive}});return result;
}
}
int main(){
    std::cout<<Json({{"event","runtime.ready"},{"protocol",1},{"role","bdsp-shiny-replay"}}).dump()<<std::endl;std::string line;
    while(std::getline(std::cin,line)){Json id;try{const auto message=Json::parse(line);id=message.at("id");std::cout<<Json({{"id",id},{"ok",true},{"result",replay(message.at("params"))}}).dump()<<std::endl;}
        catch(const std::exception& e){std::cout<<Json({{"id",id},{"ok",false},{"error",{{"message",e.what()}}}}).dump()<<std::endl;}}
}

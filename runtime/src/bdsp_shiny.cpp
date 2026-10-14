#include "bdsp_shiny.hpp"
#include "ecs_value.hpp"
#include <format>

namespace poke::automation {
AsyncShinyScript::AsyncShinyScript(std::function<void()> action,std::function<void(bool)> completed)
    :action_(std::move(action)),completed_(std::move(completed)){}
AsyncShinyScript::~AsyncShinyScript(){join();}
void AsyncShinyScript::start(){
    thread_=std::thread([this]{
        try{action_();}catch(...){std::lock_guard lock(mutex_);error_=std::current_exception();}
        try{completed_(failed());}catch(...){std::lock_guard lock(mutex_);if(!error_)error_=std::current_exception();}
        {std::lock_guard lock(mutex_);done_=true;}changed_.notify_all();
    });
}
bool AsyncShinyScript::done()const{std::lock_guard lock(mutex_);return done_;}
bool AsyncShinyScript::failed()const{std::lock_guard lock(mutex_);return bool(error_);}
void AsyncShinyScript::rethrow()const{std::exception_ptr error;{std::lock_guard lock(mutex_);error=error_;}if(error)std::rethrow_exception(error);}
bool AsyncShinyScript::wait(double seconds){std::unique_lock lock(mutex_);return changed_.wait_for(lock,std::chrono::duration<double>(seconds),[&]{return done_;});}
bool AsyncShinyScript::join(double seconds){if(!wait(seconds))return false;join();return true;}
void AsyncShinyScript::join(){if(thread_.joinable())thread_.join();}
Json monitor_shiny(int species,double threshold,const std::string& id,ShinyScript& script,const ShinyIo& io){
    const bool starter=species==387||species==390||species==393,roamer=species==481||species==488;
    std::optional<double> started;if(!roamer)started=io.dialog.monotonic();
    io.emit({{"event","shiny"},{"scriptId",id},{"kind","script"},{"status","running"}});script.start();
    auto check=[&]{io.check();script.rethrow();if(started&&io.dialog.monotonic()-*started>300)throw Error("RuntimeError","撞闪脚本超过300秒，自动流程停止");};
    Json result={{"is_shiny",false},{"interval_seconds",nullptr},{"first_event_text","出现了"},{"second_event_text","去吧"}};
    if(roamer){while(!io.battle_wait(.05)){check();if(script.done())return result;}started=io.dialog.monotonic();}
    DialogIo dialog=io.dialog;
    dialog.read=[&](const cv::Mat& image){check();return io.dialog.read(image);};
    dialog.stopped=[&]{return (io.dialog.stopped&&io.dialog.stopped())||script.failed();};
    dialog.script_done=[&]{return script.done();};
    dialog.event=[&](const Json& event){
        io.emit({{"event","shiny"},{"scriptId",id},{"kind","observation"},{"stage",event.at("event")},{"keyword",event.at("keyword")},{"intervalSeconds",event.at("interval_seconds")}});
        const double seconds=ecs::truth(event.at("interval_seconds"))?event.at("interval_seconds").get<double>():event.at("elapsed_seconds").get<double>();
        io.emit({{"event","log"},{"message",std::format("判闪 {} · {} · {:.3f}s",event.at("event").get<std::string>(),event.at("keyword").is_null()?"":event.at("keyword").get<std::string>(),seconds)}});
    };
    DialogOptions options;options.grace=30;options.hard_timeout=300;
    if(starter){options.first={"去吧","上吧"};options.second={"战斗","戰鬥"};dialog.second_capture=dialog.capture;}
    else{dialog.second_capture={};dialog.second_read={};}
    try{const auto timing=measure_keyword_interval(dialog,options);const double interval=timing.at("interval_seconds");result["is_shiny"]=interval>=threshold;result["interval_seconds"]=interval;}
    catch(const DialogFailure& error){
        if(error.code!="DialogKeywordTimeoutError")throw;
        io.emit({{"event","log"},{"message","判闪关键词超时，结果未知"}});
        io.emit({{"event","shiny"},{"scriptId",id},{"kind","observation"},{"stage","unknown"}});
    }
    const bool unknown=result.at("interval_seconds").is_null();const bool shiny=result.at("is_shiny");
    io.emit({{"event","shiny"},{"scriptId",id},{"kind","result"},{"status",unknown?"unknown":shiny?"shiny":"not_shiny"},{"intervalSeconds",result.at("interval_seconds")}});
    if(!unknown&&!shiny){io.stop_script();if(!script.join(5))throw Error("RuntimeError","撞闪脚本停止超时，自动流程停止");}
    while(!script.wait(.05))check();check();return result;
}
}

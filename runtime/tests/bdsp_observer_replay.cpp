#include "bdsp_observer.hpp"
#include <iostream>
#include <semaphore>

using namespace poke;
using namespace poke::automation;
namespace {
Json threaded() {
    using namespace std::chrono_literals;
    auto require = [](bool condition) { if (!condition) throw std::runtime_error("Observer thread synchronization failed"); };
    Json result;
    {
        std::binary_semaphore entered(0), release(0);
        ObserverIo io; io.monotonic=[] { return 100.0; };
        io.read=[&] { entered.release(); require(release.try_acquire_for(3s)); return "搞什么啊"; };
        StarterObserver observer(io); observer.start(); require(entered.try_acquire_for(3s));
        result["slow_read_nonblocking"] = !observer.latest().has_value();
        observer.close(); release.release(); observer.join();
        result["closed_no_publication"] = !observer.latest().has_value();
    }
    {
        std::atomic<int> reads=0;
        std::binary_semaphore entered(0);
        ObserverIo io; io.monotonic=[] { return 100.0; };
        io.read=[&] { if (++reads==1) entered.release(); return "起点对话"; };
        StarterObserver observer(io); observer.set_enabled(false); observer.start();
        result["paused_no_reads"] = !entered.try_acquire_for(150ms) && reads==0;
        observer.set_enabled(true); require(entered.try_acquire_for(3s)); observer.close(); observer.join();
        result["resumed_reads"] = reads>0;
    }
    {
        std::binary_semaphore entered0(0), entered1(0), entered2(0), entered3(0), release0(0), release1(0), release2(0);
        std::binary_semaphore* entered[]={&entered0,&entered1,&entered2,&entered3};
        std::binary_semaphore* release[]={&release0,&release1,&release2};
        std::atomic<int> reads=0;
        ObserverIo io; io.monotonic=[] { return 100.0; };
        io.read=[&] { const auto index=reads++; if(index<4)entered[index]->release(); if(index<3)require(release[index]->try_acquire_for(3s)); return "搞什么啊"; };
        StarterObserver observer(io); observer.start(); require(entered0.try_acquire_for(3s));
        observer.set_enabled(false); observer.set_enabled(true); release0.release(); require(entered1.try_acquire_for(3s));
        result["stale_discarded"] = !observer.latest().has_value(); release1.release(); require(entered2.try_acquire_for(3s));
        result["requires_two_fresh"] = !observer.latest().has_value(); release2.release(); require(entered3.try_acquire_for(3s));
        result["two_fresh_published"] = observer.latest()=="搞什么啊"; observer.close(); observer.join();
    }
    return result;
}
Json replay(const Json& data){
    double now=100;size_t reads=0,waits=0;bool cancelled=false;Json events=Json::array();StarterObserver* observer=nullptr;
    auto latest=[&]{try{const auto value=observer->latest();return Json({{"result",value?Json(*value):Json(nullptr)}});}catch(const Error& e){return Json({{"error",{{"type",e.code},{"message",e.what()}}}});}};
    auto actions=[&](const Json& values){for(const auto& value:values){if(value.is_boolean())observer->set_enabled(value.get<bool>());else if(value=="close")observer->close();else if(value=="cancel")cancelled=true;else now+=value.get<double>();}};
    ObserverIo io;io.monotonic=[&]{return now;};io.cancelled=[&]{return cancelled;};
    io.wait=[&](double seconds){
        ++waits;events.push_back({{"event","wait"},{"seconds",seconds},{"clock",now},{"state",observer->snapshot()},{"latest",latest()}});now+=seconds;
        actions(data.value("wait_actions",Json::object()).value(std::to_string(waits),Json::array()));
        if(waits>=data.value("max_waits",data.at("reads").size()+1))observer->close();
    };
    io.read=[&]{const auto index=reads++;const auto values=data.at("reads");const auto entry=values[std::min(index,values.size()-1)];events.push_back({{"event","read"},{"index",index},{"clock",now}});actions(entry.value("actions",Json::array()));if(entry.contains("error"))throw Error("ValueError",entry.at("error"));return entry.value("text",std::string());};
    StarterObserver instance(io);observer=&instance;actions(data.value("before",Json::array()));observer->run();Json snapshots=Json::array();
    for(const auto& seconds:data.value("after",Json::array({0,2,.000001}))){now+=seconds.get<double>();snapshots.push_back({{"clock",now},{"latest",latest()},{"state",observer->snapshot()}});}
    return {{"events",events},{"snapshots",snapshots},{"reads",reads},{"waits",waits},{"cancelled",cancelled}};
}
}
int main(){
    std::cout<<Json({{"event","runtime.ready"},{"protocol",1},{"role","bdsp-observer-replay"}}).dump()<<std::endl;std::string line;
    while(std::getline(std::cin,line)){Json id;try{const auto message=Json::parse(line);id=message.at("id");std::cout<<Json({{"id",id},{"ok",true},{"result",message.value("method",std::string())=="threaded"?threaded():replay(message.at("params"))}}).dump()<<std::endl;}
        catch(const std::exception& e){std::cout<<Json({{"id",id},{"ok",false},{"error",{{"message",e.what()}}}}).dump()<<std::endl;}}
}

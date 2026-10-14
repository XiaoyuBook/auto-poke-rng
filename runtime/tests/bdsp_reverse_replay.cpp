#include "bdsp_reverse.hpp"
#include "ecs_value.hpp"
#include <iostream>
#include <map>

using namespace poke;
using namespace poke::automation;
namespace {
Json encoded(Json value){
    if(ecs::is_integer(value)){const auto number=ecs::integer(value);return number>9007199254740991LL||number < -9007199254740991LL?Json({{"integer",number.str()}}):ecs::integer_value(number);}
    if(value.is_array()||value.is_object())for(auto& item:value)item=encoded(item);return value;
}
Json error(const std::exception& e){const auto typed=dynamic_cast<const Error*>(&e);return {{"type",typed?typed->code:"RuntimeError"},{"message",e.what()}};}
Json replay(const Json& data){
    Json trace=Json::array(),result;int frames=0,counter=0;std::map<std::string,int> counts;double clock=100;bool cancelled=false;
    auto check=[&]{if(cancelled)throw Error("Cancelled","自动流程已停止");};
    ReverseIo io;io.emit=[&](const Json& event){trace.push_back(event);};
    io.request=[&](const std::string& method,const Json& params){
        check();trace.push_back({{"event","request"},{"id",++counter},{"method",method},{"params",params}});
        const auto count=++counts[method];if(data.value("cancel_method",std::string())==method&&count==data.value("at",1))cancelled=true;
        check();if(data.value("error_method",std::string())==method&&count==data.value("at",1))throw Error("RuntimeError","模拟服务断开");
        if(method=="search")return data.at("rows");
        if(method=="ocr")return params.at("operation")=="notes"?data.at("notes"):data.at("stats")[std::min(size_t(params.at("expansion").get<int>()),data.at("stats").size()-1)];
        return Json(nullptr);
    };
    io.sleep=[&](double seconds){trace.push_back({{"event","sleep"},{"seconds",seconds}});clock+=seconds;check();};
    io.ocr=[&](const std::string& operation,int expansion){
        check();trace.push_back({{"event","frame"},{"number",++frames}});if(frames==data.value("frame_error",0))throw Error("RuntimeError","公共视频源没有可用的新画面");
        Json params={{"frame",frames},{"operation",operation}};if(operation=="stats")params["expansion"]=expansion;return io.request("ocr",params);
    };
    try{result={{"result",reverse_lookup(data.at("script"),data.at("seed"),data.at("target"),data.at("fixed_delay"),io)}};}
    catch(const std::exception& e){result={{"error",error(e)}};}
    result.update({{"trace",trace},{"clock",clock},{"frames",frames},{"cancelled",cancelled}});return result;
}
}
int main(){
    std::cout<<Json({{"event","runtime.ready"},{"protocol",1},{"role","bdsp-reverse-replay"}}).dump()<<std::endl;std::string line;
    while(std::getline(std::cin,line)){Json id;try{const auto message=Json::parse(line);id=message.at("id");const auto& data=message.at("params");Json result;
        if(message.at("method")=="characteristic")try{result={{"result",compute_characteristic(data.at("ec"),data.at("ivs"))}};}catch(const std::exception& e){result={{"error",error(e)}};}
        else result=replay(data);
        std::cout<<Json({{"id",id},{"ok",true},{"result",encoded(result)}}).dump()<<std::endl;
    }catch(const std::exception& e){std::cout<<Json({{"id",id},{"ok",false},{"error",error(e)}}).dump()<<std::endl;}}
}

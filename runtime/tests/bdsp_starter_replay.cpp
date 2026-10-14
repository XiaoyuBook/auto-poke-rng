#include "bdsp_starter.hpp"
#include "bdsp_capture.hpp"
#include "fingerprint.hpp"
#include <opencv2/imgcodecs.hpp>
#include <iostream>

using namespace poke;
using namespace poke::automation;
namespace {
Json replay(const Json& data) {
    const auto method=data.at("method").get<std::string>();
    if(method=="text"){
        const auto text=normalize_starter_dialog(data.at("text"));
        return {{"normalized",text},{"start",starter_start_dialog(text)},{"doctor",starter_doctor_dialog(text)},{"second",starter_second_dialog(text)},{"ball",starter_ball_dialog(text)}};
    }
    if(method=="crop"){
        const auto image=cv::imdecode(data.at("png").get<std::vector<uint8_t>>(),cv::IMREAD_COLOR);auto cropped=crop_starter_dialog(image);
        if(cropped.empty())return nullptr;if(!cropped.isContinuous())cropped=cropped.clone();
        return {{"shape",{cropped.rows,cropped.cols,cropped.channels()}},{"pixels_sha256",sha256(std::string(reinterpret_cast<const char*>(cropped.data),cropped.total()*cropped.elemSize()))}};
    }
    double now=0;size_t index=0;bool enabled=true,stalled=false,stopped=false,paused=false;
    Json events=Json::array(),scripts=Json::array(),reads=Json::array(),timings=Json::array(),cursors=Json::array();
    std::unique_ptr<StarterFlow> flow;
    const auto species=data.value("species",387),delay=data.value("delay",40);
    auto sleep=[&](double seconds){events.push_back({"sleep",seconds,now});now+=seconds;};
    auto monotonic=[&]{
        if(flow){const auto& tracker=flow->tracker;const auto timeline=tracker->timeline.get();const bool first=tracker->countdown&&*tracker->countdown==0&&!timeline,second=timeline&&timeline->delay2_zero_at;
            const auto late=data.value("late_zero",std::string());
            if(!paused&&((late=="first"&&first)||(late=="second"&&second))){paused=true;sleep(.2);}
        }return now;
    };
    auto to_trigger=[&]{
        while(flow->tracker->update(now).at("advances").get<int64_t>()<flow->selection_advance())sleep(std::max(.001,flow->tracker->next_time()-now));
        if(flow->tracker->update(now).at("advances").get<int64_t>()!=flow->selection_advance())throw Error("AssertionError","Trigger skipped in test helper");
    };
    StarterIo io;io.monotonic=monotonic;io.sleep=sleep;
    io.stopped=[&]{return stopped||(data.contains("stop_at")&&now>=data.at("stop_at").get<double>());};
    io.latest=[&]() -> std::optional<std::string>{
        if(!enabled)throw Error("AssertionError","OCR must be paused during fixed keys and clock waits");reads.push_back(index);
        const std::vector<std::string> dialogue={"怎么回事？刚才那两人……","咦？test！我们去看看吧！","………………","怎么了？你说不要到草丛里去？","没事没事！","就进去一下而已，宝可梦不会出来啦。","是个手提箱……","一定是刚才那人掉的，怎么办？","就是想还也不知道对方是谁啊，虽然有听到叫博士……"};
        if(index<dialogue.size())return normalize_starter_dialog(dialogue[index]);
        if(index==dialogue.size())return normalize_starter_dialog("哇啊！宝、宝可梦！？");
        if(index==dialogue.size()+1)return data.value("missing_second",false)?"其他对话":"搞什么啊";
        if(index==dialogue.size()+2)return "是精灵球用它来应战吧";
        return data.value("missing_balls",false)?"其他对话":"要选哪一只";
    };
    io.script=[&](const std::string& script,const std::string& name){
        scripts.push_back({name,now,flow->tracker->update(now).at("advances")});
        if(scripts.size()!=data.value("dropped_press",size_t(0)))++index;
        sleep(std::stoi(script.substr(2))/1000.0);
    };
    io.observe=[&](bool value){events.push_back({"observe_dialog",value,monotonic()});enabled=value;};
    io.on_press=[&](const Json& value){timings.push_back(value);};
    io.progress=[&](const std::string& stage,const std::string& message,int64_t current){
        events.push_back({"progress",stage,message,current,monotonic()});
        if(data.value("stall_dialogue",false)&&!stalled&&stage=="doctor"&&now>=3){stalled=true;sleep(10);}
        if(data.value("stall_before_cursor",false)&&stage=="position")to_trigger();
    };
    io.position=[&]{
        if(enabled)throw Error("AssertionError","OCR must be closed while positioning the cursor");
        cursors.push_back({{"species",species},{"dialogue",index},{"started",now},{"advances",flow->tracker->update(now).at("advances")}});
        if(data.value("cursor_failure",false))throw Error("RuntimeError","手柄定位失败");
        sleep(data.value("cursor_seconds",.44));if(data.value("cursor_finish_at_trigger",false))to_trigger();
        cursors.back().update({{"completed",now},{"completed_advances",flow->tracker->update(now).at("advances")}});stopped=data.value("stop_in_cursor",false);
    };
    Json output;
    try{
        const auto seed=static_seed(BlinkRng({0x12345678,0x9abcdef0,0x11111111,0x22222222}).payload(),1,1,"",0.0);
        flow=std::make_unique<StarterFlow>(seed,Json({{"raw_target_advances",401}}),delay,species,Json({{"menuClose",true}}),io);
        output["result"]=flow->run();
    }catch(const Error& e){output["error"]={{"type",e.code},{"message",e.what()}};}
    output.update({{"events",events},{"scripts",scripts},{"reads",reads},{"timings",timings},{"cursors",cursors},{"state",flow?flow->snapshot():Json(nullptr)}});return output;
}
}
int main(){
    std::cout<<Json({{"event","runtime.ready"},{"protocol",1},{"role","bdsp-starter-replay"}}).dump()<<std::endl;std::string line;
    while(std::getline(std::cin,line)){Json id;try{const auto message=Json::parse(line);id=message.at("id");std::cout<<Json({{"id",id},{"ok",true},{"result",replay(message.at("params"))}}).dump()<<std::endl;}
        catch(const std::exception& e){std::cout<<Json({{"id",id},{"ok",false},{"error",{{"message",e.what()}}}}).dump()<<std::endl;}}
}

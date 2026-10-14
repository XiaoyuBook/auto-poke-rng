#include "bdsp_starter.hpp"
#include "automation_utilities.hpp"
#include "ecs_value.hpp"
#include "script_diagnostics.hpp"
#include <algorithm>
#include <map>
#include <opencv2/imgproc.hpp>

namespace poke::automation {
namespace {
bool contains(const std::string& text, const std::string& word) { return text.find(word) != text.npos; }
[[noreturn]] void missed(const std::string& message) {throw Error("StarterTargetMissed", message);}
[[noreturn]] void failed(const std::string& message) {throw Error("RuntimeError", message);}
Json nullable(const std::optional<double>& value) {return value ? Json(*value) : Json(nullptr);}
}
void validate_starter_delay(int64_t delay) {
    if (delay < 0 || delay >= 78) throw Error("ValueError", "御三家全自动本轮 delay 为 " + std::to_string(delay) + " 帧，固定 200 帧窗口要求 delay 小于 78 帧；请检查该御三家的 delay 策略");
}
std::string normalize_starter_dialog(const Json& text) {
    std::u32string result; for (auto point : ecs::codepoints(ecs::python_string(text))) if (ecs::word(point) || point == U'…' || point == '.') result += point;
    return ecs::encode_utf8(result);
}
bool starter_start_dialog(const std::string& text) {return (contains(text,"怎么回事")||contains(text,"怎麼回事"))&&(contains(text,"刚才那两人")||contains(text,"剛才那兩人"));}
bool starter_doctor_dialog(const std::string& text) {return (contains(text,"想还")||contains(text,"想還"))&&contains(text,"博士");}
bool starter_second_dialog(const std::string& text) {return contains(text,"搞什么")||contains(text,"搞什麼");}
bool starter_ball_dialog(const std::string& text) {return contains(text,"要选哪")||contains(text,"要選哪");}
cv::Mat crop_starter_dialog(const cv::Mat& image) {
    const auto height=image.rows,width=image.cols,top=int(height*.66);cv::Mat hsv;cv::cvtColor(image(cv::Rect(0,top,width,height-top)),hsv,cv::COLOR_BGR2HSV);
    std::vector<cv::Mat> channels;cv::split(hsv,channels);const cv::Mat mask=(channels[2]>205)&(channels[1]<70);
    std::vector<std::vector<cv::Point>> contours;cv::findContours(mask,contours,cv::RETR_EXTERNAL,cv::CHAIN_APPROX_SIMPLE);
    std::optional<std::tuple<int,int,int,int,int>> best;
    for(const auto& contour:contours){const auto rect=cv::boundingRect(contour);if(rect.width>=width*.5&&height*.045<=rect.height&&rect.height<=height*.20&&cv::contourArea(contour)>=width*height*.02){
        const auto candidate=std::tuple(rect.width*rect.height,rect.x,top+rect.y,rect.width,rect.height);if(!best||candidate>*best)best=candidate;
    }}
    if(!best)return {};const auto [area,x,y,w,h]=*best;return image(cv::Rect(x,y,w,h));
}
std::string starter_selection_script(int species) {
    if(species!=387&&species!=390&&species!=393)throw Error("ValueError","御三家全自动目标无效");
    // Keep the same verified clicks and release gaps as Electron's starterActions.
    return "A 50\nWAIT 800\nUP 50\nWAIT 100\nA 50\n";
}
StarterFlow::StarterFlow(const Json& seed,const Json& target,int64_t delay,int species,Json blink,StarterIo io)
    :io_(std::move(io)),delay_(delay),anchor_(target.at("raw_target_advances").get<int64_t>()-200),select_at_(target.at("raw_target_advances").get<int64_t>()-delay),species_(species){
    validate_starter_delay(delay);
    blink.update({{"threshold",.7},{"timeDelay",0.0},{"advanceDelay",41},{"advanceDelay2",48},{"npc",1},{"timelineNpc",-1},{"pokemonNpc",2},{"noisy",false},{"mode","recover"}});
    const auto measured=seed.at("measured_at").is_null()?io_.monotonic():seed.at("measured_at").get<double>();
    tracker=std::make_unique<BlinkTracking>(BlinkRng(seed_words(seed.at("seed").at("words"))),blink,seed.at("current_advances").get<int64_t>()-int(blink.value("menuClose",true)),measured,measured);
}
double StarterFlow::press(int duration,const std::string& name,double scheduled){
    const auto started=io_.monotonic();io_.script("A "+std::to_string(duration)+"\n",name);const auto completed=io_.monotonic();
    if(io_.on_press)io_.on_press({{"name",name},{"hold_ms",duration},{"elapsed_ms",diagnostic_milliseconds((started-started_)*1000)},
        {"since_previous_press_ms",last_press_?Json(diagnostic_milliseconds((started-*last_press_)*1000)):Json(nullptr)},
        {"late_ms",diagnostic_milliseconds(std::max(0.0,started-scheduled)*1000)},{"controller_request_ms",diagnostic_milliseconds((completed-started)*1000)}});
    last_press_=started;last_completed_=completed;last_hold_=duration;return started;
}
double StarterFlow::deadline(double after,int interval)const{return std::max(after+interval/1000.0,last_completed_+std::max(0,interval-last_hold_)/1000.0);}
void StarterFlow::queue_dialogue(std::vector<int> intervals,double after){if(io_.observe)io_.observe(false);intervals_=std::move(intervals);next_interval_=1;next_dialog_=deadline(after,intervals_[0]);}
void StarterFlow::advance_dialogue(double now,const std::string& name){
    if(!next_dialog_||now<*next_dialog_)return;const auto started=press(200,name,*next_dialog_);
    next_dialog_=next_interval_==intervals_.size()?std::nullopt:std::optional<double>(deadline(started,intervals_[next_interval_++]));if(!next_dialog_&&io_.observe)io_.observe(true);
}
std::string StarterFlow::run(){
    std::string stage="start",reported_stage;auto entered=io_.monotonic();started_=entered;if(io_.observe)io_.observe(true);auto reported=-std::numeric_limits<double>::infinity();
    const std::map<std::string,std::string> labels={{"start","确认起点对话"},{"doctor","自动推进到博士对话"},{"anchor","博士对话等待目标前 200 帧"},{"first_countdown","Timeline 第一段倒计时"},{"second","自动推进到搞什么啊对话"},{"second_countdown","Timeline 第二段倒计时"},{"balls","自动推进到精灵球界面"},{"position","提前移动到目标精灵球"},{"selection","光标已定位，等待本轮 delay 触发"}};
    auto check=[&]{if(io_.stopped&&io_.stopped())failed("御三家自动接管已停止");};
    for(;;){
        check();const auto now=io_.monotonic();const auto tracking=tracker->update(now);const auto current=tracking.at("advances").get<int64_t>();const auto timeline=tracker->timeline.get();
        const auto text=(stage=="start"||stage=="doctor"||stage=="second"||stage=="balls")&&!next_dialog_?io_.latest().value_or(""):"";
        if(stage!=reported_stage||now-reported>=.2){if(io_.progress)io_.progress(stage,labels.at(stage),current);reported_stage=stage;reported=now;}
        if(current>select_at_)missed("御三家已错过选择帧 "+std::to_string(select_at_)+"（当前 "+std::to_string(current)+"），本轮不选精灵");
        if((stage=="start"||stage=="doctor"||stage=="anchor")&&current>anchor_)missed("御三家未及时进入博士对话，错过固定启动帧 "+std::to_string(anchor_));
        if(stage=="start"){
            if(starter_start_dialog(text)){if(io_.observe)io_.observe(false);const auto started=press(200,"御三家·起点对话",now);queue_dialogue({3540,1870,900,870,670,5000,1140},started);stage="doctor";}
        }else if(stage=="doctor"){
            if(next_dialog_)advance_dialogue(now,"御三家·固定推进博士对话");else if(starter_doctor_dialog(text)){if(io_.observe)io_.observe(false);stage="anchor";}else if(starter_second_dialog(text)||starter_ball_dialog(text))failed("御三家起点之后未识别到博士对话，已停止");
        }else if(stage=="anchor"){
            if(current==anchor_){if(!tracker->request_timeline())failed("御三家 Timeline 无法启动");stage="first_countdown";}
        }else if(stage=="first_countdown"){
            if(tracker->countdown_zero_at){const auto zero=*tracker->countdown_zero_at;if(io_.monotonic()-zero>.15)missed("御三家第一段倒计时按键超时，本轮不选精灵");const auto started=press(100,"御三家·第一段归零",zero);queue_dialogue({3470},started);stage="second";}
        }else if(stage=="second"){
            if(starter_ball_dialog(text)||contains(text,"是精灵球")||contains(text,"是精靈球"))missed("未确认第二段对话就进入精灵球界面，本轮不选精灵");
            if(timeline&&timeline->delay2_zero_at)missed("第二段 Timer 归零前未进入搞什么啊对话，本轮不选精灵");
            if(next_dialog_)advance_dialogue(now,"御三家·固定推进遭遇对话");else if(starter_second_dialog(text)){if(io_.observe)io_.observe(false);stage="second_countdown";}
        }else if(stage=="second_countdown"){
            if(timeline&&timeline->delay2_zero_at){const auto zero=*timeline->delay2_zero_at;if(io_.monotonic()-zero>.15)missed("御三家第二段倒计时按键超时，本轮不选精灵");const auto started=press(100,"御三家·第二段归零",zero);queue_dialogue({4840},started);stage="balls";}
        }else if(stage=="balls"){
            if(next_dialog_)advance_dialogue(now,"御三家·固定推进精灵球对话");else if(starter_ball_dialog(text)){if(io_.observe)io_.observe(false);if(io_.on_balls)io_.on_balls();stage="position";}
        }else if(stage=="position"){
            check();if(tracker->update(io_.monotonic()).at("advances").get<int64_t>()>=select_at_)missed("到达选择帧时尚未开始光标定位，本轮不选精灵");
            io_.position();check();if(tracker->update(io_.monotonic()).at("advances").get<int64_t>()>=select_at_)missed("光标定位未在选择帧前完成，本轮不选精灵");stage="selection";
        }else if(stage=="selection"&&current==select_at_){
            if(io_.progress)io_.progress("confirm","到达选择帧 "+std::to_string(select_at_)+"，使用本轮 delay "+std::to_string(delay_)+" 帧",current);return starter_selection_script(species_);
        }
        if(stage!=reported_stage)entered=now;
        if((stage=="start"||stage=="doctor"||stage=="second"||stage=="balls")&&now-entered>45)failed("御三家对话识别超时："+labels.at(stage));
        if(current==select_at_&&stage!="selection")missed("到达选择帧时尚未完成精灵球界面准备，本轮不选精灵");
        auto next=tracker->next_time();if(next_dialog_)next=std::min(next,*next_dialog_);io_.sleep(std::max(.001,std::min(.02,next-io_.monotonic())));
    }
}
Json StarterFlow::snapshot()const{return {{"delay",delay_},{"species",species_},{"anchor",anchor_},{"select_at",select_at_},{"next_dialog_at",nullable(next_dialog_)},{"last_press_at",nullable(last_press_)},{"last_completed_at",last_completed_},{"last_hold_ms",last_hold_},{"started_at",started_},{"tracker",tracker->snapshot()}};}
}

// Frozen Project_Xs timing rules: 1.018 player clock, 1.017 timeline clock,
// uncounted transition calls, and the second delay on event eleven.
#include "blink.hpp"
#include <algorithm>
#include <cmath>

namespace poke {
namespace {
double round_even(double value){const auto lower=std::floor(value);const auto fraction=value-lower;return fraction<.5?lower:fraction>.5?lower+1:std::fmod(lower,2)==0?lower:lower+1;}
}
BlinkDetector::BlinkDetector(const std::string& mode,double threshold,size_t count,double started)
    :pokemon(mode=="munchlax"),threshold(threshold),previous(started),offset(started),count(count){}
void BlinkDetector::feed(double score,double timestamp,bool changed) {
    if(changed&&(pokemon?.4:.01)<score&&score<threshold) {
        if(state==0xff) {
            if(intervals.size()<count){const auto interval=timestamp-previous;intervals.push_back(pokemon?interval:round_even(interval/1.017));blinks.push_back(0);previous=offset=timestamp;state=0xf0;}
        }else if(!pokemon&&state==0xf0&&timestamp-previous>.3){blinks.back()=1;state=0xf1;}
    }
    if(state!=0xff&&timestamp-previous>.7)state=0xff;
}
bool BlinkDetector::done()const{return intervals.size()>=count&&(pokemon||state==0xff);}
TimelineClock::TimelineClock(BlinkRng& rng,Json config,int64_t advances,double now)
    :rng_(rng),config_(std::move(config)),advances_(advances),starts_at_(now+config_.value("timeDelay",0.0)) {
    rng_.next();if(config_.value("menuClose",true))rng_.next();
}
Json TimelineClock::update(double now) {
    if(!started_&&now+1e-9>=starts_at_) {
        started_=true;const auto delay=config_.value("advanceDelay",int64_t(0));if(delay>0)rng_.advance(uint64_t(delay));advances_+=delay;
        for(int i=0;i<config_.value("timelineNpc",0)+1;++i)queue_.emplace(starts_at_+1.017,0);
        for(int i=0;i<config_.value("pokemonNpc",0);++i)queue_.emplace(starts_at_+rng_.range_float(3,12)+.285,1);
    }
    while(!queue_.empty()&&queue_.top().first<=now+1e-9) {
        const auto [timestamp,kind]=queue_.top();queue_.pop();++advances_;
        const auto delay=config_.value("advanceDelay2",int64_t(0));
        if(delay) {
            if(delay2_count>0){if(--delay2_count==0)delay2_zero_at=timestamp;}
            else if(delay2_count==0){delay2_count=-1;delay2_at=timestamp;if(delay>0)rng_.advance(uint64_t(delay));advances_+=delay;}
        }
        if(kind==0){rng_.next();queue_.emplace(timestamp+1.017,0);}
        else queue_.emplace(timestamp+rng_.range_float(3,12)+.285,1);
    }
    const auto next=queue_.empty()?(started_?now:starts_at_):queue_.top().first;auto value=rng_.payload();
    value.update({{"advances",advances_},{"phase",started_?"timeline":"delay"},{"countdown",nullptr},{"nextIn",std::max(0.0,next-now)}});return value;
}
BlinkTracking::BlinkTracking(BlinkRng rng,Json config,std::optional<int64_t> matched_advance,double offset,double now)
    :rng_(std::move(rng)),config_(std::move(config)),pokemon_(config_.at("mode")=="munchlax"),npc_(config_.value("npc",0)),next_at_(now) {
    const auto diff=pokemon_?int64_t(0):int64_t(std::max(0.0,round_even(now-offset)));
    rng_.advance(uint64_t(diff*(npc_+1)));
    advances_=pokemon_?0:(matched_advance?*matched_advance+diff*(npc_+1):0)+int(config_.value("menuClose",true));
    initial=rng_.payload();initial["baselineAdvances"]=advances_;
    if(config_.at("mode")=="reidentify"&&config_.value("noisy",false)){auto values=config_;values["pokemonNpc"]=1;timeline=std::make_unique<TimelineClock>(rng_,values,advances_,now);}
}
bool BlinkTracking::request_timeline(){if(pokemon_||timeline||pending_)return false;pending_=true;return true;}
Json BlinkTracking::update(double now) {
    while(!timeline&&next_at_<=now+1e-9) {
        if(pokemon_){++advances_;next_at_+=rng_.range_float(3,12)+.285;continue;}
        if(pending_) {
            if(!countdown)countdown=10;
            else if(*countdown>0){if(--*countdown==0)countdown_zero_at=next_at_;}
            else {timeline=std::make_unique<TimelineClock>(rng_,config_,advances_,next_at_);break;}
        }
        advances_+=npc_+1;for(int i=0;i<npc_+1;++i)rng_.next();next_at_+=1.018;
    }
    if(timeline)return timeline->update(now);
    auto value=rng_.payload();value.update({{"advances",advances_},{"phase",pokemon_?"munchlax":pending_?"countdown":"tracking"},
        {"countdown",countdown?Json(*countdown):Json(nullptr)},{"nextIn",std::max(0.0,next_at_-now)}});return value;
}
}

#pragma once
#include "common.hpp"
#include "frame_hub.hpp"
#include "blink_rng.hpp"
#include <array>
#include <atomic>
#include <memory>
#include <optional>
#include <queue>
#include <stop_token>
#include <thread>

namespace poke {
struct BlinkDetector {
    bool pokemon;
    double threshold,previous,offset;
    size_t count;
    int state=0xff;
    std::vector<int> blinks;
    std::vector<double> intervals;
    BlinkDetector(const std::string& mode,double threshold,size_t count,double started);
    void feed(double score,double timestamp,bool changed=true);
    bool done() const;
};
struct BlinkRecovery {BlinkRng rng;Json result;};
BlinkRecovery recover_blink(const Json& config,const std::vector<int>& blinks,const std::vector<double>& intervals,std::stop_token stop={});
cv::Mat decode_blink_eye(const std::string& encoded);
struct EyeMatch {double score;Json location;cv::Mat gray;};
EyeMatch match_blink_eye(const cv::Mat& frame,const cv::Mat& eye,const Json& roi);

class TimelineClock {
    BlinkRng& rng_;
    Json config_;
    int64_t advances_;
    double starts_at_;
    bool started_=false;
    std::priority_queue<std::pair<double,int>,std::vector<std::pair<double,int>>,std::greater<>> queue_;
public:
    int delay2_count=10;
    std::optional<double> delay2_zero_at,delay2_at;
    TimelineClock(BlinkRng& rng,Json config,int64_t advances,double now);
    Json update(double now);
};
class BlinkTracking {
    BlinkRng rng_;
    Json config_;
    bool pokemon_,pending_=false;
    int npc_;
    int64_t advances_;
    double next_at_;
public:
    std::optional<int> countdown;
    std::optional<double> countdown_zero_at;
    std::unique_ptr<TimelineClock> timeline;
    Json initial;
    BlinkTracking(BlinkRng rng,Json config,std::optional<int64_t> matched_advance,double offset,double now);
    bool request_timeline();
    Json update(double now);
};

// Clock-injected capture processor shared by the live service and recorded replay.
class BlinkCapture {
    Json config_;
    Emit emit_;
    cv::Mat eye_,previous_gray_;
    std::unique_ptr<BlinkDetector> detector_;
    std::optional<double> last_time_;
    double last_update_=0;
    uint64_t skipped_=0;
    size_t count_;
public:
    std::unique_ptr<BlinkTracking> tracker;
    BlinkCapture(Json config,Emit emit);
    void feed(const Frame& frame,uint64_t skipped,const std::function<double()>& clock,std::stop_token stop={});
};
class BlinkService {
    Emit emit_;
    std::atomic<bool> running_=false,timeline_requested_=false;
    std::jthread worker_;
public:
    explicit BlinkService(Emit emit):emit_(std::move(emit)){}
    ~BlinkService();
    Json command(const std::string& method,const Json& params);
};
}

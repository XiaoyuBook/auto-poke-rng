#pragma once
#include "blink.hpp"

namespace poke::automation {
void validate_starter_delay(int64_t delay);
std::string normalize_starter_dialog(const Json& text);
bool starter_start_dialog(const std::string& text);
bool starter_doctor_dialog(const std::string& text);
bool starter_second_dialog(const std::string& text);
bool starter_ball_dialog(const std::string& text);
cv::Mat crop_starter_dialog(const cv::Mat& image);
std::string starter_selection_script(int species);
struct StarterIo {
    std::function<std::optional<std::string>()> latest;
    std::function<void(const std::string&, const std::string&)> script;
    std::function<void()> position, on_balls;
    std::function<void(const std::string&, const std::string&, int64_t)> progress;
    std::function<double()> monotonic;
    std::function<void(double)> sleep;
    std::function<bool()> stopped;
    std::function<void(bool)> observe;
    Emit on_press;
};
class StarterFlow {
    StarterIo io_;
    int64_t delay_, anchor_, select_at_;
    int species_;
    std::optional<double> next_dialog_, last_press_;
    double last_completed_ = 0, started_ = 0;
    int last_hold_ = 0;
    std::vector<int> intervals_;
    size_t next_interval_ = 0;
    double press(int duration, const std::string& name, double scheduled);
    double deadline(double after, int interval) const;
    void queue_dialogue(std::vector<int> intervals, double after);
    void advance_dialogue(double now, const std::string& name);
public:
    std::unique_ptr<BlinkTracking> tracker;
    StarterFlow(const Json& seed, const Json& target, int64_t delay, int species, Json blink, StarterIo io);
    std::string run();
    int64_t selection_advance() const { return select_at_; }
    Json snapshot() const;
};
}

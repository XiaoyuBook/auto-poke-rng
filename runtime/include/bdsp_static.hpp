#pragma once
#include "bdsp_scripts.hpp"
#include "bdsp_static_core.hpp"

namespace poke::automation {
struct StaticIo {
    std::function<Json()> current_seed, capture;
    std::function<Json(const Json&)> reidentify, exit_reidentify;
    std::function<Json(const Json&, const Json&, const Json&)> search, search_sync;
    std::function<void(const std::string&, const std::string&)> script;
    std::function<void()> record_video;
    std::function<Json(const std::string&, const std::string&, double)> shiny;
    std::function<Json(const Json&, const Json&, int64_t)> starter;
    std::function<Json(const Json&, const Json&)> reverse;
    std::function<int64_t()> delay;
    std::function<void(const Json&)> record;
    std::function<bool()> zoom;
    std::function<void()> stop_script;
    std::function<double()> monotonic;
    std::function<void(double)> sleep;
    std::function<std::string()> debug_time;
    std::function<void(const std::string&)> log;
    std::function<void(const std::string&, const Json&)> history;
    Emit progress;
    std::function<bool()> external_stop;
};
// Project-specific orchestration. RNG, OCR, script execution and devices stay
// in their existing independent services; only this worker mutates state.
class StaticRunner {
    Json parameters_, scripts_, state_;
    StaticIo io_;
    LinearCounter linear_;
    std::unique_ptr<StaticTimelineCounter> timeline_;
    int64_t setting(const char* name, int64_t fallback = 0) const;
    int64_t value(const char* name) const;
    bool flag(const char* name) const;
    bool option(const char* name, bool fallback = false) const;
    std::string text_option(const char* name, const std::string& fallback = "") const;
    Json script(const char* kind) const;
    Json seed() const;
    Json target() const;
    Json flash() const;
    int64_t delay(const Json& target = nullptr) const;
    void emit_progress(const Json& progress);
    void history(const std::string& name, Json args = Json::array());
    Json measured(Json seed);
    double measured_at(const Json& seed) const;
    void reset_counter(const Json& seed);
    void freeze_delay();
    void begin_cycle();
    void clear_cycle();
    void restart(const std::string& message);
    void adopt(Json seed, const std::string& message);
    void capture();
    void search();
    void seed_script();
    void decide_advance();
    Json exit_strategy(Json decision);
    void advance_script();
    Json retry(const std::function<Json(const Json&)>& service, const Json& seed, const std::string& label, int64_t attempts);
    void reidentify(const std::string& next);
    void exit_reseed();
    void recover(const std::string& error, int64_t attempts);
    void final_wait();
    void final_adjust();
    void hit_script();
    void escape_script();
    void reverse();
    void loop_check();
    Json final_decision(const Json& seed, const Json& target, double now) const;
    void from_decision(const Json& decision, Json path = nullptr);
    std::string teleport(const std::string& text) const;
    std::string attempt(bool next = false) const;
    std::string debug(const std::string& message) const;
    Json run_hit(const std::string& text, const std::string& name);
    void handle_shiny(const Json& result, const Json& path);
    void unknown_shiny(const Json& path);
    bool next_loop() const;
public:
    Json progress;
    StaticRunner(Json config, StaticIo io);
    const Json& run(int64_t max_steps = 10000);
    void stop();
    bool should_stop();
    void set_progress(const std::string& phase, const std::string& message = "", Json updates = Json::object());
    Json snapshot() const;
};
}

#pragma once
#include "automation_utilities.hpp"
#include "bdsp_munchlax.hpp"

namespace poke::automation {
struct TidIo {
    std::function<Json()> capture;
    std::function<Json(const Json&, int64_t, const Json&)> search;
    std::function<Json(const Json&, int64_t, int64_t, int64_t)> lookup;
    std::function<void(const std::string&, const std::string&)> script;
    std::function<std::string()> recognize;
    std::function<bool()> zoom;
    std::function<void()> stop_script;
    std::function<double()> monotonic, wall_time;
    std::function<void(double)> sleep;
    std::function<void(const std::string&)> log;
    Emit progress;
    // Called only on the worker thread. The transport stores a stop request
    // atomically; runner state never races the JSONL reader.
    std::function<std::optional<std::string>()> external_stop;
};
Json tid_search(const Json& seed, int64_t threshold, const CancelCheck& cancelled = {});
Json tid_lookup(const Json& seed, int64_t tid, int64_t center, int64_t window, const CancelCheck& cancelled = {});
Json parse_tid_text(const std::string& text);

class TidRunner {
    Json parameters_, scripts_, seed_, target_;
    TidIo io_;
    bool stopped_ = false;
    int64_t loops_ = 0;
    MunchlaxCounter counter_;
    std::optional<std::string> wait_phase_;
    std::optional<double> wait_started_, wait_target_, wait_seconds_;
    std::optional<int64_t> wait_advances_, wait_logged_;
    int64_t setting(const char* key, int64_t fallback) const;
    double monotonic() const;
    void set_progress(const std::string& phase, const std::string& message = "", Json updates = Json::object());
    void begin_cycle(const std::string& message, const std::string& phase = "运行测种脚本");
    void run_script(const std::string& kind);
    void capture();
    void search();
    Json wait_updates(std::optional<double> now = {}, std::optional<int64_t> current = {}, std::optional<int64_t> target = {}) const;
    void begin_wait(const std::string& phase, int64_t trigger, const std::string& label);
    void wait(bool reverse);
    void ocr();
    void calibrate();
    std::string stop_message(const Json& previous, const std::string& reason, const std::string& error) const;
public:
    // The snapshot is public for integrations which resume an existing phase;
    // only run/stop mutate the live timing schedule.
    Json progress;
    TidRunner(Json config, TidIo io);
    const Json& run(int64_t max_steps = 10000);
    void stop(Json reason = nullptr);
    bool should_stop();
    Json snapshot() const;
};
}

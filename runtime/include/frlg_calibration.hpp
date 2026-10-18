#pragma once
#include "frlg_script_compute.hpp"
#include <optional>
#include <vector>

namespace poke::frlg {
// Units are deliberately different: Seed is ms, F1/TV are game frames, F2 is ADV.
struct CalibrationRequest {
    int seed_ms = 1, seed_correction = 0, seed_fine_ms = 0;
    int f1 = 0, tv = 0, f2 = 0;
    bool menu = false;
    Json json() const;
    static CalibrationRequest parse(const Json& value);
    std::string key() const; // Identity of the instructions actually sent.
};
struct CalibrationPhase { int64_t q, r; };
CalibrationPhase calibration_phase(int64_t error, int period = 313);

// One session owns one target/scene. Complete observations may enrich a round,
// but cannot spend its attempt or dispatch its correction twice.
class CalibrationSession {
    struct Impl;
    std::shared_ptr<Impl> impl_;
public:
    explicit CalibrationSession(Json config);
    bool begin();
    Json complete(const Json& observation);
    void record_wait(const std::string& axis, int milliseconds);
    CalibrationRequest next_request() const;
    Json snapshot() const;
    Json decision() const;
    Json last_round() const;
    Json search_prediction() const;
    void restore(const Json& checkpoint);
};

// The generated project and native ScriptHost use these exact same adapters.
class MainReverseSession;
ScriptCallbacks calibration_extern_functions(const std::filesystem::path& root,
    const ScriptCallbacks& tables, const std::shared_ptr<MainReverseSession>& reverse,
    const Emit& emit_log, const std::function<void(const Json&)>& emit_bingo);
}

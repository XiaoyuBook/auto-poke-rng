#pragma once
#include "common.hpp"

namespace poke {
// One recorder per script. Evidence is extracted before the GUI log filter.
class ScriptLogs {
    Emit emit_;
    std::string mode_;
    bool diagnostics_ = false;
    Json number_ = 0;
    std::mutex mutex_;
    void record_rounds(const std::string& message);
public:
    ScriptLogs(const Json& config, Emit emit);
    void consume(const std::string& message);
};
Json script_logs_command(const Json& params);
}

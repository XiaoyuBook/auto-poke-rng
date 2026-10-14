#pragma once
#include "ecs_runtime.hpp"

namespace poke {
using ScriptSources = std::map<std::string, std::vector<std::string>>;
// Source markers are project rules; trace collection and clocks belong to ECS.
class ScriptPhases {
    Emit output_;
    std::map<std::pair<std::string, int>, std::pair<std::string, bool>> markers_;
    std::vector<std::pair<std::string, double>> active_;
public:
    ScriptPhases(const ScriptSources& sources, Emit output);
    void observe(const ecs::ExecutionPoint& point);
    void close();
};
double diagnostic_milliseconds(double value);
Json script_runtime_files();
Json script_phases_command(const Json& params);
}

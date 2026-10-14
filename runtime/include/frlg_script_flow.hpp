#pragma once
#include "frlg_script_compute.hpp"

namespace poke::frlg {
// Device routines remain ECS. Only the original three pure flow helpers live here.
ScriptCallbacks flow_extern_functions(const std::filesystem::path& root,
    const ScriptCallbacks& tables, const std::function<void(const std::string&)>& log = {});
Json script_flow_command(const Json& params);
}

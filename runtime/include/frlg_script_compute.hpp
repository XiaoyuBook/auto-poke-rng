#pragma once
#include "ecs_runtime.hpp"

namespace poke::frlg {
// Historical EXTERN names/argument order remain the generated-project ABI.
// Callbacks are owned by a script run; cancellation reaches legacy step loops.
using ScriptCallbacks = std::map<std::string, std::function<Json(const Json&)>>;
ScriptCallbacks compute_extern_functions(std::function<bool()> cancelled = {});
Json script_compute_command(const std::string& method, const Json& params);
}

#pragma once

#include "frlg_script_compute.hpp"

namespace poke::frlg {

// Stateful FRLG EXTERN adapters are created for one ScriptHost invocation.
// The generated ECS projects keep their historical function names and call
// signatures; this boundary owns the mutable vote/BINGO/egg-flow state.
ScriptCallbacks stateful_extern_functions(
    const std::filesystem::path& root,
    const Emit& emit_log = {},
    const std::function<void(const Json&)>& emit_bingo = {},
    const std::function<bool()>& cancelled = {});

}

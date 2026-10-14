#pragma once
#include "frlg_script_compute.hpp"

namespace poke::frlg {
// One name/scope session per run, sharing the generated data/wild callbacks.
// Legacy python_ocr_names.json and EXTERN names remain the project file ABI.
ScriptCallbacks ocr_name_extern_functions(const std::filesystem::path& root,
    const ScriptCallbacks& tables, const Emit& diagnostic);
Json ocr_names_command(const Json& params);
}

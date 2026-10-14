#include "frlg_script_bindings.hpp"
#include "frlg_script_stateful.hpp"
#include "frlg_ocr_names.hpp"
#include "frlg_script_flow.hpp"

namespace poke::frlg {
ScriptCallbacks bind_script_project(const std::filesystem::path& root,
    const std::function<void(const std::string&)>& log,
    const std::function<void(const Json&)>& bingo,
    const Emit& diagnostic, const std::function<bool()>& cancelled) {
    auto callbacks = all_script_extern_functions(root, cancelled);
    const auto names = ocr_name_extern_functions(root, callbacks, diagnostic);
    callbacks.insert(names.begin(), names.end());
    const auto stateful = stateful_extern_functions(root, log, bingo, cancelled);
    callbacks.insert(stateful.begin(), stateful.end());
    const auto flow = flow_extern_functions(root, callbacks, log);
    callbacks.insert(flow.begin(), flow.end());
    return callbacks;
}
}

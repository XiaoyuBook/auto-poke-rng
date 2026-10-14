#pragma once
#include "frlg_script_compute.hpp"

namespace poke::frlg {
// A fresh set of all project-owned callbacks for one script execution. Video,
// devices, ECS evaluation and application events remain owned by the host.
ScriptCallbacks bind_script_project(const std::filesystem::path& root,
    const std::function<void(const std::string&)>& log,
    const std::function<void(const Json&)>& bingo,
    const Emit& diagnostic = {}, const std::function<bool()>& cancelled = {});
}

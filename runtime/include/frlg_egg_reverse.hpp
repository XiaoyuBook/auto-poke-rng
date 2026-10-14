#pragma once
#include "frlg_script_compute.hpp"

namespace poke::frlg {
class EggReverseSession {
    struct Impl;
    std::shared_ptr<Impl> impl_;
public:
    EggReverseSession(ScriptCallbacks tables = {}, std::function<bool()> cancelled = {});
    ScriptCallbacks callbacks() const;
    Json state() const;
};
Json egg_reverse_command(const Json& params);
}

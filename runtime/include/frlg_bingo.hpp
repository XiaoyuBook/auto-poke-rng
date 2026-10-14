#pragma once
#include "frlg_script_compute.hpp"

namespace poke::frlg {
class BingoSession {
    struct Impl;
    std::shared_ptr<Impl> impl_;
public:
    BingoSession(Emit emit_log = {}, std::function<void(const Json&)> update = {}, std::function<bool()> cancelled = {});
    ScriptCallbacks callbacks() const;
    Json state() const;
};
Json bingo_command(const Json& params);
}

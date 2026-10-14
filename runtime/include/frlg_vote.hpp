#pragma once
#include "frlg_script_compute.hpp"

namespace poke::frlg {
class VoteSession {
    struct Impl;
    std::shared_ptr<Impl> impl_;
public:
    VoteSession(ScriptCallbacks tables, bool has_seed);
    ScriptCallbacks callbacks() const;
    Json snapshot() const;
    // Refinement must restore the same session's provisional vote tables.
    Json vote_tables() const;
    void restore_vote_tables(const Json& tables);
};
Json vote_command(const Json& params);
}

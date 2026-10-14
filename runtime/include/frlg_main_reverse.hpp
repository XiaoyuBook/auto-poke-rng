#pragma once
#include "frlg_vote.hpp"

namespace poke::frlg {
// One run owns one scanner and one shared VoteSession. Generated ECS bridges
// retain their historical EXTERN names and supply the current observation.
class MainReverseSession {
    struct Impl;
    std::shared_ptr<Impl> impl_;
public:
    MainReverseSession(ScriptCallbacks tables, std::shared_ptr<VoteSession> vote,
        Emit emit_log = {}, std::function<void()> checkpoint = {});
    ScriptCallbacks callbacks() const;
    Json snapshot() const;
};
Json main_reverse_command(const Json& params);
}

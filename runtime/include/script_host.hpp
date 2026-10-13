#pragma once
#include "common.hpp"
#include <istream>

namespace poke {
// Native replacement for runtime/python/script_host.py.  The input stream is
// the existing JSONL v1 controller-reply channel; the host emits the same
// request/events and owns no controller, capture, or audio device directly.
class ScriptHost {
    std::istream& input_;
    Emit emit_;
public:
    ScriptHost(std::istream& input, Emit emit) : input_(input), emit_(std::move(emit)) {}
    void run(const Json& config);
};
}

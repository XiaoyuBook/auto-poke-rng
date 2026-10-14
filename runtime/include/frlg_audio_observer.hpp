#pragma once
#include "frlg_audio.hpp"

namespace poke::frlg_audio {
struct AudioObserverOptions {
    // Internal dependency injection for deterministic lifecycle tests. The
    // production host always reads the independent audio process.
    std::function<std::vector<AudioRead>(bool latest)> read;
    std::function<uint64_t()> now = now_ns;
    std::function<double()> monotonic = [] { return std::chrono::duration<double>(Clock::now().time_since_epoch()).count(); };
};
class AudioDiagnostic {
    struct Impl;
    std::shared_ptr<Impl> impl_;
public:
    AudioDiagnostic(const ScriptSources& sources, const Json& descriptor, const std::filesystem::path& assets,
        std::function<void(const std::string&)> output, AudioObserverOptions options = {});
    ~AudioDiagnostic();
    void observe(const ecs::ExecutionPoint& point);
    void close();
    // A test snapshot exposes queue state, never PCM tokens or descriptors.
    Json state() const;
};
Json audio_trace_command(const Json& params);
}

#pragma once
#include "ecs_runtime.hpp"
#include <memory>

namespace poke {
// Script adapter over shared-frame ownership and the existing image/OCR cores.
class ScriptVideo {
    struct Impl;
    std::unique_ptr<Impl> impl_;
public:
    ScriptVideo(const Json& config, const Json& metadata, const std::filesystem::path& script_dir, Emit output, Emit diagnostic);
    ~ScriptVideo();
    void bind(ecs::RuntimeOptions& options);
};
}

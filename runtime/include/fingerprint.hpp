#pragma once
#include "common.hpp"

namespace poke {
// Windows CNG supplies SHA256; callers preserve their public failure messages.
std::string sha256(const std::string& bytes, const std::string& failure_message = "Cannot compute SHA256 fingerprint");
}

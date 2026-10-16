#pragma once
#include "common.hpp"
#include <istream>

namespace poke {
// Windows CNG supplies SHA256; callers preserve their public failure messages.
std::string sha256(const std::string& bytes, const std::string& failure_message = "Cannot compute SHA256 fingerprint");
std::string sha256(std::istream& input, const std::string& failure_message = "Cannot compute SHA256 fingerprint");
}

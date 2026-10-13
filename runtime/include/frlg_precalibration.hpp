#pragma once
#include "common.hpp"
#include <filesystem>

namespace poke::frlg::precalibration {
Json normalize_context(const Json& value);
std::string context_key(const Json& context);
Json read_record(const std::filesystem::path& path, const Json& context);
Json finalize(const Json& params);
}

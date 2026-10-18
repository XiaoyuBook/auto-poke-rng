#pragma once
#include "common.hpp"
#include <filesystem>

namespace poke::frlg::precalibration {
Json normalize_context(const Json& value);
std::string context_key(const Json& context);
Json read_record(const std::filesystem::path& path, const Json& context);
Json read_legacy_total_record(const std::filesystem::path& path, const Json& identity);
void validate_project(const std::filesystem::path& root, const std::string& script);
Json finalize(const Json& params);
// A separate file/schema keeps 314-era scalar compensation out of V2/313.
Json read_v2_record(const std::filesystem::path& path, const Json& context);
void write_v2_record(const std::filesystem::path& path, const Json& context, const Json& snapshot);
void write_v2_checkpoint(const std::filesystem::path& path, const Json& snapshot);
}

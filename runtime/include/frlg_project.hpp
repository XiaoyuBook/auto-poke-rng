#pragma once
#include "common.hpp"
#include <filesystem>
#include <vector>

// Project-specific compatibility operations for the existing FRLG ECS format.
// Generic JSON, hashing, Unicode and file ownership remain in mature libraries.
namespace poke::frlg::project {
using Path = std::filesystem::path;
// One synchronous generation owns its inputs and writes. Reuse those bytes
// during that generation only; a later request always reads the current files.
class FileCache {
    struct Impl;
    std::unique_ptr<Impl> impl_;
public:
    FileCache();
    ~FileCache();
    FileCache(const FileCache&) = delete;
    FileCache& operator=(const FileCache&) = delete;
};
void cache_copied_file(const Path& source, const Path& destination);
std::string read_bytes(const Path& path);
void write_bytes(const Path& path, const std::string& bytes);
std::string text_from_bytes(std::string bytes, bool bom = true);
std::string read_text(const Path& path, bool bom = true);
void write_text(const Path& path, const std::string& text);
void write_json(const Path& path, const Json& value);
std::string sha256(const std::string& bytes);
std::string trim(const std::string& value);
std::vector<std::string> lines(const std::string& text);
std::string join(const std::vector<std::string>& values, const std::string& separator);
std::string replace(std::string text, const std::string& old, const std::string& value, size_t limit = SIZE_MAX);
std::string function_block(const std::string& text, const std::string& name, const std::string& message = "FRLG 数据库缺少函数: ");
const Json& resources();
const Json& constants(const std::string& module = "easycon118");
Json configure_template(const Json& params);
Json prepare(const Json& params);
Json materialize_main_reverse(const Path& root);
Json materialize_ocr_names(const Path& root);
Json materialize_libraries(const Path& root, const std::vector<std::string>& stages);
Json materialize_libraries(const Json& params);
}

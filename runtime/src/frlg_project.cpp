#include "frlg_project.hpp"
#include "frlg_data.hpp"
#include "ecs_text.hpp"
#include "fingerprint.hpp"
#include <fstream>
#include <sstream>

namespace poke::frlg::project {
namespace {
using Files = std::map<Path, std::string>;
thread_local Files* current_files = nullptr;
}
struct FileCache::Impl {
    Files files;
    Files* previous = current_files;
    Impl() { current_files = &files; }
    ~Impl() { current_files = previous; }
};
FileCache::FileCache() : impl_(std::make_unique<Impl>()) {}
FileCache::~FileCache() = default;
void cache_copied_file(const Path& source, const Path& destination) {
    if (current_files) (*current_files)[destination] = read_bytes(source);
}
std::string read_bytes(const Path& path) {
    if (current_files) {
        const auto found = current_files->find(path);
        if (found != current_files->end()) return found->second;
    }
    std::ifstream stream(path, std::ios::binary);
    if (!stream) throw Error("FILE_NOT_FOUND", "无法读取文件: " + utf8(path.wstring()));
    std::string bytes;
    char block[64 * 1024];
    while (stream) {
        stream.read(block, sizeof(block));
        bytes.append(block, static_cast<size_t>(stream.gcount()));
    }
    if (current_files) (*current_files)[path] = bytes;
    return bytes;
}
void write_bytes(const Path& path, const std::string& bytes) {
    std::filesystem::create_directories(path.parent_path());
    std::ofstream stream(path, std::ios::binary | std::ios::trunc);
    stream.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
    if (!stream) throw Error("IO_ERROR", "无法写入文件: " + utf8(path.wstring()));
    if (current_files) (*current_files)[path] = bytes;
}
std::string text_from_bytes(std::string bytes, bool bom) {
    if (bom && bytes.starts_with("\xef\xbb\xbf")) bytes.erase(0, 3);
    bytes = replace(std::move(bytes), "\r\n", "\n");
    return replace(std::move(bytes), "\r", "\n");
}
std::string read_text(const Path& path, bool bom) { return text_from_bytes(read_bytes(path), bom); }
void write_text(const Path& path, const std::string& text) {
    // Existing generated Windows projects use Python's platform text newline.
    write_bytes(path, replace(text, "\n", "\r\n"));
}
void write_json(const Path& path, const Json& value) { write_text(path, value.dump(2)); }
std::string sha256(const std::string& bytes) {
    return poke::sha256(bytes, "Cannot compute FRLG project fingerprint");
}
std::string trim(const std::string& value) {
    // Generated declarations and JSON arrays have ASCII boundaries. Avoid
    // decoding their complete (sometimes very large) contents just to trim.
    size_t first = 0, last = value.size();
    while (first < last && static_cast<unsigned char>(value[first]) < 128 && ecs::whitespace(value[first])) ++first;
    while (last > first && static_cast<unsigned char>(value[last - 1]) < 128 && ecs::whitespace(value[last - 1])) --last;
    if (first == last) return {};
    if (static_cast<unsigned char>(value[first]) < 128 && static_cast<unsigned char>(value[last - 1]) < 128) {
        if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, value.data() + first, int(last - first), nullptr, 0))
            throw Error("INVALID_ARGUMENT", "Invalid UTF-8");
        return value.substr(first, last - first);
    }
    return ecs::encode_utf8(ecs::trim(ecs::codepoints(value)));
}
std::vector<std::string> lines(const std::string& text) {
    std::vector<std::string> result;
    std::istringstream input(text); std::string line;
    while (std::getline(input, line)) {
        if (!line.empty() && line.back() == '\r') line.pop_back();
        result.push_back(std::move(line));
    }
    return result;
}
std::string join(const std::vector<std::string>& values, const std::string& separator) {
    std::string result;
    for (size_t index = 0; index < values.size(); ++index) { if (index) result += separator; result += values[index]; }
    return result;
}
std::string replace(std::string text, const std::string& old, const std::string& value, size_t limit) {
    if (old.empty()) throw Error("INVALID_ARGUMENT", "Empty project replacement anchor");
    auto position = limit ? text.find(old) : std::string::npos;
    if (position == std::string::npos) return text;
    std::string result;
    result.reserve(text.size());
    size_t start = 0, count = 0;
    do {
        result.append(text, start, position - start);
        result.append(value);
        start = position + old.size();
    } while (++count < limit && (position = text.find(old, start)) != std::string::npos);
    result.append(text, start, text.size() - start);
    return result;
}
std::string function_block(const std::string& text, const std::string& name, const std::string& message) {
    const auto prefix = "FUNC " + name;
    size_t start = 0;
    while ((start = text.find(prefix, start)) != std::string::npos) {
        const auto after = start + prefix.size();
        if ((start == 0 || text[start - 1] == '\n') && after < text.size() &&
            (text[after] == '(' || text[after] == '\n' || text[after] == '\r')) {
            const auto end = text.find("\nENDFUNC", after);
            if (end != std::string::npos) return text.substr(start, end + 8 - start);
        }
        start += prefix.size();
    }
    throw Error("INVALID_ARGUMENT", message + name);
}
const Json& resources() {
    static const auto value = Json::parse(read_bytes(Path(wide(data().path())) / L"generator-resources.json"));
    return value;
}
const Json& constants(const std::string& module) { return resources().at("modules").at(module).at("constants"); }
}

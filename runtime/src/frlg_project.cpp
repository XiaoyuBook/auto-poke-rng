#include "frlg_project.hpp"
#include "frlg_data.hpp"
#include "ecs_text.hpp"
#include <array>
#include <bcrypt.h>
#include <fstream>
#include <iomanip>
#include <sstream>

namespace poke::frlg::project {
std::string read_bytes(const Path& path) {
    std::ifstream stream(path, std::ios::binary);
    if (!stream) throw Error("FILE_NOT_FOUND", "无法读取文件: " + utf8(path.wstring()));
    return {std::istreambuf_iterator<char>(stream), {}};
}
void write_bytes(const Path& path, const std::string& bytes) {
    std::filesystem::create_directories(path.parent_path());
    std::ofstream stream(path, std::ios::binary | std::ios::trunc);
    stream.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
    if (!stream) throw Error("IO_ERROR", "无法写入文件: " + utf8(path.wstring()));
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
    BCRYPT_ALG_HANDLE algorithm = nullptr; BCRYPT_HASH_HANDLE hash = nullptr;
    struct Cleanup { BCRYPT_ALG_HANDLE& a; BCRYPT_HASH_HANDLE& h;
        ~Cleanup() { if (h) BCryptDestroyHash(h); if (a) BCryptCloseAlgorithmProvider(a, 0); }
    } cleanup{algorithm, hash};
    std::array<unsigned char, 32> digest{};
    if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0 ||
        BCryptCreateHash(algorithm, &hash, nullptr, 0, nullptr, 0, 0) < 0 ||
        BCryptHashData(hash, reinterpret_cast<PUCHAR>(const_cast<char*>(bytes.data())), static_cast<ULONG>(bytes.size()), 0) < 0 ||
        BCryptFinishHash(hash, digest.data(), static_cast<ULONG>(digest.size()), 0) < 0)
        throw Error("HASH_FAILED", "Cannot compute FRLG project fingerprint");
    std::ostringstream result; result << std::hex << std::setfill('0');
    for (const auto byte : digest) result << std::setw(2) << static_cast<unsigned>(byte);
    return result.str();
}
std::string trim(const std::string& value) { return ecs::encode_utf8(ecs::trim(ecs::codepoints(value))); }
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
    size_t count = 0, position = 0;
    while (count++ < limit && (position = text.find(old, position)) != std::string::npos) {
        text.replace(position, old.size(), value); position += value.size();
    }
    return text;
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

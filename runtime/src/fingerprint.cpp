#include "fingerprint.hpp"
#include <array>
#include <bcrypt.h>
#include <iomanip>
#include <sstream>

namespace poke {
namespace {
struct Hash {
    BCRYPT_ALG_HANDLE algorithm = nullptr;
    BCRYPT_HASH_HANDLE hash = nullptr;
    ~Hash() { if (hash) BCryptDestroyHash(hash); if (algorithm) BCryptCloseAlgorithmProvider(algorithm, 0); }
    void start(const std::string& failure) {
        if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0 ||
            BCryptCreateHash(algorithm, &hash, nullptr, 0, nullptr, 0, 0) < 0) throw Error("HASH_FAILED", failure);
    }
    void append(const char* data, size_t length, const std::string& failure) {
        if (length > ULONG_MAX || BCryptHashData(hash, reinterpret_cast<PUCHAR>(const_cast<char*>(data)), ULONG(length), 0) < 0)
            throw Error("HASH_FAILED", failure);
    }
    std::string finish(const std::string& failure) {
        std::array<unsigned char, 32> digest{};
        if (BCryptFinishHash(hash, digest.data(), ULONG(digest.size()), 0) < 0) throw Error("HASH_FAILED", failure);
        std::ostringstream result; result << std::hex << std::setfill('0');
        for (const auto byte : digest) result << std::setw(2) << static_cast<unsigned>(byte);
        return result.str();
    }
};
}
std::string sha256(const std::string& bytes, const std::string& failure_message) {
    Hash hash; hash.start(failure_message);
    hash.append(bytes.data(), bytes.size(), failure_message);
    return hash.finish(failure_message);
}
std::string sha256(std::istream& input, const std::string& failure_message) {
    Hash hash; hash.start(failure_message);
    char block[64 * 1024];
    while (input) {
        input.read(block, sizeof(block));
        hash.append(block, size_t(input.gcount()), failure_message);
    }
    if (input.bad() || !input.eof()) throw Error("HASH_FAILED", failure_message);
    return hash.finish(failure_message);
}
}

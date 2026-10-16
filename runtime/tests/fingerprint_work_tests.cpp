#include "fingerprint.hpp"
#include "script_diagnostics.hpp"
#include <algorithm>
#include <fstream>
#include <iostream>
#include <sstream>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)
int main() {
    using namespace poke;
    try {
        for (const size_t length : {size_t(0), size_t(1), size_t(65535), size_t(65536), size_t(65537), size_t(200000)}) {
            std::string bytes(length, '\0');
            for (size_t i = 0; i < length; ++i) bytes[i] = char(i % 256);
            std::istringstream stream(bytes);
            CHECK(sha256(stream) == sha256(bytes));
        }
        std::istringstream empty;
        CHECK(sha256(empty) == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        std::istringstream failed; failed.setstate(std::ios::badbit);
        bool rejected = false;
        try { sha256(failed, "read failed"); } catch (const Error& error) { rejected = error.code == "HASH_FAILED" && std::string(error.what()) == "read failed"; }
        CHECK(rejected);
        std::wstring filename(32768, L'\0');
        filename.resize(GetModuleFileNameW(nullptr, filename.data(), DWORD(filename.size())));
        const auto root = std::filesystem::path(filename).parent_path();
        const auto expected = script_runtime_files();
        const auto bulk = [&] {
            auto result = Json::array();
            for (const auto& file : expected) {
                std::ifstream input(root / wide(file.at("source")), std::ios::binary);
                CHECK(input);
                std::string bytes; char block[64 * 1024];
                while (input) { input.read(block, sizeof(block)); bytes.append(block, size_t(input.gcount())); }
                result.push_back({{"source", file.at("source")}, {"sha256", sha256(bytes)}});
            }
            return result;
        };
        const auto cycles = [&](const auto& operation) {
            ULONG64 before{}, after{};
            CHECK(QueryThreadCycleTime(GetCurrentThread(), &before));
            const auto actual = operation();
            CHECK(QueryThreadCycleTime(GetCurrentThread(), &after));
            CHECK(actual == expected);
            return after - before;
        };
        std::vector<ULONG64> reference, actual;
        for (int i = 0; i < 3; ++i) { reference.push_back(cycles(bulk)); actual.push_back(cycles(script_runtime_files)); }
        std::sort(reference.begin(), reference.end()); std::sort(actual.begin(), actual.end());
        std::cout << "Runtime fingerprint vs bulk read CPU-cycle ratio: " << double(actual[1]) / reference[1] << "x\n";
        CHECK(actual[1] < reference[1] * 3);
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

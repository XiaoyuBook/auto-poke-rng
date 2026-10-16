#include "frlg_project.hpp"
#include <algorithm>
#include <iostream>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)

namespace {
using poke::frlg::project::replace;

// Compare CPU work at 16x input size. A generous 64x ceiling distinguishes
// linear construction from repeated suffix moves without a wall-clock budget.
unsigned long long cycles(const std::string& input, int repetitions) {
    ULONG64 start{}, end{};
    CHECK(QueryThreadCycleTime(GetCurrentThread(), &start));
    for (int i = 0; i < repetitions; ++i) {
        const auto result = replace(input, "\n", "\r\n");
        CHECK(result.size() == input.size() / 16 * 17);
        CHECK(result.ends_with("\r\n"));
    }
    CHECK(QueryThreadCycleTime(GetCurrentThread(), &end));
    return (end - start) / repetitions;
}
}

int main() {
    try {
        CHECK(replace("aaaaa", "aa", "b") == "bba");
        CHECK(replace("aaaaa", "aa", "bbb", 1) == "bbbaaa");
        CHECK(replace("aaa", "a", "aa") == "aaaaaa");
        CHECK(replace("abcabc", "abc", "") == "");
        CHECK(replace("abc", "a", "z", 0) == "abc");
        CHECK(replace("没有匹配", "abc", "z") == "没有匹配");
        CHECK(replace("中文\n末尾\n", "\n", "\r\n") == "中文\r\n末尾\r\n");
        CHECK(replace("a\r\nb\n", "\n", "\r\n") == "a\r\r\nb\r\n");
        CHECK(poke::frlg::project::text_from_bytes("\xef\xbb\xbf\r\na\rb\n") == "\na\nb\n");
        bool rejected = false;
        try { replace("text", "", "x"); }
        catch (const poke::Error& error) { rejected = error.code == "INVALID_ARGUMENT"; }
        CHECK(rejected);

        const auto directory = std::filesystem::temp_directory_path() / poke::wide(poke::uuid());
        const auto file = directory / L"读写.bin", copy = directory / L"副本.bin";
        using namespace poke::frlg::project;
        const std::string binary("a\0b\xff", 4);
        write_bytes(file, binary);
        {
            FileCache cache;
            CHECK(read_bytes(file) == binary);
            std::filesystem::copy_file(file, copy);
            cache_copied_file(file, copy);
            CHECK(read_bytes(copy) == binary);
            write_bytes(file, "updated");
            CHECK(read_bytes(file) == "updated");
            CHECK(read_bytes(copy) == binary);
        }
        write_bytes(file, "next request");
        { FileCache cache; CHECK(read_bytes(file) == "next request"); }
        std::filesystem::remove(file); std::filesystem::remove(copy); std::filesystem::remove(directory);
        CHECK(poke::frlg::project::trim(" \t$中文 = [1,2]\r\n") == "$中文 = [1,2]");
        CHECK(poke::frlg::project::trim("　中文 ") == "中文");
        CHECK(poke::frlg::project::trim("\x1c\t \n") == "");
        CHECK(poke::frlg::project::trim(" \t") == "");
        rejected = false;
        try { poke::frlg::project::trim("[\xff]"); }
        catch (const poke::Error& error) { rejected = error.code == "INVALID_ARGUMENT"; }
        CHECK(rejected);

        std::string small, large;
        for (int i = 0; i < 4096; ++i) small += "123456789012345\n";
        for (int i = 0; i < 16; ++i) large += small;
        std::vector<unsigned long long> smallSamples, largeSamples;
        for (int i = 0; i < 5; ++i) {
            smallSamples.push_back(cycles(small, 8));
            largeSamples.push_back(cycles(large, 1));
        }
        std::sort(smallSamples.begin(), smallSamples.end());
        std::sort(largeSamples.begin(), largeSamples.end());
        std::cout << "16x input CPU-cycle growth: " << double(largeSamples[2]) / smallSamples[2] << "x\n";
        CHECK(largeSamples[2] < smallSamples[2] * 64);
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n'; return 1;
    }
}

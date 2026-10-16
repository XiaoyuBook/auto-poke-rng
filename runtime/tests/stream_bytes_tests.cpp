#include "stream_bytes.hpp"
#include <algorithm>
#include <cstring>
#include <iostream>
#include <stdexcept>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)
// Count reads at a stream boundary without depending on wall-clock speed.
class CountedBuffer : public std::streambuf {
    const std::string& bytes_;
    size_t offset_ = 0;
    int_type underflow() override {
        ++reads;
        return offset_ == bytes_.size() ? traits_type::eof() : traits_type::to_int_type(bytes_[offset_]);
    }
    int_type uflow() override { const auto value = underflow(); if (!traits_type::eq_int_type(value, traits_type::eof())) ++offset_; return value; }
    std::streamsize xsgetn(char* output, std::streamsize size) override {
        ++reads;
        const auto count = std::min(size_t(size), bytes_.size() - offset_);
        std::memcpy(output, bytes_.data() + offset_, count); offset_ += count;
        return std::streamsize(count);
    }
public:
    size_t reads = 0;
    explicit CountedBuffer(const std::string& bytes) : bytes_(bytes) {}
};
int main() {
    try {
        for (const size_t length : {size_t(0), size_t(1), size_t(65535), size_t(65536), size_t(65537), size_t(1024 * 1024)}) {
            std::string bytes(length, '\0'); for (size_t i = 0; i < length; ++i) bytes[i] = char(i % 256);
            CountedBuffer buffer(bytes); std::istream input(&buffer);
            CHECK(poke::read_stream_bytes(input) == bytes);
            CHECK(poke::read_stream_bytes(input).empty());
            if (length >= 65536) {
                std::cout << length << " bytes: " << buffer.reads << " stream reads\n";
                CHECK(buffer.reads <= (length / 4096 + 1) * 2);
            }
        }
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

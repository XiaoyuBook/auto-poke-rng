#pragma once
#include <istream>
#include <string>

namespace poke {
inline std::string read_stream_bytes(std::istream& input) {
    std::string bytes;
    char block[64 * 1024];
    while (input) {
        input.read(block, sizeof(block));
        bytes.append(block, static_cast<size_t>(input.gcount()));
    }
    return bytes;
}
}

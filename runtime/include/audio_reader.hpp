#pragma once
#include "audio.hpp"
#include <optional>

namespace poke {
// Read-only consumer of the existing audio process. Each consumer has its own
// cursor; a corrupt later packet never commits a partially decoded batch.
class AudioReader {
    Json source_;
    uint64_t cursor_ = 0;
    std::unique_ptr<httplib::Client> client_;
    std::optional<httplib::Response> request(const std::string& mode, int max_blocks = 64);
    AudioRead decode(const Json& metadata, const std::string& pcm, size_t offset, uint64_t cursor) const;
public:
    explicit AudioReader(Json descriptor, uint64_t cursor = 0);
    std::optional<AudioRead> read(bool next = true);
    std::vector<AudioRead> read_many(int max_blocks = 64);
    uint64_t cursor() const { return cursor_; }
    bool batch() const;
    void stop();
};
Json audio_reader_command(const Json& params);
}

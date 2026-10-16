#pragma once
#include "frame_hub.hpp"

namespace poke {
// Existing consumers retain the protocol code/message; adapters that previously
// exposed ctypes.WinError can also preserve the underlying Windows diagnostic.
struct SharedFrameSystemError : Error {
    DWORD system_error;
    SharedFrameSystemError(DWORD value, const char* message) : Error("SHARED_MEMORY", message), system_error(value) {}
};
// Fixed little-endian v1 ABI. All access, including headers, holds the named mutex.
// Producer tries the mutex without waiting: a slow external reader cannot block capture.
struct SharedHeader {
    char magic[8]; uint32_t version, header_size, slot_count, payload_capacity;
    uint64_t latest_sequence, timestamp_ns;
    uint32_t width, height, stride, state;
    uint64_t reserved;
};
struct SlotHeader {
    uint64_t sequence, timestamp_ns;
    uint32_t payload_size, width, height, stride;
};
static_assert(sizeof(SharedHeader)==64 && sizeof(SlotHeader)==32);
class SharedFrames {
    Handle mapping_, mutex_;
    unsigned char* bytes_=nullptr;
    std::string mapping_name_, mutex_name_;
    uint32_t capacity_=0, slots_=0;
public:
    SharedFrames(const Frame& first);
    ~SharedFrames();
    void publish(const Frame& frame);
    Json descriptor() const;
};
// Read-only consumer of the existing ABI; each instance owns an independent
// cursor and returns a pixel copy before releasing the writer's mutex.
class SharedFrameReader {
    Handle mapping_,mutex_;
    const unsigned char* bytes_=nullptr;
    uint32_t capacity_=0,slots_=0;
    uint64_t cursor_=0;
    std::shared_ptr<const Frame> cached_;
public:
    explicit SharedFrameReader(const Json& descriptor);
    ~SharedFrameReader();
    SharedFrameReader(const SharedFrameReader&)=delete;
    SharedFrameReader& operator=(const SharedFrameReader&)=delete;
    FrameRead read(bool next_frame=false,int max_age_ms=1000);
    // Recheck mapping state/freshness each time. Reuse immutable pixels only
    // when sequence, timestamp and geometry still identify the same frame.
    FrameRead latest(int max_age_ms=1000) { cursor_=0; return read(false,max_age_ms); }
};
}

#pragma once
#include "common.hpp"
#include <stop_token>

namespace poke {
// Wait for cancellation and optionally another Win32 handle in the same wait.
// The callback is destroyed before the owned event, including an early stop.
class StopWait {
    Handle event_{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
public:
    StopWait() { if (!event_.get()) throw Error("INTERNAL", "Cannot create stop event"); }
    DWORD wait(std::stop_token stop, DWORD timeout = INFINITE, HANDLE other = nullptr) {
        std::stop_callback wake(stop, [this] { SetEvent(event_.get()); });
        const HANDLE handles[]{event_.get(), other};
        return WaitForMultipleObjects(other ? 2 : 1, handles, FALSE, timeout);
    }
};
}

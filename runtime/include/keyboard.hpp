#pragma once
#include "common.hpp"
#include <condition_variable>
#include <set>
#include <thread>

namespace poke {
// Product capture policy, independent of the Windows hook and its message pump.
class KeyboardState {
    std::set<int64_t> mapped_;
    std::set<int64_t> pressed_;
    bool enabled_ = true;
public:
    void set_keys(const std::set<int64_t>& keys) { mapped_ = keys; }
    void set_enabled(bool enabled) { enabled_ = enabled; if (!enabled) pressed_.clear(); }
    struct Transition { bool capture; Json event; };
    Transition transition(int code, uint32_t message, uint32_t vk, bool control);
    const std::set<int64_t>& pressed() const { return pressed_; }
};

class KeyboardService {
    Emit emit_;
    KeyboardState state_;
    std::mutex mutex_;
    std::condition_variable ready_;
    std::jthread thread_;
    DWORD thread_id_ = 0;
    bool initialized_ = false, running_ = false;
    std::string startup_error_;
    static thread_local KeyboardService* current_;
    static LRESULT CALLBACK callback(int code, WPARAM message, LPARAM data);
    void run();
    void stop();
public:
    explicit KeyboardService(Emit emit) : emit_(std::move(emit)) {}
    ~KeyboardService() { stop(); }
    Json command(const std::string& method, const Json& params);
};
}

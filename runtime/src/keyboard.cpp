#include "keyboard.hpp"

namespace poke {
KeyboardState::Transition KeyboardState::transition(int code, uint32_t message, uint32_t vk, bool control) {
    const bool down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
    const bool up = message == WM_KEYUP || message == WM_SYSKEYUP;
    const bool mapped = mapped_.contains(vk);
    if (code < 0 || (!down && !up) || (!mapped && vk != VK_ESCAPE && vk != VK_LCONTROL && vk != VK_RCONTROL && vk != VK_CONTROL)) return {false, nullptr};
    const bool capture = vk == VK_ESCAPE || (enabled_ && mapped);
    if (down ? !pressed_.insert(vk).second : !pressed_.erase(vk)) return {capture, nullptr};
    return {capture, capture ? Json{{"event", "key"}, {"vk", vk}, {"down", down}, {"control", control}} : Json(nullptr)};
}

thread_local KeyboardService* KeyboardService::current_ = nullptr;

LRESULT CALLBACK KeyboardService::callback(int code, WPARAM message, LPARAM data) {
    if (code < 0 || !current_) return CallNextHookEx(nullptr, code, message, data);
    const auto* event = reinterpret_cast<const KBDLLHOOKSTRUCT*>(data);
    KeyboardState::Transition result;
    {
        std::lock_guard lock(current_->mutex_);
        const bool control = (GetAsyncKeyState(VK_LCONTROL) & 0x8000) || (GetAsyncKeyState(VK_RCONTROL) & 0x8000) || (GetAsyncKeyState(VK_CONTROL) & 0x8000);
        result = current_->state_.transition(code, uint32_t(message), event->vkCode, control);
    }
    if (!result.event.is_null()) current_->emit_(result.event);
    return result.capture ? 1 : CallNextHookEx(nullptr, code, message, data);
}

void KeyboardService::run() {
    MSG message{};
    PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE);
    current_ = this;
    const auto hook = SetWindowsHookExW(WH_KEYBOARD_LL, callback, GetModuleHandleW(nullptr), 0);
    const auto error = hook ? 0 : GetLastError();
    {
        std::lock_guard lock(mutex_);
        thread_id_ = GetCurrentThreadId();
        running_ = hook != nullptr;
        if (!hook) startup_error_ = "无法启动 Windows 键盘捕获（" + std::to_string(error) + "）";
    }
    if (hook) emit_({{"event", "ready"}});
    else emit_({{"event", "error"}, {"message", startup_error_}});
    { std::lock_guard lock(mutex_); initialized_ = true; }
    ready_.notify_one();
    if (hook) {
        while (GetMessageW(&message, nullptr, 0, 0) > 0) {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        UnhookWindowsHookEx(hook);
    }
    current_ = nullptr;
    { std::lock_guard lock(mutex_); running_ = false; }
    emit_({{"event", "stopped"}});
}

void KeyboardService::stop() {
    DWORD id;
    { std::lock_guard lock(mutex_); id = thread_id_; }
    if (thread_.joinable()) {
        if (id) PostThreadMessageW(id, WM_QUIT, 0, 0);
        thread_.join();
    }
    std::lock_guard lock(mutex_);
    thread_id_ = 0;
    running_ = false;
}

Json KeyboardService::command(const std::string& method, const Json& params) {
    if (method == "keyboard.stop") { stop(); return Json::object(); }
    if (method == "keyboard.start") {
        { std::lock_guard lock(mutex_); if (running_) throw Error("BUSY", "Keyboard hook already running"); }
        const auto keys = params.value("keys", std::set<int64_t>{});
        const bool enabled = params.value("enabled", true);
        stop();
        {
            std::lock_guard lock(mutex_);
            state_ = KeyboardState{};
            state_.set_keys(keys);
            state_.set_enabled(enabled);
            initialized_ = false;
            startup_error_.clear();
        }
        thread_ = std::jthread([this] { run(); });
        std::unique_lock lock(mutex_);
        ready_.wait(lock, [this] { return initialized_; });
        if (!startup_error_.empty()) throw Error("KEYBOARD_FAILED", startup_error_);
        return Json::object();
    }
    std::lock_guard lock(mutex_);
    if (method == "keyboard.keys") state_.set_keys(params.value("keys", std::set<int64_t>{}));
    else if (method == "keyboard.enabled") state_.set_enabled(params.value("value", false));
    else throw Error("METHOD_NOT_FOUND", "Unknown keyboard method");
    return Json::object();
}
}

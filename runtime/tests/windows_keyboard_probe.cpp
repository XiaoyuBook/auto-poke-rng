// Test-only foreground window. Injection is restricted to F22/F23/F24/Esc/LControl
// and is refused unless this window still owns the real Windows foreground.
#include <windows.h>
#include <json.hpp>
#include <iostream>
#include <memory>
#include <mutex>
#include <queue>
#include <set>
#include <thread>

namespace {
using Json = nlohmann::json;
struct Inbox { std::mutex mutex; std::queue<Json> commands; HWND window = nullptr; };
std::shared_ptr<Inbox> inbox = std::make_shared<Inbox>();
HWND previous = nullptr;
std::set<BYTE> pressed;
void emit(const Json& value) { std::cout << value.dump() << std::endl; }
bool foreground(HWND window) { return GetForegroundWindow() == window; }
void close(HWND window) {
    for (const auto vk : pressed) keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
    pressed.clear();
    const bool restore = foreground(window);
    DestroyWindow(window);
    if (restore && previous) SetForegroundWindow(previous);
}
LRESULT CALLBACK window_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_CLOSE) { close(window); return 0; }
    if (message == WM_DESTROY) { PostQuitMessage(0); return 0; }
    if (message == WM_KEYDOWN || message == WM_KEYUP || message == WM_SYSKEYDOWN || message == WM_SYSKEYUP) {
        emit({{"event", "key"}, {"vk", wparam}, {"down", message == WM_KEYDOWN || message == WM_SYSKEYDOWN}});
        return 0;
    }
    if (message == WM_TIMER) {
        KillTimer(window, wparam);
        if (wparam == 1) {
            ShowWindow(window, SW_SHOW);
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            SetForegroundWindow(window);
            SetFocus(window);
            if (!foreground(window)) {
                POINT cursor{}; RECT bounds{};
                GetCursorPos(&cursor); GetWindowRect(window, &bounds);
                SetCursorPos((bounds.left + bounds.right) / 2, (bounds.top + bounds.bottom) / 2);
                mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
                SetCursorPos(cursor.x, cursor.y);
            }
            SetTimer(window, 2, 100, nullptr);
        } else emit({{"event", "ready"}, {"foreground", foreground(window)}, {"hwnd", reinterpret_cast<uintptr_t>(window)},
            {"foregroundHwnd", reinterpret_cast<uintptr_t>(GetForegroundWindow())}, {"visible", IsWindowVisible(window) != FALSE}});
        return 0;
    }
    if (message == WM_APP) {
        std::queue<Json> commands;
        { std::lock_guard lock(inbox->mutex); commands.swap(inbox->commands); }
        while (!commands.empty()) {
            const auto command = commands.front(); commands.pop();
            if (command.value("stop", false)) { close(window); return 0; }
            if (!foreground(window)) { emit({{"event", "error"}, {"message", "Probe lost OS foreground; input was not injected"}}); continue; }
            const int vk = command.value("vk", 0);
            if (vk != VK_F22 && vk != VK_F23 && vk != VK_F24 && vk != VK_ESCAPE && vk != VK_LCONTROL) {
                emit({{"event", "error"}, {"message", "Unexpected regression test key"}}); continue;
            }
            const bool down = command.value("down", false);
            if (down) pressed.insert(BYTE(vk)); else pressed.erase(BYTE(vk));
            keybd_event(BYTE(vk), 0, down ? 0 : KEYEVENTF_KEYUP, 0);
            emit({{"event", "sent"}, {"id", command.at("id")}, {"foreground", foreground(window)}});
        }
        return 0;
    }
    return DefWindowProcW(window, message, wparam, lparam);
}
}
int main() {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    previous = GetForegroundWindow();
    WNDCLASSW cls{};
    cls.lpfnWndProc = window_proc;
    cls.hInstance = GetModuleHandleW(nullptr);
    cls.lpszClassName = L"AutoPokeKeyboardRegression";
    cls.hCursor = LoadCursor(nullptr, IDC_ARROW);
    cls.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_WINDOW + 1);
    if (!RegisterClassW(&cls)) return 1;
    const auto window = CreateWindowExW(0, cls.lpszClassName, L"Auto Poke RNG keyboard regression",
        WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 380, 160, nullptr, nullptr, cls.hInstance, nullptr);
    if (!window) return 1;
    CreateWindowExW(0, L"STATIC", L"Independent foreground window\nF23 / F24 keyboard regression",
        WS_CHILD | WS_VISIBLE | SS_CENTER, 20, 30, 330, 60, window, nullptr, cls.hInstance, nullptr);
    inbox->window = window;
    // Node hides the console via STARTUPINFO; Windows applies that flag to the
    // first ShowWindow call. The readiness timer explicitly shows the test UI.
    ShowWindow(window, SW_SHOWNORMAL);
    auto reader = std::thread([queue = inbox] {
        auto push = [&](Json command) {
            std::lock_guard lock(queue->mutex);
            queue->commands.push(std::move(command));
            PostMessageW(queue->window, WM_APP, 0, 0);
        };
        std::string line;
        while (std::getline(std::cin, line)) {
            try { push(Json::parse(line)); }
            catch (...) { push({{"stop", true}}); return; }
        }
        push({{"stop", true}});
    });
    SetTimer(window, 1, 100, nullptr);
    MSG message{};
    while (GetMessageW(&message, nullptr, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    CancelSynchronousIo(reader.native_handle());
    reader.join();
    return 0;
}

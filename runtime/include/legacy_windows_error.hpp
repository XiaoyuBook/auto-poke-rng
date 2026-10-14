#pragma once
#include "ecs_text.hpp"

namespace poke {
// Match the existing ctypes.WinError boundary using the Windows message table.
// Generic native consumers keep their original protocol error code/message.
inline Error legacy_windows_error(DWORD code) {
    wchar_t buffer[2048]{};
    const auto length = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr,
        code, MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT), buffer, DWORD(std::size(buffer)), nullptr);
    const auto message = length ? ecs::encode_utf8(ecs::trim(ecs::codepoints(utf8(std::wstring(buffer, length))))) : "Windows error";
    const auto type = code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND ? "FileNotFoundError"
        : code == ERROR_ACCESS_DENIED ? "PermissionError" : "OSError";
    return Error(type, "[WinError " + std::to_string(code) + "] " + message);
}
}

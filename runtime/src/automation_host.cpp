#include "automation_host.hpp"
#include "automation_utilities.hpp"
#include "bdsp_dialog.hpp"
#include "shared_frames.hpp"
#include "ecs_value.hpp"
#include <wincrypt.h>
#include <opencv2/imgcodecs.hpp>
#include <atomic>
#include <condition_variable>
#include <map>
#include <thread>

namespace poke::automation {
namespace {
const Json& required(const Json& object, const std::string& key) {
    if (object.is_array()) throw Error("TypeError", "list indices must be integers or slices, not str");
    if (object.is_string()) throw Error("TypeError", "string indices must be integers, not 'str'");
    if (!object.is_object()) throw Error("TypeError", "'" + python_type(object) + "' object is not subscriptable");
    if (!object.contains(key)) throw Error("KeyError", ecs::repr(Json(key)));
    return object.at(key);
}
// Specialization of the existing script-host request transport for the BDSP
// request/error/stop contract. It owns no camera, controller or OCR model.
struct Session {
    std::istream& input;
    Emit emit;
    Json config;
    std::atomic<bool> cancelled = false;
    std::mutex mutex;
    std::condition_variable changed;
    uint64_t counter = 0;
    struct Reply { bool ready = false; Json response; };
    std::map<uint64_t, std::shared_ptr<Reply>> pending;
    Session(std::istream& input, Emit emit, Json config) : input(input), emit(std::move(emit)), config(std::move(config)) {}
    void check() const { if (cancelled) throw Error("Cancelled", "自动流程已停止"); }
    void stop() { { std::lock_guard lock(mutex); cancelled = true; } changed.notify_all(); }
    void listen() {
        std::string line;
        while (std::getline(input, line)) {
            try {
                const auto message = Json::parse(line);
                if (message.value("command", std::string()) == "stop") { stop(); continue; }
                if (!message.contains("id") || !message.at("id").is_number_unsigned()) continue;
                {
                    std::lock_guard lock(mutex);
                    const auto found = pending.find(message.at("id").get<uint64_t>());
                    if (found != pending.end()) { found->second->response = message; found->second->ready = true; }
                }
                changed.notify_all();
            } catch (const std::exception&) { stop(); }
        }
        stop();
    }
    Json request(const std::string& method, const Json& params) {
        check();
        auto reply = std::make_shared<Reply>(); uint64_t id;
        { std::lock_guard lock(mutex); id = ++counter; pending.emplace(id, reply); }
        try {
            emit({{"event", "request"}, {"id", id}, {"method", method}, {"params", params}});
            std::unique_lock lock(mutex);
            changed.wait(lock, [&] { return reply->ready || cancelled.load(); });
            pending.erase(id); check();
            const auto& response = reply->response;
            if (response.contains("error") && ecs::truth(response.at("error"))) throw Error("RuntimeError", ecs::python_string(response.at("error")));
            return response.value("result", Json(nullptr));
        } catch (...) { std::lock_guard lock(mutex); pending.erase(id); throw; }
    }
    void sleep(double seconds) {
        std::unique_lock lock(mutex);
        changed.wait_for(lock, std::chrono::duration<double>(std::max(0.0, seconds)), [&] { return cancelled.load(); });
        check();
    }
    cv::Mat frame() {
        check();
        try {
            SharedFrameReader reader(required(required(config, "video"), "sharedMemory"));
            auto value = reader.read(false, 500).frame;
            if (!value) throw Error("RuntimeError", "公共视频源没有可用的新画面");
            return value->bgr;
        } catch (const SharedFrameSystemError& error) {
            wchar_t buffer[2048]{};
            const auto length = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr,
                error.system_error, MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT), buffer, DWORD(std::size(buffer)), nullptr);
            const auto message = length ? ecs::encode_utf8(ecs::trim(ecs::codepoints(utf8(std::wstring(buffer, length))))) : "Windows error";
            const auto type = error.system_error == ERROR_FILE_NOT_FOUND || error.system_error == ERROR_PATH_NOT_FOUND ? "FileNotFoundError"
                : error.system_error == ERROR_ACCESS_DENIED ? "PermissionError" : "OSError";
            throw Error(type, "[WinError " + std::to_string(error.system_error) + "] " + message);
        }
    }
    Json ocr(const cv::Mat& image, const std::string& field) {
        std::vector<unsigned char> png;
        if (!cv::imencode(".png", image, png)) throw Error("RuntimeError", "OCR 图像编码失败");
        DWORD length = 0;
        constexpr DWORD flags = CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF;
        if (!CryptBinaryToStringA(png.data(), DWORD(png.size()), flags, nullptr, &length)) throw Error("RuntimeError", "OCR 图像编码失败");
        std::string encoded(length, '\0');
        if (!CryptBinaryToStringA(png.data(), DWORD(png.size()), flags, encoded.data(), &length)) throw Error("RuntimeError", "OCR 图像编码失败");
        if (!encoded.empty() && encoded.back() == '\0') encoded.pop_back();
        return request("ocr", {{"imageBase64", encoded}, {"operation", "text"}, {"field", field}});
    }
    void calibrate() {
        emit({{"event", "ready"}});
        DialogIo io;
        io.capture = [&] { return frame(); };
        io.read = [&](const cv::Mat& image) { return required(ocr(image, "shiny_dialog"), "text"); };
        io.second_read = [&](const cv::Mat& image) { return required(ocr(image, "starter_battle"), "text"); };
        io.monotonic = monotonic_seconds;
        io.sleep = [&](double seconds) { sleep(seconds); };
        io.stopped = [&] { return cancelled.load(); };
        emit({{"event", "result"}, {"result", calibrate_dialog(required(config, "species").get<int>(), io)}});
    }
};
}
void run_host(std::istream& input, const Emit& emit, const Json& config) {
    if (config.value("command", std::string()) != "calibrate") { run_utility_host(input, emit, config); return; }
    auto session = std::make_shared<Session>(input, emit, config);
    std::thread([session] { session->listen(); }).detach();
    try { session->calibrate(); }
    catch (const std::exception& error) { emit({{"event", "done"}, {"status", session->cancelled ? "stopped" : "failed"}, {"message", error.what()}}); }
    session->stop();
}
}

#include "automation_host.hpp"
#include "automation_utilities.hpp"
#include "bdsp_dialog.hpp"
#include "bdsp_capture.hpp"
#include "bdsp_tid.hpp"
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
    HostServices services;
    std::atomic<bool> cancelled = false;
    std::stop_source cancellation;
    std::string stop_reason = "用户停止";
    std::unique_ptr<TidRunner> tid;
    std::mutex mutex;
    std::condition_variable changed;
    uint64_t counter = 0;
    struct Reply { bool ready = false; Json response; };
    std::map<uint64_t, std::shared_ptr<Reply>> pending;
    Session(std::istream& input, Emit emit, Json config, HostServices services)
        : input(input), emit(std::move(emit)), config(std::move(config)), services(std::move(services)) {}
    double clock() const { return services.monotonic ? services.monotonic() : monotonic_seconds(); }
    double wall() const { return services.wall_time ? services.wall_time() : wall_time(); }
    std::optional<std::string> cancellation_reason() {
        std::lock_guard lock(mutex); return cancelled ? std::optional<std::string>(stop_reason) : std::nullopt;
    }
    void check() {
        if (cancelled) { if (tid) tid->should_stop(); throw Error("Cancelled", "自动流程已停止"); }
    }
    void stop(const std::string& reason = "用户停止") {
        { std::lock_guard lock(mutex); if (!cancelled) stop_reason = reason; cancelled = true; }
        cancellation.request_stop(); changed.notify_all();
    }
    void listen() {
        std::string line;
        while (std::getline(input, line)) {
            try {
                const auto message = Json::parse(line);
                if (message.value("command", std::string()) == "stop") {
                    const auto reason = message.value("reason", Json(nullptr)); stop(ecs::truth(reason) ? ecs::python_string(reason) : "用户停止"); continue;
                }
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
            pending.erase(id); lock.unlock(); check();
            const auto& response = reply->response;
            if (response.contains("error") && ecs::truth(response.at("error"))) throw Error("RuntimeError", ecs::python_string(response.at("error")));
            return response.value("result", Json(nullptr));
        } catch (...) { std::lock_guard lock(mutex); pending.erase(id); throw; }
    }
    void sleep(double seconds) {
        if (services.sleep) { services.sleep(seconds); check(); return; }
        std::unique_lock lock(mutex);
        changed.wait_for(lock, std::chrono::duration<double>(std::max(0.0, seconds)), [&] { return cancelled.load(); });
        lock.unlock();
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
        Json params = {{"imageBase64", encoded}, {"operation", "text"}};
        if (!field.empty()) params["field"] = field;
        return request("ocr", params);
    }
    void calibrate() {
        emit({{"event", "ready"}});
        DialogIo io;
        io.capture = [&] { return frame(); };
        io.read = [&](const cv::Mat& image) { return required(ocr(image, "shiny_dialog"), "text"); };
        io.second_read = [&](const cv::Mat& image) { return required(ocr(image, "starter_battle"), "text"); };
        io.monotonic = [&] { return clock(); };
        io.sleep = [&](double seconds) { sleep(seconds); };
        io.stopped = [&] { return cancelled.load(); };
        emit({{"event", "result"}, {"result", calibrate_dialog(required(config, "species").get<int>(), io)}});
    }
    static double wall_time() {
        FILETIME value; GetSystemTimeAsFileTime(&value);
        const auto ticks = (uint64_t(value.dwHighDateTime) << 32) | value.dwLowDateTime;
        const auto ns = (ticks - 116444736000000000ULL) * 100;
        return ns % 1'000'000'000 == 0 ? static_cast<double>(ns / 1'000'000'000) : static_cast<double>(ns) / 1e9;
    }
    Json capture(const Json& previous = nullptr, bool tid_mode = false, bool exit_scene = false) {
        std::unique_ptr<SharedFrameReader> reader;
        CaptureIo io;
        io.emit = emit;
        io.identifier = [] {
            std::string result;
            for (const char c : uuid()) if (c != '{' && c != '}' && c != '-') result += c >= 'A' && c <= 'F' ? char(c - 'A' + 'a') : c;
            return result;
        };
        if (services.capture_id) io.identifier = services.capture_id;
        io.check = [&] { check(); };
        io.open = [&] { reader = std::make_unique<SharedFrameReader>(required(required(config, "video"), "sharedMemory")); };
        io.close = [&] { reader.reset(); };
        io.read = [&] { return reader->read(true, 250); };
        if (services.frame_open) io.open = services.frame_open;
        if (services.frame_close) io.close = services.frame_close;
        if (services.frame_read) io.read = services.frame_read;
        io.monotonic = [&] { return clock(); };
        io.perf_counter = [] { const auto ns = now_ns(); return ns % 1'000'000'000 == 0 ? double(ns / 1'000'000'000) : double(ns) / 1e9; };
        if (services.perf_counter) io.perf_counter = services.perf_counter;
        io.wall_time = [&] { return wall(); }; io.sleep = [&](double seconds) { sleep(seconds); }; io.stop = cancellation.get_token();
        try { return capture_seed(config, previous, tid_mode, exit_scene, io); }
        catch (const SharedFrameSystemError& error) {
            wchar_t buffer[2048]{};
            const auto length = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr,
                error.system_error, MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT), buffer, DWORD(std::size(buffer)), nullptr);
            const auto message = length ? ecs::encode_utf8(ecs::trim(ecs::codepoints(utf8(std::wstring(buffer, length))))) : "Windows error";
            const auto type = error.system_error == ERROR_FILE_NOT_FOUND || error.system_error == ERROR_PATH_NOT_FOUND ? "FileNotFoundError"
                : error.system_error == ERROR_ACCESS_DENIED ? "PermissionError" : "OSError";
            throw Error(type, "[WinError " + std::to_string(error.system_error) + "] " + message);
        } catch (const Error& error) {
            if (error.code.starts_with("FRAME_")) throw Error("RuntimeError", error.what());
            throw;
        }
    }
    bool recover_zoom() {
        DialogIo io; io.capture = [&] { return frame(); };
        io.read = [&](const cv::Mat& image) { return required(ocr(image, ""), "text"); };
        io.monotonic = [&] { return clock(); }; io.sleep = [&](double seconds) { sleep(seconds); }; io.stopped = [&] { return cancelled.load(); };
        return recover_zoom_overlay(io, [&](const std::string& text, const std::string& name) { request("script", {{"text", text}, {"name", name}, {"scriptId", nullptr}}); });
    }
    void run_tid() {
        TidIo io;
        io.capture = [&] { return capture(nullptr, true); };
        io.script = [&](const std::string& text, const std::string& name) { request("script", {{"text", text}, {"name", name}, {"scriptId", nullptr}}); };
        io.zoom = [&] { return recover_zoom(); };
        io.monotonic = [&] { return clock(); }; io.wall_time = [&] { return wall(); }; io.sleep = [&](double seconds) { sleep(seconds); };
        io.log = [&](const std::string& message) { emit({{"event", "log"}, {"message", message}}); };
        io.progress = [&](const Json& value) { emit({{"event", "progress"}, {"progress", value}, {"clock", clock()}, {"wall", wall()}}); };
        io.external_stop = [&] { return cancellation_reason(); };
        tid = std::make_unique<TidRunner>(config, io);
        emit({{"event", "ready"}});
        while (!cancelled) {
            const auto& progress = tid->run();
            if (progress.at("phase") == "已完成" || progress.at("phase") == "失败") {
                emit({{"event", "done"}, {"status", progress.at("phase") == "失败" ? "failed" : "completed"}, {"message", progress.at("log_message")}}); return;
            }
        }
        check();
    }
};
}
void run_host(std::istream& input, const Emit& emit, const Json& config, HostServices services) {
    const auto command = config.value("command", std::string());
    if (command == "tid-preview" || command == "delay-estimate" ||
        (command != "calibrate" && config.value("kind", std::string()) != "tid")) { run_utility_host(input, emit, config); return; }
    auto session = std::make_shared<Session>(input, emit, config, std::move(services));
    std::thread([session] { session->listen(); }).detach();
    try { if (command == "calibrate") session->calibrate(); else session->run_tid(); }
    catch (const std::exception& error) { emit({{"event", "done"}, {"status", session->cancelled ? "stopped" : "failed"}, {"message", error.what()}}); }
    session->stop();
}
}

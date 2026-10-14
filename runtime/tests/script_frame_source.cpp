// Test-only publisher. Both frozen Python and native hosts consume the same
// pixels through production PKFRAME1 shared memory; no OCR is stubbed.
#include "shared_frames.hpp"
#include <opencv2/imgcodecs.hpp>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <thread>

int main() {
    using namespace poke;
    std::mutex mutex;
    std::unique_ptr<SharedFrames> shared;
    Frame frame;
    bool paused = false;
    Handle held;
    std::jthread publisher([&](std::stop_token stop) {
        while (!stop.stop_requested()) {
            { std::lock_guard lock(mutex); if (shared && !paused) { frame.timestamp_ns = now_ns(); shared->publish(frame); } }
            std::this_thread::sleep_for(20ms);
        }
    });
    std::cout << Json({{"event", "runtime.ready"}, {"role", "script-frame-source"}, {"protocol", 1}}).dump() << std::endl;
    std::string line;
    while (std::getline(std::cin, line)) {
        Json id;
        try {
            const auto request = Json::parse(line); id = request.at("id");
            const auto method = request.at("method").get<std::string>();
            const auto params = request.value("params", Json::object());
            std::lock_guard lock(mutex);
            Json result = Json::object();
            if (method == "start") {
                if (held.get()) { ReleaseMutex(held.get()); held.reset(); }
                std::ifstream file(std::filesystem::path(wide(params.at("path"))), std::ios::binary);
                const std::vector<unsigned char> bytes((std::istreambuf_iterator<char>(file)), {});
                frame.bgr = cv::imdecode(bytes, cv::IMREAD_COLOR);
                if (frame.bgr.empty()) throw std::runtime_error("Invalid fixed frame");
                frame.sequence = 1; frame.timestamp_ns = now_ns(); frame.session = uuid();
                shared = std::make_unique<SharedFrames>(frame); shared->publish(frame); paused = false;
                result = {{"sharedMemory", shared->descriptor()}, {"status", "connected"}, {"session", "fixed-video"}, {"width", frame.bgr.cols}, {"height", frame.bgr.rows}};
            } else if (method == "image") {
                std::ifstream file(std::filesystem::path(wide(params.at("path"))), std::ios::binary);
                const std::vector<unsigned char> bytes((std::istreambuf_iterator<char>(file)), {});
                const auto image = cv::imdecode(bytes, cv::IMREAD_COLOR);
                if (!shared || image.empty() || image.size() != frame.bgr.size()) throw std::runtime_error("Fixture frame size changed");
                frame.bgr = image; ++frame.sequence; frame.timestamp_ns = now_ns(); shared->publish(frame);
            } else if (method == "hold") {
                held.reset(OpenMutexW(SYNCHRONIZE | MUTEX_MODIFY_STATE, FALSE, wide(shared->descriptor().at("mutex")).c_str()));
                if (!held.get() || WaitForSingleObject(held.get(), 1000) != WAIT_OBJECT_0) throw std::runtime_error("Cannot hold fixture mapping mutex");
            } else if (method == "release") {
                if (held.get()) { ReleaseMutex(held.get()); held.reset(); }
            } else if (method == "stale") {
                paused = true; frame.timestamp_ns = now_ns() - 5'000'000'000ULL; shared->publish(frame);
            } else if (method == "stop") shared.reset();
            else if (method == "shutdown") {
                std::cout << Json({{"id", id}, {"ok", true}, {"result", result}}).dump() << std::endl; break;
            } else throw std::runtime_error("Unknown fixture method");
            std::cout << Json({{"id", id}, {"ok", true}, {"result", result}}).dump() << std::endl;
        } catch (const std::exception& error) {
            std::cout << Json({{"id", id}, {"ok", false}, {"error", {{"message", error.what()}}}}).dump() << std::endl;
        }
    }
    publisher.request_stop(); publisher.join();
    if (held.get()) ReleaseMutex(held.get());
}

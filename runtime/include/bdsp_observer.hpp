#pragma once
#include "common.hpp"
#include <atomic>
#include <condition_variable>
#include <optional>
#include <thread>

namespace poke::automation {
struct ObserverIo {
    std::function<Json()> read;
    std::function<bool()> cancelled;
    std::function<double()> monotonic;
    std::function<void(double)> wait;
};
class StarterObserver {
    ObserverIo io_;
    std::atomic<bool> stopped_=false;
    std::atomic<bool> finished_=false;
    mutable std::mutex mutex_;
    std::condition_variable changed_;
    std::thread thread_;
    std::optional<std::string> text_;
    double observed_at_=0;
    std::exception_ptr error_;
    bool enabled_=true;
    uint64_t generation_=0;
    bool cancelled() const;
    void wait(double seconds);
public:
    explicit StarterObserver(ObserverIo io):io_(std::move(io)){}
    ~StarterObserver();
    void start();
    void run();
    // Closing never waits before a time-critical controller press. The owner
    // joins after it has cancelled any outstanding service requests.
    void close();
    void join();
    bool finished()const{return finished_.load();}
    void set_enabled(bool enabled);
    std::optional<std::string> latest() const;
    Json snapshot() const;
};
}

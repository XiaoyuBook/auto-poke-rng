#pragma once
#include "bdsp_dialog.hpp"
#include <condition_variable>
#include <thread>

namespace poke::automation {
// The task interface is the thread/scheduler boundary; monitoring and OCR
// timing remain the same code in production and deterministic replay.
struct ShinyScript {
    virtual ~ShinyScript() = default;
    virtual void start() = 0;
    virtual bool done() const = 0;
    virtual bool failed() const = 0;
    virtual void rethrow() const = 0;
    virtual bool wait(double seconds) = 0;
    virtual bool join(double seconds) = 0;
    virtual void join() = 0;
};
class AsyncShinyScript final : public ShinyScript {
    std::function<void()> action_;
    std::function<void(bool)> completed_;
    mutable std::mutex mutex_;
    std::condition_variable changed_;
    std::exception_ptr error_;
    bool done_ = false;
    std::thread thread_;
public:
    AsyncShinyScript(std::function<void()> action, std::function<void(bool)> completed);
    // Owner first cancels its outstanding I/O, then joins every retained task.
    ~AsyncShinyScript();
    void start() override;
    bool done() const override;
    bool failed() const override;
    void rethrow() const override;
    bool wait(double seconds) override;
    bool join(double seconds) override;
    void join() override;
};
struct ShinyIo {
    DialogIo dialog;
    Emit emit;
    std::function<void()> check, stop_script;
    std::function<bool(double)> battle_wait;
};
Json monitor_shiny(int species, double threshold, const std::string& script_id, ShinyScript& script, const ShinyIo& io);
}

#include "frlg_audio_observer.hpp"
#include <atomic>
#include <condition_variable>
#include <iostream>
#include <thread>

using namespace poke;
using namespace poke::frlg_audio;
namespace {
void check(bool condition, const char* message) { if (!condition) throw std::runtime_error(message); }
template<class Predicate> void until(Predicate predicate, const char* message) {
    const auto deadline = Clock::now() + 2s;
    while (!predicate() && Clock::now() < deadline) std::this_thread::sleep_for(5ms);
    check(predicate(), message);
}
ScriptSources sources() { return {{"lib/17_获取_野生目标.ecs", {"FUNC 甜甜香气(): INT", "A", "WAIT 10000",
    "$name = 识别抓捕对象名称优先OCR(85)", "$shiny = CheckCaptureShiny(25, 85)", "IF $shiny == 1", "    RETURN -1", "ENDIF", "A", "RETURN 1", "ENDFUNC"}}}; }
ecs::ExecutionPoint point(int line, std::optional<int64_t> duration = {}) {
    ecs::ExecutionPoint value; value.location = {"lib/17_获取_野生目标.ecs", line, 1}; value.duration_ms = duration; return value;
}
struct Logs {
    std::mutex mutex; std::vector<std::string> lines;
    void add(const std::string& line) { std::lock_guard lock(mutex); lines.push_back(line); }
    bool contains(const std::string& text) { std::lock_guard lock(mutex); for (const auto& line : lines) if (line.find(text) != std::string::npos) return true; return false; }
};
std::vector<AudioRead> packets(const Pcm& reference) {
    const size_t rate = reference.rate, channels = reference.channels;
    std::vector<float> pcm(rate * 2 * channels);
    std::copy(reference.samples.begin(), reference.samples.end(), pcm.begin() + rate * channels);
    std::vector<AudioRead> values;
    for (size_t at = 0; at < rate * 2; at += rate / 100) {
        auto block = std::make_shared<AudioBlock>(); block->sample_rate = static_cast<uint32_t>(rate); block->channels = static_cast<uint32_t>(channels);
        block->timestamp_ns = block->received_ns = 1'000'000'000ULL + at * 1'000'000'000ULL / rate;
        block->samples.assign(pcm.begin() + at * channels, pcm.begin() + (at + rate / 100) * channels); values.push_back({block, 0});
    }
    return values;
}
}
int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const auto assets = std::filesystem::path(wide(argv[1]));
        const auto reference = load_reference(assets / L"shiny-effect-original.wav"); check(reference.has_value(), "reference missing");
        const auto blocks = packets(*reference);
        // The background deadline must fire during a long OCR call without a
        // new source trace, and returning to the same WAIT must not restart it.
        {
            std::atomic<uint64_t> now = 1'000'000'000; Logs logs;
            AudioObserverOptions options; options.now = [&] { return now.load(); };
            options.read = [](bool) { std::this_thread::sleep_for(5ms); return std::vector<AudioRead>{}; };
            AudioDiagnostic observer(sources(), {}, assets, [&](const auto& value) { logs.add(value); }, options);
            observer.observe(point(3, 10000)); now = 14'800'000'000;
            until([&] { return logs.contains("截止=时长上限"); }, "background did not expire window");
            observer.observe(point(3, 10000)); check(observer.state().at("number") == 1, "resumed WAIT restarted window");
            check(logs.contains("window_seconds=13.000"), "deadline cutoff drift"); observer.close();
        }
        // A deliberately slow report cannot hold the collector's mutex or
        // prevent it from draining additional immutable PCM packets.
        {
            std::atomic<uint64_t> now = 1'000'000'000; std::atomic<int> reads = 0;
            std::atomic<bool> analyzing = false, release = false, feed = false; Logs logs;
            AudioObserverOptions options; options.now = [&] { return now.load(); };
            options.read = [&](bool latest) {
                if (latest) return std::vector<AudioRead>{};
                ++reads; std::this_thread::sleep_for(5ms);
                return feed.exchange(false) ? std::vector<AudioRead>{blocks[0]} : std::vector<AudioRead>{};
            };
            AudioDiagnostic observer(sources(), {}, assets, [&](const auto& value) {
                if (value.find("窗口=1") != std::string::npos) { analyzing = true; const auto deadline = Clock::now() + 1500ms; while (!release && Clock::now() < deadline) std::this_thread::sleep_for(2ms); }
                logs.add(value);
            }, options);
            observer.observe(point(3, 10000)); now = 14'800'000'000;
            until([&] { return analyzing.load(); }, "report did not start");
            feed = true; until([&] { return observer.state().at("buffered") == 1; }, "report blocked PCM collection");
            observer.observe(point(4)); release = true; observer.close();
            const auto stopped = reads.load(); std::this_thread::sleep_for(15ms); check(reads == stopped, "collector survived close");
        }
        // Continue collecting the final packets within the old 250ms grace;
        // the end timestamp stays at the pre-A/early-return cutoff.
        {
            std::atomic<uint64_t> now = 1'000'000'000; std::atomic<int> reads = 0; std::atomic<bool> tail = false; Logs logs;
            AudioObserverOptions options; options.now = [&] { return now.load(); };
            options.read = [&](bool latest) {
                if (latest) return std::vector<AudioRead>{};
                if (++reads == 1) return std::vector<AudioRead>(blocks.begin(), blocks.end() - 10);
                std::this_thread::sleep_for(5ms);
                return tail.exchange(false) ? std::vector<AudioRead>(blocks.end() - 10, blocks.end()) : std::vector<AudioRead>{};
            };
            AudioDiagnostic observer(sources(), {}, assets, [&](const auto& value) { logs.add(value); }, options);
            until([&] { return observer.state().at("buffered") == 190; }, "initial audio not drained");
            observer.observe(point(3, 10000)); now = 3'000'000'000; observer.observe(point(7));
            std::thread closing([&] { observer.close(); });
            try { until([&] { return observer.state().at("closing") == true; }, "close did not enter grace"); tail = true; }
            catch (...) { tail = true; closing.join(); throw; }
            closing.join();
            check(logs.contains("检出闪光音效候选"), "tail was lost during close");
            check(logs.contains("end_qpc_ns=3000000000"), "grace changed cutoff");
            check(logs.contains("tail_gap_seconds=0.000"), "tail incomplete");
        }
        // Bound each independent reader by elapsed history, packet count and
        // PCM bytes, including formats wider than the reference WAVs.
        for (const std::string bound : {"packets", "bytes", "time"}) {
            std::vector<AudioRead> feed;
            const int count = bound == "bytes" ? 40 : 4000;
            for (int i = 0; i < count; ++i) {
                auto block = std::make_shared<AudioBlock>(); block->sample_rate = 384000; block->channels = bound == "bytes" ? 32 : 1;
                block->timestamp_ns = 1'000'000'000ULL + uint64_t(i) * (bound == "time" ? 10'000'000ULL : 1000ULL);
                block->samples.resize(bound == "bytes" ? 3840 * 32 : 1); feed.push_back({block, 0});
            }
            std::atomic<bool> sent = false; AudioObserverOptions options;
            options.read = [&](bool latest) {
                if (!latest && !sent.exchange(true)) return feed;
                std::this_thread::sleep_for(5ms); return std::vector<AudioRead>{};
            };
            AudioDiagnostic observer(sources(), {}, assets, [](const auto&) {}, options);
            until([&] { return observer.state().at("buffered") != 0; }, "bounded history not received");
            const auto state = observer.state();
            check(state.at("bytes").get<size_t>() <= 16 * 1024 * 1024, "audio byte cap exceeded");
            check(state.at("buffered") == (bound == "packets" ? 3200 : bound == "time" ? 1601 : 34), "audio history eviction differs");
            observer.close();
        }
        // The shared read-only input can fail independently of the script.
        {
            std::atomic<uint64_t> now = 1'000'000'000; Logs logs;
            AudioObserverOptions options; options.now = [&] { return now.load(); };
            options.read = [](bool) -> std::vector<AudioRead> { throw std::runtime_error("session changed"); };
            AudioDiagnostic observer(sources(), {}, assets, [&](const auto& value) { logs.add(value); }, options);
            observer.observe(point(3, 10000)); now = 14'800'000'000;
            until([&] { return logs.contains("reason=音频读取失败或会话已变化"); }, "source failure did not report unknown"); observer.close();
        }
        std::cout << "FRLG audio deadline, independent collection, grace cutoff and shutdown: passed\n";
        return 0;
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

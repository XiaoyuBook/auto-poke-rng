#include "frlg_audio_observer.hpp"
#include "audio_reader.hpp"
#include "ecs_value.hpp"
#include <algorithm>
#include <charconv>
#include <fstream>

namespace poke::frlg_audio {
namespace {
int64_t end_of(const AudioRead& read) { const auto& b = *read.block; return static_cast<int64_t>(b.timestamp_ns) + static_cast<int64_t>(b.samples.size() / b.channels) * 1'000'000'000LL / b.sample_rate; }
struct Job {
    int number; std::string name; int64_t start, end; std::string reason, cutoff; int window_ms; double ready;
    Json json() const { return Json::array({number, name, start, end, reason.empty() ? Json(nullptr) : Json(reason), cutoff, window_ms, ready}); }
};
struct Active { int number; Gate gate; int64_t start; };
class Windows {
public:
    std::vector<Gate> gates;
    std::optional<Active> active;
    std::optional<std::pair<std::string, int>> start_location;
    int number = 0;
    std::deque<Job> jobs;
    explicit Windows(const ScriptSources& sources) : gates(encounter_gates(sources)) {}
    void finish(int64_t now, double monotonic, const std::string& reason = {}, std::string cutoff = "脚本结束") {
        if (!active) return;
        const auto value = *active; active.reset();
        const auto deadline = value.start + int64_t(value.gate.window_ms) * 1'000'000;
        if (now >= deadline) cutoff = "时长上限";
        jobs.push_back({value.number, value.gate.name, value.start, std::min(now, deadline), reason, std::move(cutoff), value.gate.window_ms, monotonic + .25});
    }
    void expire(int64_t now, double monotonic) { if (active && now >= active->start + int64_t(active->gate.window_ms) * 1'000'000) finish(now, monotonic, {}, "时长上限"); }
    void observe(const ecs::ExecutionPoint& point, int64_t now, double monotonic) {
        const auto location = std::pair{point.location.source, point.location.line};
        if (start_location != location) start_location.reset();
        if (active && point.location.source == active->gate.source) {
            if (point.location.line == active->gate.end) finish(now, monotonic, {}, "我方入场A前");
            else if (std::find(active->gate.returns.begin(), active->gate.returns.end(), point.location.line) != active->gate.returns.end()) finish(now, monotonic, {}, "遭遇函数提前返回");
        }
        const auto gate = std::find_if(gates.begin(), gates.end(), [&](const Gate& value) { return value.source == location.first && value.start == location.second; });
        if (gate != gates.end() && point.duration_ms == gate->wait_ms && start_location != location) {
            if (active) return;
            ++number; start_location = location; active = Active{number, *gate, now};
        }
    }
    Json state() const {
        Json queue = Json::array(); for (const auto& job : jobs) queue.push_back(job.json());
        return {{"number", number}, {"start_location", start_location ? Json::array({start_location->first, start_location->second}) : Json(nullptr)},
            {"active", active ? Json::array({active->number, active->gate.json(), active->start}) : Json(nullptr)}, {"jobs", queue}};
    }
};
std::string fixed(double value, int digits = 3) {
    char buffer[512]; const auto result = std::to_chars(buffer, buffer + sizeof(buffer), value, std::chars_format::fixed, digits);
    if (result.ec != std::errc()) throw std::runtime_error("Cannot format audio interval"); return std::string(buffer, result.ptr);
}
std::string general(double value) {
    char buffer[512]; const auto result = std::to_chars(buffer, buffer + sizeof(buffer), value, std::chars_format::general, 6);
    if (result.ec != std::errc()) throw std::runtime_error("Cannot format audio window"); return std::string(buffer, result.ptr);
}
std::string report(const Job& job, const std::vector<AudioRead>& blocks, const std::optional<Pcm>& reference,
    const std::optional<Pcm>& comparison, const std::string& failure, bool batch) {
    auto result = evaluate_window(blocks, job.start, job.end, reference, job.reason.empty() ? failure : job.reason, comparison);
    const auto duration = double(job.end - job.start) / 1e9, shortfall = std::max(0., double(job.window_ms) / 1000 - duration);
    if (shortfall > .15 && result.at("result") == "not_detected") result.update({{"result", "unknown"}, {"reason", "提前截止，未覆盖计划音频窗口"}});
    const std::map<std::string, std::string> labels{{"unknown", "无法判定"}, {"candidate", "检出闪光音效候选"}, {"not_detected", "未检出闪光音效"}};
    std::vector<std::string> fields{"窗口=" + std::to_string(job.number), "遭遇=" + job.name, "截止=" + job.cutoff, labels.at(result.at("result").get<std::string>()),
        "threshold=0.85", "planned_seconds=" + general(double(job.window_ms) / 1000), "shortfall_seconds=" + fixed(shortfall),
        "start_qpc_ns=" + std::to_string(job.start), "end_qpc_ns=" + std::to_string(job.end), "window_seconds=" + fixed(duration)};
    std::vector<AudioRead> relevant;
    for (const auto& block : blocks) if (static_cast<int64_t>(block.block->timestamp_ns) < job.end && end_of(block) > job.start) relevant.push_back(block);
    fields.push_back("packet_count=" + std::to_string(relevant.size()));
    if (!relevant.empty()) {
        const auto& first = *relevant[0].block; uint64_t skipped = 0, discontinuities = 0, timestamp_errors = 0;
        for (const auto& block : relevant) { skipped += block.skipped; discontinuities += block.block->discontinuity; timestamp_errors += block.block->timestamp_error; }
        fields.insert(fields.end(), {"first_packet_qpc_ns=" + std::to_string(first.timestamp_ns), "last_packet_end_qpc_ns=" + std::to_string(end_of(relevant.back())),
            "sample_rate=" + std::to_string(first.sample_rate), "channels=" + std::to_string(first.channels), "skipped_packets=" + std::to_string(skipped),
            "discontinuities=" + std::to_string(discontinuities), "timestamp_errors=" + std::to_string(timestamp_errors), "tail_gap_seconds=" + fixed(std::max(0., double(job.end - end_of(relevant.back())) / 1e9))});
    }
    fields.push_back(std::string("reader_mode=") + (batch ? "batch" : "single"));
    // JSON maps are sorted; the public legacy log uses insertion order.
    for (const auto key : {"seconds", "peak", "score", "offset_seconds", "enhanced_score", "enhanced_offset_seconds", "reason"})
        if (result.contains(key)) fields.push_back(std::string(key) + "=" + ecs::python_string(result.at(key)));
    std::string message = "【音频判闪·实验】";
    for (size_t i = 0; i < fields.size(); ++i) { if (i) message += "；"; message += fields[i]; }
    return message;
}
std::vector<AudioRead> fixture_blocks(const Json& value, const std::filesystem::path& root) {
    if (value.is_null()) return {};
    const auto file = root / wide(value.at("blob").get<std::string>());
    std::ifstream stream(file, std::ios::binary | std::ios::ate); if (!stream) throw Error("FILE_NOT_FOUND", "Cannot read audio trace PCM");
    const auto size = stream.tellg(); if (size < 0 || size > 64 * 1024 * 1024 || size % 4) throw Error("INVALID_ARGUMENT", "Invalid audio trace PCM");
    std::vector<float> samples(static_cast<size_t>(size) / 4); stream.seekg(0); stream.read(reinterpret_cast<char*>(samples.data()), size);
    const size_t rate = value.at("sample_rate"), channels = value.at("channels"), frames = samples.size() / channels;
    std::vector<AudioRead> result;
    for (size_t at = 0; at < frames; at += rate / 100) {
        auto block = std::make_shared<AudioBlock>(); block->sample_rate = static_cast<uint32_t>(rate); block->channels = static_cast<uint32_t>(channels);
        block->session = "one"; block->sequence = result.size() + 1; block->timestamp_ns = block->received_ns = 1'000'000'000ULL + at * 1'000'000'000ULL / rate;
        block->samples.assign(samples.begin() + at * channels, samples.begin() + std::min(frames, at + rate / 100) * channels); result.push_back({block, 0});
    }
    return result;
}
}
struct AudioDiagnostic::Impl {
    Windows windows;
    AudioObserverOptions options;
    std::function<void(const std::string&)> output;
    std::optional<Pcm> reference, comparison;
    std::shared_ptr<AudioReader> reader;
    bool batch = false;
    mutable std::mutex mutex;
    std::condition_variable wake, reporter_finished;
    std::deque<AudioRead> blocks;
    size_t bytes = 0;
    std::string failure;
    bool stopping = false, closing = false, reported = false, closed = false;
    std::thread collector, reporter;
    Impl(const ScriptSources& sources, AudioObserverOptions dependencies, std::function<void(const std::string&)> log)
        : windows(sources), options(std::move(dependencies)), output(std::move(log)) {}
    void emit(const std::string& value) { try { output(value); } catch (...) { /* Diagnostics cannot fail a script. */ } }
    void expire_locked() { windows.expire(static_cast<int64_t>(options.now()), options.monotonic()); }
    void collect() {
        try {
            options.read(true); // Establish a cursor; never replay old cache.
            for (;;) {
                bool failed;
                { std::lock_guard lock(mutex); if (stopping) break; failed = !failure.empty(); }
                if (!failed) {
                    try {
                        const auto values = options.read(false);
                        std::lock_guard lock(mutex);
                        for (const auto& value : values) {
                            if (!value.block) continue;
                            blocks.push_back(value); bytes += value.block->samples.size() * 4;
                            while (!blocks.empty() && (static_cast<int64_t>(value.block->timestamp_ns) - static_cast<int64_t>(blocks.front().block->timestamp_ns) > 16'000'000'000LL || blocks.size() > 3200 || bytes > 16 * 1024 * 1024)) {
                                bytes -= blocks.front().block->samples.size() * 4; blocks.pop_front();
                            }
                        }
                        expire_locked(); wake.notify_all();
                    } catch (...) { std::lock_guard lock(mutex); failure = "音频读取失败或会话已变化"; }
                } else {
                    std::unique_lock lock(mutex); wake.wait_for(lock, 20ms, [&] { return stopping; }); expire_locked();
                }
            }
        } catch (...) { std::lock_guard lock(mutex); failure = "音频读取失败或会话已变化"; }
        wake.notify_all();
    }
    void flush(bool force) {
        for (;;) {
            Job job; std::vector<AudioRead> snapshot; std::string error;
            {
                std::lock_guard lock(mutex); expire_locked();
                if (windows.jobs.empty()) return;
                const auto& first = windows.jobs.front();
                const bool covered = !blocks.empty() && end_of(blocks.back()) >= first.end;
                if (!force && failure.empty() && !covered && first.ready > options.monotonic()) return;
                job = first; windows.jobs.pop_front(); snapshot.assign(blocks.begin(), blocks.end()); error = failure;
            }
            try { emit(report(job, snapshot, reference, comparison, error, batch)); }
            catch (...) { emit("【音频判闪·实验】窗口=" + std::to_string(job.number) + "；无法判定；检测器异常"); }
        }
    }
    void report_loop() {
        try {
            for (;;) {
                { std::lock_guard lock(mutex); if (stopping) break; }
                flush(false);
                std::unique_lock lock(mutex);
                if (closing && windows.jobs.empty()) break;
                wake.wait_for(lock, 20ms);
            }
            flush(true);
        } catch (...) { /* Optional diagnostics never escape the worker. */ }
        { std::lock_guard lock(mutex); reported = true; } reporter_finished.notify_all();
    }
};
AudioDiagnostic::AudioDiagnostic(const ScriptSources& sources, const Json& descriptor, const std::filesystem::path& assets,
    std::function<void(const std::string&)> output, AudioObserverOptions options)
    : impl_(std::make_shared<Impl>(sources, std::move(options), std::move(output))) {
    const auto state = impl_;
    try {
        state->reference = load_reference(assets / L"shiny-effect-original.wav");
        state->comparison = load_reference(assets / L"shiny-effect-enhanced.wav");
        if (!state->options.read) {
            state->reader = std::make_shared<AudioReader>(descriptor);
            state->batch = state->reader->batch();
            state->options.read = [reader = state->reader](bool latest) {
                if (!latest) return reader->read_many();
                const auto value = reader->read(false); return value ? std::vector<AudioRead>{*value} : std::vector<AudioRead>{};
            };
        }
    } catch (...) { state->failure = "音频源未连接或参考音效无效"; }
    if (state->options.read && !state->windows.gates.empty()) {
        state->reporter = std::thread([state] { state->report_loop(); });
        try { state->collector = std::thread([state] { state->collect(); }); }
        catch (...) { close(); throw; }
    }
    std::string status;
    { std::lock_guard lock(state->mutex); status = state->failure; }
    if (status.empty()) status = state->reference ? "参考音效已加载；匹配阈值尚待实机验证" : "缺少已确认的闪光参考音效，暂输出采样状态和无法判定";
    state->emit("【音频判闪·实验】" + status + "；仅观察普通野生遭遇，不参与抓捕或停止决策");
    if (state->windows.gates.empty()) state->emit("【音频判闪·实验】未找到已核对的普通野生采样位置，跳过检测");
}
AudioDiagnostic::~AudioDiagnostic() { close(); }
void AudioDiagnostic::observe(const ecs::ExecutionPoint& point) {
    const auto state = impl_; std::lock_guard lock(state->mutex);
    state->windows.observe(point, static_cast<int64_t>(state->options.now()), state->options.monotonic()); state->wake.notify_all();
}
void AudioDiagnostic::close() {
    const auto state = impl_;
    {
        std::unique_lock lock(state->mutex); if (state->closed) return; state->closed = true;
        state->windows.finish(static_cast<int64_t>(state->options.now()), state->options.monotonic(), "脚本结束前未完成遭遇窗口");
        state->closing = true; state->wake.notify_all();
        if (state->reporter.joinable()) state->reporter_finished.wait_for(lock, 1s, [&] { return state->reported; });
        state->stopping = true; state->wake.notify_all();
    }
    if (state->reader) state->reader->stop();
    if (state->collector.joinable()) state->collector.join();
    if (state->reporter.joinable()) state->reporter.join();
    else state->flush(true);
}
Json AudioDiagnostic::state() const {
    const auto state = impl_; std::lock_guard lock(state->mutex); auto result = state->windows.state();
    result.update({{"buffered", state->blocks.size()}, {"bytes", state->bytes}, {"failure", state->failure}, {"closing", state->closing}, {"closed", state->closed}}); return result;
}
Json audio_trace_command(const Json& params) {
    const auto root = std::filesystem::path(wide(params.at("blobs").get<std::string>()));
    const auto row = params.at("trace"); Windows windows(row.at("sources").get<ScriptSources>());
    Json logs = Json::array({"【音频判闪·实验】音频源未连接或参考音效无效；仅观察普通野生遭遇，不参与抓捕或停止决策"}), history = Json::array();
    if (windows.gates.empty()) logs.push_back("【音频判闪·实验】未找到已核对的普通野生采样位置，跳过检测");
    const auto blocks = fixture_blocks(row.at("actual"), root); std::optional<Pcm> reference, comparison;
    if (!row.at("actual").is_null()) {
        reference = load_reference(root / wide(params.at("references").at("shiny-effect-original.wav").get<std::string>()));
        comparison = load_reference(root / wide(params.at("references").at("shiny-effect-enhanced.wav").get<std::string>()));
    }
    const auto failure = row.at("failure").is_null() ? std::string() : row.at("failure").get<std::string>();
    for (const auto& op : row.at("operations")) {
        const int64_t now = op.at("now"); const auto action = op.value("action", std::string("observe"));
        if (action == "observe") {
            ecs::ExecutionPoint point; point.location = {op.value("source", std::string("lib/17_获取_野生目标.ecs")), op.at("line"), 1};
            if (op.contains("duration") && !op.at("duration").is_null()) point.duration_ms = op.at("duration").get<int64_t>();
            windows.observe(point, now, 0);
        } else if (action == "expire") windows.expire(now, 0);
        else if (action == "close") windows.finish(now, 0, "脚本结束前未完成遭遇窗口");
        if (action == "flush" || action == "close") {
            windows.expire(now, 0);
            while (!windows.jobs.empty()) {
                const auto job = windows.jobs.front(); const bool covered = !blocks.empty() && end_of(blocks.back()) >= job.end;
                if (action != "close" && !op.value("force", false) && failure.empty() && !covered && job.ready > 0) break;
                windows.jobs.pop_front();
                try { logs.push_back(report(job, blocks, reference, comparison, failure, false)); }
                catch (...) { logs.push_back("【音频判闪·实验】窗口=" + std::to_string(job.number) + "；无法判定；检测器异常"); }
            }
        }
        auto snapshot = windows.state(); snapshot["logs"] = logs; history.push_back(snapshot);
    }
    return history;
}
}

#include "bdsp_tid.hpp"
#include "ecs_value.hpp"
#include <algorithm>
#include <cmath>
#include <format>
#include <set>

namespace poke::automation {
namespace {
const std::string idle = "空闲", seed_script = "运行测种脚本", capture_phase = "TID/SID测种", search_phase = "搜索目标Display TID";
const std::string wait_name = "等待取名帧", name_script = "运行取名脚本", wait_reverse = "等待反查帧", reverse_script = "运行反查ID脚本";
const std::string ocr_phase = "OCR识别TID", calibrate_phase = "校准delay", completed = "已完成", failed = "失败";
template<class T> Json json_value(const std::optional<T>& value) { return value ? Json(*value) : Json(nullptr); }
int64_t integer(const Json& value) { return ecs::is_integer(value) ? ecs::integer(value).convert_to<int64_t>() : value.get<int64_t>(); }
std::string string(const Json& value) { return ecs::python_string(value); }
std::string seconds(const Json& value) { return value.is_number() && std::isfinite(value.get<double>()) ? std::format("{:.3f}", value.get<double>()) : "-"; }
std::string duration(const Json& value) { auto text = seconds(value); return text == "-" ? text : text + "s"; }
std::string display(const Json& value) { return value.is_null() ? "-" : std::format("{:06}", integer(value)); }
std::string join(const std::vector<std::string>& values, const std::string& separator = "；") {
    std::string result; for (const auto& value : values) { if (!result.empty()) result += separator; result += value; } return result;
}
std::string seed_text(const Json& seed) {
    if (!seed.at("seed_text").get<std::string>().empty()) return seed.at("seed_text");
    const auto& pair = seed.at("seed").at("pair"); return pair[0].get<std::string>() + " " + pair[1].get<std::string>();
}
std::string exception_chain(const std::exception& error) {
    const auto typed = dynamic_cast<const Error*>(&error);
    auto text = std::string(typed ? typed->code : "RuntimeError") + ": " + error.what();
    try { std::rethrow_if_nested(error); } catch (const std::exception& nested) { text += " <- " + exception_chain(nested); }
    return text;
}
std::string timing_message(const std::string& prefix, const Json& updates, bool include_start = false) {
    const auto& start = updates.at("wait_started_at");
    auto relative = [&](const Json& value) { return start.is_null() || value.is_null() ? "-" : duration(value.get<double>() - start.get<double>()); };
    const auto& target = updates.at("wait_target_at");
    const Json theoretical = start.is_null() || target.is_null() ? Json(nullptr) : Json(std::max(0.0, target.get<double>() - start.get<double>()));
    std::vector<std::string> fields{prefix};
    if (include_start) fields.push_back("计时起点(monotonic)=" + seconds(start));
    fields.insert(fields.end(), {"当前Adv=" + string(updates.at("current_advances")), "剩余Adv=" + string(updates.at("remaining_to_trigger")),
        "等待已用=" + duration(updates.at("wait_elapsed_seconds")), "理论等待=" + duration(theoretical), "目标时刻=" + relative(target),
        "下一tick=" + relative(updates.at("wait_next_tick_at")), "tick滞后=" + duration(updates.at("wait_tick_lag_seconds")),
        "最大tick滞后=" + duration(updates.at("wait_max_tick_lag_seconds")), "等待Adv保活=未启用（等待期间不发送按键；眨眼捕捉阶段每10次按L）"});
    return join(fields);
}
Json initial_progress() {
    Json result = {{"phase", idle}, {"loop_index", 0}, {"seed_text", ""}, {"ocr_text", ""}, {"log_message", ""}, {"stop_reason", ""},
        {"id_states", Json::array()}, {"id_elapsed_seconds", Json::array()}, {"id_search_completed", false}};
    for (const auto name : {"current_advances", "target_tid", "target_sid", "target_display_tid", "target_advances", "trigger_advances", "remaining_to_trigger",
        "ocr_tid", "ocr_advances", "actual_delay", "last_script_path", "wait_started_at", "wait_elapsed_seconds", "wait_next_tick_at", "wait_target_at",
        "wait_tick_lag_seconds", "wait_max_tick_lag_seconds", "wait_keep_awake", "seed_measured_wall_time"}) result[name] = nullptr;
    return result;
}
}
Json tid_search(const Json& seed, int64_t threshold, const CancelCheck& cancelled) {
    const uint64_t count = uint64_t(std::max<int64_t>(0, threshold)) + 1;
    if (count > UINT32_MAX) throw Error("OverflowError", "TID range exceeds native generator range");
    return generate_ids(seed_words(seed.at("seed").at("words")), 0, uint32_t(count), cancelled);
}
Json tid_lookup(const Json& seed, int64_t tid, int64_t center, int64_t window, const CancelCheck& cancelled) {
    const auto size = std::clamp<int64_t>(window, 0, 10000);
    const auto start = std::max<int64_t>(0, center - size), end = center + size;
    if (end - start + 1 < 0) throw Error("ValueError", "max_advances must be non-negative");
    if (start > UINT32_MAX || end > UINT32_MAX) throw Error("OverflowError", "TID range exceeds native generator range");
    const auto rows = generate_ids(seed_words(seed.at("seed").at("words")), uint32_t(start), uint32_t(end - start + 1), cancelled);
    Json best; int64_t distance = INT64_MAX;
    for (const auto& row : rows) if (integer(row.at("tid")) == tid) {
        const auto delta = std::abs(integer(row.at("advances")) - center);
        if (delta < distance) { best = row; distance = delta; }
    }
    return best;
}
Json parse_tid_text(const std::string& text) {
    const auto points = ecs::codepoints(text);
    for (size_t i = 0; i < points.size();) {
        if (ecs::decimal(points[i]) < 0) { ++i; continue; }
        int value = 0, length = 0;
        while (i < points.size() && ecs::decimal(points[i]) >= 0 && length < 6) { value = value * 10 + ecs::decimal(points[i++]); ++length; }
        if (value <= 65535) return value;
    }
    return nullptr;
}
TidRunner::TidRunner(Json config, TidIo io) : parameters_(config.at("parameters")), scripts_(config.at("scripts")), io_(std::move(io)), progress(initial_progress()) {}
int64_t TidRunner::setting(const char* key, int64_t fallback) const { return parameters_.contains(key) ? integer(parameters_.at(key)) : fallback; }
double TidRunner::monotonic() const {
    const auto now = io_.monotonic();
    if (!std::isfinite(now)) throw Error("ValueError", "monotonic clock returned a non-finite value");
    return now;
}
void TidRunner::set_progress(const std::string& phase, const std::string& message, Json updates) {
    if (stopped_ && phase != idle) return;
    const bool search_done = updates.contains("id_states") && (phase == search_phase || phase == wait_name);
    progress.update(updates); progress.update({{"phase", phase}, {"log_message", message}, {"id_search_completed", search_done}});
    const auto published = progress;
    if (io_.log && !message.empty()) io_.log(message);
    if (io_.progress) io_.progress(published);
}
void TidRunner::begin_cycle(const std::string& message, const std::string& phase) {
    ++loops_; target_ = nullptr;
    wait_phase_.reset(); wait_started_.reset(); wait_target_.reset(); wait_advances_.reset(); wait_seconds_.reset(); wait_logged_.reset();
    auto updates = initial_progress(); updates.erase("phase"); updates.erase("log_message"); updates["loop_index"] = loops_;
    set_progress(phase, message, updates);
}
const Json& TidRunner::run(int64_t max_steps) {
    if (progress.at("phase") == idle) {
        if (parameters_.value("start", std::string("script")) == "capture") begin_cycle("开始自动 TID 乱数，从捕获 Seed 开始", capture_phase);
        else begin_cycle("开始自动 TID 乱数，运行测种脚本");
    }
    for (int64_t step = 0; !should_stop() && step < max_steps; ++step) {
        const auto phase = progress.at("phase").get<std::string>();
        if (phase == seed_script) run_script("seed");
        else if (phase == capture_phase) capture();
        else if (phase == search_phase) search();
        else if (phase == wait_name) wait(false);
        else if (phase == name_script) run_script("name");
        else if (phase == wait_reverse) wait(true);
        else if (phase == reverse_script) run_script("reverse_id");
        else if (phase == ocr_phase) ocr();
        else if (phase == calibrate_phase) calibrate();
        else break;
    }
    return progress;
}
void TidRunner::run_script(const std::string& kind) {
    const auto label = kind == "seed" ? "测种脚本" : kind == "name" ? "取名脚本" : "反查 ID 脚本";
    std::string path;
    try {
        if (!scripts_.contains(kind) || scripts_.at(kind).is_null()) throw Error("RuntimeError", std::string(label) + "未配置");
        const auto& script = scripts_.at(kind); path = script.at("path");
        const auto text = script.at("text").get<std::string>();
        if (kind == "seed") {
            if (loops_ > 1 && io_.zoom) {
                const bool recovered = io_.zoom(); if (should_stop()) return;
                if (recovered) set_progress(seed_script, "检测到缩放模式，已执行双 HOME 恢复", {{"loop_index", loops_}});
            }
            if (should_stop()) return;
        }
        io_.script(text, path);
    } catch (const std::exception& error) { set_progress(failed, error.what()); return; }
    if (kind == "seed" && should_stop()) return;
    set_progress(kind == "seed" ? capture_phase : kind == "name" ? completed : ocr_phase, std::string(label) + "完成——" + path, {{"last_script_path", path}});
}
void TidRunner::capture() {
    Json seed;
    try { seed = io_.capture(); }
    catch (const std::exception& error) { begin_cycle("TID/SID 测种失败: " + exception_chain(error) + "；捕获服务将重新运行测种脚本"); return; }
    if (seed.at("measured_at").is_null()) seed["measured_at"] = monotonic();
    if (seed.at("measured_wall_time").is_null()) { const auto now = monotonic(); seed["measured_wall_time"] = io_.wall_time() + (seed.at("measured_at").get<double>() - now); }
    const auto text = seed_text(seed); if (seed.at("seed_text") != text && text != "-") seed["seed_text"] = text;
    seed_ = seed;
    set_progress(search_phase, "TID/SID 测种完成，搜索目标 TID；Seed=" + text + "；起点Adv=" + string(seed.at("current_advances")) +
        "；计时起点(monotonic)=" + seconds(seed.at("measured_at")), {{"seed_text", seed.at("seed_text")}, {"current_advances", seed.at("current_advances")}, {"seed_measured_wall_time", seed.at("measured_wall_time")}});
}
void TidRunner::search() {
    if (seed_.is_null()) throw Error("RuntimeError", "TID/SID seed 尚未捕获");
    const auto threshold = setting("frame_threshold", 300), delay = setting("delay", 0);
    auto targets = parameters_.value("target_display_tids", Json::array());
    if (targets.empty()) targets = parameters_.value("target_tids", Json::array());
    const auto rows = io_.search ? io_.search(seed_, threshold, targets) : tid_search(seed_, threshold, [&] { return should_stop(); });
    Json frames = Json::array(); for (const auto& row : rows) frames.push_back(row.at("advances"));
    const auto current = integer(seed_.at("current_advances"));
    const auto elapsed = tid_elapsed(seed_words(seed_.at("seed").at("words")), frames, current, [&] { return should_stop(); });
    if (should_stop()) return;
    Json target;
    for (const auto& row : rows) {
        const auto advance = integer(row.at("advances"));
        if (advance >= 0 && advance <= threshold && std::find(targets.begin(), targets.end(), row.at("display_tid")) != targets.end() &&
            (target.is_null() || advance < integer(target.at("advances")))) target = row;
    }
    Json updates = {{"current_advances", current}, {"id_states", rows}, {"id_elapsed_seconds", elapsed}};
    if (target.is_null()) {
        set_progress(search_phase, "阈值 " + std::to_string(threshold) + " 帧内未命中目标 Display TID，重新运行测种脚本", updates);
        std::vector<std::string> ids; for (const auto& value : targets) ids.push_back(display(value));
        set_progress(search_phase, "本轮搜索详情：候选数=" + std::to_string(rows.size()) + "；搜索范围=0.." + std::to_string(std::max<int64_t>(0, threshold)) +
            "；目标DisplayTID=" + (ids.empty() ? "-" : join(ids, ",")) + "；Seed=" + seed_text(seed_) + "；当前Adv=" + std::to_string(current), updates);
        begin_cycle(""); return;
    }
    const auto advance = integer(target.at("advances"));
    const ecs::Integer wide_trigger = ecs::Integer(advance) - delay;
    if (wide_trigger < INT64_MIN || wide_trigger > INT64_MAX) throw Error("OverflowError", "TID trigger exceeds native range");
    const auto trigger = wide_trigger.convert_to<int64_t>();
    target_ = target; target_["state"] = target;
    if (trigger < 0) { begin_cycle("目标 Display TID " + display(target.at("display_tid")) + " @ Adv " + std::to_string(advance) + " 小于 delay " + std::to_string(delay) + "，重新测种"); return; }
    updates.update({{"target_tid", target.at("tid")}, {"target_sid", target.at("sid")}, {"target_display_tid", target.at("display_tid")}, {"target_advances", advance}, {"trigger_advances", trigger}});
    set_progress(wait_name, "命中目标 Display TID " + display(target.at("display_tid")) + " @ Adv " + std::to_string(advance) + "，取名脚本触发帧 " + std::to_string(trigger) +
        "；delay=" + std::to_string(delay) + "；需等待Adv=" + std::to_string(std::max<int64_t>(0, trigger - current)), updates);
}
Json TidRunner::wait_updates(std::optional<double> now, std::optional<int64_t> current, std::optional<int64_t> target) const {
    if (!wait_started_) return Json::object();
    double at = now ? *now : monotonic(); if (!std::isfinite(at)) at = *wait_started_;
    auto advance = current.value_or(counter_.current);
    auto wanted = target ? target : wait_advances_;
    if (!wanted && !progress.at("trigger_advances").is_null()) wanted = integer(progress.at("trigger_advances"));
    Json next = counter_.initialized() && std::isfinite(counter_.next) ? Json(counter_.next) : progress.at("wait_next_tick_at");
    auto lag = counter_.lag, max_lag = counter_.max_lag;
    if (lag) lag = std::max(0.0, *lag);
    if (!next.is_null()) lag = std::max(lag.value_or(0), std::max(0.0, at - next.get<double>()));
    if (max_lag) max_lag = std::max(0.0, *max_lag);
    if (!progress.at("wait_max_tick_lag_seconds").is_null()) max_lag = std::max(progress.at("wait_max_tick_lag_seconds").get<double>(), max_lag.value_or(0));
    return {{"current_advances", advance}, {"remaining_to_trigger", wanted ? Json(std::max<int64_t>(0, *wanted - advance)) : Json(nullptr)},
        {"wait_started_at", *wait_started_}, {"wait_elapsed_seconds", std::max(0.0, at - *wait_started_)}, {"wait_next_tick_at", next}, {"wait_target_at", json_value(wait_target_)},
        {"wait_tick_lag_seconds", json_value(lag)}, {"wait_max_tick_lag_seconds", json_value(max_lag)}, {"wait_keep_awake", false}};
}
void TidRunner::begin_wait(const std::string& phase, int64_t trigger, const std::string& label) {
    double start = seed_.at("measured_at").is_null() ? monotonic() : seed_.at("measured_at").get<double>();
    if (!std::isfinite(start)) start = monotonic();
    const auto current = integer(seed_.at("current_advances"));
    counter_.reset(current, seed_words(seed_.at("seed").at("words")), start);
    wait_phase_ = phase; wait_started_ = start; wait_advances_ = trigger; wait_target_.reset();
    const auto& rows = progress.at("id_states"); const auto& times = progress.at("id_elapsed_seconds");
    for (size_t i = 0; i < std::min(rows.size(), times.size()); ++i) if (integer(rows[i].at("advances")) == trigger) {
        if (!times[i].is_null()) wait_target_ = start + times[i].get<double>(); break;
    }
    if (!wait_target_) wait_target_ = counter_.estimate(trigger);
    if (!wait_target_ && trigger <= current) wait_target_ = start;
    wait_seconds_ = wait_target_ ? std::optional<double>(std::max(0.0, *wait_target_ - start)) : std::nullopt;
    wait_logged_ = current;
    const auto updates = wait_updates(monotonic(), current, trigger);
    set_progress(phase, timing_message(label + "等待开始：起点Adv=" + std::to_string(current) + "；目标触发Adv=" + std::to_string(trigger), updates, true), updates);
}
void TidRunner::wait(bool reverse) {
    if (seed_.is_null()) throw Error("RuntimeError", "TID/SID seed 尚未捕获");
    const auto& trigger_value = progress.at("trigger_advances");
    if (trigger_value.is_null()) { set_progress(failed, reverse ? "反查 ID 启动帧尚未计算" : "取名脚本触发帧尚未计算"); return; }
    const auto trigger = integer(trigger_value), origin = integer(seed_.at("current_advances"));
    const std::string phase = reverse ? wait_reverse : wait_name, label = reverse ? "反查帧" : "取名帧", script_label = reverse ? "反查 ID" : "取名";
    if (trigger < origin) {
        auto message = "已超过" + script_label + (reverse ? " 启动帧 " : "脚本触发帧 ") + std::to_string(trigger) + "，当前帧 " + std::to_string(origin);
        if (reverse) set_progress(failed, message); else begin_cycle(message + "，重新测种"); return;
    }
    begin_wait(phase, trigger, label);
    while (counter_.current < trigger && !should_stop()) {
        const auto sleep = counter_.next - io_.monotonic();
        if (sleep > 0) { io_.sleep(sleep); if (should_stop()) break; }
        if (counter_.advance_to(io_.monotonic()) <= 0) continue;
        const auto updates = wait_updates(monotonic(), counter_.current, trigger);
        const auto milestone = (counter_.current / 500) * 500, previous = wait_logged_ ? (*wait_logged_ / 500) * 500 : 0;
        std::string message;
        if (milestone > 0 && milestone > previous) { wait_logged_ = milestone; message = timing_message(label + "等待进度", updates); }
        set_progress(phase, message, updates);
    }
    if (should_stop()) return;
    const auto updates = wait_updates(monotonic(), counter_.current, trigger);
    auto prefix = "到达" + script_label + (reverse ? " 启动帧 " : "脚本触发帧 ") + std::to_string(trigger);
    if (counter_.current != trigger) prefix += " 时实际Adv=" + std::to_string(counter_.current) + "（超出" + std::to_string(std::max<int64_t>(0, counter_.current - trigger)) + "）";
    set_progress(reverse ? reverse_script : name_script, timing_message(prefix + "，运行" + script_label + (reverse ? " 脚本" : "脚本"), updates), updates);
    wait_phase_.reset();
}
void TidRunner::ocr() {
    std::string text;
    try { text = io_.recognize(); } catch (const std::exception& error) { set_progress(failed, "OCR 失败: " + std::string(error.what())); return; }
    const auto tid = parse_tid_text(text);
    if (tid.is_null()) { set_progress(failed, "OCR 未识别到有效 TID：" + text, {{"ocr_text", text}}); return; }
    set_progress(calibrate_phase, "OCR TID=" + string(tid), {{"ocr_text", text}, {"ocr_tid", tid}});
}
void TidRunner::calibrate() {
    if (seed_.is_null()) throw Error("RuntimeError", "TID/SID seed 尚未捕获");
    if (target_.is_null()) throw Error("RuntimeError", "目标 TID 尚未锁定");
    const auto& trigger = progress.at("trigger_advances"); const auto& tid = progress.at("ocr_tid");
    if (trigger.is_null() || tid.is_null()) { set_progress(failed, "缺少 delay 校准所需的启动帧或 OCR TID"); return; }
    const auto window = setting("reverse_lookup_window", 50), center = integer(target_.at("advances"));
    const auto row = io_.lookup ? io_.lookup(seed_, integer(tid), center, window) : tid_lookup(seed_, integer(tid), center, window, [&] { return should_stop(); });
    if (row.is_null()) { set_progress(failed, "ID 数据中未找到 OCR TID " + string(tid) + "（反查范围 ±" + std::to_string(window) + "）"); return; }
    const auto actual = integer(row.at("advances")) - integer(trigger);
    set_progress(completed, "delay 校准完成：实际 delay=" + std::to_string(actual), {{"ocr_advances", row.at("advances")}, {"actual_delay", actual}});
}
std::string TidRunner::stop_message(const Json& p, const std::string& reason, const std::string& error) const {
    auto value = [&](const char* key) { const auto& item = p.at(key); return item.is_null() || item == "" ? "-" : string(item); };
    Json remaining = p.at("remaining_to_trigger"), delta;
    if (!p.at("current_advances").is_null() && !p.at("trigger_advances").is_null()) {
        delta = integer(p.at("trigger_advances")) - integer(p.at("current_advances"));
        if (remaining.is_null()) remaining = std::max<int64_t>(0, integer(delta));
    }
    std::vector<std::string> fields{"已请求停止自动 TID 乱数", "原因=" + reason, "阶段=" + string(p.at("phase")), "轮次=" + value("loop_index"),
        "当前Adv=" + value("current_advances"), "目标Adv=" + value("target_advances"), "触发Adv=" + value("trigger_advances"),
        "剩余Adv=" + (remaining.is_null() ? "-" : string(remaining)), "触发差Adv=" + (delta.is_null() ? "-" : string(delta)),
        "目标DisplayTID=" + display(p.at("target_display_tid")), "目标TID=" + value("target_tid"), "目标SID=" + value("target_sid"),
        "配置delay=" + std::to_string(setting("delay", 0)), "候选数=" + std::to_string(p.at("id_states").size())};
    if (ecs::truth(p.at("seed_text"))) fields.push_back("Seed=" + string(p.at("seed_text")));
    if (!p.at("ocr_tid").is_null() || ecs::truth(p.at("ocr_text"))) {
        fields.push_back("OCR_TID=" + value("ocr_tid")); if (ecs::truth(p.at("ocr_text"))) fields.push_back("OCR原文=" + string(p.at("ocr_text")));
    }
    if (!p.at("actual_delay").is_null()) fields.push_back("实际delay=" + value("actual_delay"));
    if (!p.at("last_script_path").is_null()) fields.push_back("最近脚本=" + string(p.at("last_script_path")));
    if (!p.at("wait_started_at").is_null() || p.at("phase") == wait_name || p.at("phase") == wait_reverse) {
        const auto& start = p.at("wait_started_at"); const auto& target = p.at("wait_target_at");
        auto relative = [&](const Json& item) { return start.is_null() || item.is_null() ? "-" : duration(item.get<double>() - start.get<double>()); };
        const Json theoretical = start.is_null() || target.is_null() ? Json(nullptr) : Json(std::max(0.0, target.get<double>() - start.get<double>()));
        fields.insert(fields.end(), {"计时起点(monotonic)=" + seconds(start), "等待已用=" + duration(p.at("wait_elapsed_seconds")), "理论等待=" + duration(theoretical),
            "目标时刻=" + relative(target), "下一tick=" + relative(p.at("wait_next_tick_at")), "tick滞后=" + duration(p.at("wait_tick_lag_seconds")),
            "最大tick滞后=" + duration(p.at("wait_max_tick_lag_seconds")), std::string("等待Adv保活=") + (p.at("wait_keep_awake") == true ? "启用" : "未启用")});
    }
    if (!error.empty()) fields.push_back("停止脚本调用失败=" + error);
    return join(fields);
}
void TidRunner::stop(Json reason) {
    if (stopped_) return;
    if (wait_phase_) try { progress.update(wait_updates()); } catch (const std::exception&) {}
    const auto previous = progress; stopped_ = true;
    std::u32string normalized; bool space = false;
    if (!reason.is_null()) for (const auto c : ecs::codepoints(string(reason))) {
        if (ecs::whitespace(c)) { space = !normalized.empty(); continue; }
        if (space) normalized += U' '; space = false; normalized += c == U'；' ? U'/' : c;
    }
    const auto text = ecs::encode_utf8(normalized); std::string error;
    if (io_.stop_script) try { io_.stop_script(); } catch (const std::exception& e) {
        const auto typed = dynamic_cast<const Error*>(&e); error = std::string(typed ? typed->code : "RuntimeError") + ": " + e.what();
    }
    std::string message = "已请求停止自动 TID 乱数";
    if (!text.empty()) message = stop_message(previous, text, error);
    else if (!error.empty()) message += "；停止脚本调用失败=" + error;
    try { set_progress(idle, message, {{"stop_reason", text}}); } catch (const std::exception&) {}
}
bool TidRunner::should_stop() {
    if (!stopped_ && io_.external_stop) { const auto reason = io_.external_stop(); if (reason) stop(*reason); }
    return stopped_;
}
Json TidRunner::snapshot() const {
    return {{"progress", progress}, {"seed", seed_}, {"target", target_}, {"stopped", stopped_}, {"completed_loops", loops_}, {"counter", counter_.snapshot()},
        {"wait", Json::array({json_value(wait_phase_), json_value(wait_started_), json_value(wait_target_), json_value(wait_advances_), json_value(wait_seconds_), json_value(wait_logged_)})}};
}
}

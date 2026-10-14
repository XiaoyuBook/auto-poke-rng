#include "script_logs.hpp"
#include "ecs_text.hpp"
#include <boost/regex.hpp>
#include <map>
#include <optional>
#include <vector>

namespace poke {
namespace {
std::string trim(const std::string& text) { return ecs::encode_utf8(ecs::trim(ecs::codepoints(text))); }
std::vector<std::string> lines(const std::string& text) {
    const auto points = ecs::codepoints(text);
    std::vector<std::string> result; size_t begin = 0;
    for (size_t i = 0; i < points.size(); ++i) {
        const auto c = points[i];
        if (c == '\n' || c == '\r' || c == '\v' || c == '\f' || (c >= 0x1c && c <= 0x1e) || c == 0x85 || c == 0x2028 || c == 0x2029) {
            result.push_back(ecs::encode_utf8(std::u32string_view(points).substr(begin, i - begin)));
            if (c == '\r' && i + 1 < points.size() && points[i + 1] == '\n') ++i;
            begin = i + 1;
        }
    }
    if (begin < points.size()) result.push_back(ecs::encode_utf8(std::u32string_view(points).substr(begin)));
    return result;
}
std::vector<std::string> split(const std::string& text, const std::string& separator) {
    std::vector<std::string> result; size_t begin = 0, end;
    while ((end = text.find(separator, begin)) != std::string::npos) { result.push_back(text.substr(begin, end - begin)); begin = end + separator.size(); }
    result.push_back(text.substr(begin)); return result;
}
std::map<std::string, std::string> fields(const std::string& text, const std::string& separator, size_t skip = 0) {
    std::map<std::string, std::string> result;
    const auto parts = split(text, separator);
    for (size_t i = skip; i < parts.size(); ++i) if (const auto at = parts[i].find('='); at != std::string::npos)
        result[parts[i].substr(0, at)] = parts[i].substr(at + 1);
    return result;
}
std::string get(const std::map<std::string, std::string>& values, const std::string& name, const std::string& fallback = "") {
    const auto found = values.find(name); return found == values.end() ? fallback : found->second;
}
bool starts(const std::string& line, std::initializer_list<const char*> prefixes) {
    return std::any_of(prefixes.begin(), prefixes.end(), [&](const char* value) { return line.starts_with(value); });
}
bool contains(const std::string& line, std::initializer_list<const char*> words) {
    return std::any_of(words.begin(), words.end(), [&](const char* value) { return line.find(value) != std::string::npos; });
}
bool error_word(const std::string& line) {
    return contains(line, {"失败", "错误", "无效", "异常", "未找到", "没有找到", "无法", "不能", "停止", "超时", "缺少", "不支持", "请检查", "不完整", "暂无"});
}
boost::smatch match(const std::string& line, const std::string& expression, bool full = false) {
    // Boost supplies the regex engine; only Python's frozen Unicode classes
    // need adaptation. Patterns here place these classes outside character sets.
    static const auto classes = [] {
        std::pair<std::string, std::string> result{"(?:[\\x09-\\x0d\\x1c-\\x20]", "(?:[0-9]"};
        for (char32_t c = 0x80; c <= 0x10ffff; ++c) {
            if (ecs::whitespace(c)) result.first += "|" + ecs::encode_utf8(std::u32string(1, c));
            if (ecs::decimal(c) >= 0) result.second += "|" + ecs::encode_utf8(std::u32string(1, c));
        }
        result.first += ')'; result.second += ')'; return result;
    }();
    static std::map<std::string, boost::regex> patterns;
    static std::mutex mutex;
    const boost::regex* regex;
    {
        std::lock_guard lock(mutex);
        auto found = patterns.find(expression);
        if (found == patterns.end()) {
            auto text = expression;
            for (const auto& [before, after] : {std::pair<std::string, std::string>{"\\s", classes.first}, {"\\d", classes.second}}) {
                size_t cursor = 0;
                while ((cursor = text.find(before, cursor)) != std::string::npos) { text.replace(cursor, before.size(), after); cursor += after.size(); }
            }
            found = patterns.emplace(expression, boost::regex(text, boost::regex::perl | boost::regex::no_mod_s)).first;
        }
        regex = &found->second;
    }
    boost::smatch result;
    if (!(full ? boost::regex_match(line, result, *regex) : boost::regex_search(line, result, *regex))) return boost::smatch();
    return result;
}
Json number(const std::string& text) {
    // Keep the JSON numeric wire type; counters need not fit ECS's int32.
    return Json::parse(ecs::parse_integer(ecs::codepoints(text)).str());
}
std::string compact_audio(const std::string& line) {
    const std::string prefix = "【音频判闪·实验】";
    const auto payload = line.substr(prefix.size());
    const auto parts = split(payload, "；");
    const auto values = fields(payload, "；");
    const std::map<std::string, std::string> verdicts = {{"检出闪光音效候选", "疑似出闪"}, {"未检出闪光音效", "未检出"}, {"无法判定", "无法判定"}};
    for (const auto& part : parts) if (const auto found = verdicts.find(part); found != verdicts.end()) {
        auto result = prefix + found->second + "；分数 " + get(values, "score", "—") + " / 阈值 " + get(values, "threshold", "0.85");
        auto reason = get(values, "reason");
        if (!values.contains("reason") && part == "无法判定")
            for (const auto& value : parts) if (!value.empty() && value.find('=') == std::string::npos && !verdicts.contains(value)) { reason = value; break; }
        if (reason == "提前截止，未覆盖计划音频窗口") reason = "采样提前结束";
        if (!reason.empty()) result += "；" + reason;
        return result;
    }
    if (parts.front().starts_with("参考音效已加载")) return prefix + "已启用；阈值 0.85";
    return prefix + parts.front();
}
std::optional<std::string> compact(const std::string& input) {
    const auto line = trim(input);
    if (line.empty()) return {};
    if (line.starts_with("【音频判闪·实验】")) return compact_audio(line);
    if (line.starts_with("FRLG_STAGE|")) {
        const auto parts = split(line, "|");
        if (parts.size() >= 3) {
            if (parts[1] == "BEGIN") return "阶段开始：" + parts[2];
            if (parts[1] == "END") return "阶段完成：" + parts[2];
            if (parts[1] == "FAIL") return "阶段失败：" + parts[2] + "：" + (parts.size() > 3 && !parts[3].empty() ? parts[3] : "阶段执行失败");
        }
        return {};
    }
    if (line.starts_with("PRECALIBRATION_UPDATE|")) return line;
    if (line.starts_with("FRLG_REFINEMENT|V=1|")) {
        const auto values = fields(line, "|", 2);
        auto reason = get(values, "REASON");
        if (get(values, "STATUS") == "refining") reason = "继续升至 LV" + get(values, "NEXT_LEVEL", "?");
        else if (reason == "升级能力值无法区分剩余落点，等待跨轮证据") reason = "升级无法消歧，转下一轮";
        return "候选细分：" + get(values, "CANDIDATES", "?") + " 个，已用 " + get(values, "CANDIES", "?") + " 颗糖；" + reason;
    }
    if (line.starts_with("OCR地点筛选:") || starts(line, {"SIDREV|META|", "SIDREV|ERROR|", "SIDREV|DONE|"})) return line;
    if (line.starts_with("SIDREV|")) return {};
    if (starts(line, {"【BINGO】", "【BINGO TV归一化】", "横轴:", "纵轴:", "图例:", "消耗帧　", "TV模式:", "TV帧　", "Seed"})) return {};
    if (starts(line, {"－", "＋", "　", " ?"}) && contains(line, {"＠", "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "ｘ", "ｏ", "．"})) return {};
    if (starts(line, {"HOME_BUFFER_", "TID_HOME_BUFFER_", "孵蛋重启识图", "设置识别 ", "孵蛋池塘冲浪检测|尝试=", "孵蛋池塘战斗检测|尝试=", "孵蛋Seed校准控制器",
        "观测差:", "索引修正:", "毫秒细调:", "目标Seed保持:", "方案2接续方向票:", "下轮Seed", "快捷登记识别:", "孵蛋快捷登记识别:", "TV局部时间轴:",
        "日版性格最高匹配度:", "日版HP最高匹配度:", "日版ATK最高匹配度:", "日版DEF最高匹配度:", "日版SPA最高匹配度:", "日版SPD最高匹配度:", "日版SPE最高匹配度:"}) || line.find("OCR原文:") != std::string::npos) return {};
    if (starts(line, {"BINGO稳定校准", "条件:", "Seed距离:", "消耗帧偏移:", "累计命中:"})) return line;
    if (starts(line, {"HOME_BUFFER", "TID_HOME_BUFFER"})) return error_word(line) ? std::optional(line) : std::nullopt;
    if (line.find("匹配度=") != std::string::npos) return {};
    if (error_word(line) || contains(line, {"已命中", "流程完成", "流程已结束", "目标Seed已确认", "出闪", "闪光", "开始", "完成", "正确", "准备", "重启", "重试", "继续", "校准成功",
        "可用", "候选命中", "观测采集完成", "最终候选", "唯一", "目标Seed:", "孵蛋方法", "BINGO稳定校准", "本轮结果波动较大，参数保持不变", "本轮离群跳过"})) return line;
    return {};
}
}
ScriptLogs::ScriptLogs(const Json& config, Emit emit) : emit_(std::move(emit)) {
    diagnostics_ = config.contains("diagnostics") && config.at("diagnostics").is_boolean() && config.at("diagnostics").get<bool>();
    const auto text = config.value("text", std::string());
    const auto found = match(text, R"(^# GUI_ECS_LOG_POLICY_V1 mode=(compact|full)\s*$)");
    if (!found.empty()) mode_ = found[1].str();
}
void ScriptLogs::record_rounds(const std::string& message) {
    for (const auto& raw : lines(message)) {
        const auto line = trim(raw);
        auto found = match(line, R"((?:孵蛋同Seed实战)?第\s*(\d+)\s*轮(?:开始)?)", true);
        if (!found.empty()) { number_ = number(found[1].str()); emit_({{"event", "script.round"}, {"number", number_}, {"start", true}}); continue; }
        Json patch = Json::object();
        if (line.starts_with("FRLG_REFINEMENT|V=1|")) {
            const auto values = fields(line, "|", 2);
            try {
                const auto candidates = number(values.at("CANDIDATES")), points = number(values.at("POINTS")), level = number(values.at("LEVEL")), candies = number(values.at("CANDIES")), next = number(values.at("NEXT_LEVEL"));
                const auto status = values.at("STATUS");
                if (candidates >= 0 && points >= 0 && level >= 0 && candies >= 0 && next >= 0 && (status == "refining" || status == "resolved" || status == "unresolved")) {
                    patch.update({{"candidateCount", candidates}, {"candidatePointCount", points}, {"observedLevel", level}, {"candyCount", candies}, {"nextObservationLevel", next}, {"refinementStatus", status}, {"note", get(values, "REASON")}});
                    if (status == "unresolved") patch["result"] = "待消歧";
                }
            } catch (const std::exception&) { /* Preserve malformed-marker omission. */ }
        }
        found = match(line, R"(FRLG_TARGET_CONFIRMED\|V=1\|DEX=(\d+)\|KIND=TARGET_SHINY)", true);
        if (!found.empty()) { const auto dex = number(found[1].str()); if (dex >= 1 && dex <= 386) patch.update({{"result", "目标出闪"}, {"shiny", true}, {"observedDex", dex}}); }
        if (line == "已命中目标，脚本停止" || line == "孵蛋目标Seed、Held帧和Pickup帧全部命中，流程完成") patch.update({{"result", "完整命中"}, {"targetHit", true}});
        if (line == "已识别到闪光个体" || line == "已识别到出闪，脚本停止" || line == "时差检测到出闪" || line == "狩猎区闪光已确认，继续投球；仅在抓获成功后停止") patch.update({{"result", "发现闪光"}, {"shiny", true}});
        if (line == "已在孵化蛋能力页识别到闪光，目标命中并结束反查") patch.update({{"result", "目标出闪"}, {"shiny", true}});
        found = match(line, R"(遇到非目标闪光：图鉴\s*(\d+)，目标\s*(\d+)；按配置停止脚本)", true);
        if (!found.empty()) { const auto dex = number(found[1].str()), target = number(found[2].str()); if (dex >= 1 && dex <= 386 && target >= 1 && target <= 386 && dex != target) patch.update({{"result", "非目标出闪"}, {"shiny", true}, {"observedDex", dex}}); }
        if (line.starts_with("PRECALIBRATION_UPDATE|") && line.find("|EVIDENCE=TARGET_SHINY|") != std::string::npos) {
            const auto values = fields(line, "|", 1);
            try {
                const auto target = number(values.at("TARGET_DEX")), observed = number(values.at("OBSERVED_DEX"));
                if (target >= 1 && target <= 386 && target == observed) patch.update({{"result", "目标出闪"}, {"shiny", true}, {"observedDex", observed},
                    {"executionCorrection", {{"seedIndex", number(values.at("SEED_INDEX"))}, {"frame", number(values.at("FRAME_PRE"))}}}, {"note", "已识别目标闪光；保存当前执行修正，未反查实际 Seed / 帧"}});
            } catch (const std::exception&) { }
        }
        found = match(line, R"(^(本轮请求|下轮请求):\s*Seed\s*(-?\d+)\s*ms(?:，|,)\s*F1\s*(-?\d+)(?:，|,)\s*TV\s*(-?\d+)(?:，|,)\s*F2\s*(-?\d+)(?:，|,)\s*菜单\s*(-?\d+))");
        if (!found.empty()) patch[found[1] == "本轮请求" ? "request" : "nextRequest"] = {{"seedMs", number(found[2].str())}, {"f1", number(found[3].str())}, {"tv", number(found[4].str())}, {"f2", number(found[5].str())}, {"menu", number(found[6].str())}};
        found = match(line, R"(^(本轮请求):\s*Seed\s*(-?\d+)\s*ms，Held\s*(-?\d+)，Pickup\s*(-?\d+))");
        if (!found.empty()) patch["request"] = {{"seedMs", number(found[2].str())}, {"held", number(found[3].str())}, {"pickup", number(found[4].str())}};
        found = match(line, R"(^本轮结果:\s*Seed\s*((?:\d|[a-fA-F])+)（偏差\s*(-?\d+)），消耗帧\s*(-?\d+)（偏差\s*(-?\d+)）)");
        if (!found.empty()) patch.update({{"hitSeed", found[1].str()}, {"seedOffset", number(found[2].str())}, {"hitFrame", number(found[3].str())}, {"frameError", number(found[4].str())}, {"result", "已反查"}});
        for (const auto& [expression, field] : std::vector<std::pair<std::string, std::string>>{
            {R"(^命中Seed:\s*((?:\d|[a-fA-F])+)$)", "hitSeed"}, {R"(^与目标Seed差:\s*(-?\d+))", "seedOffset"},
            {R"(^命中消耗帧:\s*(-?\d+))", "hitFrame"}, {R"(^(?:真实消耗帧误差|误差):\s*(-?\d+)\s*帧)", "frameError"},
            {R"(^(?:SeedMS误差|误差):\s*(-?\d+)\s*ms)", "seedMsError"}, {R"(^(?:候选数|候选命中数量):\s*(\d+))", "candidateCount"},
            {R"(^(?:下轮Seed请求|下轮Seed等待):\s*(-?\d+))", "nextSeedMs"}, {R"(^F1等待帧:\s*(-?\d+))", "f1"},
            {R"(^TV等待帧:\s*(-?\d+))", "tv"}, {R"(^F2等待帧:\s*(-?\d+))", "f2"}}) {
            found = match(line, expression);
            if (!found.empty()) { patch[field] = field == "hitSeed" ? Json(found[1].str()) : number(found[1].str()); if (field == "hitSeed") patch["result"] = "已反查"; }
        }
        if (starts(line, {"原因:", "Seed结果:", "蛋帧结果:", "无蛋结果:", "下轮帧修正:", "观测差:", "修正模式:"})) patch["note"] = line;
        if (line == "本轮没有找到匹配个体" || line == "Seed容差内没有找到候选") patch["result"] = "无匹配个体";
        if (line.starts_with("本轮停止反查")) patch["result"] = "反查中止";
        if (starts(line, {"本轮离群跳过", "本轮结果波动较大，参数保持不变"})) patch.update({{"result", "校准跳过"}, {"note", line}});
        if (line.starts_with("多候选跨组筛选: 本轮候选")) { found = match(line, R"(本轮候选(\d+))"); if (!found.empty()) patch["candidateCount"] = number(found[1].str()); }
        if (starts(line, {"跨组候选尚未由共同区消歧", "跨组共同候选重新计算未通过识图校验"})) patch.update({{"result", "待消歧"}, {"note", line}});
        if (starts(line, {"目标获取未完成", "孵蛋Seed预校准反查失败", "本轮时间轴截止已错过"})) patch.update({{"result", "继续重试"}, {"note", line}});
        if (!patch.empty()) emit_({{"event", "script.round"}, {"number", number_}, {"data", patch}});
    }
}
void ScriptLogs::consume(const std::string& message) {
    std::lock_guard lock(mutex_);
    if (!mode_.empty()) record_rounds(message);
    if (diagnostics_) emit_({{"event", "script.diagnostic"}, {"kind", "ecs.output"}, {"message", message},
        {"hostTimestamp", std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count()}, {"monotonicNs", std::to_string(now_ns())}});
    if (mode_ != "compact") emit_({{"event", "script.log"}, {"message", message}});
    else for (const auto& line : lines(message)) if (const auto result = compact(line)) emit_({{"event", "script.log"}, {"message", *result}});
}
Json script_logs_command(const Json& params) {
    Json events = Json::array(); ScriptLogs logs(params.at("config"), [&](const Json& event) { events.push_back(event); });
    for (const auto& message : params.at("messages")) logs.consume(message.get<std::string>());
    return events;
}
}

#include "script_diagnostics.hpp"
#include "ecs_text.hpp"
#include "fingerprint.hpp"
#include <algorithm>
#include <charconv>
#include <fstream>

namespace poke {
Json script_runtime_files() {
    std::wstring filename(32768, L'\0');
    const auto length = GetModuleFileNameW(nullptr, filename.data(), DWORD(filename.size()));
    if (!length || length == filename.size()) throw Error("FILE_NOT_FOUND", "Cannot locate script runtime");
    filename.resize(length);
    const std::filesystem::path executable(filename);
    auto files = Json::array();
    for (const auto& path : {executable, executable.parent_path() / L"opencv_world4120.dll", executable.parent_path() / L"onnxruntime.dll"}) {
        if (!std::filesystem::is_regular_file(path)) continue;
        std::ifstream input(path, std::ios::binary);
        if (!input) throw Error("FILE_NOT_FOUND", "Cannot fingerprint script runtime");
        const std::string bytes((std::istreambuf_iterator<char>(input)), {});
        files.push_back({{"source", utf8(path.filename().wstring())}, {"sha256", sha256(bytes)}});
    }
    return files;
}
double diagnostic_milliseconds(double value) {
    // Fixed decimal conversion uses nearest/even rounding, as Python round(x, 3).
    char buffer[512];
    const auto encoded = std::to_chars(buffer, buffer + sizeof(buffer), value, std::chars_format::fixed, 3);
    if (encoded.ec != std::errc()) throw std::runtime_error("Cannot format diagnostic duration");
    double result = 0;
    const auto decoded = std::from_chars(buffer, encoded.ptr, result);
    if (decoded.ec != std::errc()) throw std::runtime_error("Cannot parse diagnostic duration");
    return result;
}
ScriptPhases::ScriptPhases(const ScriptSources& sources, Emit output) : output_(std::move(output)) {
    const std::vector<std::pair<std::u32string, std::string>> rules = {
        {U"识别抓捕对象名称优先OCR(", "ocr.name"}, {U"CheckCaptureShiny(", "image.shiny"}};
    for (const auto& [source, lines] : sources) {
        for (size_t i = 0; i < lines.size(); ++i) {
            const auto line = ecs::codepoints(lines[i]);
            for (const auto& [function, phase] : rules) {
                bool found = false;
                for (size_t at = 0; (at = line.find(U'=', at)) != line.npos;) {
                    ++at;
                    while (at < line.size() && ecs::whitespace(line[at])) ++at;
                    if (std::u32string_view(line).substr(at).starts_with(function)) { found = true; break; }
                }
                if (!found) continue;
                markers_[{source, int(i + 1)}] = {phase, true};
                for (size_t next = i + 1; next < lines.size(); ++next) {
                    if (!ecs::trim(ecs::codepoints(lines[next])).empty()) {
                        markers_[{source, int(next + 1)}] = {phase, false}; break;
                    }
                }
            }
        }
    }
}
void ScriptPhases::observe(const ecs::ExecutionPoint& point) {
    const auto& location = point.location;
    if (const auto marker = markers_.find({location.source, location.line}); marker != markers_.end()) {
        const auto& [phase, begin] = marker->second;
        const auto active = std::find_if(active_.begin(), active_.end(), [&](const auto& item) { return item.first == phase; });
        if (begin) {
            if (active == active_.end()) active_.emplace_back(phase, point.started_at);
            else active->second = point.started_at;
            output_({{"kind", "phase.begin"}, {"phase", phase}, {"source", location.source}, {"line", location.line}});
        } else if (active != active_.end()) {
            const auto elapsed = diagnostic_milliseconds((point.started_at - active->second) * 1000);
            active_.erase(active);
            output_({{"kind", "phase.end"}, {"phase", phase}, {"source", location.source}, {"line", location.line}, {"elapsedMs", elapsed}});
        }
    }
    if (point.duration_ms && *point.duration_ms >= 1000)
        output_({{"kind", "execution.wait"}, {"source", location.source}, {"line", location.line}, {"action", point.action}, {"durationMs", *point.duration_ms}});
}
void ScriptPhases::close() {
    for (const auto& [phase, started] : active_) output_({{"kind", "phase.interrupted"}, {"phase", phase}});
    active_.clear();
}
Json script_phases_command(const Json& params) {
    Json events = Json::array();
    ScriptPhases phases(params.at("sources").get<ScriptSources>(), [&](const Json& event) { events.push_back(event); });
    for (const auto& value : params.at("points")) {
        ecs::ExecutionPoint point;
        point.location = {value.at("source"), value.at("line"), 1};
        point.action = value.at("action"); point.started_at = value.at("started_at");
        if (!value.at("duration_ms").is_null()) point.duration_ms = value.at("duration_ms").get<int64_t>();
        phases.observe(point);
    }
    phases.close(); return events;
}
}

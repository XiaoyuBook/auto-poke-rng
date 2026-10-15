// Offline whole-script replay. Only camera observations, device replies and
// TIME are supplied by the fixture; the host's complete FRLG binding factory
// and the unmodified generated ECS control flow execute in runtime_core.
#include "ecs_runtime.hpp"
#include "ecs_value.hpp"
#include "fingerprint.hpp"
#include "frlg_script_bindings.hpp"
#include "script_logs.hpp"
#include <algorithm>
#include <fstream>
#include <iostream>

using namespace poke;
namespace {
Json normalize(Json value, const std::string& root) {
    if (value.is_string()) {
        auto text = value.get<std::string>(); size_t at = 0;
        while ((at = text.find(root, at)) != text.npos) { text.replace(at, root.size(), "<root>"); at += 6; }
        return text;
    }
    if (value.is_structured()) for (auto& item : value) item = normalize(item, root);
    return value;
}
}
int wmain(int argc, wchar_t** argv) {
    if (argc != 3) return 2;
    try {
        const auto root = std::filesystem::path(argv[1]);
        Json row; std::ifstream(std::filesystem::path(argv[2])) >> row;
        std::ifstream source(root / L"main.ecs", std::ios::binary);
        if (!source) throw std::runtime_error("Cannot read workflow main.ecs");
        const std::string text((std::istreambuf_iterator<char>(source)), std::istreambuf_iterator<char>());
        Json events = Json::array(); std::string trace_bytes;
        size_t trace_count = 0, request_count = 0, observation = 0;
        int64_t clock_ms = 0; bool cancelled = false, fault_fired = false;
        const auto fault = row.value("fault", Json());
        auto emit = [&](Json value) { events.push_back(normalize(std::move(value), utf8(root.wstring()))); };
        ScriptLogs logs({{"text", text}}, emit);
        auto request = [&](const std::string& method, const Json& params) {
            emit({{"request", method}, {"params", params}}); ++request_count;
            if (fault.is_object() && fault.value("request", size_t(0)) == request_count) {
                fault_fired = true;
                if (fault.at("kind") == "cancel") { cancelled = true; throw ecs::ScriptError("ScriptCancelled", "脚本已取消"); }
                throw std::runtime_error(fault.at("message").get<std::string>());
            }
            if (method == "controller.sequence") for (const auto& action : params.at("actions"))
                if (action.at("kind") == "wait") clock_ms += action.at("duration_ms").get<int64_t>();
        };
        auto next_observation = [&](const std::string& kind, const std::string& name, const Json& args) -> Json {
            const auto& sample = row.at("observations").at(observation);
            if (sample.at("kind") != kind || (kind == "label" ? sample.at("name") != name : sample.at("args") != args))
                throw std::runtime_error("Unexpected recorded camera observation: " + name);
            emit({{"observation", observation++}}); return sample.at("value");
        };
        Json done{{"event", "script.done"}, {"status", "completed"}};
        try {
            const auto program = ecs::compile(text, "main.ecs", root);
            std::map<std::string, std::vector<std::string>> sources;
            sources["main.ecs"] = ecs::split_lines(text);
            for (const auto& library : program.libraries) sources[library.source] = ecs::split_lines(library.text);
            ecs::RuntimeOptions options;
            options.cancelled = [&] { return cancelled; };
            options.extern_functions = frlg::bind_script_project(root,
                [&](const auto& message) { logs.consume(message); },
                [&](const Json& state) { emit({{"event", "script.bingo"}, {"state", state}}); }, {}, options.cancelled);
            options.extern_functions["OCR"] = [&](const Json& args) { return next_observation("ocr", "OCR", args); };
            const auto metadata = program.metadata();
            for (const auto& label : metadata.at("external_labels")) {
                const auto name = label.get<std::string>();
                options.external_getters[name] = [&, name] { return next_observation("label", name, {}); };
            }
            options.print = [&](const auto& message, bool newline) { logs.consume(message + (newline ? "\n" : "")); };
            options.alert = [&](const auto& message) { logs.consume(message); };
            options.monotonic_ns = [&] { return ++clock_ms * 1'000'000; };
            options.wait = [&](int64_t ms) { request("controller.sequence", {{"actions", Json::array({{{"kind", "wait"}, {"duration_ms", ms}}})}}); };
            options.device = [&](const std::string& operation, const Json& args) {
                if (operation == "press_buttons" || operation == "release_buttons") request("controller.key", {{"key", args.at(0)}, {"down", operation == "press_buttons"}});
                else if (operation == "set_stick") request("controller.stick", {{"side", args.at(0)}, {"x", args.at(1)}, {"y", args.at(2)}});
                else if (operation == "click_buttons") request("controller.sequence", {{"actions", Json::array({
                    {{"kind", "button"}, {"key", args.at(0)}, {"down", true}}, {{"kind", "wait"}, {"duration_ms", args.at(1)}}, {{"kind", "button"}, {"key", args.at(0)}, {"down", false}}})}});
                else if (operation == "click_stick") request("controller.sequence", {{"actions", Json::array({
                    {{"kind", "stick"}, {"side", args.at(0)}, {"x", args.at(1)}, {"y", args.at(2)}}, {{"kind", "wait"}, {"duration_ms", args.at(3)}}, {{"kind", "stick"}, {"side", args.at(0)}, {"x", 128}, {"y", 128}}})}});
                else throw std::runtime_error("Unexpected device operation: " + operation);
            };
            options.trace = [&](const ecs::ExecutionPoint& point) {
                if (++trace_count > 250000) throw std::runtime_error("Replay exceeded its independent trace bound");
                trace_bytes += normalize(point.json(false), utf8(root.wstring())).dump() + '\n';
                if (fault.is_object() && !fault_fired && fault.contains("source_text")) {
                    const auto line = ecs::encode_utf8(ecs::trim(ecs::codepoints(sources.at(point.location.source).at(size_t(point.location.line - 1)))));
                    auto source_name = point.location.source;
                    if (source_name.starts_with(utf8(root.wstring()) + "\\")) source_name.erase(0, utf8(root.wstring()).size() + 1);
                    std::replace(source_name.begin(), source_name.end(), '\\', '/');
                    if (fault.at("source_text") == line && (!fault.contains("action") || point.action.starts_with(fault.at("action").get<std::string>()))
                        && (!fault.contains("source") || fault.at("source") == source_name)) {
                        fault_fired = true;
                        if (fault.at("kind") == "cancel") cancelled = true;
                        else throw std::runtime_error(fault.at("message").get<std::string>());
                    }
                }
            };
            request("script.acquire", Json::object());
            // Camera preflight is outside this virtual-boundary replay, just as
            // in the frozen Python host wrapper. No video lease is advertised.
            emit({{"event", "script.started"}, {"requiresVideo", false}, {"videoSession", nullptr}});
            ecs::evaluate(program, options);
        } catch (const ecs::ScriptError& error) {
            done["status"] = error.type == "ScriptCancelled" ? "cancelled" : "failed";
            if (error.type != "ScriptCancelled") {
                done["message"] = error.what();
                if (error.location) {
                    const auto relative = std::filesystem::path(wide(error.location->source)).lexically_relative(root);
                    done.update({{"source", relative.empty() || *relative.begin() == L".." ? error.location->source : utf8(relative.generic_wstring())},
                        {"line", error.location->line}, {"column", error.location->column}});
                }
            }
        } catch (const std::exception& error) { done.update({{"status", "failed"}, {"message", error.what()}}); }
        emit(done);
        if (!row.value("allow_unconsumed",false) && observation != row.at("observations").size()) throw std::runtime_error("Unconsumed camera observations: " + std::to_string(observation));
        Json output={{"events", events}, {"trace_sha256", sha256(trace_bytes)}, {"trace_count", trace_count},
            {"clock_ms", clock_ms}, {"request_count", request_count}, {"fault_fired", fault_fired}};
        if(row.value("allow_unconsumed",false))output["observations_used"]=observation;
        std::cout << output.dump() << '\n';
        return 0;
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

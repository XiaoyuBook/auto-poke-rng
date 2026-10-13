#include "ecs_runtime.hpp"
#include <atomic>
#include <filesystem>
#include <fstream>
#include <future>
#include <iostream>
#include <limits>
#include <random>
#include <sstream>
#include <thread>

using namespace poke;
using namespace poke::ecs;
namespace {
Json normalize(Json value, const std::string& root) {
    if (value.is_string()) {
        auto text = value.get<std::string>();
        size_t position = 0;
        while ((position = text.find(root, position)) != text.npos) { text.replace(position, root.size(), "<root>"); position += 6; }
        return text;
    }
    if (value.is_structured()) for (auto& item : value) item = normalize(item, root);
    return value;
}
bool contains(const Json& values, const std::string& name) { return std::find(values.begin(), values.end(), name) != values.end(); }
}
int main(int argc, char** argv) {
    if (argc != 2) return 2;
    Json fixture; std::ifstream(std::filesystem::path(wide(argv[1]))) >> fixture;
    const auto root = std::filesystem::temp_directory_path() / wide("ECS 执行测试-" + uuid());
    std::filesystem::create_directories(root);
    int failures = 0, count = 0;
    for (const auto& row : fixture["cases"]) {
        if (row["kind"] != "run") continue;
        const auto directory = root / std::to_wstring(count++);
        if (row.contains("libraries")) {
            std::filesystem::create_directories(directory / L"lib");
            for (const auto& [name, content] : row["libraries"].items()) {
                const auto file = directory / L"lib" / wide(name);
                std::filesystem::create_directories(file.parent_path());
                std::ofstream(file, std::ios::binary) << content.get<std::string>();
            }
        }
        auto output = Json::array(), calls = Json::array(), trace = Json::array();
        Json actual;
        try {
            const auto program = compile(row["text"],row["source"],row.contains("libraries") ? std::optional(directory) : std::nullopt);
            RuntimeOptions options;
            options.print = [&](const auto& message, bool newline) {output.push_back(message + (newline ? "\n" : ""));};
            options.alert = [&](const auto& message) {output.push_back(message);};
            options.trace = [&](const auto& point) {trace.push_back(point.json(false));};
            options.cancelled = [&] {return row.contains("cancel_after") && trace.size() >= row["cancel_after"].get<size_t>();};
            options.wait = [&](int64_t ms) {calls.push_back({"wait",ms});};
            options.beep = [&](int64_t frequency, int64_t ms) {calls.push_back({"beep",frequency,ms});};
            if (row.value("pad",true)) options.device = [&](const auto& name, const auto& args) {
                Json call = Json::array({name}); for (const auto& value : args) call.push_back(value); calls.push_back(call);
            };
            std::mt19937 random; std::ostringstream serialized;
            for (const auto& word : fixture.at("random_state")) serialized << word.get<uint32_t>() << ' ';
            std::istringstream input(serialized.str()); input >> random;
            if (!input) throw std::runtime_error("Invalid reference MT state");
            options.random_word = [&] {return random();};
            int64_t clock = 0;
            if (row.contains("clock_step_ms")) options.monotonic_ns = [&] {clock += row["clock_step_ms"].get<int64_t>() * 1'000'000; return clock;};
            const auto metadata = program.metadata();
            size_t getter_index = 0;
            for (const auto& label : metadata["external_labels"]) {
                const auto name = label.get<std::string>();
                if (contains(row.value("missing_getters",Json::array()),name)) continue;
                options.external_getters[name] = [&,name] {
                    calls.push_back({"getter",name});
                    if (row.contains("getter_samples")) {
                        const auto& sample = row["getter_samples"].at(getter_index++);
                        if (sample["name"] != name) throw std::runtime_error("Unexpected replay getter: " + name);
                        return sample["value"];
                    }
                    return row.value("getters",Json::object()).value(name,Json(87));
                };
            }
            auto callback = [&](const std::string& name, const Json& args) -> Json {
                auto call = Json::array({"extern",name}); for (const auto& value : args) call.push_back(value); calls.push_back(call);
                if (name == "cancelled") throw ScriptError("ScriptCancelled","stopped during native scan");
                if (name == "failed") throw std::runtime_error("固定 EXTERN 错误");
                // The frozen Python hook evaluates dict.get's default eagerly.
                // Preserve even this hook error; never change golden expectations
                // to conceal a mismatch between the two recording adapters.
                int64_t sum = 0;
                if (name != "OCR") for (const auto& value : args) {
                    if (value.is_string()) throw std::runtime_error("unsupported operand type(s) for +: 'int' and 'str'");
                    sum += value.get<int64_t>();
                }
                if (row.contains("extern_result")) return row["extern_result"];
                return name == "OCR" ? Json("识别文本") : Json(sum);
            };
            auto record = [&](const Unit& unit) {
                for (const auto& s : unit.statements) if (s->kind == Statement::Extern && !contains(row.value("missing_externs",Json::array()),s->name))
                    options.extern_functions[s->name] = [&,name=s->name](const Json& args) {return callback(name,args);};
            };
            for (const auto& unit : program.libraries) record(unit);
            record(program.main);
            if (!contains(row.value("missing_externs",Json::array()),"OCR")) options.extern_functions["OCR"] = [&](const Json& args) {return callback("OCR",args);};
            const auto value = evaluate(program,options);
            if (row.contains("getter_samples") && getter_index != row["getter_samples"].size()) throw std::runtime_error("Unconsumed replay getter samples");
            actual = {{"result",{{"value",encode_value(value)},{"output",output},{"calls",encode_value(calls)},{"trace",trace},{"metadata",program.metadata()}}}};
        } catch (const ScriptError& error) {
            actual = {{"error",error.json()},{"partial",{{"output",output},{"calls",encode_value(calls)},{"trace",trace}}}};
        } catch (const std::exception& error) {actual = {{"unexpected",error.what()}};}
        actual = normalize(actual,utf8(directory.wstring()));
        Json expected; for (const auto* key : {"result","error","partial"}) if (row.contains(key)) expected[key] = row[key];
        if (actual != expected) {++failures; std::cerr << row["id"] << ' ' << Json::diff(expected,actual).dump() << '\n';}
    }
    // Real cooperative waits, including a duration that would overflow a
    // steady_clock time_point if converted to nanoseconds and added directly.
    // The 50ms observation and 1s wake bound test cancellation/liveness only;
    // they are not a hardware timing or millisecond-accuracy assertion.
    for (const auto duration : {int64_t(5000), std::numeric_limits<int64_t>::max()}) {
        std::atomic<bool> cancel = false;
        std::atomic<int> device_calls = 0;
        std::promise<void> entered;
        std::promise<Json> completion;
        auto started = entered.get_future();
        auto done = completion.get_future();
        const auto program = compile("WAIT 5000\nA 50", "取消.ecs");
        RuntimeOptions options;
        options.cancelled = [&] {return cancel.load();};
        options.wait = [&](int64_t) {entered.set_value(); cancellable_wait(duration, options.cancelled);};
        options.device = [&](const auto&, const auto&) {++device_calls;};
        std::jthread worker([&] {
            try {evaluate(program, options); completion.set_value({{"unexpected","completed"}});}
            catch (const ScriptError& error) {completion.set_value(error.json());}
            catch (const std::exception& error) {completion.set_value({{"unexpected",error.what()}});}
        });
        const bool waiting = started.wait_for(1s) == std::future_status::ready && done.wait_for(50ms) == std::future_status::timeout;
        cancel = true;
        const bool stopped = done.wait_for(1s) == std::future_status::ready;
        worker.join();
        const auto result = done.get();
        const auto expected = ScriptError("ScriptCancelled", "脚本已取消", Location{"取消.ecs",1,1}).json();
        if (!waiting || !stopped || device_calls != 0 || result != expected) {
            ++failures; std::cerr << "wait cancellation " << duration << ' ' << result.dump() << '\n';
        }
    }
    // Only the unique test-owned directory is removed.
    std::filesystem::remove_all(root);
    std::cout << count << " execution cases; " << failures << " failures\n";
    return failures ? 1 : 0;
}

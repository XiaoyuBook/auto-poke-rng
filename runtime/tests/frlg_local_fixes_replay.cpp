#include "ecs_runtime.hpp"
#include "frlg_script_bindings.hpp"
#include "frlg_project.hpp"
#include <fstream>
#include <iostream>

using namespace poke;
int wmain(int argc, wchar_t** argv) {
    if (argc != 2) return 2;
    const std::filesystem::path root(argv[1]);
    Json fixture; std::ifstream(root / L"reference.json") >> fixture;
    const auto blobs = root / L"blobs";
    const auto read = [&](const Json& key) { return frlg::project::read_bytes(blobs / wide(key.get<std::string>())); };
    int failures = 0, count = 0;
    for (const auto& row : fixture.at("cases")) {
        const auto directory = root / L"projects" / std::to_wstring(count++);
        std::filesystem::create_directories(directory / L"lib");
        for (const auto& [name, key] : row.at("libraries").items()) frlg::project::write_bytes(directory / L"lib" / wide(name), read(key));
        for (const auto& [name, key] : row.at("project").items()) frlg::project::write_bytes(directory / wide(name), read(key));
        Json output = Json::array(), device = Json::array(), waits = Json::array();
        size_t cursor = 0;
        try {
            ecs::Program program;
            if (row.at("libraries").empty()) program = ecs::compile(read(row.at("text")), "local-fix-probe.ecs", directory);
            else {
                // The preserved IV tests replace an already-validated Python
                // AST to omit unrelated startup statements. Reproduce that
                // test boundary; generated production projects are separately
                // compiled through the real ScriptRunner validation path.
                program.main = ecs::parse_text(read(row.at("text")), "local-fix-probe.ecs");
                for (const auto& [name, key] : row.at("libraries").items())
                    program.libraries.push_back(ecs::parse_text(read(key), name, true));
            }
            const auto native = frlg::bind_script_project(directory, {}, {}, {}, {});
            const auto sample = [&](const std::string& kind, const std::string& name, const Json& args = Json::array()) -> Json {
                if (cursor >= row.at("samples").size()) throw std::runtime_error("Unexpected extra callback: " + name);
                const auto& expected = row.at("samples")[cursor++];
                if (expected.at("kind") != kind || expected.at("name") != name || (kind == "extern" && expected.at("args") != args))
                    throw std::runtime_error("Callback order/arguments differ: " + name);
                if (expected.value("native", false)) {
                    const auto value = native.at(name)(args);
                    if (value != expected.at("result")) throw std::runtime_error("Native stat/IV result differs: " + name);
                    return value;
                }
                return expected.at("result");
            };
            ecs::RuntimeOptions options;
            options.print = [&](const auto& text, bool newline) { output.push_back(text + (newline ? "\n" : "")); };
            options.wait = [&](int64_t duration) { waits.push_back(duration); };
            options.device = [&](const auto& name, const Json& args) {
                auto call = Json::array({name}); for (const auto& value : args) call.push_back(value); device.push_back(call);
            };
            const auto metadata = program.metadata();
            for (const auto& label : metadata.at("external_labels")) {
                const auto name = label.get<std::string>(); options.external_getters[name] = [&, name] { return sample("getter", name); };
            }
            for (const auto& expected : row.at("samples")) if (expected.at("kind") == "extern") {
                const auto name = expected.at("name").get<std::string>();
                options.extern_functions[name] = [&, name](const Json& args) { return sample("extern", name, args); };
            }
            const auto result = ecs::evaluate(program, options);
            const Json actual = {{"output", output}, {"device", device}, {"waits", waits}, {"result", result}};
            const Json expected = {{"output", row.at("output")}, {"device", row.at("device")}, {"waits", row.at("waits")}, {"result", row.at("result")}};
            if (actual != expected || cursor != row.at("samples").size()) {
                ++failures; std::cerr << row.at("id") << ' ' << Json::diff(expected, actual).dump() << '\n';
            }
        } catch (const std::exception& error) { ++failures; std::cerr << row.at("id") << ' ' << error.what() << '\n'; }
    }
    std::cout << count << " local FRLG execution probes; " << failures << " failures\n";
    return failures ? 1 : 0;
}

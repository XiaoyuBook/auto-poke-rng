#include "keyboard.hpp"
#include <filesystem>
#include <fstream>
#include <iostream>

int main(int argc, char** argv) {
    using namespace poke;
    if (argc != 2) return 2;
    Json fixture;
    std::ifstream(std::filesystem::path(argv[1])) >> fixture;
    int failures = 0, transitions = 0;
    for (const auto& row : fixture["cases"]) {
        KeyboardState state;
        state.set_keys(row["keys"].get<std::set<int64_t>>());
        state.set_enabled(row["enabled"]);
        Json actual = Json::array();
        for (const auto& command : row["commands"]) {
            Json result = nullptr, events = Json::array();
            if (command.contains("keys")) state.set_keys(command["keys"].get<std::set<int64_t>>());
            else if (command.contains("enabled")) state.set_enabled(command["enabled"]);
            else {
                const auto value = state.transition(command.value("code", 0), command["message"], command["vk"], command.value("control", false));
                result = value.capture ? Json(1) : fixture["call_next_return"];
                if (!value.event.is_null()) events.push_back(value.event);
            }
            actual.push_back({{"return", result}, {"events", events}, {"pressed", state.pressed()}});
            ++transitions;
        }
        if (row["result"] != actual) {
            ++failures;
            std::cerr << row["id"] << " " << Json::diff(row["result"], actual).dump() << "\n";
        }
    }
    std::cout << transitions << " transitions; " << failures << " failures\n";
    return failures ? 1 : 0;
}

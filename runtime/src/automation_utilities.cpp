#include "automation_utilities.hpp"
#include "ecs_value.hpp"
#include <atomic>
#include <charconv>
#include <iostream>
#include <thread>

namespace poke::automation {
std::string python_type(const Json& value) {
    if (value.is_null()) return "NoneType";
    if (value.is_boolean()) return "bool";
    if (value.is_number_integer()) return "int";
    if (value.is_number_float()) return "float";
    if (value.is_string()) return "str";
    return value.is_array() ? "list" : "dict";
}
namespace {
const Json& required(const Json& object, const std::string& key) {
    if (!object.contains(key)) throw Error("KeyError", ecs::repr(Json(key)));
    return object.at(key);
}
}
std::array<uint32_t, 4> seed_words(const Json& words) {
    if (words.size() != 4) throw Error("ValueError", "Seed[0-3] input must contain exactly four hex words");
    std::array<uint32_t, 4> result{};
    for (size_t i = 0; i < result.size(); ++i) {
        const auto& value = words.at(i);
        if (!value.is_string()) throw Error("AttributeError", "'" + python_type(value) + "' object has no attribute 'strip'");
        auto text = ecs::trim(ecs::codepoints(value.get<std::string>()));
        if (text.size() >= 2 && text[0] == U'0' && (text[1] == U'x' || text[1] == U'X')) text.erase(0, 2);
        const auto label = "S" + std::to_string(i);
        if (text.empty()) throw Error("ValueError", label + " must not be empty");
        if (text.size() > 8) throw Error("ValueError", label + " must fit in 8 hexadecimal digits");
        for (const auto c : text)
            if (!((c >= U'0' && c <= U'9') || (c >= U'a' && c <= U'f') || (c >= U'A' && c <= U'F')))
                throw Error("ValueError", label + " must be hexadecimal");
        const auto ascii = ecs::encode_utf8(text);
        std::from_chars(ascii.data(), ascii.data() + ascii.size(), result[i], 16);
    }
    return result;
}
Json utility_command(const Json& config, const CancelCheck& cancelled) {
    const auto command = config.value("command", std::string());
    if (command == "delay-estimate") return estimate_delay_profile(required(config, "profile"));
    if (command == "tid-preview") {
        const auto words = seed_words(required(config, "seed"));
        const auto& threshold = required(config, "frame_threshold");
        if (threshold.is_string()) throw Error("TypeError", "can only concatenate str (not \"int\") to str");
        if (!threshold.is_number() && !threshold.is_boolean()) throw Error("TypeError", "unsupported operand type(s) for +: '" + python_type(threshold) + "' and 'int'");
        if (threshold.is_number_float()) {
            if (threshold.get<double>() < -1) throw Error("ValueError", "max_advances must be non-negative");
            throw Error("TypeError", "'float' object cannot be interpreted as an integer");
        }
        const ecs::Integer count = (threshold.is_boolean() ? ecs::Integer(threshold.get<bool>()) : ecs::integer(threshold)) + 1;
        if (count < 0) throw Error("ValueError", "max_advances must be non-negative");
        if (count > UINT32_MAX) throw Error("OverflowError", "TID range exceeds native generator range");
        const auto rows = generate_ids(words, 0, count.convert_to<uint32_t>(), cancelled);
        Json frames = Json::array(); for (const auto& row : rows) frames.push_back(row.at("advances"));
        const auto elapsed = tid_elapsed(words, frames, 0, cancelled);
        if (cancelled && cancelled()) throw Error("Cancelled", "自动流程已停止");
        return {{"id_states", rows}, {"id_elapsed_seconds", elapsed}};
    }
    throw Error("INVALID_ARGUMENT", "Unknown automation utility command: " + command);
}
void run_utility_host(std::istream& input, const Emit& emit, const Json& config) {
    auto cancelled = std::make_shared<std::atomic<bool>>(false);
    // One-shot host: the parent closes stdin after result/done. Shared state
    // outlives calculation if the reader is still in the blocking pipe read.
    std::thread([&input, cancelled] {
        std::string line;
        while (std::getline(input, line)) {
            try {
                const auto message = Json::parse(line);
                if (message.value("command", std::string()) == "stop") *cancelled = true;
            } catch (const std::exception&) { *cancelled = true; }
        }
        *cancelled = true;
    }).detach();
    try {
        const auto result = utility_command(config, [cancelled] { return cancelled->load(); });
        if (*cancelled) throw Error("Cancelled", "自动流程已停止");
        emit({{"event", "result"}, {"result", result}});
    } catch (const std::exception& error) {
        emit({{"event", "done"}, {"status", *cancelled ? "stopped" : "failed"}, {"message", error.what()}});
    }
}
}

#include "audio_reader.hpp"
#include "ecs_value.hpp"
#include "fingerprint.hpp"
#include <cstring>

namespace poke {
namespace {
[[noreturn]] void bad_block() { throw Error("RuntimeError", "Invalid audio block or changed format"); }
[[noreturn]] void bad_batch() { throw Error("RuntimeError", "Invalid audio batch"); }
std::string header(const httplib::Response& response, const std::string& name) {
    const auto key = "X-Audio-" + name;
    if (!response.has_header(key)) throw Error("KeyError", ecs::repr(Json(key)));
    return response.get_header_value(key);
}
Json header_integer(const httplib::Response& response, const std::string& name) { return ecs::integer_value(ecs::parse_integer(ecs::codepoints(header(response, name)))); }
Json snapshot(const AudioRead& read) {
    const auto& b = *read.block;
    return {{"session", b.session}, {"sequence", b.sequence}, {"timestamp_ns", static_cast<int64_t>(b.timestamp_ns)},
        {"received_ns", static_cast<int64_t>(b.received_ns)}, {"sample_rate", b.sample_rate}, {"channels", b.channels},
        {"frames", b.samples.size() / b.channels}, {"skipped", read.skipped}, {"discontinuity", b.discontinuity},
        {"timestamp_error", b.timestamp_error}, {"silent", b.silent},
        {"pcm", sha256(std::string(reinterpret_cast<const char*>(b.samples.data()), b.samples.size() * sizeof(float)))}};
}
}
AudioReader::AudioReader(Json descriptor, uint64_t cursor) : source_(std::move(descriptor)), cursor_(cursor) {
    if (!source_.is_object() || source_.value("status", Json()) != "connected" || source_.value("format", Json()) != "f32le")
        throw Error("ValueError", "Audio source is not connected or has an unsupported format");
    // cpp-httplib has no implicit system proxy, keeping the local token local.
    client_ = std::make_unique<httplib::Client>(source_.at("baseUrl").get<std::string>());
    client_->set_connection_timeout(0, 400000); client_->set_read_timeout(0, 400000); client_->set_write_timeout(0, 400000);
    // 0.20.1's integer Client overload is declared without a forwarding
    // definition; the documented duration overload forwards to ClientImpl.
    client_->set_max_timeout(400ms);
}
bool AudioReader::batch() const { return source_.value("batchVersion", Json()) == 1; }
void AudioReader::stop() { client_->stop(); }
std::optional<httplib::Response> AudioReader::request(const std::string& mode, int max_blocks) {
    httplib::Params params{{"session", source_.at("session").get<std::string>()}, {"after", std::to_string(cursor_)}, {"mode", mode}};
    if (mode == "batch") params.emplace("max_blocks", std::to_string(max_blocks));
    const size_t limit = 16 * 1024 * 1024 + (mode == "batch" ? 65540 : 0);
    std::string body; bool exceeded = false;
    const auto response = client_->Get("/audio", params, {{"Authorization", "Bearer " + source_.at("token").get<std::string>()}},
        [&](const char* data, size_t size) { if (size > limit - body.size()) { exceeded = true; return false; } body.append(data, size); return true; });
    if (exceeded) throw Error("RuntimeError", "Audio response exceeds limit");
    if (!response) throw Error("RuntimeError", "Audio read failed");
    if (response->status == 204) return {};
    if (response->status >= 400) {
        const std::map<int, std::string> messages{{409, "Audio source session changed"}, {503, "Audio source stopped or data is stale"}, {401, "Audio reader authorization failed"}};
        throw Error("RuntimeError", messages.contains(response->status) ? messages.at(response->status) : "Audio read failed: HTTP " + std::to_string(response->status));
    }
    auto result = *response; result.body = std::move(body); return result;
}
AudioRead AudioReader::decode(const Json& metadata, const std::string& pcm, size_t offset, uint64_t cursor) const {
    const auto frames = ecs::integer(metadata.at("frames")), rate = ecs::integer(metadata.at("sample_rate")), channels = ecs::integer(metadata.at("channels"));
    const auto sequence = ecs::integer(metadata.at("sequence")), skipped = ecs::integer(metadata.at("skipped"));
    const ecs::Integer length = frames * channels * 4;
    if (metadata.at("session") != source_.at("session") || sequence <= cursor || metadata.at("sample_rate") != source_.at("sampleRate") ||
        metadata.at("channels") != source_.at("channels") || frames <= 0 || frames > rate || length <= 0 || length > 16 * 1024 * 1024 ||
        length > pcm.size() - offset || skipped != (cursor ? sequence - cursor - 1 : ecs::Integer(0))) bad_block();
    auto block = std::make_shared<AudioBlock>(); block->session = metadata.at("session");
    block->sequence = sequence.convert_to<uint64_t>(); block->sample_rate = rate.convert_to<uint32_t>(); block->channels = channels.convert_to<uint32_t>();
    block->timestamp_ns = metadata.at("timestamp_ns").get<uint64_t>(); block->received_ns = metadata.at("received_ns").get<uint64_t>();
    block->discontinuity = metadata.at("discontinuity"); block->timestamp_error = metadata.at("timestamp_error"); block->silent = metadata.at("silent");
    block->samples.resize(length.convert_to<size_t>() / 4); std::memcpy(block->samples.data(), pcm.data() + offset, length.convert_to<size_t>());
    return {block, skipped.convert_to<uint64_t>()};
}
std::optional<AudioRead> AudioReader::read(bool next) {
    const auto response = request(next ? "next" : "latest");
    if (!response) return {};
    Json data{{"session", header(*response, "Session")}};
    for (const auto& [name, key] : std::vector<std::pair<std::string, std::string>>{{"Sequence", "sequence"}, {"Timestamp-Ns", "timestamp_ns"},
        {"Received-Ns", "received_ns"}, {"Sample-Rate", "sample_rate"}, {"Channels", "channels"}, {"Frames", "frames"}, {"Skipped", "skipped"}}) data[key] = header_integer(*response, name);
    for (const auto& [name, key] : std::vector<std::pair<std::string, std::string>>{{"Discontinuity", "discontinuity"}, {"Timestamp-Error", "timestamp_error"}, {"Silent", "silent"}}) data[key] = ecs::integer(header_integer(*response, name)) != 0;
    if (header(*response, "Format") != "f32le") throw Error("RuntimeError", "Invalid audio format");
    if (ecs::integer(data.at("frames")) * ecs::integer(data.at("channels")) * 4 != response->body.size()) bad_block();
    const auto decoded = decode(data, response->body, 0, cursor_); cursor_ = decoded.block->sequence; return decoded;
}
std::vector<AudioRead> AudioReader::read_many(int max_blocks) {
    if (max_blocks < 1 || max_blocks > 64) throw Error("ValueError", "Audio batch size must be 1-64");
    if (!batch()) { const auto value = read(); return value ? std::vector<AudioRead>{*value} : std::vector<AudioRead>{}; }
    const auto response = request("batch", max_blocks); if (!response) return {};
    try {
        const auto& body = response->body;
        if (header(*response, "Format") != "f32le-batch-v1" || body.size() < 4) bad_batch();
        uint32_t size = 0; for (int i = 0; i < 4; ++i) size |= uint32_t(static_cast<unsigned char>(body[i])) << (8 * i);
        if (!size || size > 65536 || body.size() < 4 + size) bad_batch();
        const auto metadata = Json::parse(body.substr(4, size)); const auto entries = metadata.at("blocks");
        if (metadata.at("version") != 1 || !entries.is_array() || entries.empty() || entries.size() > size_t(max_blocks)) bad_batch();
        std::vector<AudioRead> blocks; auto cursor = cursor_; size_t offset = 4 + size;
        for (const auto& entry : entries) {
            for (const auto key : {"sequence", "timestamp_ns", "received_ns", "sample_rate", "channels", "frames", "skipped"}) if (!entry.at(key).is_number_integer()) bad_batch();
            for (const auto key : {"discontinuity", "timestamp_error", "silent"}) if (!entry.at(key).is_boolean()) bad_batch();
            const ecs::Integer length = ecs::integer(entry.at("frames")) * ecs::integer(entry.at("channels")) * 4;
            if (length <= 0 || length > body.size() - offset) bad_batch();
            auto decoded = decode(entry, body, offset, cursor); offset += length.convert_to<size_t>(); cursor = decoded.block->sequence; blocks.push_back(std::move(decoded));
        }
        if (offset != body.size()) bad_batch();
        cursor_ = cursor; return blocks;
    } catch (const Json::exception&) { bad_batch(); }
      catch (const Error& error) { if (error.code == "KeyError" || error.code == "ValueError" || error.code == "TypeError") bad_batch(); throw; }
}
Json audio_reader_command(const Json& params) {
    AudioReader reader(params.at("descriptor"), params.value("cursor", uint64_t(0))); Json results = Json::array();
    for (const auto& operation : params.at("operations")) {
        try {
            Json result; const auto method = operation.at("method");
            if (method == "batch") {
                const auto limit = operation.at("max_blocks");
                if (!limit.is_number_integer() || limit < 1 || limit > 64) throw Error("ValueError", "Audio batch size must be 1-64");
                result = Json::array(); for (const auto& read : reader.read_many(limit.get<int>())) result.push_back(snapshot(read));
            } else { const auto value = reader.read(method != "latest"); result = value ? snapshot(*value) : Json(nullptr); }
            results.push_back({{"result", result}, {"cursor", reader.cursor()}});
        } catch (const Error& error) { results.push_back({{"error", {{"type", error.code}, {"message", error.what()}}}, {"cursor", reader.cursor()}}); }
          catch (const ecs::ScriptError& error) { results.push_back({{"error", {{"type", error.type}, {"message", error.what()}}}, {"cursor", reader.cursor()}}); }
    }
    return results;
}
}

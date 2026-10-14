// Frozen log-only FRLG audio observation. OpenCV supplies DFT/correlation;
// Windows MMIO supplies the WAV reader. No devices or decisions are owned here.
#include "frlg_audio.hpp"
#include "ecs_value.hpp"
#include "fingerprint.hpp"
#include <mmsystem.h>
#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <array>
#include <charconv>
#include <cmath>
#include <fstream>
#include <numbers>

namespace poke::frlg_audio {
namespace {
[[noreturn]] void invalid(const std::string& message) { throw Error("ValueError", message); }
std::string strip(const std::string& text) { return ecs::encode_utf8(ecs::trim(ecs::codepoints(text))); }
int64_t packet_end(const AudioRead& read) {
    const auto& b = *read.block;
    return static_cast<int64_t>(b.timestamp_ns) + static_cast<int64_t>(b.samples.size() / b.channels) * 1'000'000'000LL / b.sample_rate;
}
int64_t floor_div(int64_t numerator, int64_t denominator) {
    const auto quotient = numerator / denominator, remainder = numerator % denominator;
    return remainder < 0 ? quotient - 1 : quotient;
}
std::vector<AudioRead> relevant(const std::vector<AudioRead>& blocks, int64_t start, int64_t end) {
    std::vector<AudioRead> result;
    for (const auto& block : blocks) if (static_cast<int64_t>(block.block->timestamp_ns) < end && packet_end(block) > start) result.push_back(block);
    return result;
}
std::vector<float> read_pcm(const std::filesystem::path& path) {
    std::ifstream input(path, std::ios::binary | std::ios::ate);
    if (!input) throw Error("FILE_NOT_FOUND", "Cannot read PCM fixture");
    const auto length = input.tellg();
    if (length < 0 || length > 64 * 1024 * 1024 || length % 4 != 0) invalid("Invalid PCM size");
    std::vector<float> values(static_cast<size_t>(length) / 4); input.seekg(0); input.read(reinterpret_cast<char*>(values.data()), length);
    if (!input) throw Error("IO_ERROR", "Cannot read PCM fixture");
    return values;
}
Pcm fixture_pcm(const Json& value, const std::filesystem::path& root) { return {value.at("sample_rate"), value.at("channels"), read_pcm(root / wide(value.at("blob").get<std::string>()))}; }
}
double round_decimal(double value, int digits) {
    char buffer[512];
    const auto encoded = std::to_chars(buffer, buffer + sizeof(buffer), value, std::chars_format::fixed, digits);
    if (encoded.ec != std::errc()) invalid("Cannot round audio diagnostic value");
    double result = 0; const auto decoded = std::from_chars(buffer, encoded.ptr, result);
    if (decoded.ec != std::errc()) invalid("Cannot parse audio diagnostic value");
    return result;
}
Json Gate::json() const { return {{"source", source}, {"name", name}, {"first", first}, {"last", last}, {"start", start}, {"end", end}, {"wait_ms", wait_ms}, {"window_ms", window_ms}, {"returns", returns}}; }
std::vector<Gate> encounter_gates(const ScriptSources& sources) {
    std::vector<Gate> gates;
    const std::map<std::string, int> waits{{"甜甜香气", 10000}, {"碎岩", 8500}, {"钓鱼", 5500}};
    for (const auto& [source, lines] : sources) {
        if (std::filesystem::path(wide(source)).filename() != L"17_获取_野生目标.ecs") continue;
        for (size_t first = 0; first < lines.size(); ++first) {
            const auto declaration = ecs::codepoints(lines[first]);
            if (!declaration.starts_with(U"FUNC") || declaration.size() < 6 || !ecs::whitespace(declaration[4])) continue;
            size_t at = 4; while (at < declaration.size() && ecs::whitespace(declaration[at])) ++at;
            const auto open = declaration.find(U'(', at);
            if (open == declaration.npos || open == at) continue;
            const auto word = declaration.substr(at, open - at);
            if (std::any_of(word.begin(), word.end(), ecs::whitespace)) continue;
            const auto name = ecs::encode_utf8(word); if (!waits.contains(name)) continue;
            size_t last = first + 1; while (last < lines.size() && strip(lines[last]) != "ENDFUNC") ++last;
            std::vector<size_t> starts, names, checks;
            for (size_t i = first; i < last; ++i) {
                if (strip(lines[i]) == "WAIT " + std::to_string(waits.at(name))) starts.push_back(i);
                if (lines[i].find("= 识别抓捕对象名称优先OCR(") != std::string::npos) names.push_back(i);
                if (lines[i].find("= CheckCaptureShiny(") != std::string::npos) checks.push_back(i);
            }
            if (starts.size() != 1 || names.size() != 1 || checks.size() != 1 || starts[0] >= names[0] || names[0] >= checks[0]) continue;
            size_t end = last;
            for (size_t i = starts[0] + 1; i < last; ++i) {
                const auto text = ecs::trim(ecs::codepoints(lines[i].substr(0, lines[i].find('#'))));
                if (text.empty() || text[0] != U'A') continue;
                if (text.size() == 1) { end = i; break; }
                if (!ecs::whitespace(text[1])) continue;
                size_t index = 1; while (index < text.size() && ecs::whitespace(text[index])) ++index;
                if (index < text.size() && std::all_of(text.begin() + static_cast<ptrdiff_t>(index), text.end(), [](char32_t c) { return ecs::decimal(c) >= 0; })) { end = i; break; }
            }
            if (end == last || end <= checks[0]) continue;
            Gate gate{source, name, static_cast<int>(first + 1), static_cast<int>(last + 1), static_cast<int>(starts[0] + 1), static_cast<int>(end + 1), waits.at(name), name == "甜甜香气" ? 13000 : waits.at(name), {}};
            for (size_t i = starts[0] + 1; i < end; ++i) {
                const auto text = ecs::trim(ecs::codepoints(lines[i]));
                if (text.starts_with(U"RETURN") && (text.size() == 6 || ecs::whitespace(text[6]))) gate.returns.push_back(static_cast<int>(i + 1));
            }
            gates.push_back(std::move(gate));
        }
    }
    return gates;
}
std::optional<Pcm> load_reference(const std::filesystem::path& path) {
    if (path.empty() || !std::filesystem::is_regular_file(path)) return {};
    auto filename = path.wstring();
    struct Reader { HMMIO handle; ~Reader() { if (handle) mmioClose(handle, 0); } } reader{mmioOpenW(filename.data(), nullptr, MMIO_READ | MMIO_ALLOCBUF)};
    if (!reader.handle) throw Error("Error", "Cannot open WAV reference");
    MMCKINFO riff{}; riff.fccType = mmioFOURCC('W', 'A', 'V', 'E');
    if (mmioDescend(reader.handle, &riff, nullptr, MMIO_FINDRIFF)) throw Error("Error", "file does not start with RIFF id");
    MMCKINFO format{}; format.ckid = mmioFOURCC('f', 'm', 't', ' ');
    WAVEFORMATEX info{};
    if (mmioDescend(reader.handle, &format, &riff, MMIO_FINDCHUNK) || format.cksize < 16 || mmioRead(reader.handle, reinterpret_cast<HPSTR>(&info), 16) != 16) throw Error("Error", "fmt chunk and/or data chunk missing");
    if (info.wFormatTag != WAVE_FORMAT_PCM) throw Error("Error", "unknown format: " + std::to_string(info.wFormatTag));
    if (info.wBitsPerSample != 16 || info.nChannels < 1 || info.nChannels > 2 || info.nSamplesPerSec < 8000 || info.nSamplesPerSec > 192000) invalid("参考音效需为16位PCM WAV，单声道或双声道");
    mmioAscend(reader.handle, &format, 0);
    MMCKINFO data{}; data.ckid = mmioFOURCC('d', 'a', 't', 'a');
    if (mmioDescend(reader.handle, &data, &riff, MMIO_FINDCHUNK)) throw Error("Error", "fmt chunk and/or data chunk missing");
    const size_t frames = data.cksize / (info.nChannels * 2);
    const double seconds = double(frames) / info.nSamplesPerSec;
    if (seconds < .15 || seconds > 3) invalid("参考音效需截取0.15至3秒的闪光音效");
    std::vector<int16_t> words(frames * info.nChannels);
    const auto read = mmioRead(reader.handle, reinterpret_cast<HPSTR>(words.data()), static_cast<LONG>(words.size() * 2));
    if (read < 0 || read % (info.nChannels * 2)) invalid("Invalid WAV sample count");
    words.resize(static_cast<size_t>(read) / 2);
    Pcm result{static_cast<int>(info.nSamplesPerSec), info.nChannels, {}}; result.samples.reserve(words.size());
    float peak = 0;
    for (const auto word : words) { const auto sample = float(word) / 32768.f; peak = std::max(peak, std::abs(sample)); result.samples.push_back(sample); }
    if (peak < .001f) invalid("参考音效为静音");
    return result;
}
cv::Mat spectral_features(const Pcm& pcm) {
    if (pcm.rate <= 0 || pcm.channels <= 0) invalid("Invalid audio format");
    const auto frames = pcm.frames();
    const auto count = static_cast<size_t>(std::nearbyint(double(frames) * 8000 / pcm.rate));
    if (count < 256) invalid("音频长度不足");
    const int rows = static_cast<int>((count - 256) / 80 + 1);
    const auto hanning = [] { std::array<double, 256> values{}; for (int i = 0; i < 256; ++i) values[i] = .5 + .5 * std::cos(std::numbers::pi * (1 - 256 + 2 * i) / 255); return values; }();
    cv::Mat combined = cv::Mat::zeros(rows, 126, CV_32F);
    for (int channel = 0; channel < pcm.channels; ++channel) {
        std::vector<double> resampled(count);
        for (size_t i = 0; i < count; ++i) {
            const double position = double(i) * pcm.rate / 8000;
            const auto first = std::min(static_cast<size_t>(position), frames - 1), last = std::min(first + 1, frames - 1);
            const double value = pcm.samples[first * pcm.channels + channel], next = pcm.samples[last * pcm.channels + channel];
            resampled[i] = value + (position - double(first)) * (next - value);
        }
        cv::Mat windows(rows, 256, CV_64F), spectrum;
        for (int row = 0; row < rows; ++row) for (int i = 0; i < 256; ++i) windows.at<double>(row, i) = resampled[size_t(row) * 80 + i] * hanning[i];
        cv::dft(windows, spectrum, cv::DFT_ROWS | cv::DFT_COMPLEX_OUTPUT);
        for (int row = 0; row < rows; ++row) {
            std::array<double, 126> values{}; double mean = 0, squared = 0;
            for (int bin = 3; bin <= 128; ++bin) {
                const auto value = spectrum.at<cv::Vec2d>(row, bin);
                values[bin - 3] = std::log1p(std::hypot(value[0], value[1]) * 20); mean += values[bin - 3];
            }
            mean /= 126;
            for (auto& value : values) { value -= mean; squared += value * value; }
            const auto norm = std::max(std::sqrt(squared), 1e-8);
            for (int bin = 0; bin < 126; ++bin) combined.at<float>(row, bin) += static_cast<float>(values[bin] / norm);
        }
    }
    // Average channel fingerprints, never opposite-phase waveforms.
    combined /= static_cast<float>(pcm.channels); return combined;
}
std::pair<double, double> template_score(const Pcm& actual_pcm, const Pcm& reference) {
    const auto actual = spectral_features(actual_pcm), expected = spectral_features(reference);
    if (actual.rows < expected.rows) invalid("窗口短于参考音效");
    cv::Mat scores; cv::matchTemplate(actual, expected, scores, cv::TM_CCORR);
    scores /= static_cast<float>(expected.rows);
    double value; cv::Point location; cv::minMaxLoc(scores, nullptr, &value, nullptr, &location);
    return {value, location.y * .01};
}
Json evaluate_window(const std::vector<AudioRead>& blocks, int64_t start, int64_t end, const std::optional<Pcm>& reference,
    const std::string& failure, const std::optional<Pcm>& comparison) {
    auto unknown = [](const std::string& reason) -> Json { return {{"result", "unknown"}, {"reason", reason}}; };
    if (!failure.empty()) return unknown(failure);
    const auto selected = relevant(blocks, start, end);
    if (selected.empty()) return unknown("窗口内没有音频数据");
    std::optional<int64_t> prior_end, covered_start;
    const auto& first_block = *selected[0].block;
    Pcm samples{static_cast<int>(first_block.sample_rate), static_cast<int>(first_block.channels), {}};
    for (const auto& read : selected) {
        const auto& b = *read.block;
        if (read.skipped) return unknown("读取落后，音频块已被缓存淘汰");
        if (b.discontinuity) return unknown("音频采集端报告数据不连续");
        if (b.timestamp_error) return unknown("音频采集端报告时间戳不可靠");
        if (b.sample_rate != first_block.sample_rate || b.channels != first_block.channels) return unknown("音频格式变化");
        const auto stamp = static_cast<int64_t>(b.timestamp_ns);
        if (prior_end && std::abs(stamp - *prior_end) > 50'000'000) return unknown("音频时间不连续");
        prior_end = packet_end(read); if (!covered_start) covered_start = stamp;
        const auto first = std::max<int64_t>(0, floor_div((start - stamp) * b.sample_rate, 1'000'000'000) + 1);
        const auto last = std::min<int64_t>(static_cast<int64_t>(b.samples.size() / b.channels), floor_div((end - stamp) * b.sample_rate, 1'000'000'000));
        if (last > first) samples.samples.insert(samples.samples.end(), b.samples.begin() + first * b.channels, b.samples.begin() + last * b.channels);
    }
    if (*covered_start > start + 150'000'000 || *prior_end < end - 150'000'000 || samples.samples.empty()) return unknown("音频未覆盖完整遭遇窗口");
    float peak = 0;
    for (const auto value : samples.samples) { if (!std::isfinite(value)) return unknown("音频样本无效"); peak = std::max(peak, std::abs(value)); }
    Json details{{"seconds", round_decimal(double(samples.frames()) / samples.rate, 3)}, {"peak", round_decimal(peak, 4)}};
    auto incomplete = [&](const std::string& reason) { auto value = details; value.update(unknown(reason)); return value; };
    if (details.at("peak").get<double>() < .001) return incomplete("音频静音或音量过低");
    if (!reference) return incomplete("缺少已确认的闪光参考音效");
    std::pair<double, double> score;
    try { score = template_score(samples, *reference); }
    catch (const Error& error) { if (error.code == "ValueError") return incomplete(error.what()); throw; }
    details["score"] = round_decimal(score.first, 4); details["offset_seconds"] = round_decimal(score.second, 3);
    if (comparison) {
        const auto alternate = template_score(samples, *comparison);
        details["enhanced_score"] = round_decimal(alternate.first, 4); details["enhanced_offset_seconds"] = round_decimal(alternate.second, 3);
    }
    details["result"] = score.first >= shiny_threshold ? "candidate" : "not_detected"; return details;
}
Json diagnostic_command(const Json& params) {
    const auto root = std::filesystem::path(wide(params.at("blobs").get<std::string>()));
    const auto kind = params.at("kind").get<std::string>(); const auto args = params.at("params");
    try {
        Json result;
        if (kind == "gates") { result = Json::array(); for (const auto& gate : encounter_gates(args.at("sources").get<ScriptSources>())) result.push_back(gate.json()); }
        else if (kind == "features") {
            const auto values = spectral_features(fixture_pcm(args, root));
            result = {{"shape", {values.rows, values.cols}}, {"values", std::vector<float>(values.ptr<float>(), values.ptr<float>() + values.total())}};
        } else if (kind == "reference") {
            const auto pcm = load_reference(root / wide(args.value("blob", std::string("missing.wav"))));
            if (pcm) result = {{"sample_rate", pcm->rate}, {"channels", pcm->channels}, {"frames", pcm->frames()},
                {"blob", sha256(std::string(reinterpret_cast<const char*>(pcm->samples.data()), pcm->samples.size() * sizeof(float)))}};
            else result = nullptr;
        } else {
            const auto references = params.at("references");
            const auto original = load_reference(root / wide(references.at("shiny-effect-original.wav").get<std::string>()));
            const auto enhanced = load_reference(root / wide(references.at("shiny-effect-enhanced.wav").get<std::string>()));
            const auto actual = fixture_pcm(args.at("actual"), root);
            if (kind == "score") {
                const auto score = template_score(actual, *original); result = Json::array({score.first, score.second});
            } else if (kind == "window") {
                std::vector<AudioRead> blocks;
                const size_t packet = size_t(actual.rate) / 100;
                for (size_t first = 0; first < actual.frames(); first += packet) {
                    auto block = std::make_shared<AudioBlock>(); block->sample_rate = actual.rate; block->channels = actual.channels;
                    block->session = "one"; block->sequence = blocks.size() + 1;
                    block->timestamp_ns = block->received_ns = 1'000'000'000ULL + first * 1'000'000'000ULL / actual.rate;
                    block->samples.assign(actual.samples.begin() + first * actual.channels, actual.samples.begin() + std::min(actual.frames(), first + packet) * actual.channels);
                    blocks.push_back({block, 0});
                }
                for (const auto& edit : args.at("edits")) {
                    auto& entry = blocks.at(edit.at("index").get<size_t>()); auto block = std::make_shared<AudioBlock>(*entry.block); const auto changes = edit.at("changes");
                    if (changes.contains("skipped")) entry.skipped = changes.at("skipped");
                    if (changes.contains("discontinuity")) block->discontinuity = changes.at("discontinuity");
                    if (changes.contains("timestamp_error")) block->timestamp_error = changes.at("timestamp_error");
                    if (changes.contains("sample_rate")) block->sample_rate = changes.at("sample_rate");
                    if (changes.contains("channels")) block->channels = changes.at("channels");
                    if (changes.contains("timestamp_ns")) block->timestamp_ns = changes.at("timestamp_ns");
                    entry.block = block;
                }
                if (!args.at("drop").is_null()) {
                    const auto low = args["drop"][0].get<size_t>(), high = args["drop"][1].is_null() ? blocks.size() : args["drop"][1].get<size_t>();
                    blocks = std::vector<AudioRead>(blocks.begin() + low, blocks.begin() + high);
                }
                result = evaluate_window(blocks, args.at("start"), args.at("end"), args.value("reference", true) ? original : std::nullopt,
                    args.at("failure").is_null() ? "" : args.at("failure").get<std::string>(), args.value("comparison", false) ? enhanced : std::nullopt);
            } else throw Error("METHOD_NOT_FOUND", "Unknown audio inspection operation");
        }
        return {{"result", result}};
    } catch (const Error& error) { return {{"error", {{"type", error.code}, {"message", error.what()}}}}; }
}
}

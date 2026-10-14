#pragma once
#include "audio.hpp"
#include "script_diagnostics.hpp"
#include <opencv2/core.hpp>
#include <optional>

namespace poke::frlg_audio {
inline constexpr double shiny_threshold = .85;
struct Pcm { int rate = 0, channels = 0; std::vector<float> samples; size_t frames() const { return channels > 0 ? samples.size() / size_t(channels) : 0; } };
struct Gate {
    std::string source, name;
    int first = 0, last = 0, start = 0, end = 0, wait_ms = 0, window_ms = 0;
    std::vector<int> returns;
    Json json() const;
};
std::vector<Gate> encounter_gates(const ScriptSources& sources);
std::optional<Pcm> load_reference(const std::filesystem::path& path);
cv::Mat spectral_features(const Pcm& pcm);
std::pair<double, double> template_score(const Pcm& actual, const Pcm& reference);
Json evaluate_window(const std::vector<AudioRead>& blocks, int64_t start, int64_t end,
    const std::optional<Pcm>& reference, const std::string& failure = {}, const std::optional<Pcm>& comparison = {});
double round_decimal(double value, int digits);
Json diagnostic_command(const Json& params);
}

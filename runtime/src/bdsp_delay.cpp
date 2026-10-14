// Frozen BDSP per-round weighting and tie rules; Boost supplies exact fractions.
#include "automation_utilities.hpp"
#include "ecs_value.hpp"
#include <algorithm>
#include <chrono>
#include <cmath>
#include <map>
#include <regex>
#include <set>

namespace poke::automation {
namespace {
using Int = boost::multiprecision::cpp_int;
using Rational = boost::multiprecision::cpp_rational;
using Points = std::map<Int, Rational>;
[[noreturn]] void invalid(const std::string& message) { throw Error("ValueError", message); }
std::string stripped(const std::string& value) { return ecs::encode_utf8(ecs::trim(ecs::codepoints(value))); }
Int as_int(const Json& value) {
    if (value.is_boolean()) return Int(value.get<bool>());
    if (ecs::is_integer(value)) return ecs::integer(value);
    if (value.is_number_float() && std::isfinite(value.get<double>())) return Int(value.get<double>());
    if (value.is_string()) return ecs::parse_integer(ecs::codepoints(value.get<std::string>()));
    invalid("invalid integer");
}
void keywords(const Json& object, const std::set<std::string>& allowed, const std::string& owner) {
    for (auto it = object.begin(); it != object.end(); ++it)
        if (!allowed.contains(it.key())) throw Error("TypeError", owner + ".__init__() got an unexpected keyword argument " + ecs::repr(Json(it.key())));
}
std::string normalize(const Json& input, bool strategy) {
    const auto value = ecs::encode_utf8(ecs::lower(ecs::trim(ecs::codepoints(ecs::python_string(input)))));
    if (strategy) {
        if (value == "rolling_mean") return "mean";
        if (value == "ewma") return "ema";
        for (const auto* name : {"fixed", "last", "mode", "median", "mean", "ema", "trimmed_mean", "dense_interval"})
            if (value == name) return value;
    } else if (value == "ignore" || value == "weighted") return value;
    invalid(std::string(strategy ? "unsupported delay strategy: " : "unsupported multi-candidate policy: ") +
        (input.is_string() ? ecs::repr(input) : ecs::python_string(input)));
}
Rational fraction(const Json& value) {
    if (value.is_boolean()) invalid("boolean is not a numeric setting");
    const auto points = ecs::trim(ecs::codepoints(ecs::python_string(value)));
    std::string text;
    for (size_t i = 0; i < points.size(); ++i) {
        const int digit = ecs::decimal(points[i]);
        if (digit >= 0) text += char('0' + digit);
        else if (points[i] == U'_') {
            if (i == 0 || i + 1 == points.size() || ecs::decimal(points[i - 1]) < 0 || ecs::decimal(points[i + 1]) < 0)
                invalid("invalid fraction");
        } else if (ecs::whitespace(points[i])) text += ' ';
        else if (points[i] <= 127) text += char(points[i]);
        else invalid("invalid fraction");
    }
    std::smatch match;
    static const std::regex ratio(R"(^([+-]?[0-9]+) */ *([0-9]+)$)");
    if (std::regex_match(text, match, ratio)) {
        const Int numerator = ecs::parse_integer(ecs::codepoints(match[1].str()));
        const Int denominator = ecs::parse_integer(ecs::codepoints(match[2].str()));
        if (denominator == 0) throw Error("ZeroDivisionError", "Fraction(" + numerator.str() + ", 0)");
        return Rational(numerator, denominator);
    }
    static const std::regex decimal(R"(^([+-]?)(?:([0-9]+)(?:\.([0-9]*))?|\.([0-9]+))(?:[eE]([+-]?[0-9]+))?$)");
    if (!std::regex_match(text, match, decimal)) invalid("invalid fraction");
    const std::string tail = match[4].matched ? match[4].str() : match[3].str();
    const std::string digits = (match[2].matched ? match[2].str() : "0") + tail;
    Int numerator = ecs::parse_integer(ecs::codepoints(digits));
    Int denominator = 1;
    const int64_t exponent = match[5].matched ? std::stoll(match[5].str()) : 0;
    const int64_t scale = static_cast<int64_t>(tail.size()) - exponent;
    if (scale >= 0) denominator = boost::multiprecision::pow(Int(10), static_cast<unsigned>(scale));
    else numerator *= boost::multiprecision::pow(Int(10), static_cast<unsigned>(-scale));
    if (match[1].str() == "-") numerator = -numerator;
    return Rational(numerator, denominator);
}

// Python 3.12 fromisoformat-compatible input validation. Calendar/week validity
// is delegated to C++20 chrono; no timestamps or timezone conversion are needed.
bool iso_datetime(const std::string& value) {
    const auto points = ecs::codepoints(value);
    std::string text;
    for (const auto c : points) text += c < 128 ? char(c) : '?';
    std::smatch date;
    static const std::regex date_format(R"(^([0-9]{4})(?:(-)([0-9]{2})-([0-9]{2})|([0-9]{2})([0-9]{2})|-W([0-9]{2})(?:-([1-7]))?|W([0-9]{2})([1-7])?))");
    if (!std::regex_search(text, date, date_format)) return false;
    const int year_value = std::stoi(date[1].str());
    if (year_value < 1) return false;
    const std::chrono::year year(year_value);
    if (date[7].matched || date[9].matched) {
        const int week = std::stoi(date[7].matched ? date[7].str() : date[9].str());
        const int weekday = date[8].matched ? std::stoi(date[8].str()) : date[10].matched ? std::stoi(date[10].str()) : 1;
        const int jan1 = std::chrono::weekday(std::chrono::sys_days(year / std::chrono::January / 1)).iso_encoding();
        if (week < 1 || week > (jan1 == 4 || (jan1 == 3 && year.is_leap()) ? 53 : 52)) return false;
        const auto jan4 = std::chrono::sys_days(year / std::chrono::January / 4);
        const auto result = std::chrono::year_month_day(jan4 + std::chrono::days((week - 1) * 7 + weekday -
            int(std::chrono::weekday(jan4).iso_encoding())));
        if (int(result.year()) < 1 || int(result.year()) > 9999) return false;
    } else {
        const auto month = unsigned(std::stoi(date[3].matched ? date[3].str() : date[5].str()));
        const auto day = unsigned(std::stoi(date[4].matched ? date[4].str() : date[6].str()));
        if (!(year / std::chrono::month(month) / std::chrono::day(day)).ok()) return false;
    }
    const auto used = static_cast<size_t>(date.length());
    if (used == text.size()) return true;
    if (used + 1 >= text.size()) return false;
    const auto time = text.substr(used + 1); // one Unicode separator, as in fromisoformat
    const auto zone_at = time.find_first_of("Z+-");
    static const std::regex time_format(R"(^([0-9]{2})(?:(:?)([0-9]{2})(?:\2([0-9]{2}))?)?(?:[.,]([0-9]+))?$)");
    auto components = [&](const std::string& source, bool zone) {
        std::smatch match;
        if (!std::regex_match(source, match, time_format)) return false;
        const int hour = std::stoi(match[1].str());
        const int minute = match[3].matched ? std::stoi(match[3].str()) : 0;
        const int second = match[4].matched ? std::stoi(match[4].str()) : 0;
        // Python normalizes timezone minute/second overflow before checking <24h.
        return zone ? hour * 3600 + minute * 60 + second < 86400 : hour < 24 && minute < 60 && second < 60;
    };
    if (!components(time.substr(0, zone_at), false)) return false;
    if (zone_at == std::string::npos) return true;
    return time[zone_at] == 'Z' ? zone_at + 1 == time.size() : components(time.substr(zone_at + 1), true);
}
struct Config {
    std::string strategy, policy;
    Int baseline, window, width;
    Rational alpha;
    explicit Config(const Json& input) {
        keywords(input, {"strategy", "baseline_delay", "multi_candidate_policy", "window_size", "ewma_alpha", "dense_interval_width"}, "DelayStrategyConfig");
        strategy = normalize(input.value("strategy", Json("fixed")), true);
        policy = normalize(input.value("multi_candidate_policy", Json("ignore")), false);
        Rational raw_alpha;
        try {
            baseline = as_int(input.value("baseline_delay", Json(100)));
            window = as_int(input.value("window_size", Json(5)));
            width = as_int(input.value("dense_interval_width", Json(2)));
            raw_alpha = fraction(input.value("ewma_alpha", Json(0.5)));
        } catch (const Error& error) {
            if (error.code == "ZeroDivisionError") throw;
            invalid("invalid delay strategy configuration");
        } catch (const std::exception&) { invalid("invalid delay strategy configuration"); }
        if (baseline < 0) invalid("baseline_delay must be non-negative");
        if (window < 1) invalid("window_size must be at least 1");
        if (raw_alpha <= 0 || raw_alpha > 1) invalid("ewma_alpha must be greater than 0 and at most 1");
        if (width < 0) invalid("dense_interval_width must be non-negative");
        // The old dataclass stores float(alpha), then EWMA re-parses its shortest
        // decimal string. Preserve that two-step normalization (not binary ratio).
        alpha = fraction(Json(raw_alpha.convert_to<double>()));
    }
};
struct Sample {
    std::set<Int> candidates;
    Int number;
    bool excluded;
    std::string status;
    explicit Sample(const Json& input) {
        keywords(input, {"candidates", "round_number", "observed_at", "excluded"}, "DelaySampleRound");
        const auto raw_number = input.value("round_number", Json(0));
        try { if (raw_number.is_boolean()) invalid("boolean"); number = as_int(raw_number); }
        catch (const std::exception&) { invalid("round_number must be a non-negative integer"); }
        if (number < 0) invalid("round_number must be a non-negative integer");
        const auto observed = input.value("observed_at", Json());
        if (!observed.is_null()) {
            if (!observed.is_string()) invalid("observed_at must be an ISO datetime string or None");
            const auto value = stripped(observed.get<std::string>());
            if (!value.empty() && !iso_datetime(value)) invalid("observed_at must be an ISO datetime string or None");
        }
        const auto excluded_value = input.value("excluded", Json(false));
        if (!excluded_value.is_boolean()) invalid("excluded must be a boolean");
        excluded = excluded_value.get<bool>();
        const auto values = input.value("candidates", Json::array());
        auto add = [&](const Json& value) {
            if (value.is_boolean()) return;
            try { const auto number = as_int(value); if (number >= 0) candidates.insert(number); }
            catch (const std::exception&) {} // The old normalization ignores invalid candidates.
        };
        if (values.is_array()) for (const auto& value : values) add(value);
        else if (values.is_object()) for (auto it = values.begin(); it != values.end(); ++it) add(it.key());
        else if (values.is_string()) for (const auto c : ecs::codepoints(values.get<std::string>())) add(ecs::encode_utf8(std::u32string(1, c)));
    }
};
Rational mean(const Points& points) {
    Rational total = 0, weight = 0;
    for (const auto& [value, current] : points) { total += value * current; weight += current; }
    return total / weight;
}
Rational median(const Points& points) {
    Rational total = 0, cumulative = 0;
    for (const auto& [value, weight] : points) total += weight;
    for (auto it = points.begin(); it != points.end(); ++it) {
        cumulative += it->second;
        if (cumulative * 2 > total) return Rational(it->first);
        if (cumulative * 2 == total) {
            auto next = std::next(it);
            while (next != points.end() && next->second <= 0) ++next;
            return Rational(it->first + (next == points.end() ? it->first : next->first), 2);
        }
    }
    return Rational(points.rbegin()->first);
}
Json integer_json(const Int& value) {
    if (value <= INT64_MAX) return value.convert_to<int64_t>();
    if (value <= UINT64_MAX) return value.convert_to<uint64_t>();
    throw Error("OverflowError", "delay result exceeds JSON integer range");
}
}
Json normalize_delay_candidates(const Json& values) {
    const Sample sample({{"candidates", values}});
    Json result = Json::array(); for (const auto& value : sample.candidates) result.push_back(ecs::integer_value(value)); return result;
}
Json estimate_delay_profile(const Json& profile) {
    for (const auto* key : {"config", "samples"}) if (!profile.contains(key)) throw Error("KeyError", ecs::repr(Json(key)));
    const Config config(profile.at("config"));
    std::vector<Sample> samples;
    for (const auto& value : profile.at("samples")) samples.emplace_back(value);
    std::vector<size_t> eligible;
    for (size_t index = 0; index < samples.size(); ++index) {
        auto& sample = samples[index];
        if (sample.excluded) sample.status = "excluded";
        else if (sample.candidates.empty()) sample.status = "empty";
        else if (config.strategy == "fixed") sample.status = "fixed_strategy";
        else if (sample.candidates.size() > 1 && (config.strategy == "last" || config.policy != "weighted")) sample.status = "ambiguous";
        else { sample.status = "outside_window"; eligible.push_back(index); }
    }
    const Int window = config.strategy == "last" ? Int(1) : config.window;
    const size_t used_count = window > eligible.size() ? eligible.size() : window.convert_to<size_t>();
    const size_t start = eligible.size() - used_count;
    Points points;
    Json used = Json::array(), statuses = Json::array();
    size_t candidate_count = 0;
    for (size_t i = start; i < eligible.size(); ++i) {
        auto& sample = samples[eligible[i]]; sample.status = "used";
        used.push_back(integer_json(sample.number)); candidate_count += sample.candidates.size();
        const Rational weight(1, sample.candidates.size());
        for (const auto& value : sample.candidates) points[value] += weight;
    }
    for (const auto& sample : samples) statuses.push_back(sample.status);
    bool fallback = used_count == 0 && config.strategy != "fixed";
    std::string effective = fallback ? "fixed" : config.strategy;
    Rational estimate(config.baseline);
    if (used_count) {
        if (config.strategy == "last") estimate = *samples[eligible.back()].candidates.begin();
        else if (config.strategy == "mean") estimate = mean(points);
        else if (config.strategy == "median") estimate = median(points);
        else if (config.strategy == "mode") {
            auto best = points.begin();
            for (auto it = points.begin(); it != points.end(); ++it)
                if (it->second > best->second || (it->second == best->second && abs(it->first - config.baseline) < abs(best->first - config.baseline))) best = it;
            estimate = best->first;
        } else if (config.strategy == "ema") {
            for (size_t i = start; i < eligible.size(); ++i) {
                const auto& values = samples[eligible[i]].candidates;
                Int sum = 0; for (const auto& value : values) sum += value;
                estimate = (1 - config.alpha) * estimate + config.alpha * Rational(sum, values.size());
            }
        } else if (config.strategy == "trimmed_mean") {
            if (used_count < 5) { effective = "mean"; fallback = true; }
            else {
                Rational remaining = 1;
                for (auto& [value, weight] : points) { const Rational removed = weight < remaining ? weight : remaining; weight -= removed; remaining -= removed; }
                remaining = 1;
                for (auto it = points.rbegin(); it != points.rend(); ++it) { const Rational removed = it->second < remaining ? it->second : remaining; it->second -= removed; remaining -= removed; }
                std::erase_if(points, [](const auto& pair) { return pair.second <= 0; });
            }
            estimate = mean(points);
        } else if (config.strategy == "dense_interval") {
            auto right = points.begin(), best_left = points.begin(), best_right = points.begin();
            Rational weight = 0, best_weight = -1, best_distance = 0, best_center = 0;
            for (auto left = points.begin(); left != points.end(); ++left) {
                while (right != points.end() && right->first <= left->first + config.width) { weight += right->second; ++right; }
                const Rational center(left->first + std::prev(right)->first, 2);
                const Rational distance = abs(center - config.baseline);
                if (weight > best_weight || (weight == best_weight && (distance < best_distance || (distance == best_distance && center < best_center)))) {
                    best_weight = weight; best_distance = distance; best_center = center; best_left = left; best_right = right;
                }
                weight -= left->second;
            }
            estimate = median(Points(best_left, best_right));
        }
    }
    const Int numerator = boost::multiprecision::numerator(estimate), denominator = boost::multiprecision::denominator(estimate);
    const Int rounded = (2 * numerator + denominator) / (2 * denominator);
    return {{"value", integer_json(rounded)}, {"effective_strategy", effective}, {"valid_round_count", used_count},
        {"candidate_count", candidate_count}, {"used_fallback", fallback}, {"sample_statuses", statuses}, {"used_round_numbers", used}};
}
}

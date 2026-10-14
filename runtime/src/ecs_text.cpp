#include "ecs_text.hpp"
#include "ecs_unicode_data.hpp"
#include "ocr_text_data.hpp"
#include <algorithm>
#include <charconv>
#include <cmath>
#include <iomanip>
#include <sstream>
#include <boost/version.hpp>
static_assert(BOOST_VERSION == 109000, "ECS compatibility uses the audited Boost 1.90.0 headers");

namespace poke::ecs {
std::vector<std::string> split_lines(const std::string& text, bool keepends) {
    const auto points = codepoints(text);
    std::vector<std::string> result; size_t begin = 0;
    for (size_t i = 0; i < points.size(); ++i) {
        const auto c = points[i];
        if (c == '\n' || c == '\r' || c == '\v' || c == '\f' || (c >= 0x1c && c <= 0x1e) || c == 0x85 || c == 0x2028 || c == 0x2029) {
            const auto end = i;
            if (c == '\r' && i + 1 < points.size() && points[i + 1] == '\n') ++i;
            result.push_back(encode_utf8(std::u32string_view(points).substr(begin, (keepends ? i + 1 : end) - begin)));
            begin = i + 1;
        }
    }
    if (begin < points.size()) result.push_back(encode_utf8(std::u32string_view(points).substr(begin)));
    return result;
}
const std::pair<std::string, std::string>& regex_classes() {
    // The existing frozen Python Unicode tables supply character classes;
    // Boost supplies matching, captures, backtracking and substitution.
    static const auto classes = [] {
        std::pair<std::string, std::string> result{"(?:[\\x09-\\x0d\\x1c-\\x20]", "(?:[0-9]"};
        for (char32_t c = 0x80; c <= 0x10ffff; ++c) {
            if (whitespace(c)) result.first += "|" + encode_utf8(std::u32string(1, c));
            if (decimal(c) >= 0) result.second += "|" + encode_utf8(std::u32string(1, c));
        }
        result.first += ')'; result.second += ')'; return result;
    }();
    return classes;
}
std::u32string codepoints(const std::string& text) {
    const auto value = wide(text);
    std::u32string result;
    for (size_t i = 0; i < value.size(); ++i) {
        char32_t c = value[i];
        if (c >= 0xd800 && c <= 0xdbff && i + 1 < value.size() && value[i + 1] >= 0xdc00 && value[i + 1] <= 0xdfff)
            c = 0x10000 + ((c - 0xd800) << 10) + (value[++i] - 0xdc00);
        result.push_back(c);
    }
    return result;
}
std::string encode_utf8(std::u32string_view text) {
    std::wstring result;
    for (auto c : text) {
        if (c > 0xffff) { c -= 0x10000; result += wchar_t(0xd800 + (c >> 10)); result += wchar_t(0xdc00 + (c & 1023)); }
        else result += wchar_t(c);
    }
    return utf8(result);
}
template <size_t N> bool in_ranges(char32_t c, const std::pair<char32_t, char32_t> (&ranges)[N]) {
    const auto found = std::lower_bound(std::begin(ranges), std::end(ranges), c, [](auto range, auto cp) { return range.second < cp; });
    return found != std::end(ranges) && c >= found->first;
}
bool whitespace(char32_t c) {
    return (c >= 9 && c <= 13) || (c >= 0x1c && c <= 0x20) || c == 0x85 || c == 0xa0 || c == 0x1680 ||
        (c >= 0x2000 && c <= 0x200a) || c == 0x2028 || c == 0x2029 || c == 0x202f || c == 0x205f || c == 0x3000;
}
bool word(char32_t c) { return c == '_' || in_ranges(c, ocr_data::alphanumeric); }
bool digit(char32_t c) { return in_ranges(c, unicode_data::digit); }
int decimal(char32_t c) { for (auto zero : ocr_data::decimal_zero) if (c >= zero && c <= zero + 9) return int(c - zero); return -1; }
bool identifier_start(char32_t c) { return word(c) && decimal(c) < 0; }
std::u32string trim(std::u32string_view text) {
    size_t a = 0, b = text.size();
    while (a < b && whitespace(text[a])) ++a;
    while (b > a && whitespace(text[b - 1])) --b;
    return std::u32string(text.substr(a, b - a));
}
template<size_t N> std::u32string change_case(std::u32string_view text, const std::pair<char32_t, std::u32string_view> (&table)[N]) {
    std::u32string result;
    for (auto c : text) {
        const auto found = std::lower_bound(std::begin(table), std::end(table), c, [](auto entry, auto cp) { return entry.first < cp; });
        if (found != std::end(table) && found->first == c) result += found->second; else result += c;
    }
    return result;
}
std::u32string upper(std::u32string_view text) { return change_case(text, unicode_data::upper); }
std::u32string lower(std::u32string_view text) { return change_case(text, unicode_data::lower); }
std::u32string casefold(std::u32string_view text) { return change_case(text, unicode_data::casefold); }
std::string repr(std::u32string_view text) {
    const char32_t quote = text.find(U'\'') != text.npos && text.find(U'"') == text.npos ? U'"' : U'\'';
    std::string result(1, char(quote));
    for (auto c : text) {
        if (c == quote || c == U'\\') { result += '\\'; result += char(c); }
        else if (c == U'\n') result += "\\n";
        else if (c == U'\r') result += "\\r";
        else if (c == U'\t') result += "\\t";
        else if (in_ranges(c, unicode_data::printable)) result += encode_utf8(std::u32string(1, c));
        else {
            std::ostringstream stream;
            stream << (c <= 0xff ? "\\x" : c <= 0xffff ? "\\u" : "\\U") << std::hex << std::setfill('0') << std::setw(c <= 0xff ? 2 : c <= 0xffff ? 4 : 8) << uint32_t(c);
            result += stream.str();
        }
    }
    return result + char(quote);
}
std::string repr(const Json& value) {
    if (value.is_string()) return repr(std::u32string_view(codepoints(value.get<std::string>())));
    if (value.is_boolean()) return value.get<bool>() ? "True" : "False";
    if (value.is_object() && value.contains("integer")) return value["integer"].get<std::string>();
    if (value.is_number_float()) return python_float(value.get<double>());
    return value.dump();
}
std::string python_float(double value) {
    if (!std::isfinite(value)) return std::isnan(value) ? "nan" : value < 0 ? "-inf" : "inf";
    // The standard library supplies the correctly rounded shortest conversion.
    // Only Python's fixed/scientific selection and integral .0 need adapting.
    char buffer[64];
    const auto converted = std::to_chars(std::begin(buffer), std::end(buffer), value, std::chars_format::scientific);
    if (converted.ec != std::errc()) throw std::runtime_error("Floating point formatting failed");
    const std::string scientific(buffer, converted.ptr);
    const auto marker = scientific.find('e');
    const int exponent = std::stoi(scientific.substr(marker + 1));
    if (exponent < -4 || exponent >= 16) return scientific;
    auto digits = scientific.substr(0, marker); const bool negative = digits.starts_with('-');
    if (negative) digits.erase(0, 1);
    digits.erase(std::remove(digits.begin(), digits.end(), '.'), digits.end());
    std::string result;
    const int decimal_point = exponent + 1;
    if (decimal_point <= 0) result = "0." + std::string(size_t(-decimal_point), '0') + digits;
    else if (decimal_point >= int(digits.size())) result = digits + std::string(size_t(decimal_point) - digits.size(), '0') + ".0";
    else result = digits.substr(0, decimal_point) + "." + digits.substr(decimal_point);
    return (negative ? "-" : "") + result;
}
Integer parse_integer(std::u32string_view input, int base) {
    const auto text = trim(input);
    auto invalid = [&]() -> void { throw ScriptError("ValueError", "invalid literal for int() with base " + std::to_string(base) + ": " + repr(input)); };
    size_t i = 0;
    bool negative = false, previous_digit = false;
    if (i < text.size() && (text[i] == U'+' || text[i] == U'-')) negative = text[i++] == U'-';
    if (base == 16 && i + 1 < text.size() && text[i] == U'0' && (text[i + 1] == U'x' || text[i + 1] == U'X')) i += 2;
    Integer result = 0;
    size_t digits = 0;
    for (; i < text.size(); ++i) {
        const auto c = text[i];
        if (c == U'_' && previous_digit) { previous_digit = false; continue; }
        const int d = c >= 'a' && c <= 'f' ? int(c - 'a') + 10 : c >= 'A' && c <= 'F' ? int(c - 'A') + 10 : decimal(c);
        if (d < 0 || d >= base) invalid();
        result *= base; result += d; previous_digit = true; ++digits;
    }
    if (!previous_digit) invalid();
    if (base == 10 && digits > 4300) throw ScriptError("ValueError", "Exceeds the limit (4300 digits) for integer string conversion: value has " + std::to_string(digits) + " digits; use sys.set_int_max_str_digits() to increase the limit");
    return negative ? -result : result;
}
Json integer_literal(const Integer& value) { return {{"integer", value.str()}}; }
Json Location::json() const { return {{"node", "SourceLocation"}, {"source", source}, {"line", line}, {"column", column}}; }
std::string Location::string() const { return source + ":" + std::to_string(line) + ":" + std::to_string(column); }
ScriptError::ScriptError(std::string type, std::string message, std::optional<Location> location)
    : std::runtime_error((location ? location->string() + ": " : "") + message), type(std::move(type)), message(std::move(message)), location(std::move(location)) {}
Json ScriptError::json() const { return {{"type", type}, {"message", what()}, {"detail", message}, {"location", location ? location->json() : Json(nullptr)}}; }
void compile_error(const std::string& message, const Location& location) { throw ScriptError("ScriptCompileError", message, location); }
}

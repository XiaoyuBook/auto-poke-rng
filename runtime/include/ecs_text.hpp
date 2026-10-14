#pragma once
#include "ecs.hpp"
#include <boost/multiprecision/cpp_int.hpp>

namespace poke::ecs {
using Integer = boost::multiprecision::cpp_int;
std::u32string codepoints(const std::string& text);
std::string encode_utf8(std::u32string_view text);
std::vector<std::string> split_lines(const std::string& text, bool keepends = false);
const std::pair<std::string, std::string>& regex_classes();
std::u32string trim(std::u32string_view text);
bool whitespace(char32_t c);
bool word(char32_t c);
bool digit(char32_t c);
int decimal(char32_t c);
bool identifier_start(char32_t c);
std::u32string upper(std::u32string_view text);
std::u32string lower(std::u32string_view text);
std::u32string casefold(std::u32string_view text);
std::string repr(std::u32string_view text);
std::string repr(const Json& value);
std::string python_float(double value);
Integer parse_integer(std::u32string_view text, int base = 10);
Json integer_literal(const Integer& value);
}

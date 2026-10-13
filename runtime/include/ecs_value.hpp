#pragma once
#include "ecs_text.hpp"
#include "ecs_runtime.hpp"

namespace poke::ecs {
bool is_integer(const Json& value);
Integer integer(const Json& value);
Json integer_value(const Integer& value);
int32_t int32(const Integer& value);
Integer require_integer(const Json& value, const Location& location, const std::string& purpose = "整数");
[[noreturn]] void runtime_error(const std::string& message, const Location& location);
bool truth(const Json& value);
bool same_type(const Json& left, const Json& right);
Json coerce(const Json& value, const std::string& type);
Json binary(const std::string& op, const Json& left, const Json& right, const Location& location);
std::string python_string(const Json& value);
std::pair<int, int> stick_xy(const Json& direction);
}

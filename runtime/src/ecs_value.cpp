#include "ecs_value.hpp"
#include <algorithm>
#include <cmath>
#include <format>
#include <limits>
#include <map>
#include <numbers>

namespace poke::ecs {
bool is_integer(const Json& value) { return value.is_number_integer() || (value.is_object() && value.contains("integer")); }
Integer integer(const Json& value) {
    if (value.is_object()) return Integer(value.at("integer").get<std::string>());
    if (value.is_number_unsigned()) return Integer(value.get<uint64_t>());
    return Integer(value.get<int64_t>());
}
Json integer_value(const Integer& value) {
    if (value >= std::numeric_limits<int64_t>::min() && value <= std::numeric_limits<int64_t>::max()) return value.convert_to<int64_t>();
    return integer_literal(value);
}
int32_t int32(const Integer& value) {
    const auto bits = (value & Integer(0xffffffffU)).convert_to<uint32_t>();
    return static_cast<int32_t>(bits < 0x80000000U ? int64_t(bits) : int64_t(bits) - 0x100000000LL);
}
[[noreturn]] void runtime_error(const std::string& message, const Location& location) { throw ScriptError("ScriptRuntimeError", message, location); }
std::string value_type(const Json& value) {
    if (value.is_null()) return "VOID";
    if (value.is_boolean()) return "BOOL";
    if (is_integer(value)) return "INT";
    if (value.is_number_float()) return "DOUBLE";
    if (value.is_string()) return "STRING";
    if (value.is_array()) return (value.empty() ? std::string("INT") : value_type(value[0])) + "[]";
    return "dict";
}
Integer require_integer(const Json& value, const Location& location, const std::string& purpose) {
    if (!is_integer(value)) runtime_error(purpose + "需要 INT，实际为 " + value_type(value), location);
    return integer(value);
}
bool truth(const Json& value) {
    if (value.is_null()) return false;
    if (value.is_boolean()) return value.get<bool>();
    if (is_integer(value)) return integer(value) != 0;
    if (value.is_number_float()) return value.get<double>() != 0;
    if (value.is_string()) return !value.get_ref<const std::string&>().empty();
    if (value.is_array()) return !value.empty();
    return true;
}
bool same_type(const Json& left, const Json& right) {
    if (is_integer(left) || is_integer(right)) return is_integer(left) && is_integer(right);
    return left.type() == right.type();
}
std::string format_value(const Json& value) {
    if (value.is_null()) return "void";
    if (value.is_boolean()) return value.get<bool>() ? "true" : "false";
    if (value.is_string()) return value.get<std::string>();
    if (is_integer(value)) return integer(value).str();
    if (value.is_number_float()) {
        auto text = std::format("{:.2f}", value.get<double>());
        while (!text.empty() && text.back() == '0') text.pop_back();
        if (!text.empty() && text.back() == '.') text.pop_back();
        return text;
    }
    if (value.is_array()) {
        std::string result = "[";
        for (size_t i = 0; i < value.size(); ++i) { if (i) result += ", "; result += format_value(value[i]); }
        return result + "]";
    }
    return value.dump();
}
std::string python_string(const Json& value) {
    if (value.is_null()) return "None";
    if (value.is_boolean()) return value.get<bool>() ? "True" : "False";
    if (value.is_number_float()) {
        return python_float(value.get<double>());
    }
    if (value.is_array()) {
        std::string result = "(";
        for (size_t i = 0; i < value.size(); ++i) {
            if (i) result += ", ";
            result += value[i].is_string() ? repr(value[i]) : python_string(value[i]);
        }
        return result + (value.size() == 1 ? ",)" : ")");
    }
    return format_value(value);
}
Json encode_value(const Json& value) {
    if (value.is_number_float() && !std::isfinite(value.get<double>())) return {{"float", python_string(value)}};
    if (value.is_array()) { auto result = Json::array(); for (const auto& item : value) result.push_back(encode_value(item)); return result; }
    return value;
}
Json coerce(const Json& value, const std::string& type) { return type == "STRING" ? Json(format_value(value)) : value; }
namespace {
bool equal(const Json& left, const Json& right) {
    if (is_integer(left) && is_integer(right)) return integer(left) == integer(right);
    if (left.is_array() && right.is_array()) {
        if (left.size() != right.size()) return false;
        for (size_t i = 0; i < left.size(); ++i) if (!equal(left[i], right[i])) return false;
        return true;
    }
    // Python tuple equality uses numeric equality for nested bool/int/float.
    if (left.is_boolean() && right.is_number()) return Json(int(left.get<bool>())) == right;
    if (right.is_boolean() && left.is_number()) return left == Json(int(right.get<bool>()));
    return left == right;
}
int32_t divide(const Integer& left, const Integer& right, bool rounded, const Location& location) {
    if (!right) runtime_error("除数不能为 0", location);
    Integer quotient = abs(left) / abs(right);
    if (rounded && abs(left) % abs(right) * 2 >= abs(right)) ++quotient;
    if ((left < 0) != (right < 0)) quotient = -quotient;
    return int32(quotient);
}
double numeric(const Json& value, const Location& location) {
    if (value.is_number_float()) return value.get<double>();
    const auto result = integer(value).convert_to<double>();
    if (!std::isfinite(result)) runtime_error("int too large to convert to float", location);
    return result;
}
}
Json binary(const std::string& op, const Json& left, const Json& right, const Location& location) {
    if (op == "in") {
        if (left.is_string() && right.is_string()) return right.get_ref<const std::string&>().find(left.get<std::string>()) != std::string::npos;
        if (right.is_array()) { for (const auto& item : right) if (same_type(left, item) && equal(left, item)) return true; return false; }
        runtime_error("IN 需要字符串或同类型数组", location);
    }
    if (op == "==" || op == "!=") { const bool result = same_type(left, right) && equal(left, right); return op == "==" ? result : !result; }
    if (op == "<" || op == "<=" || op == ">" || op == ">=") {
        if (!same_type(left, right) || !(is_integer(left) || left.is_number_float() || left.is_string())) runtime_error("比较两侧类型必须相同且支持排序", location);
        auto compare = [&](const auto& a, const auto& b) { return op == "<" ? a < b : op == "<=" ? a <= b : op == ">" ? a > b : a >= b; };
        if (is_integer(left)) return compare(integer(left), integer(right));
        if (left.is_number_float()) return compare(left.get<double>(), right.get<double>());
        return compare(codepoints(left), codepoints(right));
    }
    if (op == "&" && (left.is_string() || right.is_string())) return format_value(left) + format_value(right);
    if (op == "+" && left.is_string() && right.is_string()) return left.get<std::string>() + right.get<std::string>();
    if (op == "+" && left.is_array() && right.is_array()) {
        if (!left.empty() && !right.empty() && value_type(left[0]) != value_type(right[0])) runtime_error("数组元素类型不一致", location);
        auto result = left; for (const auto& item : right) result.push_back(item); return result;
    }
    if ((op == "+" || op == "-" || op == "*" || op == "/") && (left.is_number_float() || right.is_number_float())) {
        if ((!left.is_number_float() && !is_integer(left)) || (!right.is_number_float() && !is_integer(right))) runtime_error("算术运算只支持数值", location);
        const auto a = numeric(left, location), b = numeric(right, location);
        if (op == "+") return a + b;
        if (op == "-") return a - b;
        if (op == "*") return a * b;
        if (b == 0) runtime_error("除数不能为 0", location);
        return a / b;
    }
    const auto a = require_integer(left, location, "运算"), b = require_integer(right, location, "运算");
    if (op == "+") return int32(a + b);
    if (op == "-") return int32(a - b);
    if (op == "*") return int32(a * b);
    if (op == "/" || op == "\\") return divide(a, b, op == "\\", location);
    if (op == "%") return int32(a - Integer(divide(a, b, false, location)) * b);
    if (op == "&") return int32(a & b);
    if (op == "|") return int32(a | b);
    if (op == "^") return int32(a ^ b);
    const auto shift = (b & Integer(31)).convert_to<unsigned>();
    if (op == "<<") return int32(a << shift);
    if (op == ">>") return int32(a >> shift);
    runtime_error("不支持运算符 " + op, location);
}
std::pair<int, int> stick_xy(const Json& direction) {
    static const std::map<std::string, int> degrees = {{"RIGHT",0},{"UPRIGHT",45},{"UP",90},{"UPLEFT",135},{"LEFT",180},{"DOWNLEFT",225},{"DOWN",270},{"DOWNRIGHT",315},{"RESET",-1}};
    const Integer degree = direction.is_string() ? Integer(degrees.at(encode_utf8(upper(codepoints(direction))))) : integer(direction);
    if (degree == -1) return {128,128};
    const double radians = degree.convert_to<double>() * std::numbers::pi / 180.0;
    if (!std::isfinite(radians)) throw std::runtime_error("math domain error");
    const auto tangent = std::tan(radians), cosine = std::cos(radians), sine = std::sin(radians);
    const int sign_cos = (cosine > 0) - (cosine < 0), sign_sin = (sine > 0) - (sine < 0);
    // Decimal round-to-nearest-even, matching Python round(value, 4).
    auto round4 = [](double value) { return std::stod(std::format("{:.4f}", value)); };
    const auto dy = std::clamp(round4(tangent * sign_cos), -1.0, 1.0);
    const auto dx = std::clamp(radians == 0 ? 1.0 : tangent == 0 ? (cosine < 0 ? -1.0 : 1.0) : round4(1.0 / tangent * sign_sin), -1.0, 1.0);
    return {int(std::clamp((dx + 1) * 128, 0.0, 255.0)), int(std::clamp((-dy + 1) * 128, 0.0, 255.0))};
}
}

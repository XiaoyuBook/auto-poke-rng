#include "ecs.hpp"
#include <cmath>

namespace poke::ecs {
namespace {
Json json(const Expr& value) { return value ? value->json() : Json(nullptr); }
template <class T> Json list(const std::vector<T>& values) {
    auto result = Json::array();
    for (const auto& value : values) {
        if constexpr (std::is_same_v<T, Expr> || std::is_same_v<T, Stmt>) result.push_back(value->json());
        else result.push_back(value.json());
    }
    return result;
}
}
Json Expression::json() const {
    auto result = location.json(); result = {{"location", result}};
    switch (kind) {
    case Literal: {
        Json encoded = value;
        if (value.is_number_float() && !std::isfinite(value.get<double>()))
            encoded = {{"float", std::isnan(value.get<double>()) ? "nan" : value.get<double>() < 0 ? "-inf" : "inf"}};
        result.update({{"node", "Literal"}, {"value", encoded}}); break;
    }
    case Name: result.update({{"node", "Name"}, {"name", name}, {"kind", name_kind}}); break;
    case Unary: result.update({{"node", "Unary"}, {"operator", op}, {"operand", ecs::json(right)}}); break;
    case Binary: result.update({{"node", "Binary"}, {"operator", op}, {"left", ecs::json(left)}, {"right", ecs::json(right)}}); break;
    case Call: result.update({{"node", "Call"}, {"name", name}, {"arguments", list(arguments)}}); break;
    case Array: result.update({{"node", "ArrayLiteral"}, {"items", list(arguments)}}); break;
    case Index: result.update({{"node", "Index"}, {"target", ecs::json(left)}, {"index", ecs::json(right)}}); break;
    case Slice: result.update({{"node", "Slice"}, {"target", ecs::json(left)}, {"start", ecs::json(start)}, {"end", ecs::json(end)}}); break;
    }
    return result;
}
Json Parameter::json() const { return {{"node", "Parameter"}, {"name", name}, {"type_name", type_name}}; }
Json Branch::json() const { return {{"node", "IfBranch"}, {"condition", ecs::json(condition)}, {"body", list(body)}}; }
Json Statement::json() const {
    Json result = {{"location", location.json()}};
    switch (kind) {
    case Assignment: result.update({{"node", "Assignment"}, {"name", name}, {"operator", op}, {"expression", ecs::json(expression)}, {"constant", constant}, {"indices", list(indices)}}); break;
    case Wait: result.update({{"node", "Wait"}, {"duration", ecs::json(duration)}, {"omitted_keyword", omitted_keyword}}); break;
    case Button: result.update({{"node", "ButtonAction"}, {"button", name}, {"action", action}, {"duration", ecs::json(duration)}}); break;
    case Stick: result.update({{"node", "StickAction"}, {"side", name}, {"direction", direction}, {"duration", ecs::json(duration)}}); break;
    case Call: result.update({{"node", "CallStatement"}, {"name", name}, {"arguments", list(arguments)}}); break;
    case If: result.update({{"node", "IfStatement"}, {"branches", list(branches)}, {"else_body", list(else_body)}}); break;
    case For: result.update({{"node", "ForStatement"}, {"body", list(body)}, {"count", ecs::json(count)}, {"variable", name.empty() ? Json(nullptr) : Json(name)}, {"lower", ecs::json(lower)}, {"upper", ecs::json(upper)}, {"step", ecs::json(step)}}); break;
    case While: result.update({{"node", "WhileStatement"}, {"condition", ecs::json(expression)}, {"body", list(body)}}); break;
    case Break: result.update({{"node", "BreakStatement"}, {"level", level}}); break;
    case Continue: result["node"] = "ContinueStatement"; break;
    case Return: result.update({{"node", "ReturnStatement"}, {"expression", ecs::json(expression)}}); break;
    case Import: result.update({{"node", "ImportStatement"}, {"module", name}}); break;
    case Function: result.update({{"node", "FunctionDeclaration"}, {"name", name}, {"parameters", list(parameters)}, {"return_type", return_type}, {"body", list(body)}, {"library", library}}); break;
    case Extern: result.update({{"node", "ExternDeclaration"}, {"name", name}, {"parameters", list(parameters)}, {"return_type", return_type}, {"library_name", library_name}}); break;
    }
    return result;
}
Json Unit::json() const { return {{"node", "ParsedUnit"}, {"source", source}, {"statements", list(statements)}, {"library", library}, {"text", text}}; }
Json Program::json() const { return {{"node", "Program"}, {"main", main.json()}, {"libraries", list(libraries)}}; }
}

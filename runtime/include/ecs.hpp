#pragma once
#include "common.hpp"
#include <filesystem>
#include <memory>
#include <optional>
#include <vector>

namespace poke::ecs {
struct Location {
    std::string source;
    int line = 1, column = 1;
    Json json() const;
    std::string string() const;
};
class ScriptError : public std::runtime_error {
public:
    std::string type, message;
    std::optional<Location> location;
    ScriptError(std::string type, std::string message, std::optional<Location> location = {});
    Json json() const;
};
[[noreturn]] void compile_error(const std::string& message, const Location& location);

struct Expression;
using Expr = std::shared_ptr<Expression>;
struct Expression {
    enum Kind { Literal, Name, Unary, Binary, Call, Array, Index, Slice } kind = Literal;
    Location location;
    // Integer literals are decimal strings in {integer: ...}, preserving arbitrary
    // source precision until the evaluator explicitly applies the ECS int32 rule.
    Json value;
    std::string name, name_kind, op;
    Expr left, right, start, end;
    std::vector<Expr> arguments;
    Json json() const;
};
struct Statement;
using Stmt = std::shared_ptr<Statement>;
using Sequence = std::vector<Stmt>;
struct Parameter { std::string name, type_name; Json json() const; };
struct Branch { Expr condition; Sequence body; Json json() const; };
struct Statement {
    enum Kind { Assignment, Wait, Button, Stick, Call, If, For, While, Break, Continue, Return, Import, Function, Extern } kind;
    Location location;
    std::string name, op, action, return_type, library_name;
    bool constant = false, omitted_keyword = false, library = false;
    int level = 1;
    Json direction;
    Expr expression, duration, count, lower, upper, step;
    std::vector<Expr> indices, arguments;
    std::vector<Parameter> parameters;
    Sequence body, else_body;
    std::vector<Branch> branches;
    Json json() const;
};
struct Unit {
    std::string source, text;
    bool library = false;
    Sequence statements;
    Json json() const;
};
struct Program {
    Unit main;
    std::vector<Unit> libraries;
    Json json() const;
    Json metadata() const;
};
Expr parse_expression(const std::string& text, const std::string& source = "<script>", int line = 1, int column_offset = 0);
Unit parse_text(const std::string& text, const std::string& source = "<script>", bool library = false);
void validate(const Program& program);
Program compile(const std::string& text, const std::string& source = "<script>", std::optional<std::filesystem::path> root = {});
std::string preview_aliases(const std::string& text);
Json compiler_command(const std::string& method, const Json& params);
}

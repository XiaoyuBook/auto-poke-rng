#include "ecs_text.hpp"
#include <map>
#include <set>

namespace poke::ecs {
namespace {
struct Symbol { std::string type; bool readonly = false; };
struct Scope {
    Scope* parent = nullptr;
    std::map<std::string, Symbol> symbols;
    const Symbol* lookup(const std::string& name) const {
        const auto found = symbols.find(name);
        return found != symbols.end() ? &found->second : parent ? parent->lookup(name) : nullptr;
    }
};
bool assignable(const std::string& destination, const std::string& source) { return destination == source || destination == "ANY" || source == "UNKNOWN" || destination == "STRING"; }
std::optional<std::string> element(const std::string& type) { return type.ends_with("[]") ? std::optional(type.substr(0, type.size() - 2)) : std::nullopt; }
void expect(const std::string& actual, const std::string& expected, const Location& location) {
    if (!assignable(expected, actual)) compile_error("表达式需要 " + expected + "，实际为 " + actual, location);
}
class Validator {
    const Program& program_;
    Scope library_, main_;
    std::map<std::string, Stmt> functions_;
    std::string binary(const std::string& op, const std::string& left, const std::string& right, const Location& location) const {
        if (op == "in") {
            if (!((left == "STRING" && right == "STRING") || right == left + "[]")) compile_error("IN 不支持 " + left + " 和 " + right, location);
            return "BOOL";
        }
        if (op == "==" || op == "!=") {
            if (left != right) compile_error("比较两侧类型不一致: " + left + " 和 " + right, location);
            return "BOOL";
        }
        if (op == "<" || op == "<=" || op == ">" || op == ">=") {
            if (left != right || (left != "INT" && left != "DOUBLE" && left != "STRING")) compile_error(op + " 不支持 " + left + " 和 " + right, location);
            return "BOOL";
        }
        if (op == "&" && (left == "STRING" || right == "STRING")) return "STRING";
        if (op == "+" && left == right && (left == "STRING" || left == "INT" || left == "DOUBLE" || element(left))) return left;
        if ((op == "+" || op == "-" || op == "*" || op == "/") && (left == "INT" || left == "DOUBLE") && (right == "INT" || right == "DOUBLE")) return left == "DOUBLE" || right == "DOUBLE" ? "DOUBLE" : "INT";
        if (std::set<std::string>{"\\", "%", "&", "|", "^", "<<", ">>"}.contains(op) && left == "INT" && right == "INT") return "INT";
        compile_error("运算符 " + op + " 不支持 " + left + " 和 " + right, location);
    }
    std::string call(const std::string& name, const std::vector<std::string>& arguments, const Location& location) const {
        if (const auto found = functions_.find(name); found != functions_.end()) {
            const auto& signature = *found->second;
            if (arguments.size() != signature.parameters.size()) compile_error("函数 " + name + " 需要 " + std::to_string(signature.parameters.size()) + " 个参数，实际为 " + std::to_string(arguments.size()), location);
            for (size_t i = 0; i < arguments.size(); ++i) if (!assignable(signature.parameters[i].type_name, arguments[i]))
                compile_error("函数 " + name + " 参数需要 " + signature.parameters[i].type_name + "，实际为 " + arguments[i], location);
            return signature.return_type;
        }
        struct Signature { std::vector<std::string> parameters; std::string result; size_t minimum; };
        static const std::map<std::string, Signature> builtins = {
            {"WAIT", {{"INT"}, "VOID", 0}}, {"PRINT", {{"ANY"}, "VOID", 0}}, {"ALERT", {{"ANY"}, "VOID", 1}},
            {"RAND", {{"INT"}, "INT", 0}}, {"TIME", {{}, "INT", 0}}, {"AMIIBO", {{"INT"}, "VOID", 1}},
            {"BEEP", {{"INT", "INT"}, "VOID", 2}}, {"APPEND", {{"ARRAY", "ANY"}, "ARRAY", 2}},
            {"LEN", {{"CONTAINER"}, "INT", 1}}, {"OCR", {{"INT", "INT", "INT", "INT", "STRING"}, "STRING", 5}}};
        const auto normalized = encode_utf8(upper(codepoints(name))); const auto found = builtins.find(normalized);
        if (found == builtins.end()) compile_error("找不到函数 " + name, location);
        const auto& signature = found->second;
        if (arguments.size() < signature.minimum || arguments.size() > signature.parameters.size()) {
            const auto expected = std::to_string(signature.minimum) + (signature.minimum == signature.parameters.size() ? "" : ".." + std::to_string(signature.parameters.size()));
            compile_error("函数 " + normalized + " 需要 " + expected + " 个参数，实际为 " + std::to_string(arguments.size()), location);
        }
        if (normalized == "APPEND" && arguments.size() == 2) {
            const auto inner = element(arguments[0]);
            if (!inner) compile_error("APPEND 的第一个参数必须是数组", location);
            if (*inner != arguments[1]) compile_error("APPEND 需要 " + *inner + " 元素，实际为 " + arguments[1], location);
            return arguments[0];
        }
        if (normalized == "LEN" && !arguments.empty() && arguments[0] != "STRING" && !element(arguments[0])) compile_error("LEN 不支持 " + arguments[0], location);
        for (size_t i = 0; i < arguments.size(); ++i) {
            const auto& expected = signature.parameters[i];
            if (expected == "ANY" || expected == "ARRAY" || expected == "CONTAINER") continue;
            if (!assignable(expected, arguments[i])) compile_error("函数 " + normalized + " 参数需要 " + expected + "，实际为 " + arguments[i], location);
        }
        return signature.result;
    }
    std::string expression(const Expr& value, const Scope& scope) const {
        const auto& loc = value->location;
        switch (value->kind) {
        case Expression::Literal:
            return value->value.is_boolean() ? "BOOL" : value->value.is_object() ? "INT" : value->value.is_number_float() ? "DOUBLE" : value->value.is_string() ? "STRING" : "UNKNOWN";
        case Expression::Name: {
            if (value->name_kind == "external") return "INT";
            const auto symbol = scope.lookup(value->name);
            if (!symbol) compile_error("找不到变量 " + value->name, loc);
            return symbol->type;
        }
        case Expression::Unary: {
            const auto operand = expression(value->right, scope);
            if (value->op == "not") return "BOOL";
            expect(operand, "INT", loc); return "INT";
        }
        case Expression::Binary: {
            const auto left = expression(value->left, scope), right = expression(value->right, scope);
            return value->op == "and" || value->op == "or" ? "BOOL" : binary(value->op, left, right, loc);
        }
        case Expression::Call: {
            std::vector<std::string> types; for (const auto& argument : value->arguments) types.push_back(expression(argument, scope));
            return call(value->name, types, loc);
        }
        case Expression::Array: {
            if (value->arguments.empty()) return "INT[]";
            std::vector<std::string> types; for (const auto& item : value->arguments) types.push_back(expression(item, scope));
            for (const auto& type : types) if (type != types[0]) compile_error("数组元素类型必须一致", loc);
            return types[0] + "[]";
        }
        case Expression::Index: {
            const auto target = expression(value->left, scope); expect(expression(value->right, scope), "INT", loc);
            if (target == "STRING") return "STRING";
            const auto inner = element(target); if (!inner) compile_error(target + " 不支持索引", loc); return *inner;
        }
        case Expression::Slice: {
            const auto target = expression(value->left, scope);
            if (target != "STRING" && !element(target)) compile_error(target + " 不支持切片", loc);
            if (value->start) expect(expression(value->start, scope), "INT", loc);
            if (value->end) expect(expression(value->end, scope), "INT", loc);
            return target;
        }
        }
        throw std::logic_error("Unknown ECS expression kind");
    }
    bool constant(const Expr& value, const Scope& scope) const {
        if (!value) return true;
        switch (value->kind) {
        case Expression::Literal: return true;
        case Expression::Name: { const auto symbol = scope.lookup(value->name); return value->name_kind == "constant" && symbol && symbol->readonly; }
        case Expression::Unary: return constant(value->right, scope);
        case Expression::Binary: case Expression::Index: return constant(value->left, scope) && constant(value->right, scope);
        case Expression::Array: for (const auto& item : value->arguments) if (!constant(item, scope)) return false; return true;
        case Expression::Slice: return constant(value->left, scope) && constant(value->start, scope) && constant(value->end, scope);
        default: return false;
        }
    }
    bool returns(const Sequence& body) const {
        for (const auto& s : body) {
            if (s->kind == Statement::Return) return true;
            if (s->kind == Statement::If && !s->else_body.empty() && returns(s->else_body)) {
                bool all = true; for (const auto& branch : s->branches) if (!returns(branch.body)) all = false;
                if (all) return true;
            }
        }
        return false;
    }
    void statements(const Sequence& body, Scope& scope, const Stmt& function) const {
        for (const auto& s : body) {
            const auto& loc = s->location;
            switch (s->kind) {
            case Statement::Assignment: {
                auto type = expression(s->expression, scope);
                if (type == "VOID") compile_error("VOID 表达式不能赋值", loc);
                const auto existing = scope.lookup(s->name);
                if (!s->indices.empty()) {
                    if (!existing) compile_error("找不到变量 " + s->name, loc);
                    if (existing->readonly) compile_error("变量 " + s->name + " 是只读的", loc);
                    auto inner = existing->type;
                    for (const auto& index : s->indices) {
                        expect(expression(index, scope), "INT", index->location);
                        const auto next = element(inner); if (!next) compile_error("数组元素赋值要求数组变量", loc); inner = *next;
                    }
                    if (s->op != "=") type = binary(s->op.substr(0, s->op.size() - 1), inner, type, loc);
                    if (!assignable(inner, type)) compile_error("不能把 " + type + " 赋给 " + inner + " 数组元素", loc);
                    break;
                }
                if (s->constant) {
                    if (existing) compile_error("常量 " + s->name + " 已经定义", loc);
                    if (s->op != "=") compile_error("常量不能使用复合赋值", loc);
                    if (!constant(s->expression, scope)) compile_error("常量只能使用编译期表达式，不能引用变量、getter 或函数", loc);
                    scope.symbols[s->name] = {type, true}; break;
                }
                if (s->op != "=") {
                    if (!existing) compile_error("找不到变量 " + s->name, loc);
                    if (existing->readonly) compile_error("变量 " + s->name + " 是只读的", loc);
                    type = binary(s->op.substr(0, s->op.size() - 1), existing->type, type, loc);
                }
                if (existing) {
                    if (existing->readonly) compile_error("变量 " + s->name + " 是只读的", loc);
                    if (!assignable(existing->type, type)) compile_error("不能把 " + type + " 赋给 " + existing->type + " 变量 " + s->name, loc);
                } else scope.symbols[s->name] = {type};
                break;
            }
            case Statement::Wait: case Statement::Button: case Statement::Stick:
                if (s->duration) expect(expression(s->duration, scope), "INT", loc); break;
            case Statement::Call: {
                std::vector<std::string> types; for (const auto& argument : s->arguments) types.push_back(expression(argument, scope));
                call(s->name, types, loc); break;
            }
            case Statement::If:
                for (const auto& branch : s->branches) { expression(branch.condition, scope); Scope child{&scope}; statements(branch.body, child, function); }
                { Scope child{&scope}; statements(s->else_body, child, function); } break;
            case Statement::For: {
                Scope loop{&scope};
                if (!s->name.empty()) {
                    expect(expression(s->lower, scope), "INT", loc); expect(expression(s->upper, scope), "INT", loc); expect(expression(s->step, scope), "INT", loc);
                    if (const auto existing = scope.lookup(s->name)) { expect(existing->type, "INT", loc); if (existing->readonly) compile_error("变量 " + s->name + " 是只读的", loc); }
                    loop.symbols[s->name] = {"INT", true};
                } else if (s->count) expect(expression(s->count, scope), "INT", loc);
                statements(s->body, loop, function); break;
            }
            case Statement::While: expression(s->expression, scope); statements(s->body, scope, function); break;
            case Statement::Return: {
                if (!function) { if (s->expression) expression(s->expression, scope); break; }
                if (function->return_type == "VOID") { if (s->expression) compile_error("VOID 函数 " + function->name + " 不能返回值", loc); }
                else if (!s->expression) compile_error("函数 " + function->name + " 必须返回 " + function->return_type, loc);
                else {
                    const auto actual = expression(s->expression, scope);
                    if (!assignable(function->return_type, actual)) compile_error("函数 " + function->name + " 返回值需要 " + function->return_type + "，实际为 " + actual, loc);
                }
                break;
            }
            default: break;
            }
        }
    }
    void functions(const Unit& unit, Scope& scope) const {
        for (const auto& s : unit.statements) if (s->kind == Statement::Function) {
            Scope child{&scope}; for (const auto& parameter : s->parameters) child.symbols[parameter.name] = {parameter.type_name};
            statements(s->body, child, s);
            if (s->return_type != "VOID" && !returns(s->body)) compile_error("函数 " + s->name + " 并非所有路径都返回值", s->location);
        }
    }
public:
    explicit Validator(const Program& program) : program_(program) {}
    void validate() {
        auto collect = [&](const Unit& unit) {
            for (const auto& s : unit.statements) if (s->kind == Statement::Function || s->kind == Statement::Extern) {
                if (functions_.contains(s->name)) compile_error("函数 " + s->name + " 已经定义", s->location);
                functions_[s->name] = s;
            }
        };
        for (const auto& unit : program_.libraries) collect(unit); collect(program_.main);
        for (const auto& unit : program_.libraries) statements(unit.statements, library_, {});
        statements(program_.main.statements, main_, {});
        for (const auto& unit : program_.libraries) functions(unit, library_);
        functions(program_.main, main_);
    }
};
}
void validate(const Program& program) { Validator(program).validate(); }
}

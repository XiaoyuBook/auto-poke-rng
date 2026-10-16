#include "ecs_value.hpp"
#include <algorithm>
#include <bit>
#include <format>
#include <random>
#include <set>
#include <thread>

namespace poke::ecs {
Json LoopProgress::json() const { return {{"node","LoopProgress"},{"location",location.json()},{"iteration",iteration},{"total",total}}; }
Json ExecutionPoint::json(bool include_clock) const {
    auto frames = Json::array(); for (const auto& loop : loops) frames.push_back(loop.json());
    Json result = {{"node","ExecutionPoint"},{"location",location.json()},{"action",action},{"duration_ms",duration_ms ? Json(*duration_ms) : Json(nullptr)},
        {"caller",caller ? caller->json() : Json(nullptr)},{"loops",frames}};
    if (include_clock) result["started_at"] = started_at;
    return result;
}
void cancellable_wait(int64_t milliseconds, const std::function<bool()>& cancelled) {
    if (milliseconds < 0) throw std::invalid_argument("等待时间不能小于 0");
    auto check = [&] { if (cancelled && cancelled()) throw ScriptError("ScriptCancelled", "脚本已取消"); };
    check(); if (!milliseconds) return;
    const auto start = Clock::now();
    const double duration = milliseconds / 1000.0;
    auto remaining = [&] {return duration - std::chrono::duration<double>(Clock::now() - start).count();};
    // Compare elapsed time instead of adding an arbitrary EXTERN-supplied
    // duration to a nanosecond time_point, which could overflow its integer rep.
    while (remaining() > 0.020) {
        check(); std::this_thread::sleep_for(std::chrono::duration<double>(std::min(0.020, remaining() - 0.020)));
    }
    while (true) { check(); if (remaining() <= 0) return; Sleep(0); }
}
namespace {
struct Finally { std::function<void()> run; ~Finally() { run(); } };
struct BreakSignal { int level; };
struct ContinueSignal {};
std::set<std::string> declarations(const Sequence& statements) {
    std::set<std::string> result;
    for (const auto& s : statements) {
        if (s->kind == Statement::Assignment && s->indices.empty()) result.insert(s->name);
        else if (s->kind == Statement::While) { const auto inner = declarations(s->body); result.insert(inner.begin(), inner.end()); }
    }
    return result;
}
struct Environment {
    Environment* parent = nullptr;
    std::map<std::string, Json> values;
    std::set<std::string> readonly, declared;
    bool default_unassigned = false;
    Environment* find(const std::string& name) {
        if (values.contains(name) || declared.contains(name)) return this;
        return parent ? parent->find(name) : nullptr;
    }
    Json get(const std::string& name, const Location& location) {
        const auto owner = find(name);
        if (!owner) runtime_error("找不到变量 " + name, location);
        const auto found = owner->values.find(name);
        if (found != owner->values.end()) return found->second;
        if (owner->default_unassigned) return 0;
        runtime_error("变量 " + name + " 尚未赋值", location);
    }
    void declare(const std::set<std::string>& names) {
        for (const auto& name : names) if (!find(name)) declared.insert(name);
    }
    void assign(const std::string& name, const Json& value, const Location& location, bool constant = false) {
        auto owner = find(name); if (!owner) owner = this;
        if (owner->readonly.contains(name)) runtime_error("变量 " + name + " 是只读的", location);
        const auto found = owner->values.find(name);
        if (found != owner->values.end() && !same_type(found->second, value)) runtime_error("不能把 " + value_type(value) + " 赋给 " + value_type(found->second) + " 变量 " + name, location);
        owner->values[name] = value;
        if (constant) owner->readonly.insert(name);
    }
};
class Evaluator {
    const Program& program_;
    const RuntimeOptions& options_;
    Environment main_, library_;
    std::map<std::string, std::pair<Stmt, Environment*>> functions_;
    std::map<std::string, Stmt> externs_;
    std::vector<Location> callers_;
    std::vector<LoopProgress> loops_;
    Json last_;
    std::optional<Json> returned_;
    int64_t started_;
    std::mt19937 random_;
    int64_t now() const { return options_.monotonic_ns ? options_.monotonic_ns() : int64_t(now_ns()); }
    bool cancelled() const { return options_.cancelled && options_.cancelled(); }
    void check(const std::optional<Location>& location = {}) const { if (cancelled()) throw ScriptError("ScriptCancelled", "脚本已取消", location); }
    void observe(const Location& location, const std::string& action, std::optional<int64_t> duration = {}) {
        if (options_.trace) options_.trace({location, action, double(now_ns()) / 1e9, duration, callers_.empty() ? std::optional<Location>{} : callers_.back(), loops_});
    }
    void sequence(const Sequence& body, Environment& environment, bool skip = false) {
        environment.declare(declarations(body));
        for (const auto& s : body) {
            check(s->location);
            if (skip && (s->kind == Statement::Function || s->kind == Statement::Extern || s->kind == Statement::Import)) continue;
            statement(*s, environment);
            if (returned_) return;
        }
    }
    Json expression(const Expr& e, Environment& env) {
        if (!e) return nullptr;
        try {
            switch (e->kind) {
            case Expression::Literal: return is_integer(e->value) ? Json(int32(integer(e->value))) : e->value;
            case Expression::Name: {
                if (e->name_kind != "external") return env.get(e->name, e->location);
                auto found = options_.external_getters.find(e->name);
                if (found == options_.external_getters.end() || !found->second) found = options_.external_getters.find("@" + e->name);
                if (found == options_.external_getters.end() || !found->second) runtime_error("找不到外部变量 " + e->name + " 的 getter", e->location);
                return int32(require_integer(found->second(), e->location, "外部变量 getter 返回值"));
            }
            case Expression::Unary: {
                const auto operand = expression(e->right, env);
                if (e->op == "not") return !truth(operand);
                const auto value = require_integer(operand, e->location, "一元运算");
                return e->op == "-" ? int32(-value) : int32(~value);
            }
            case Expression::Binary: {
                const auto left = expression(e->left, env);
                if (e->op == "and") return truth(left) && truth(expression(e->right, env));
                if (e->op == "or") return truth(left) || truth(expression(e->right, env));
                const auto right = expression(e->right, env);
                return binary(e->op, left, right, e->location);
            }
            case Expression::Call: return call(e->name, arguments(e->arguments, env), e->location);
            case Expression::Array: {
                const auto items = arguments(e->arguments, env);
                for (size_t i = 1; i < items.size(); ++i) if (value_type(items[i]) != value_type(items[0])) runtime_error("数组元素类型必须一致", e->location);
                return items;
            }
            case Expression::Index: {
                const auto target = expression(e->left, env);
                const auto index = require_integer(expression(e->right, env), e->location, "数组下标");
                if (!target.is_string() && !target.is_array()) runtime_error(value_type(target) + " 不支持索引", e->location);
                const auto length = target.is_string() ? codepoints(target).size() : target.size();
                if (index < 0 || index >= length) runtime_error("数组下标越界", e->location);
                const auto pos = index.convert_to<size_t>();
                return target.is_string() ? Json(encode_utf8(std::u32string(1, codepoints(target)[pos]))) : target[pos];
            }
            case Expression::Slice: {
                const auto target = expression(e->left, env);
                if (!target.is_string() && !target.is_array()) runtime_error(value_type(target) + " 不支持切片", e->location);
                const auto length = target.is_string() ? codepoints(target).size() : target.size();
                const Integer start = e->start ? require_integer(expression(e->start, env), e->location, "切片下标") : Integer(0);
                const Integer end = e->end ? require_integer(expression(e->end, env), e->location, "切片下标") : Integer(length);
                if (start < 0 || end < 0 || start > end || end > length) runtime_error("数组下标越界", e->location);
                const auto a = start.convert_to<size_t>(), b = end.convert_to<size_t>();
                if (target.is_string()) return encode_utf8(codepoints(target).substr(a, b - a));
                auto result = Json::array(); for (size_t i = a; i < b; ++i) result.push_back(target[i]); return result;
            }
            }
        } catch (const ScriptError& error) {
            if (error.type == "ScriptRuntimeError" || error.type == "ScriptCancelled") throw;
            if (cancelled()) throw ScriptError("ScriptCancelled", "脚本已取消", e->location);
            runtime_error(error.what(), e->location);
        } catch (const std::exception& error) {
            if (cancelled()) throw ScriptError("ScriptCancelled", "脚本已取消", e->location);
            runtime_error(error.what(), e->location);
        }
        runtime_error("无法执行表达式", e->location);
    }
    Json arguments(const std::vector<Expr>& values, Environment& env) {
        auto result = Json::array(); for (const auto& value : values) result.push_back(expression(value, env)); return result;
    }
    Json call(const std::string& name, const Json& args, const Location& location) {
        check(location);
        if (const auto found = functions_.find(name); found != functions_.end()) {
            const auto& [declaration, globals] = found->second;
            if (args.size() != declaration->parameters.size()) runtime_error("函数 " + name + " 需要 " + std::to_string(declaration->parameters.size()) + " 个参数，实际为 " + std::to_string(args.size()), location);
            Environment locals; locals.parent = globals;
            for (size_t i = 0; i < args.size(); ++i) locals.values[declaration->parameters[i].name] = coerce(args[i], declaration->parameters[i].type_name);
            auto previous_return = std::move(returned_); returned_.reset();
            callers_.push_back(location);
            Finally pop{[&] {callers_.pop_back(); returned_ = std::move(previous_return);}};
            sequence(declaration->body, locals);
            if (returned_) return coerce(*returned_, declaration->return_type);
            return nullptr;
        }
        const auto builtin = encode_utf8(upper(codepoints(name)));
        if (builtin == "OCR") {
            const auto found = options_.extern_functions.find("OCR");
            if (found == options_.extern_functions.end()) runtime_error("OCR 没有运行时实现", location);
            if (args.size() != 5) runtime_error("函数 OCR 需要 5 个参数，实际为 " + std::to_string(args.size()), location);
            try { return python_string(found->second(args)); }
            catch (const std::exception& error) { runtime_error("OCR 调用失败: " + std::string(error.what()), location); }
        }
        static const std::set<std::string> builtins = {"WAIT","PRINT","ALERT","RAND","TIME","AMIIBO","BEEP","APPEND","LEN"};
        if (builtins.contains(builtin)) return call_builtin(builtin, args, location);
        if (const auto found = externs_.find(name); found != externs_.end()) {
            const auto callback = options_.extern_functions.find(name);
            if (callback == options_.extern_functions.end()) runtime_error("EXTERN 函数 " + name + " 没有运行时实现", location);
            try {
                auto converted = Json::array(); const auto& parameters = found->second->parameters;
                if (args.size() != parameters.size()) throw std::runtime_error(args.size() > parameters.size() ? "zip() argument 2 is longer than argument 1" : "zip() argument 2 is shorter than argument 1");
                for (size_t i = 0; i < args.size(); ++i) converted.push_back(coerce(args[i], parameters[i].type_name));
                return coerce(callback->second(converted), found->second->return_type);
            } catch (const ScriptError& error) {
                if (error.type == "ScriptCancelled") throw;
                runtime_error("EXTERN 函数 " + name + " 调用失败: " + error.what(), location);
            } catch (const std::exception& error) { runtime_error("EXTERN 函数 " + name + " 调用失败: " + error.what(), location); }
        }
        runtime_error("找不到函数 " + name, location);
    }
    Json random_below(const Integer& maximum) {
        if (maximum <= 0) return 0;
        const auto bits = boost::multiprecision::msb(maximum) + 1;
        while (true) {
            Integer value = 0;
            for (unsigned offset = 0; offset < bits; offset += 32) {
                uint32_t word = options_.random_word ? options_.random_word() : random_();
                if (bits - offset < 32) word >>= 32 - (bits - offset);
                value |= Integer(word) << offset;
            }
            if (value < maximum) return integer_value(value);
        }
    }
    Json call_builtin(const std::string& name, Json args, const Location& location) {
        static const std::map<std::string, std::pair<size_t,size_t>> counts = {{"WAIT",{0,1}},{"PRINT",{0,1}},{"ALERT",{1,1}},{"RAND",{0,1}},{"TIME",{0,0}},{"AMIIBO",{1,1}},{"BEEP",{2,2}},{"APPEND",{2,2}},{"LEN",{1,1}}};
        const auto [minimum, maximum] = counts.at(name);
        if (args.size() < minimum || args.size() > maximum) runtime_error("函数 " + name + " 需要 " + std::to_string(minimum) + (minimum == maximum ? "" : ".." + std::to_string(maximum)) + " 个参数，实际为 " + std::to_string(args.size()), location);
        if (args.empty()) { if (name == "WAIT") args.push_back(50); else if (name == "PRINT") args.push_back(""); else if (name == "RAND") args.push_back(100); }
        if (name == "WAIT") { wait(require_integer(args[0], location, "等待时间").convert_to<int64_t>(), location); return nullptr; }
        if (name == "PRINT" || name == "ALERT") {
            auto message = format_value(args[0]); const bool newline = !message.ends_with('\\');
            if (!newline) message.pop_back();
            if (name == "PRINT") { if (options_.print) options_.print(message, newline); }
            else if (options_.alert) options_.alert(message);
            else if (options_.print) options_.print(message, true);
            return nullptr;
        }
        if (name == "RAND") return random_below(require_integer(args[0], location, "RAND 参数"));
        if (name == "TIME") return int32(Integer((now() - started_) / 1'000'000));
        if (name == "AMIIBO") {
            const auto index = require_integer(args[0], location, "AMIIBO 参数");
            if (index <= 9 && options_.device) options_.device("change_amiibo", Json::array({(index & Integer(0xffffffffU)).convert_to<uint32_t>()}));
            return nullptr;
        }
        if (name == "BEEP") {
            const auto frequency = require_integer(args[0], location, "BEEP 频率"), duration = require_integer(args[1], location, "BEEP 时长");
            if (frequency < 37 || frequency > 32767) runtime_error("BEEP 参数 freq 范围不正确 (37..32767)", location);
            if (options_.beep) options_.beep(frequency.convert_to<int64_t>(), duration.convert_to<int64_t>());
            else if (!Beep(frequency.convert_to<DWORD>(), duration.convert_to<DWORD>())) throw std::runtime_error("Failed to beep");
            return nullptr;
        }
        if (name == "LEN") {
            if (!args[0].is_string() && !args[0].is_array()) runtime_error("LEN 不支持 " + value_type(args[0]), location);
            return args[0].is_string() ? codepoints(args[0]).size() : args[0].size();
        }
        if (name == "APPEND") {
            auto result = args[0];
            if (!result.is_array()) runtime_error("APPEND 的第一个参数必须是数组", location);
            if (!result.empty() && value_type(result[0]) != value_type(args[1])) runtime_error("APPEND 的元素类型与数组不一致", location);
            result.push_back(args[1]); return result;
        }
        runtime_error("未知内置函数 " + name, location);
    }
    void wait(int64_t duration, const Location& location) {
        if (duration < 0) runtime_error("等待时间不能小于 0", location);
        check(location); observe(location, "等待 " + std::format("{:.6g}", duration / 1000.0) + " 秒", duration);
        try { if (options_.wait) options_.wait(duration); else cancellable_wait(duration, options_.cancelled); }
        catch (const ScriptError& error) { if (error.type == "ScriptCancelled" && !error.location) throw ScriptError(error.type, error.message, location); throw; }
        check(location);
    }
    void button(const Statement& s, Environment& env) {
        if (!options_.device) return;
        if (s.action == "down") { observe(s.location, "按下 " + s.name + "（持续按住）"); options_.device("press_buttons", Json::array({s.name})); }
        else if (s.action == "up") { observe(s.location, "松开 " + s.name); options_.device("release_buttons", Json::array({s.name})); }
        else {
            const auto duration = require_integer(expression(s.duration, env), s.location, "按键持续时间");
            if (duration < 0) runtime_error("按键持续时间不能小于 0", s.location);
            observe(s.location, "按住 " + s.name + " " + duration.str() + " 毫秒", duration.convert_to<int64_t>());
            options_.device("click_buttons", Json::array({s.name, integer_value(duration)}));
        }
        check(s.location);
    }
    void stick(const Statement& s, Environment& env) {
        if (!options_.device) return;
        const auto [x,y] = stick_xy(s.direction);
        const auto side = s.name == "LS" || s.name == "LSTICK" ? "左摇杆" : "右摇杆";
        static const std::map<std::string,std::string> names = {{"UP","向上"},{"DOWN","向下"},{"LEFT","向左"},{"RIGHT","向右"},{"UPLEFT","向左上"},{"UPRIGHT","向右上"},{"DOWNLEFT","向左下"},{"DOWNRIGHT","向右下"},{"RESET","回中"}};
        auto direction = python_string(s.direction);
        if (const auto found = names.find(encode_utf8(upper(codepoints(direction)))); found != names.end()) direction = found->second;
        if (!s.duration) { observe(s.location, side + direction); options_.device("set_stick", Json::array({s.name,x,y})); }
        else {
            const auto duration = require_integer(expression(s.duration, env), s.location, "摇杆持续时间");
            if (duration < 0) runtime_error("摇杆持续时间不能小于 0", s.location);
            observe(s.location, side + direction + " " + duration.str() + " 毫秒", duration.convert_to<int64_t>());
            options_.device("click_stick", Json::array({s.name,x,y,integer_value(duration)}));
        }
        check(s.location);
    }
    bool loop_body(const Statement& s, Environment& env, const LoopProgress& progress, const std::string& action) {
        loops_.push_back(progress); Finally pop{[&] {loops_.pop_back();}};
        try { observe(s.location, action); sequence(s.body, env); }
        catch (const ContinueSignal&) { return false; }
        catch (const BreakSignal& signal) { if (signal.level == 1) return true; throw BreakSignal{signal.level - 1}; }
        return returned_.has_value();
    }
    void for_loop(const Statement& s, Environment& env) {
        Environment local; local.parent = &env; local.default_unassigned = env.default_unassigned;
        if (!s.name.empty()) {
            auto current = require_integer(expression(s.lower, env), s.location, "FOR 下界");
            const auto upper = require_integer(expression(s.upper, env), s.location, "FOR 上界"), step = require_integer(expression(s.step, env), s.location, "FOR 步长");
            if (!step) runtime_error("FOR 步长不能为 0", s.location);
            auto owner = env.find(s.name);
            if (!owner) { owner = &local; owner->values[s.name] = integer_value(current); owner->readonly.insert(s.name); }
            else env.assign(s.name, integer_value(current), s.location);
            Integer total = (upper - current) / step;
            if ((upper - current) % step != 0 && ((upper - current < 0) != (step < 0))) --total;
            total += 1; if (total < 0) total = 0;
            int64_t iteration = 0;
            while (step > 0 ? current <= upper : current >= upper) {
                check(s.location); owner->values[s.name] = integer_value(current);
                if (loop_body(s, local, {s.location, ++iteration, integer_value(total)}, "循环 · $" + s.name + " = " + current.str())) return;
                current = int32(current + step);
            }
        } else if (s.count) {
            const auto count = require_integer(expression(s.count, env), s.location, "FOR 次数");
            for (int64_t i = 0; i < count; ++i) {
                check(s.location);
                if (loop_body(s, local, {s.location,i + 1,integer_value(count)}, "循环 " + std::to_string(i + 1) + " / " + count.str())) return;
            }
        } else {
            int64_t iteration = 0;
            while (true) { check(s.location); if (loop_body(s, local, {s.location,++iteration,{}}, "继续循环")) return; }
        }
    }
    void statement(const Statement& s, Environment& env) {
        try {
            static const std::map<Statement::Kind,std::string> actions = {{Statement::Assignment,"设置变量"},{Statement::Wait,"计算等待时间"},{Statement::Button,"执行按键"},{Statement::Stick,"操作摇杆"},{Statement::Call,"调用函数"},{Statement::If,"判断条件"},{Statement::For,"进入循环"},{Statement::While,"判断循环条件"},{Statement::Break,"退出循环"},{Statement::Continue,"继续下一轮"},{Statement::Return,"函数返回"}};
            auto action = actions.contains(s.kind) ? actions.at(s.kind) : "执行语句";
            if (s.kind == Statement::Assignment || s.kind == Statement::Call) action += " " + s.name;
            observe(s.location, action);
            switch (s.kind) {
            case Statement::Assignment: {
                auto value = expression(s.expression, env);
                if (!s.indices.empty()) {
                    const auto container = env.get(s.name, s.location);
                    std::vector<Integer> indices;
                    for (const auto& index : s.indices) indices.push_back(require_integer(expression(index, env), index->location, "数组下标"));
                    std::function<Json(Json,size_t)> replace = [&](Json array, size_t depth) -> Json {
                        if (!array.is_array()) runtime_error("数组元素赋值要求数组变量", s.location);
                        const auto& index = indices[depth];
                        if (index < 0 || index >= array.size()) runtime_error("数组下标越界", s.location);
                        const auto pos = index.convert_to<size_t>();
                        if (depth + 1 < indices.size()) array[pos] = replace(array[pos], depth + 1);
                        else {
                            if (s.op != "=") value = binary(s.op.substr(0, s.op.size() - 1), array[pos], value, s.location);
                            value = coerce(value, value_type(array[pos]));
                            if (value_type(array[pos]) != value_type(value)) runtime_error("数组元素类型必须一致", s.location);
                            array[pos] = value;
                        }
                        return array;
                    };
                    env.assign(s.name, replace(container, 0), s.location);
                } else {
                    if (s.op != "=") value = binary(s.op.substr(0, s.op.size() - 1), env.get(s.name,s.location), value, s.location);
                    env.assign(s.name, value, s.location, s.constant);
                }
                last_ = value; return;
            }
            case Statement::Wait: wait(require_integer(expression(s.duration,env),s.location,"等待时间").convert_to<int64_t>(),s.location); last_ = nullptr; return;
            case Statement::Button: button(s,env); return;
            case Statement::Stick: stick(s,env); return;
            case Statement::Call: last_ = call(s.name,arguments(s.arguments,env),s.location); return;
            case Statement::If: {
                const Sequence* body = &s.else_body;
                for (const auto& branch : s.branches) { observe(branch.condition->location,"判断条件"); if (truth(expression(branch.condition,env))) {body = &branch.body; break;} }
                Environment local; local.parent = &env; local.default_unassigned = env.default_unassigned; sequence(*body,local); return;
            }
            case Statement::For: for_loop(s,env); return;
            case Statement::While: {
                int64_t iteration = 0;
                while (true) {
                    observe(s.location,"判断循环条件"); if (!truth(expression(s.expression,env))) return;
                    check(s.location); if (loop_body(s,env,{s.location,++iteration,{}},"进入本次循环")) return;
                }
            }
            case Statement::Break: throw BreakSignal{s.level};
            case Statement::Continue: throw ContinueSignal{};
            case Statement::Return: returned_ = expression(s.expression,env); return;
            default: return;
            }
        } catch (const ScriptError& error) {
            if (error.type == "ScriptRuntimeError" || error.type == "ScriptCancelled") throw;
            if (cancelled()) throw ScriptError("ScriptCancelled", "脚本已取消", s.location);
            runtime_error(error.what(),s.location);
        } catch (const std::exception& error) {
            if (cancelled()) throw ScriptError("ScriptCancelled", "脚本已取消", s.location);
            runtime_error(error.what(),s.location);
        }
    }
public:
    Evaluator(const Program& program, const RuntimeOptions& options) : program_(program), options_(options), started_(now()) {
        main_.default_unassigned = library_.default_unassigned = true;
        main_.declared = declarations(program.main.statements);
        auto record = [&](const Unit& unit, Environment& globals) {
            const auto names = declarations(unit.statements); globals.declared.insert(names.begin(),names.end());
            for (const auto& s : unit.statements) {
                if (s->kind == Statement::Function) functions_[s->name] = {s,&globals};
                if (s->kind == Statement::Extern) externs_[s->name] = s;
            }
        };
        for (const auto& unit : program.libraries) record(unit,library_);
        record(program.main,main_);
        if (!options.random_word) { std::random_device source; std::seed_seq seed{source(),source(),source(),source(),source(),source(),source(),source()}; random_.seed(seed); }
    }
    Json run() {
        for (const auto& unit : program_.libraries) {
            sequence(unit.statements,library_,true);
            if (returned_) return *returned_;
        }
        sequence(program_.main.statements,main_,true);
        return returned_ ? *returned_ : last_;
    }
};
}
Json evaluate(const Program& program, const RuntimeOptions& options) { return Evaluator(program,options).run(); }
}

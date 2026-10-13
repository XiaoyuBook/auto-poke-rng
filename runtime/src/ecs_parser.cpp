// ECS compatibility parser. Grammar/diagnostics follow the frozen project engine;
// generic Unicode conversion, arbitrary precision integers and regex use existing libraries.
#include "ecs_text.hpp"
#include <algorithm>
#include <cstdlib>
#include <map>
#include <regex>
#include <set>

namespace poke::ecs {
namespace {
using Text = std::u32string;
using View = std::u32string_view;
const std::set<Text> buttons = {U"A", U"B", U"X", U"Y", U"L", U"R", U"ZL", U"ZR", U"MINUS", U"PLUS", U"HOME", U"CAPTURE", U"LCLICK", U"RCLICK", U"DOWNLEFT", U"DOWNRIGHT", U"UPLEFT", U"UPRIGHT", U"UP", U"DOWN", U"LEFT", U"RIGHT"};
const std::set<Text> directions = {U"UP", U"DOWN", U"LEFT", U"RIGHT", U"DOWNLEFT", U"DOWNRIGHT", U"UPLEFT", U"UPRIGHT", U"RESET"};
const std::vector<Text> assignments = {U"<<=", U">>=", U"+=", U"-=", U"*=", U"/=", U"\\=", U"%=", U"&=", U"|=", U"^=", U"="};
const std::map<std::string, int> precedence = {{"or", 1}, {"and", 2}, {"==", 3}, {"!=", 3}, {"<", 3}, {"<=", 3}, {">", 3}, {">=", 3}, {"in", 3}, {"+", 4}, {"-", 4}, {"|", 4}, {"^", 4}, {"*", 5}, {"/", 5}, {"\\", 5}, {"%", 5}, {"&", 5}, {"<<", 5}, {">>", 5}};
Expr make_expr(Expression::Kind kind, const Location& location) {
    auto result = std::make_shared<Expression>(); result->kind = kind; result->location = location; return result;
}
Expr literal(const Location& location, const Json& value) { auto result = make_expr(Expression::Literal, location); result->value = value; return result; }
Stmt make_stmt(Statement::Kind kind, const Location& location) {
    auto result = std::make_shared<Statement>(); result->kind = kind; result->location = location; return result;
}
std::pair<Text, Text> head(View text) {
    size_t pos = 0; while (pos < text.size() && !whitespace(text[pos])) ++pos;
    return {upper(text.substr(0, pos)), trim(text.substr(pos))};
}
size_t variable_end(View text, size_t pos = 0) {
    const auto begin = pos;
    if (pos == text.size() || (text[pos] != '$' && text[pos] != '_' && text[pos] != '@')) return begin;
    if (text[pos++] == '$' && pos < text.size() && text[pos] == '$') ++pos;
    const auto after_prefix = pos;
    while (pos < text.size() && word(text[pos])) ++pos;
    return pos == after_prefix ? begin : pos;
}
std::vector<Text> split(View text, char32_t separator = U',') {
    std::vector<Text> result;
    size_t start = 0; char32_t quote = 0; bool escaped = false; int depth = 0;
    for (size_t i = 0; i < text.size(); ++i) {
        const auto c = text[i];
        if (escaped) { escaped = false; continue; }
        if (quote) { if (c == '\\') escaped = true; else if (c == quote) quote = 0; continue; }
        if (c == '\'' || c == '"') quote = c;
        else if (c == '(' || c == '[') ++depth;
        else if (c == ')' || c == ']') --depth;
        else if (c == separator && depth == 0) { result.push_back(trim(text.substr(start, i - start))); start = i + 1; }
    }
    result.push_back(trim(text.substr(start))); return result;
}
// Declaration regexes only need ASCII grammar plus Python's Unicode word/space
// classes. Project each code point to one byte of the same class, retaining all
// capture offsets into the original Unicode text. No regex engine locale or
// UTF-16 code-unit offsets can change source columns or identifier spelling.
std::string regex_text(View text, bool ignore_case) {
    std::string result;
    for (auto c : text) {
        if (ignore_case && (c == 0x130 || c == 0x131)) result += 'i';
        else if (ignore_case && c == 0x17f) result += 's';
        else if (ignore_case && c == 0x212a) result += 'k';
        else if (c < 128) result += whitespace(c) ? ' ' : char(c);
        else if (whitespace(c)) result += ' ';
        else if (word(c)) result += 'v';
        else result += '?';
    }
    return result;
}
std::optional<std::vector<Text>> match(View text, const std::regex& pattern, bool ignore_case = false) {
    const auto projected = regex_text(text, ignore_case); std::smatch matches;
    if (!std::regex_match(projected, matches, pattern)) return {};
    std::vector<Text> result;
    for (size_t i = 0; i < matches.size(); ++i) result.emplace_back(matches[i].matched ? text.substr(matches.position(i), matches.length(i)) : View{});
    return result;
}
struct Token { std::string kind; Json value; int column; };
class ExpressionParser {
    std::string source_;
    int line_;
    std::vector<Token> tokens_;
    size_t position_ = 0;
    Location location(int column) const { return {source_, line_, column}; }
    [[noreturn]] void fail(const std::string& message, int column) const { compile_error(message, location(column)); }
    const Token& current() const { return tokens_.at(position_); }
    Token advance() { return tokens_.at(position_++); }
    void expect(const std::string& kind) {
        if (current().kind != kind) fail("需要 " + kind + "，实际为 " + repr(current().value), current().column);
        advance();
    }
    std::vector<Expr> arguments(const std::string& closing) {
        std::vector<Expr> result;
        if (current().kind == closing) return result;
        while (true) {
            result.push_back(expression());
            if (current().kind != "COMMA") break;
            advance();
            if (current().kind == closing) fail("逗号后缺少表达式", current().column);
        }
        return result;
    }
    Expr primary() {
        const auto token = current(); const auto loc = location(token.column); Expr result;
        if (token.kind == "LITERAL") { advance(); result = literal(loc, token.value); }
        else if (token.kind == "VARIABLE" || token.kind == "CONSTANT" || token.kind == "EXTERNAL") {
            advance(); result = make_expr(Expression::Name, loc); result->name = token.value;
            result->name_kind = token.kind == "VARIABLE" ? "variable" : token.kind == "CONSTANT" ? "constant" : "external";
            if (result->name_kind == "external") result->name.erase(0, 1);
        } else if (token.kind == "IDENT") {
            advance(); expect("LPAREN"); result = make_expr(Expression::Call, loc); result->name = token.value;
            result->arguments = arguments("RPAREN"); expect("RPAREN");
        } else if (token.kind == "LPAREN") { advance(); result = expression(); expect("RPAREN"); }
        else if (token.kind == "LBRACKET") {
            advance(); result = make_expr(Expression::Array, loc); result->arguments = arguments("RBRACKET"); expect("RBRACKET");
        } else fail("无效表达式 " + repr(token.value), token.column);
        while (current().kind == "LBRACKET") {
            const auto bracket = advance();
            const auto start = current().kind == "COLON" ? Expr{} : expression();
            if (current().kind == "COLON") {
                advance(); auto slice = make_expr(Expression::Slice, location(bracket.column));
                slice->left = result; slice->start = start; slice->end = current().kind == "RBRACKET" ? Expr{} : expression();
                expect("RBRACKET"); result = slice;
            } else {
                expect("RBRACKET"); auto index = make_expr(Expression::Index, location(bracket.column));
                index->left = result; index->right = start; result = index;
            }
        }
        return result;
    }
    Expr expression(int parent = 0) {
        const auto token = current(); Expr left;
        if (token.kind == "OP" && (token.value == "-" || token.value == "~" || token.value == "not")) {
            advance(); left = make_expr(Expression::Unary, location(token.column)); left->op = token.value; left->right = expression(6);
        } else left = primary();
        while (current().kind == "OP") {
            const std::string op = current().value;
            const auto found = precedence.find(op);
            if (found == precedence.end() || found->second <= parent) break;
            const auto op_token = advance(); auto binary = make_expr(Expression::Binary, location(op_token.column));
            binary->op = op; binary->left = left; binary->right = expression(found->second); left = binary;
        }
        return left;
    }
public:
    ExpressionParser(View text, std::string source, int line, int offset) : source_(std::move(source)), line_(line) {
        size_t pos = 0;
        auto push = [&](const std::string& kind, Json value, size_t begin) { tokens_.push_back({kind, std::move(value), offset + int(begin) + 1}); };
        while (pos < text.size()) {
            const auto c = text[pos]; const auto begin = pos; const int column = offset + int(pos) + 1;
            if (whitespace(c)) { ++pos; continue; }
            if (c == '\'' || c == '"') {
                ++pos; Text result; bool closed = false;
                while (pos < text.size()) {
                    auto value = text[pos++];
                    if (value == c) { closed = true; break; }
                    if (value == '\\') {
                        if (pos == text.size()) break;
                        const auto escaped = text[pos++];
                        switch (escaped) {
                        case 'n': value = '\n'; break; case 't': value = '\t'; break; case 'r': value = '\r'; break;
                        case '\'': case '"': case '\\': value = escaped; break;
                        default:
                            // Python tokenization finds a closing quote before decoding escapes.
                            // Defer this diagnostic until after scanning the full string below.
                            value = escaped; break;
                        }
                    }
                    result += value;
                }
                if (!closed) fail("字符串没有正确结束", column);
                for (size_t i = begin + 1; i < pos - 1; ++i) if (text[i] == '\\') {
                    ++i;
                    if (i >= pos - 1 || View(U"ntr'\"\\").find(text[i]) == View::npos) fail("无效的字符串转义", offset + int(i) + 1);
                }
                push("LITERAL", encode_utf8(result), begin); continue;
            }
            const auto variable = variable_end(text, pos);
            if (variable != pos) { push(c == '@' ? "EXTERNAL" : c == '_' ? "CONSTANT" : "VARIABLE", encode_utf8(text.substr(pos, variable - pos)), begin); pos = variable; continue; }
            if (digit(c)) {
                if (text.substr(pos, 2) == U"0x" || text.substr(pos, 2) == U"0X") {
                    pos += 2;
                    while (pos < text.size() && View(U"0123456789abcdefABCDEF").find(text[pos]) != View::npos) ++pos;
                    if (pos == begin + 2) fail("十六进制数字无效", column);
                    push("LITERAL", integer_literal(parse_integer(text.substr(begin, pos - begin), 16)), begin);
                } else {
                    ++pos; while (pos < text.size() && digit(text[pos])) ++pos;
                    if (pos + 1 < text.size() && text[pos] == '.' && digit(text[pos + 1])) {
                        ++pos; while (pos < text.size() && digit(text[pos])) ++pos;
                        std::string number;
                        for (auto d : text.substr(begin, pos - begin)) {
                            if (d == '.') number += '.';
                            else if (decimal(d) >= 0) number += char('0' + decimal(d));
                            else throw ScriptError("ValueError", "could not convert string to float: " + repr(text.substr(begin, pos - begin)));
                        }
                        push("LITERAL", std::strtod(number.c_str(), nullptr), begin);
                    } else {
                        auto value = parse_integer(text.substr(begin, pos - begin));
                        if (value > 2147483648LL) fail("整数超出 32 位范围", column);
                        push("LITERAL", integer_literal(value), begin);
                    }
                }
                continue;
            }
            if (identifier_start(c)) {
                ++pos; while (pos < text.size() && word(text[pos])) ++pos;
                const auto raw = text.substr(begin, pos - begin); const auto normalized = lower(raw);
                if (normalized == U"true" || normalized == U"false") push("LITERAL", normalized == U"true", begin);
                else if (normalized == U"and" || normalized == U"or" || normalized == U"not" || normalized == U"in") push("OP", encode_utf8(normalized), begin);
                else push("IDENT", encode_utf8(raw), begin);
                continue;
            }
            const auto pair = text.substr(pos, 2);
            if (pair == U"<<" || pair == U">>" || pair == U"<=" || pair == U">=" || pair == U"==" || pair == U"!=") { push("OP", encode_utf8(pair), begin); pos += 2; continue; }
            if (View(U"+-*/\\%&|^~<>=").find(c) != View::npos) { push("OP", c == '=' ? "==" : encode_utf8(Text(1, c)), begin); ++pos; continue; }
            const std::map<char32_t, std::string> punctuation = {{'(', "LPAREN"}, {')', "RPAREN"}, {'[', "LBRACKET"}, {']', "RBRACKET"}, {',', "COMMA"}, {':', "COLON"}};
            if (auto found = punctuation.find(c); found != punctuation.end()) { push(found->second, encode_utf8(Text(1, c)), begin); ++pos; continue; }
            fail("无法识别的字符 " + repr(View(text).substr(pos, 1)), column);
        }
        push("EOF", "", text.size());
    }
    Expr parse() {
        auto result = expression();
        if (current().kind != "EOF") fail("表达式末尾存在多余内容 " + repr(current().value), current().column);
        return result;
    }
};
class ProgramParser {
    struct Line { Text text; int number; };
    Unit unit_;
    std::vector<Line> lines_;
    size_t position_ = 0;
    static bool line_break(char32_t c) { return c == 10 || c == 11 || c == 12 || c == 13 || c == 0x1c || c == 0x1d || c == 0x1e || c == 0x85 || c == 0x2028 || c == 0x2029; }
    Location location(int line, int column = 1) const { return {unit_.source, line, column}; }
    [[noreturn]] void fail(const std::string& message, int line, int column = 1) const { compile_error(message, location(line, column)); }
    Expr expr(View text, int line, int offset = 0) const { return parse_expression(encode_utf8(text), unit_.source, line, offset); }
    static Text strip_comment(View text) {
        char32_t quote = 0; bool escaped = false;
        for (size_t i = 0; i < text.size(); ++i) {
            const auto c = text[i];
            if (escaped) { escaped = false; continue; }
            if (quote && c == '\\') { escaped = true; continue; }
            if (c == '\'' || c == '"') { if (!quote) quote = c; else if (quote == c) quote = 0; continue; }
            if (c == '#' && !quote) return trim(text.substr(0, i));
        }
        return trim(text);
    }
    std::string type(View text, int line, bool allow_void) const {
        const auto normalized = encode_utf8(upper(text));
        const auto base = normalized.ends_with("[]") ? normalized.substr(0, normalized.size() - 2) : normalized;
        const std::set<std::string> types = {"BOOL", "INT", "STRING", "PTR", "DOUBLE", "VOID"};
        if (!types.contains(base) || (base == "VOID" && (normalized.ends_with("[]") || !allow_void))) fail("未知类型 " + encode_utf8(text), line);
        return normalized;
    }
    std::vector<Parameter> parameters(View text, int line) const {
        if (trim(text).empty()) return {};
        std::vector<Parameter> result; std::set<std::string> names;
        static const std::regex pattern(R"((\$\$?\w+)\s*(?::\s*([\w\[\]]+))?)");
        for (const auto& item : split(text)) {
            const auto found = match(item, pattern);
            if (!found) fail("函数参数格式无效", line);
            const auto name = encode_utf8((*found)[1]);
            if (!names.insert(name).second) fail("函数参数重复定义: " + name, line);
            result.push_back({name, type((*found)[2].empty() ? U"INT" : View((*found)[2]), line, false)});
        }
        return result;
    }
    void closer(const Text& expected, const std::string& message) {
        if (position_ >= lines_.size()) fail(message, lines_.empty() ? 1 : lines_.back().number);
        const auto& line = lines_[position_]; const auto [keyword, remainder] = head(line.text);
        if (keyword != expected) fail(message, line.number);
        if (!remainder.empty()) fail(encode_utf8(expected) + " 后不能有其他内容", line.number);
        ++position_;
    }
    Expr output_expression(View text, int line) const {
        Expr result;
        for (const auto& part : split(text, '&')) {
            if (part.empty()) continue;
            Expr expression;
            if (variable_end(part) == part.size() || (part.size() >= 2 && (part.front() == '\'' || part.front() == '"') && part.back() == part.front())) expression = expr(part, line);
            else expression = literal(location(line), encode_utf8(part));
            if (!result) result = expression;
            else { auto joined = make_expr(Expression::Binary, location(line)); joined->left = result; joined->right = expression; joined->op = "&"; result = joined; }
        }
        return result ? result : literal(location(line), "");
    }
    std::optional<std::tuple<Text, Text, Text>> assignment(const Line& line) const {
        const View text = line.text;
        if (text.empty() || (text[0] != '$' && text[0] != '_')) return {};
        size_t offset = variable_end(text); if (!offset) return {};
        while (offset < text.size() && whitespace(text[offset])) ++offset;
        while (offset < text.size() && text[offset] == '[') {
            int depth = 0; char32_t quote = 0; bool escaped = false;
            while (offset < text.size()) {
                const auto c = text[offset++];
                if (quote) { if (escaped) escaped = false; else if (c == '\\') escaped = true; else if (c == quote) quote = 0; }
                else if (c == '\'' || c == '"') quote = c;
                else if (c == '[') ++depth;
                else if (c == ']') { if (!--depth) break; }
            }
            if (depth) fail("数组下标缺少结束括号", line.number);
            while (offset < text.size() && whitespace(text[offset])) ++offset;
        }
        for (const auto& op : assignments) if (text.substr(offset).starts_with(op)) {
            const auto value = trim(text.substr(offset + op.size()));
            if (value.empty()) fail("赋值语句缺少表达式", line.number, int(offset + op.size() + 1));
            return {{trim(text.substr(0, offset)), op, value}};
        }
        return {};
    }
    Stmt call_statement(View text, int line) const {
        if (text.empty() || !identifier_start(text[0])) fail("无法识别的语句", line);
        size_t end = 1; while (end < text.size() && word(text[end])) ++end;
        auto result = make_stmt(Statement::Call, location(line)); result->name = encode_utf8(text.substr(0, end));
        const auto remainder = trim(text.substr(end));
        if (remainder.starts_with(U"(")) {
            const auto expression = expr(Text(text.substr(0, end)) + remainder, line);
            if (expression->kind != Expression::Call) fail("无效函数调用", line);
            result->name = expression->name; result->arguments = expression->arguments;
        } else if (!remainder.empty()) {
            for (const auto& part : split(remainder)) { if (part.empty()) fail("函数参数不能为空", line); result->arguments.push_back(expr(part, line)); }
        }
        return result;
    }
    Stmt simple(const Line& line, bool top, int depth) const {
        const auto [keyword, remainder] = head(line.text); const auto loc = location(line.number);
        if (const auto found = assignment(line)) {
            auto [target_text, op, value_text] = *found; auto target = expr(target_text, line.number);
            auto result = make_stmt(Statement::Assignment, loc); result->op = encode_utf8(op);
            while (target->kind == Expression::Index) { result->indices.push_back(target->right); target = target->left; }
            std::reverse(result->indices.begin(), result->indices.end());
            if (target->kind != Expression::Name || target->name_kind == "external") fail("赋值目标必须是变量或数组元素", line.number);
            result->name = target->name; result->constant = target->name_kind == "constant"; result->expression = expr(value_text, line.number); return result;
        }
        if (std::all_of(line.text.begin(), line.text.end(), digit)) {
            auto result = make_stmt(Statement::Wait, loc); result->omitted_keyword = true; result->duration = literal(loc, integer_literal(parse_integer(line.text))); return result;
        }
        if (keyword == U"WAIT") { auto result = make_stmt(Statement::Wait, loc); result->duration = remainder.empty() ? literal(loc, integer_literal(50)) : expr(remainder, line.number); return result; }
        if (keyword == U"PRINT" || keyword == U"ALERT") { auto result = make_stmt(Statement::Call, loc); result->name = encode_utf8(keyword); result->arguments = {output_expression(remainder, line.number)}; return result; }
        if (buttons.contains(keyword)) {
            auto result = make_stmt(Statement::Button, loc); result->name = encode_utf8(keyword); const auto state = upper(remainder);
            if (state == U"DOWN" || state == U"UP") result->action = encode_utf8(lower(state));
            else { result->action = "click"; result->duration = remainder.empty() ? literal(loc, integer_literal(50)) : expr(remainder, line.number); }
            return result;
        }
        if (keyword == U"LS" || keyword == U"RS") {
            if (remainder.empty()) fail(encode_utf8(keyword) + " 后缺少方向或 RESET", line.number);
            const auto parts = split(remainder); if (parts.size() > 2) fail("摇杆语句参数过多", line.number);
            const auto raw = parts[0], normalized = upper(raw); auto result = make_stmt(Statement::Stick, loc); result->name = encode_utf8(keyword);
            if (directions.contains(normalized)) result->direction = encode_utf8(normalized);
            else {
                Integer angle;
                try { angle = parse_integer(raw); } catch (const ScriptError&) { fail("无效摇杆方向 " + repr(View(raw)), line.number); }
                if (angle < 0) fail("摇杆角度不能小于 0", line.number);
                result->direction = integer_literal(angle);
            }
            if (parts.size() == 2) result->duration = expr(parts[1], line.number);
            if (normalized == U"RESET" && result->duration) fail("RESET 不接受持续时间", line.number);
            return result;
        }
        if (keyword == U"BREAK") {
            if (!depth) fail("BREAK 只能在循环中使用", line.number);
            Integer level = 1;
            if (!remainder.empty()) { if (!std::all_of(remainder.begin(), remainder.end(), digit)) fail("BREAK 层级必须是整数", line.number); level = parse_integer(remainder); }
            if (level < 1 || level > 3 || level > depth) fail("BREAK 层级超出当前循环深度（最大 3）", line.number);
            auto result = make_stmt(Statement::Break, loc); result->level = level.convert_to<int>(); return result;
        }
        if (keyword == U"CONTINUE") { if (!depth) fail("CONTINUE 只能在循环中使用", line.number); if (!remainder.empty()) fail("CONTINUE 不接受参数", line.number); return make_stmt(Statement::Continue, loc); }
        if (keyword == U"RETURN") { auto result = make_stmt(Statement::Return, loc); if (!remainder.empty()) result->expression = expr(remainder, line.number); return result; }
        if (keyword == U"IMPORT") {
            if (!top) fail("IMPORT 必须在顶层", line.number);
            const auto value = expr(remainder, line.number);
            if (value->kind != Expression::Literal || !value->value.is_string()) fail("IMPORT 后必须是库文件名字符串", line.number);
            auto result = make_stmt(Statement::Import, loc); result->name = value->value; return result;
        }
        if (keyword == U"EXTERN") {
            if (!top) fail("EXTERN 声明必须在顶层", line.number);
            static const std::regex pattern(R"(FUNC\s+([^\s(]+)\s*\((.*?)\)\s*:\s*([\w\[\]]+)\s+FROM\s+(['"])(.*?)\4)", std::regex::icase);
            const auto found = match(remainder, pattern, true); if (!found) fail("EXTERN FUNC 声明格式无效", line.number);
            auto result = make_stmt(Statement::Extern, loc); result->name = encode_utf8((*found)[1]); result->parameters = parameters((*found)[2], line.number);
            result->return_type = type((*found)[3], line.number, true); result->library_name = encode_utf8((*found)[5]); return result;
        }
        if (keyword == U"CALL") { if (remainder.empty()) fail("CALL 后缺少函数名", line.number); return call_statement(remainder, line.number); }
        return call_statement(line.text, line.number);
    }
    Sequence sequence(const std::set<Text>& stop_words, bool top, int depth) {
        static const std::set<Text> closers = {U"ELIF", U"ELSE", U"ENDIF", U"NEXT", U"END", U"ENDFUNC"};
        Sequence result;
        while (position_ < lines_.size()) {
            const auto line = lines_[position_]; const auto [keyword, remainder] = head(line.text); const auto loc = location(line.number);
            if (stop_words.contains(keyword)) break;
            if (closers.contains(keyword)) fail("多余的结束语句 " + encode_utf8(keyword), line.number);
            Stmt statement;
            if (keyword == U"IF") {
                statement = make_stmt(Statement::If, loc); const auto condition = expr(remainder, line.number, 3); ++position_;
                statement->branches.push_back({condition, sequence({U"ELIF", U"ELSE", U"ENDIF"}, false, depth)});
                while (position_ < lines_.size() && head(lines_[position_].text).first == U"ELIF") {
                    const auto marker = lines_[position_]; const auto condition2 = expr(head(marker.text).second, marker.number, 5); ++position_;
                    statement->branches.push_back({condition2, sequence({U"ELIF", U"ELSE", U"ENDIF"}, false, depth)});
                }
                if (position_ < lines_.size() && head(lines_[position_].text).first == U"ELSE") {
                    if (!head(lines_[position_].text).second.empty()) fail("ELSE 后不能有其他内容", lines_[position_].number);
                    ++position_; statement->else_body = sequence({U"ENDIF"}, false, depth);
                }
                closer(U"ENDIF", "IF 语句缺少 ENDIF");
            } else if (keyword == U"FOR") {
                statement = make_stmt(Statement::For, loc);
                if (!remainder.empty()) {
                    static const std::regex pattern(R"((\$\$?\w+)\s*=\s*(.+?)\s+TO\s+(.+?)(?:\s+STEP\s+(.+))?)", std::regex::icase);
                    const auto found = match(remainder, pattern, true);
                    if (found) {
                        statement->name = encode_utf8((*found)[1]); statement->lower = expr((*found)[2], line.number); statement->upper = expr((*found)[3], line.number);
                        statement->step = (*found)[4].empty() ? literal(loc, integer_literal(1)) : expr((*found)[4], line.number);
                    } else statement->count = expr(remainder, line.number, 4);
                }
                ++position_; statement->body = sequence({U"NEXT"}, false, depth + 1); closer(U"NEXT", "FOR 语句缺少 NEXT");
            } else if (keyword == U"WHILE") {
                statement = make_stmt(Statement::While, loc); statement->expression = expr(remainder, line.number, 6);
                ++position_; statement->body = sequence({U"END"}, false, depth + 1); closer(U"END", "WHILE 语句缺少 END");
            } else if (keyword == U"FUNC") {
                if (!top) fail("函数必须在顶层定义", line.number);
                static const std::regex pattern(R"(([^\s(:]+)\s*(?:\((.*?)\))?\s*(?::\s*([\w\[\]]+))?)");
                const auto found = match(remainder, pattern); if (!found) fail("FUNC 声明格式无效", line.number);
                statement = make_stmt(Statement::Function, loc); statement->name = encode_utf8((*found)[1]); statement->parameters = parameters((*found)[2], line.number);
                statement->return_type = type((*found)[3].empty() ? U"VOID" : View((*found)[3]), line.number, true); statement->library = unit_.library;
                ++position_; statement->body = sequence({U"ENDFUNC"}, false, 0); closer(U"ENDFUNC", "FUNC 声明缺少 ENDFUNC");
            } else { statement = simple(line, top, depth); ++position_; }
            result.push_back(statement);
        }
        return result;
    }
public:
    ProgramParser(std::string text, std::string source, bool library) {
        unit_.text = std::move(text); unit_.source = std::move(source); unit_.library = library;
        const auto content = codepoints(unit_.text); size_t start = content.starts_with(U"\ufeff") ? 1 : 0; int number = 1;
        for (size_t i = start; i <= content.size(); ++i) if (i == content.size() || line_break(content[i])) {
            auto line = strip_comment(View(content).substr(start, i - start)); if (!line.empty()) lines_.push_back({std::move(line), number});
            if (i < content.size() && content[i] == '\r' && i + 1 < content.size() && content[i + 1] == '\n') ++i;
            start = i + 1; ++number;
        }
    }
    Unit parse() {
        unit_.statements = sequence({}, true, 0); bool executable = false;
        for (const auto& statement : unit_.statements) {
            if (statement->kind == Statement::Import) { if (executable) compile_error("IMPORT 只能出现在脚本开头", statement->location); }
            else executable = true;
        }
        if (unit_.library) for (const auto& statement : unit_.statements) if (statement->kind != Statement::Assignment && statement->kind != Statement::Function && statement->kind != Statement::Extern && statement->kind != Statement::Import)
            compile_error("库脚本只允许变量、常量、函数和 EXTERN 声明", statement->location);
        return std::move(unit_);
    }
};
}
Expr parse_expression(const std::string& text, const std::string& source, int line, int column_offset) {
    const auto content = codepoints(text);
    if (trim(content).empty()) compile_error("表达式不能为空", {source, line, column_offset + 1});
    return ExpressionParser(content, source, line, column_offset).parse();
}
Unit parse_text(const std::string& text, const std::string& source, bool library) { return ProgramParser(text, source, library).parse(); }
}

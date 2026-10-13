#include "ecs_text.hpp"
#include <algorithm>
#include <fstream>
#include <iomanip>
#include <regex>
#include <set>
#include <sstream>

namespace poke::ecs {
namespace {
std::vector<const Unit*> units(const Program& program) {
    std::vector<const Unit*> result; for (const auto& unit : program.libraries) result.push_back(&unit); result.push_back(&program.main); return result;
}
std::string path_string(const std::filesystem::path& path) { return utf8(path.wstring()); }
void utf8_diagnostic(const std::string& text, const Location& location) {
    // Win32 validates/decodes UTF-8. Only reproduce the frozen codec diagnostic
    // here, including byte offsets; this is not a replacement Unicode decoder.
    auto byte = [&](size_t at) { return static_cast<unsigned char>(text[at]); };
    auto fail = [&](size_t start, size_t end, const char* reason) {
        std::ostringstream detail;
        detail << "无法读取脚本: 'utf-8' codec can't decode ";
        if (end == start + 1) detail << "byte 0x" << std::hex << std::setw(2) << std::setfill('0') << int(byte(start)) << std::dec << " in position " << start;
        else detail << "bytes in position " << start << '-' << end - 1;
        compile_error(detail.str() + ": " + reason, location);
    };
    for (size_t i = 0; i < text.size();) {
        const auto c = byte(i);
        if (c < 0x80) { ++i; continue; }
        const size_t width = c >= 0xc2 && c <= 0xdf ? 2 : c >= 0xe0 && c <= 0xef ? 3 : c >= 0xf0 && c <= 0xf4 ? 4 : 0;
        if (!width) fail(i, i + 1, "invalid start byte");
        for (size_t n = 1; n < width; ++n) {
            if (i + n >= text.size()) fail(i, text.size(), "unexpected end of data");
            const auto next = byte(i + n);
            if (next < 0x80 || next > 0xbf || (n == 1 && ((c == 0xe0 && next < 0xa0) || (c == 0xed && next > 0x9f)
                || (c == 0xf0 && next < 0x90) || (c == 0xf4 && next > 0x8f)))) fail(i, i + n, "invalid continuation byte");
        }
        i += width;
    }
}
std::string read_text(const std::filesystem::path& path) {
    const Location location{path_string(path), 1, 1};
    std::ifstream stream(path, std::ios::binary);
    if (!stream) {
        const int code = errno;
        const char* message = code == EACCES ? "Permission denied" : code == ENOENT ? "No such file or directory" : code == EMFILE ? "Too many open files" : "Invalid argument";
        compile_error("无法读取脚本: [Errno " + std::to_string(code) + "] " + message + ": " + repr(std::u32string_view(codepoints(path_string(path)))), location);
    }
    std::string text((std::istreambuf_iterator<char>(stream)), {});
    if (text.starts_with("\xef\xbb\xbf")) text.erase(0, 3);
    if (!text.empty() && !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text.data(), int(text.size()), nullptr, 0))
        utf8_diagnostic(text, location);
    std::string normalized;
    for (size_t i = 0; i < text.size(); ++i) {
        if (text[i] == '\r') { normalized += '\n'; if (i + 1 < text.size() && text[i + 1] == '\n') ++i; }
        else normalized += text[i];
    }
    return normalized;
}
std::string preview_aliases(const std::string& text) {
    const auto content = codepoints(text); std::u32string result;
    static const std::regex pattern(R"(([ \t]*)press[ \t]+([a-z_+\-]+)(?:[ \t]+(\d+))?[ \t]*)", std::regex::icase);
    size_t start = 0;
    while (start < content.size()) {
        const auto end = content.find(U'\n', start); const auto line = std::u32string_view(content).substr(start, end == content.npos ? content.size() - start : end - start);
        std::string projected;
        for (auto c : line) {
            if (c < 128) projected += char(c);
            else if (c == 0x130 || c == 0x131) projected += 'i';
            else if (c == 0x17f) projected += 's';
            else if (c == 0x212a) projected += 'k';
            else if (decimal(c) >= 0) projected += char('0' + decimal(c));
            else projected += '?';
        }
        std::smatch found;
        if (std::regex_match(projected, found, pattern)) {
            auto part = [&](size_t i) { return line.substr(found.position(i), found.length(i)); };
            result += part(1); result += upper(part(2)); result += U' '; result += found[3].matched ? std::u32string(part(3)) : U"50";
        } else result += line;
        if (end == content.npos) break;
        result += U'\n'; start = end + 1;
    }
    return encode_utf8(result);
}
}
Program compile(const std::string& text, const std::string& source, std::optional<std::filesystem::path> root) {
    Program result; result.main = parse_text(text, source);
    std::filesystem::path library_root;
    if (root) {
        *root = std::filesystem::weakly_canonical(std::filesystem::absolute(*root)); library_root = *root / L"lib";
        if (std::filesystem::is_directory(library_root)) {
            std::vector<std::filesystem::path> paths;
            for (const auto& entry : std::filesystem::directory_iterator(library_root)) if (casefold(codepoints(path_string(entry.path().extension()))) == U".ecs") paths.push_back(entry.path());
            std::stable_sort(paths.begin(), paths.end(), [](const auto& a, const auto& b) { return casefold(codepoints(path_string(a.filename()))) < casefold(codepoints(path_string(b.filename()))); });
            for (const auto& path : paths) { const auto resolved = std::filesystem::weakly_canonical(path); result.libraries.push_back(parse_text(read_text(resolved), path_string(resolved), true)); }
        }
    }
    auto ordered = units(result);
    // Python validates imports in main-first order, after loading every lib/*.ecs.
    std::rotate(ordered.begin(), ordered.end() - 1, ordered.end());
    for (const auto* unit : ordered) for (const auto& s : unit->statements) if (s->kind == Statement::Import) {
        if (!root) compile_error("包含 IMPORT 的脚本必须提供 script_dir", s->location);
        const auto resolved_root = std::filesystem::weakly_canonical(library_root);
        const auto candidate = std::filesystem::weakly_canonical(resolved_root / wide(s->name));
        const auto relative = candidate.lexically_relative(resolved_root);
        if (relative.empty() || relative.is_absolute() || *relative.begin() == L"..") compile_error("IMPORT 路径不能离开 lib 目录", s->location);
        if (!std::filesystem::is_regular_file(candidate)) compile_error("找不到导入库 " + s->name, s->location);
    }
    validate(result); return result;
}
Json Program::metadata() const {
    std::set<std::string> labels, languages; bool gamepad = false, ocr = false;
    auto record = [&](const std::string& name, const std::vector<Expr>& args) {
        const auto normalized = upper(codepoints(name));
        if (normalized == U"OCR") { ocr = true; if (args.size() == 5 && args[4]->kind == Expression::Literal) {
            // All declared language arguments are strings in valid production
            // scripts. Preserve Python str() for the validator's permissive STRING coercion.
            const auto& value = args[4]->value;
            languages.insert(value.is_string() ? value.get<std::string>() : value.is_boolean() ? (value.get<bool>() ? "True" : "False") : value.is_object() ? value["integer"].get<std::string>() : value.dump());
        } }
        if (normalized == U"AMIIBO") gamepad = true;
    };
    std::function<void(const Expr&)> visit_expression = [&](const Expr& value) {
        if (!value) return;
        if (value->kind == Expression::Name && value->name_kind == "external") labels.insert(value->name);
        if (value->kind == Expression::Call) record(value->name, value->arguments);
        visit_expression(value->left); visit_expression(value->right); visit_expression(value->start); visit_expression(value->end);
        for (const auto& arg : value->arguments) visit_expression(arg);
    };
    std::function<void(const Sequence&)> visit_statements = [&](const Sequence& body) {
        for (const auto& s : body) {
            if (s->kind == Statement::Button || s->kind == Statement::Stick) gamepad = true;
            if (s->kind == Statement::Call) record(s->name, s->arguments);
            visit_expression(s->expression); visit_expression(s->duration); visit_expression(s->count);
            visit_expression(s->lower); visit_expression(s->upper); visit_expression(s->step);
            for (const auto& value : s->indices) visit_expression(value);
            for (const auto& value : s->arguments) visit_expression(value);
            for (const auto& branch : s->branches) { visit_expression(branch.condition); visit_statements(branch.body); }
            visit_statements(s->body); visit_statements(s->else_body);
        }
    };
    for (const auto* unit : units(*this)) visit_statements(unit->statements);
    return {{"external_labels", labels}, {"has_gamepad_actions", gamepad}, {"ocr_languages", languages}, {"has_ocr", ocr}, {"requires_video", !labels.empty() || ocr}};
}
Json compiler_command(const std::string& method, const Json& params) {
    if (method == "script.validate") {
        try {
            compile(preview_aliases(params.at("text")), params.at("name"), std::filesystem::path(wide(params.at("scriptDir"))));
            return {{"event", "script.validation"}, {"valid", true}};
        } catch (const ScriptError& error) {
            Json diagnostic = {{"message", error.message}};
            if (error.location) {
                auto source = error.location->source; const std::filesystem::path path(wide(source));
                if (path.is_absolute()) {
                    const std::filesystem::path root(wide(params.value("rootDirectory", std::string())));
                    const auto relative = path.lexically_relative(root);
                    source = utf8((!relative.empty() && *relative.begin() != L".." ? relative : path).generic_wstring());
                }
                diagnostic.update({{"source", source}, {"line", error.location->line}, {"column", error.location->column}});
            }
            return {{"event", "script.validation"}, {"valid", false}, {"diagnostic", diagnostic}};
        } catch (const std::exception& error) {
            return {{"event", "script.validation"}, {"valid", false}, {"diagnostic", {{"message", error.what()}}}};
        }
    }
    const auto text = params.at("text").get<std::string>(), source = params.value("source", std::string("<script>"));
    if (method == "ecs.parse_expression") return parse_expression(text, source, params.value("line", 1), params.value("column_offset", 0))->json();
    if (method == "ecs.parse") return parse_text(text, source, params.value("library", false)).json();
    if (method == "ecs.compile") {
        std::optional<std::filesystem::path> root; if (params.contains("script_dir")) root = wide(params["script_dir"]);
        const auto program = compile(text, source, root); return {{"ast", program.json()}, {"metadata", program.metadata()}};
    }
    throw Error("METHOD_NOT_FOUND", "Unknown ECS compiler method");
}
}

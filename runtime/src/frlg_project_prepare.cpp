#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"
#include <iostream>

namespace poke::frlg::project {
using namespace detail;
namespace {
std::string filename(const Path& path) { return utf8(path.filename().wstring()); }
bool inside(const Path& parent, const Path& child) {
    auto left = parent.begin(), right = child.begin();
    while (left != parent.end() && right != child.end()) {
        if (ecs::lower(ecs::codepoints(utf8(left->wstring()))) != ecs::lower(ecs::codepoints(utf8(right->wstring())))) return false;
        ++left; ++right;
    }
    return left == parent.end();
}
void corpus(const Path& source) {
    std::vector<std::pair<std::string, Path>> files;
    std::vector<std::string> missing;
    for (const auto& value : constants().at("EXPECTED_TEMPLATE_NAMES")) {
        const auto name = value.get<std::string>();
        const auto path = source / wide(name);
        if (!std::filesystem::is_regular_file(path)) missing.push_back(name);
        files.emplace_back(name, path);
    }
    if (!missing.empty()) throw Error("FILE_NOT_FOUND", "2.0 脚本包缺少正式/孵蛋入口: " + join(missing, ", "));
    const auto library = source / L"lib";
    if (!std::filesystem::is_directory(library)) throw Error("FILE_NOT_FOUND", "2.0 脚本包缺少 lib 目录: " + utf8(library.wstring()));
    std::vector<Path> libraries;
    for (const auto& entry : std::filesystem::recursive_directory_iterator(library)) {
        if (!entry.is_regular_file()) continue;
        const auto relative = entry.path().lexically_relative(library);
        if (*relative.begin() == L"seed_backup" || *relative.begin() == L"python_backup") continue;
        libraries.push_back(entry.path());
    }
    std::stable_sort(libraries.begin(), libraries.end(), [](const Path& left, const Path& right) {
        return ecs::lower(ecs::codepoints(utf8(left.wstring()))) < ecs::lower(ecs::codepoints(utf8(right.wstring())));
    });
    for (const auto& path : libraries) files.emplace_back(utf8(path.lexically_relative(source).generic_wstring()), path);
    const auto expected = constants().at("EXPECTED_SCRIPT_FILE_COUNT").get<size_t>();
    require(files.size() == expected, "2.0 主脚本/lib 文件数应为 " + std::to_string(expected) + "，当前为 " + std::to_string(files.size()));
    std::string fingerprint;
    const auto append_size = [&](uint64_t value, size_t width) { for (size_t i = width; i > 0; --i) fingerprint += static_cast<char>((value >> ((i - 1) * 8)) & 255); };
    for (const auto& [name, path] : files) {
        const auto bytes = read_bytes(path);
        append_size(name.size(), 4); fingerprint += name; append_size(bytes.size(), 8); fingerprint += bytes;
    }
    const auto hash = sha256(fingerprint);
    bool supported = hash == constant("EXPECTED_SCRIPT_SHA256");
    for (const auto& value : constants().at("SUPPORTED_RUNTIME_SCRIPT_SHA256S")) if (value == hash) supported = true;
    if (!supported) std::cerr << "警告：2.0 主脚本/lib 指纹未登记，仍继续生成：" << hash << '\n';
}
void copy_directory(const Path& source, const Path& target) {
    std::filesystem::create_directories(target);
    for (const auto& entry : std::filesystem::recursive_directory_iterator(source)) {
        const auto destination = target / entry.path().lexically_relative(source);
        if (entry.is_directory()) std::filesystem::create_directories(destination);
        else if (entry.is_regular_file()) {
            std::filesystem::create_directories(destination.parent_path());
            std::filesystem::copy_file(entry.path(), destination, std::filesystem::copy_options::overwrite_existing);
            cache_copied_file(entry.path(), destination);
        }
    }
}
void retained(const Path& root) {
    const auto library = root / L"lib", backup = library / L"python_backup";
    std::filesystem::create_directories(backup);
    const auto& notes = literal("annotate_retained_stateful_ecs/notes");
    const auto marker = constant("RETAINED_ECS_MIGRATION_MARKER");
    for (auto it = notes.begin(); it != notes.end(); ++it) {
        const auto path = library / wide(it.key());
        if (!std::filesystem::is_regular_file(path)) continue;
        const auto bytes = read_bytes(path), text = text_from_bytes(bytes);
        if (text.find(marker) != std::string::npos) continue;
        if (!std::filesystem::exists(backup / wide(it.key()))) write_bytes(backup / wide(it.key()), bytes);
        write_text(path, marker + '\n' + it.value().get<std::string>() + text);
    }
}
void common_regions(const Path& root) {
    const auto main = root / L"main.ecs", library = root / wide(constant("LIBRARY", "seed_common_regions"));
    const auto original = read_text(main, false);
    if (original.find("FUNC 处理匹配候选") == std::string::npos) return;
    const auto configured = upgrade_common_entry(original);
    const auto old_library = read_text(library, false), new_library = upgrade_common_library(old_library);
    if (configured != original) write_text(main, configured);
    if (new_library != old_library) write_text(library, new_library);
}
std::string ocr_fallback(const Path& path) {
    auto text = read_text(path, false);
    if (text.find(constant("OCR_RUNTIME_FALLBACK_MARKER")) == std::string::npos) {
        const auto original = constant("OCR_NAME_ORIGINAL_FUNCTION"), next = constant("OCR_NAME_NEXT_FUNCTION");
        require(count(text, original) == 1, "OCR 名称库缺少唯一的识别函数，拒绝应用不可用兜底");
        require(count(text, next) == 1, "OCR 名称库缺少唯一的后继函数，拒绝应用不可用兜底");
        const auto start = text.find(original), end = text.find(next, start);
        require(end != std::string::npos, "substring not found");
        text.replace(start, end - start, rstrip(constant("OCR_RUNTIME_FALLBACK_FUNCTION")) + "\n\n");
    }
    write_text(path, text); return sha256(constant("OCR_RUNTIME_FALLBACK_FUNCTION"));
}
}
Json prepare(const Json& params) {
    FileCache files;
    require(params.contains("nativePlan") && !params.at("nativePlan").is_null() &&
        params.value("request", Json()) == params.at("nativePlan").at("request"), "方案已失效，请重新搜索");
    auto plan = params.at("nativePlan");
    // RunPlan.to_dict() persists the selected plan, not PlanSearchResult's counters.
    plan.erase("search_summary");
    const auto payload = params.value("options", Json::object());
    execution_options(payload, plan);
    const auto entry = payload.value("entry", Json("formal"));
    require(entry == "formal" || entry == "timeline", "未知火叶脚本入口");
    const auto name = constant(entry == "formal" ? "STANDARD_TEMPLATE_NAME" : "EGG_TEMPLATE_NAME");
    const auto source = std::filesystem::weakly_canonical(std::filesystem::absolute(Path(wide(params.at("source").get<std::string>()))));
    const auto output = std::filesystem::weakly_canonical(std::filesystem::absolute(Path(wide(params.at("output").get<std::string>()))));
    require(!inside(source, output) && !inside(output, source), "生成目录必须与脚本包目录分离");
    require(!std::filesystem::exists(output), "本次运行目录已存在，拒绝覆盖");
    require(std::filesystem::is_directory(source), "请先在脚本库安装「火红叶绿／野生／静态自动流程」脚本包");
    for (const auto& file : std::filesystem::recursive_directory_iterator(source)) {
        const auto attributes = GetFileAttributesW(file.path().c_str());
        require(attributes == INVALID_FILE_ATTRIBUTES || !(attributes & FILE_ATTRIBUTE_REPARSE_POINT), "火叶脚本包不允许链接文件或目录");
    }
    corpus(source);
    auto arguments = params;
    arguments["plan"] = plan; arguments["template"] = read_text(source / wide(name), false);
    const auto configured = configure_template(arguments);
    const auto main = output / L"main.ecs";
    write_text(main, configured.at("text").get<std::string>());
    for (const std::string directory : {"lib", "ImgLabel"}) {
        const auto from = source / wide(directory), target = output / wide(directory);
        if (!std::filesystem::is_directory(from)) throw Error("FILE_NOT_FOUND", "2.0 脚本包缺少 " + directory + " 目录");
        copy_directory(from, target);
        if (directory == "ImgLabel")
            for (auto it = project_resources().at("labels").begin(); it != project_resources().at("labels").end(); ++it) write_bytes(target / wide(it.key()), it.value().get<std::string>());
    }
    retained(output);
    common_regions(output);
    const auto options = configured.at("options");
    const auto tables = apply_seed_tables(output, options.at("japanese_starter").get<bool>());
    const auto libraries = materialize_libraries(output, {"seed_tables", "compute", "data", "catalog", "text", "wild_data", "stateful", "bingo", "flow", "main_reverse"});
    const auto setting_library = output / L"lib" / wide(constant("EGG_SETTINGS_LIBRARY_NAME"));
    const auto original = read_text(setting_library, false), mapped = mode3_mapping(original);
    if (mapped != original) write_text(setting_library, mapped);
    const auto ocr_hash = ocr_fallback(output / L"lib" / wide(constant("OCR_NAME_LIBRARY_NAME")));
    const auto ocr = materialize_ocr_names(output);
    Json overrides = {{"home_buffer_controller", entry == "formal" ? "FORMAL" : "TIMELINE"},
        {"ocr_unavailable_fallback_sha256", ocr_hash},
        {"wild_pid_retry_limit_sha256", sha256(constant("WILD_PID_RETRY_LIMIT_MARKER") + '\n' + constant("WILD_PID_RETRY_LIMIT_RUNTIME"))},
        {"home_buffer_adaptive_classifier_sha256", sha256(asset("HOME_BUFFER_ADAPTIVE_CLASSIFIER_PATH"))},
        {"home_buffer_recovery_sha256", project_resources().at("recovery_sha256")},
        {"seed_hold_observation_window_sha256", sha256(constant("SEED_HOLD_OBSERVATION_MIN_GLOBAL") + constant("SEED_SCHEME2_CONTINUATION_GLOBALS") + asset("SEED_LOCK_CONTROLLER_OVERRIDE_PATH"))},
        {"seed_tables", tables}, {"python_ocr_names", ocr}, {"temporary_japanese_starter", options.at("japanese_starter")}};
    for (auto it = libraries.begin(); it != libraries.end(); ++it) overrides["python_" + it.key()] = it.value();
    const Json manifest = {{"source", utf8(source.wstring())}, {"template", name}, {"plan", plan}, {"easycon118_options", options},
        {"precalibration", configured.at("precalibration")},
        {"labels", {{"expected_count", constants().at("EXPECTED_LABEL_COUNT")}, {"expected_methods", constants().at("EXPECTED_LABEL_METHODS")}, {"expected_sha256", constants().at("EXPECTED_LABEL_SHA256")}}},
        {"scripts", {{"expected_count", constants().at("EXPECTED_SCRIPT_FILE_COUNT")}, {"expected_sha256", constants().at("EXPECTED_SCRIPT_SHA256")}}},
        {"runtime_overrides", overrides}, {"backend", {{"name", constant("EASYCON_BACKEND_NAME")}, {"expected_cli_version", constant("EXPECTED_EZCON_VERSION")}, {"expected_cli_sha256", constant("EXPECTED_EZCON_SHA256")}}}};
    write_json(output / L"plan.json", manifest);
    finalize_project(main, plan, payload);
    summary_shiny_actions(main);
    shiny_policy(main, plan);
    if(options.value("controller_version",1)==2)calibration_v2(main,plan,options,Path(wide(params.at("calibrationStore").get<std::string>())));
    if (std::filesystem::is_directory(source / L"Tessdata")) copy_directory(source / L"Tessdata", output / L"Tessdata");
    return {{"main", utf8(main.wstring())}, {"manifest", utf8((output / L"plan.json").wstring())},
        {"targetSpeciesId", data().species_id(plan.at("request").at("pokemon").get<std::string>())}, {"options", options}};
}
}

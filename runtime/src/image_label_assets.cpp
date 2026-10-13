#include "image_label_assets.hpp"
#include "ecs_value.hpp"
#include <boost/json/basic_parser_impl.hpp>
#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <fstream>
#include <set>

namespace poke {
namespace {
using ecs::Integer;
[[noreturn]] void invalid(const std::string& message) {throw Error("IMAGE_LABEL_ERROR",message);}
std::string path_string(const std::filesystem::path& path) {return utf8(path.wstring());}
// Boost's SAX interface retains number tokens, allowing Python's arbitrary
// integers and nonfinite JSON extensions without losing numeric precision.
struct LabelJsonHandler {
    static constexpr size_t max_array_size = size_t(-1), max_object_size = size_t(-1), max_string_size = size_t(-1), max_key_size = size_t(-1);
    struct Level {Json value; std::string key;};
    std::vector<Level> stack;
    Json result;
    std::map<std::string,std::string> numeric_fields;
    std::string fragment, number_fragment;
    using EC = boost::system::error_code;
    using View = boost::json::string_view;
    bool put(Json value, const std::string* token = nullptr) {
        if (stack.empty()) result = std::move(value);
        else if (stack.back().value.is_array()) stack.back().value.push_back(std::move(value));
        else {
            const auto& key = stack.back().key;
            if (stack.size() == 1) {if (token) numeric_fields[key] = *token; else numeric_fields.erase(key);}
            stack.back().value[key] = std::move(value);
        }
        return true;
    }
    bool on_document_begin(EC&) {return true;}
    bool on_document_end(EC&) {return true;}
    bool on_array_begin(EC&) {stack.push_back({Json::array(),{}}); return true;}
    bool on_object_begin(EC&) {stack.push_back({Json::object(),{}}); return true;}
    bool end() {auto value = std::move(stack.back().value); stack.pop_back(); return put(std::move(value));}
    bool on_array_end(size_t,EC&) {return end();}
    bool on_object_end(size_t,EC&) {return end();}
    bool on_string_part(View value,size_t,EC&) {fragment.append(value.data(),value.size()); return true;}
    bool on_string(View value,size_t,EC&) {fragment.append(value.data(),value.size()); auto text = std::move(fragment); fragment.clear(); return put(text);}
    bool on_key_part(View value,size_t,EC&) {fragment.append(value.data(),value.size()); return true;}
    bool on_key(View value,size_t,EC&) {fragment.append(value.data(),value.size()); stack.back().key = std::move(fragment); fragment.clear(); return true;}
    bool on_number_part(View value,EC&) {number_fragment.append(value.data(),value.size()); return true;}
    bool number(View tail) {
        number_fragment.append(tail.data(),tail.size()); auto token = std::move(number_fragment); number_fragment.clear();
        Json value;
        if (token.find_first_of(".eEINa") == token.npos) value = ecs::integer_value(ecs::parse_integer(ecs::codepoints(token)));
        else value = std::strtod(token.c_str(),nullptr);
        return put(std::move(value),&token);
    }
    bool on_int64(int64_t,View text,EC&) {return number(text);}
    bool on_uint64(uint64_t,View text,EC&) {return number(text);}
    bool on_double(double,View text,EC&) {return number(text);}
    bool on_bool(bool value,EC&) {return put(value);}
    bool on_null(EC&) {return put(nullptr);}
    bool on_comment_part(View,EC&) {return true;}
    bool on_comment(View,EC&) {return true;}
};
Integer required_integer(const LabelJsonHandler& document, const std::string& key) {
    if (!document.result.contains(key)) invalid("Invalid EasyCon .IL field: " + key);
    const auto& value = document.result.at(key);
    try {
        if (value.is_boolean()) return Integer(int(value.get<bool>()));
        if (value.is_number_integer()) return ecs::integer(value);
        if (value.is_object() && document.numeric_fields.contains(key)) return ecs::integer(value);
        if (value.is_string()) return ecs::parse_integer(ecs::codepoints(value));
        if (value.is_number_float()) {
            const double number = value.get<double>();
            if (std::isinf(number)) throw ecs::ScriptError("OverflowError","cannot convert float infinity to integer");
            if (std::isnan(number)) invalid("Invalid EasyCon .IL field: " + key);
            return Integer(number);
        }
    } catch (const ecs::ScriptError& error) {
        if (error.type != "ValueError") throw;
    }
    invalid("Invalid EasyCon .IL field: " + key);
}
ImageLabelAsset load_label(const std::filesystem::path& path) {
    std::ifstream input(path,std::ios::binary);
    if (!input) invalid("Cannot load EasyCon image label " + path_string(path));
    std::string text((std::istreambuf_iterator<char>(input)),{});
    if (text.starts_with("\xef\xbb\xbf")) text.erase(0,3);
    boost::json::parse_options options;
    options.allow_infinity_and_nan = true;
    options.numbers = boost::json::number_precision::none;
    options.max_depth = 1000;
    boost::json::basic_parser<LabelJsonHandler> parser(options);
    boost::system::error_code error;
    const auto consumed = parser.write_some(false,text.data(),text.size(),error);
    if (error || consumed != text.size()) invalid("Cannot load EasyCon image label " + path_string(path) + ": " + (error ? error.message() : "Extra data"));
    const auto& document = parser.handler();
    if (!document.result.is_object()) invalid("EasyCon image label must contain a JSON object: " + path_string(path));
    const auto method = required_integer(document,"searchMethod");
    if (!((method >= 0 && method <= 9) || (method >= 11 && method <= 14) || method == 107)) invalid("Unsupported EasyCon search method in " + path_string(path));
    const auto image = document.result.value("ImgBase64",Json(""));
    if (!image.is_string()) invalid("Invalid EasyCon .IL field: ImgBase64");
    if (method != 107 && image.get_ref<const std::string&>().empty()) invalid("EasyCon image label has no template: " + path_string(path));
    auto rectangle = [&](const std::string& prefix) {
        auto result = Json::array();
        for (const auto* suffix : {"X","Y","Width","Height"}) result.push_back(ecs::integer_value(required_integer(document,prefix + suffix)));
        return result;
    };
    return {path_string(path.stem()),image.get<std::string>(),path,method.convert_to<int>(),rectangle("Range"),rectangle("Target")};
}
LabelRect bounded_rect(const Json& values, const cv::Mat& frame, const std::string& field) {
    const auto x = ecs::integer(values[0]), y = ecs::integer(values[1]), width = ecs::integer(values[2]), height = ecs::integer(values[3]);
    if (width <= 0 || height <= 0) invalid(field + " width and height must be positive");
    if (x < 0 || y < 0 || x + width > frame.cols || y + height > frame.rows)
        invalid(field + " (" + x.str() + ", " + y.str() + ", " + width.str() + ", " + height.str() + ") is outside frame " + std::to_string(frame.cols) + "x" + std::to_string(frame.rows));
    return {x.convert_to<int64_t>(),y.convert_to<int64_t>(),width.convert_to<int64_t>(),height.convert_to<int64_t>()};
}
}
Json ImageLabelAsset::metadata() const {
    return {{"name",name},{"path",path_string(path)},{"search_method",method},{"image_base64",image_base64},{"range_rect",range_rect},{"target_rect",target_rect}};
}
ImageLabel ImageLabelAsset::preflight(const cv::Mat& frame) const {
    const auto range = bounded_rect(range_rect,frame,"Range");
    const auto target = bounded_rect(target_rect,frame,"Target");
    ImageLabel result{name,image_base64,method,range,target};
    result.preflight(frame); return result;
}
ImageLabelCollection load_image_labels(const std::vector<std::filesystem::path>& roots) {
    ImageLabelCollection result;
    for (const auto& root : roots) {
        const auto directory = root / L"ImgLabel";
        std::error_code error;
        if (!std::filesystem::is_directory(directory,error)) continue;
        std::vector<std::filesystem::path> files;
        for (std::filesystem::directory_iterator it(directory,error), end; !error && it != end; it.increment(error)) {
            const auto filename = ecs::casefold(ecs::codepoints(path_string(it->path().filename())));
            if (filename.ends_with(U".il")) files.push_back(it->path());
        }
        if (error) continue;
        std::stable_sort(files.begin(),files.end(),[](const auto& a,const auto& b) {
            return ecs::casefold(ecs::codepoints(path_string(a.filename()))) < ecs::casefold(ecs::codepoints(path_string(b.filename())));
        });
        for (const auto& file : files) {
            ++result.total_files;
            try {
                auto label = load_label(file);
                if (result.labels.contains(label.name)) {++result.duplicate_names; continue;}
                result.order.push_back(label.name); result.labels.emplace(label.name,std::move(label));
            } catch (const Error& error) {
                if (error.code != "IMAGE_LABEL_ERROR") throw;
                result.failed_files.push_back(file);
            }
        }
    }
    return result;
}
Json inspect_image_label_collection(const Json& params, const cv::Mat& frame) {
    std::vector<std::filesystem::path> roots;
    for (const auto& root : params.at("roots")) roots.emplace_back(wide(root));
    const auto collection = load_image_labels(roots);
    auto labels = Json::array(), failed = Json::array();
    for (const auto& name : collection.order) {
        const auto& label = collection.labels.at(name); auto record = label.metadata();
        try {label.preflight(frame); record["preflight"] = {{"ok",true}};}
        catch (const std::exception& error) {record["preflight"] = {{"error",error.what()}};}
        labels.push_back(record);
    }
    for (const auto& path : collection.failed_files) failed.push_back(path_string(path));
    return {{"labels",labels},{"total_files",collection.total_files},{"duplicate_names",collection.duplicate_names},{"failed_files",failed}};
}
}

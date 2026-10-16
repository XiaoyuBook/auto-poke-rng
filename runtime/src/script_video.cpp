#include "script_video.hpp"
#include "script_diagnostics.hpp"
#include "ecs_value.hpp"
#include "image_label_assets.hpp"
#include "ocr.hpp"
#include "shared_frames.hpp"
#include "legacy_windows_error.hpp"

namespace poke {
struct ScriptVideo::Impl {
    Emit output, diagnostic;
    std::unique_ptr<SharedFrameReader> frames;
    std::unique_ptr<OcrReader> ocr;
    std::map<std::string, ImageLabel> labels;
    std::shared_ptr<const Frame> cached_frame;
    std::map<std::string,ImageSearchResult> searches;
    std::map<std::pair<LabelRect,std::string>,Json> recognitions;
    bool requires_ocr = false;
    bool diagnostics = false;
    static Json frame_info(const Frame& frame) {
        return {{"sequence", frame.sequence}, {"timestampNs", std::to_string(frame.timestamp_ns)}, {"width", frame.bgr.cols}, {"height", frame.bgr.rows}};
    }
    std::shared_ptr<const Frame> read_frame() {
        try {
            auto frame = frames->latest().frame;
            if (!frame) throw std::runtime_error("视频帧暂不可用");
            if(frame!=cached_frame) { searches.clear();recognitions.clear();cached_frame=frame; }
            return frame;
        } catch (const SharedFrameSystemError& error) {
            throw legacy_windows_error(error.system_error);
        }
    }
    Impl(const Json& config, const Json& metadata, const std::filesystem::path& root, Emit emit, Emit diagnostics_sink)
        : output(std::move(emit)), diagnostic(std::move(diagnostics_sink)), requires_ocr(metadata.value("has_ocr", false)), diagnostics(config.value("diagnostics", Json(false)) == true) {
        const auto video = config.value("video", Json::object());
        if (!video.contains("sharedMemory") || video.at("sharedMemory").empty())
            throw std::runtime_error("脚本需要搜图或 OCR，请先连接视频源");
        try { frames = std::make_unique<SharedFrameReader>(video.at("sharedMemory")); }
        catch (const SharedFrameSystemError& error) { throw legacy_windows_error(error.system_error); }
        ImageLabelCollection collection;
        bool label_ocr = false;
        if (!metadata.at("external_labels").empty()) {
            collection = load_image_labels({root});
            std::string missing;
            for (const auto& item : metadata.at("external_labels")) {
                const auto name = item.get<std::string>();
                if (!collection.labels.contains(name)) { if (!missing.empty()) missing += ", "; missing += name; }
                else if (collection.labels.at(name).method == 107) label_ocr = true;
            }
            if (!missing.empty()) throw std::runtime_error("找不到搜图标签: " + missing);
        }
        // Loading models and validating all referenced images precede the lease.
        if (requires_ocr || label_ocr) {
            ocr = std::make_unique<OcrReader>();
            if (diagnostics) diagnostic({{"kind", "ocr.model"}, {"model", "PP-OCRv6 small"}, {"files", ocr->model_files()}});
        }
        const auto first = read_frame();
        diagnostic({{"kind", "video.frame"}, {"videoFrame", frame_info(*first)}});
        for (const auto& name : metadata.at("external_labels"))
            labels.emplace(name.get<std::string>(), collection.labels.at(name.get<std::string>()).preflight(first->bgr));
    }
    Json search(const std::string& name) {
        const auto frame = read_frame();
        LabelOcrReader reader;
        if (ocr) reader = [this](const cv::Mat& image) {
            const auto result = ocr->read(image);
            return std::pair<std::string, double>{result.at("text"), result.at("confidence")};
        };
        auto found=searches.find(name);
        if(found==searches.end())found=searches.emplace(name,labels.at(name).search(frame->bgr,reader)).first;
        const auto& result=found->second;
        output({{"event", "script.image-result"}, {"labelName", result.label_name},
            {"hostTimestamp", std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count()},
            {"monotonicNs", std::to_string(now_ns())}, {"score", result.score}, {"scriptValue", result.script_value()},
            {"location", {result.location.x, result.location.y}}, {"rangeRect", result.range_rect}, {"matchRect", result.match_rect}, {"videoFrame", frame_info(*frame)}});
        return int64_t(result.script_value());
    }
    Json recognize(const Json& args) {
        const auto x = ecs::integer(args.at(0)), y = ecs::integer(args.at(1)), w = ecs::integer(args.at(2)), h = ecs::integer(args.at(3));
        const auto frame = read_frame();
        // Coordinates keep full integer precision until the range is proven;
        // signed x+w overflow must never select a different crop or diagnostic.
        if (x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > frame->bgr.cols || y + h > frame->bgr.rows)
            throw std::runtime_error("OCR 区域超出视频帧范围: (" + x.str() + ", " + y.str() + ", " + w.str() + ", " + h.str() + ") / "
                + std::to_string(frame->bgr.cols) + "x" + std::to_string(frame->bgr.rows));
        const auto region = Json::array({x.convert_to<int>(), y.convert_to<int>(), w.convert_to<int>(), h.convert_to<int>()});
        const auto language = ecs::python_string(args.at(4));
        const auto started = now_ns();
        diagnostic({{"kind", "ocr.inference.begin"}, {"region", region}, {"language", language}, {"videoFrame", frame_info(*frame)}});
        const auto key=std::make_pair(LabelRect{x.convert_to<int>(),y.convert_to<int>(),w.convert_to<int>(),h.convert_to<int>()},language);
        auto found=recognitions.find(key);
        if(found==recognitions.end()) {
            auto result=ocr->read(frame->bgr(cv::Rect(int(key.first[0]),int(key.first[1]),int(key.first[2]),int(key.first[3]))),language);
            // Bound scripts that ask for many distinct crops of a frozen frame.
            if(recognitions.size()>=64)recognitions.clear();
            found=recognitions.emplace(key,std::move(result)).first;
        }
        const auto& result=found->second;
        diagnostic({{"kind", "ocr.inference.end"}, {"raw", result.at("text")}, {"confidence", result.at("confidence")}, {"region", region},
            {"videoFrame", frame_info(*frame)}, {"elapsedMs", diagnostic_milliseconds(double(now_ns() - started) / 1e6)}});
        return result.at("text");
    }
};
ScriptVideo::ScriptVideo(const Json& config, const Json& metadata, const std::filesystem::path& root, Emit output, Emit diagnostic)
    : impl_(std::make_unique<Impl>(config, metadata, root, std::move(output), std::move(diagnostic))) {}
ScriptVideo::~ScriptVideo() = default;
void ScriptVideo::bind(ecs::RuntimeOptions& options) {
    for (const auto& [name, label] : impl_->labels) options.external_getters[name] = [this, name] { return impl_->search(name); };
    if (impl_->requires_ocr) options.extern_functions["OCR"] = [this](const Json& args) { return impl_->recognize(args); };
}
}

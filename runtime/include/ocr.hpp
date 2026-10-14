#pragma once
#include "common.hpp"
#include <opencv2/core.hpp>
#include <array>
#include <filesystem>
#include <memory>

namespace poke {
struct OcrLine {
    // RapidOCR emits float32 boxes; the business adapter adds ROI offsets as
    // Python doubles. Retain that precision for ranking nearly tied numbers.
    std::array<cv::Point2d,4> box;
    std::string text;
    double confidence = 0;
};
using OcrLines = std::vector<OcrLine>;
using OcrProvider = std::function<OcrLines(const cv::Mat&)>;

// ORT CPU + OpenCV/Clipper, matching the pinned RapidOCR 3.9.2 adapter.
class OcrReader {
    struct Impl;
    std::unique_ptr<Impl> impl_;
    std::filesystem::path root_;
public:
    explicit OcrReader(std::filesystem::path root = {});
    ~OcrReader();
    OcrLines rows(const cv::Mat& image);
    Json read(const cv::Mat& image, const Json& language = nullptr);
    Json model_files() const;
};
Json ocr_rows_json(const OcrLines& rows);
Json inspect_ocr_image(const cv::Mat& image, const Json& params, OcrReader& reader);
Json inspect_ocr_business(const cv::Mat& image, const Json& params, const OcrProvider& provider);
cv::Mat decode_ocr_image(const Json& params);
class OcrService {
    OcrReader reader_;
public:
    Json command(const std::string& method, const Json& params);
};
}

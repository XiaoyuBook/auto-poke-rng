#pragma once
#include "common.hpp"
#include <opencv2/core.hpp>
#include <array>
#include <optional>

namespace poke {
using LabelRect = std::array<int64_t,4>;
using LabelOcrReader = std::function<std::pair<std::string,double>(const cv::Mat&)>;
struct ImageSearchResult {
    std::string label_name;
    double score = 0;
    cv::Point location;
    LabelRect range_rect, match_rect;
    std::optional<std::string> recognized_text;
    double script_value() const;
};
struct ImageLabel {
    std::string name, image_base64;
    int method = 5;
    LabelRect range_rect{}, target_rect{};
    void preflight(const cv::Mat& frame) const;
    ImageSearchResult search(const cv::Mat& frame, const LabelOcrReader& ocr = {}) const;
};
double string_match_simple(const std::string& left, const std::string& right);
Json preview_image_label(const Json& params);
Json image_label_command(const std::string& method, const Json& params);
}

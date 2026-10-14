#pragma once
#include "image_labels.hpp"
#include <filesystem>
#include <map>

namespace poke {
// Preserve the file's exact integer coordinates for diagnostics. A real OpenCV
// frame has bounded dimensions; materialize its native label only after those
// coordinates pass the original preflight checks.
struct ImageLabelAsset {
    std::string name, image_base64;
    std::filesystem::path path;
    int method = 5;
    Json range_rect, target_rect;
    Json metadata() const;
    ImageLabel preflight(const cv::Mat& frame) const;
};
struct ImageLabelCollection {
    std::map<std::string, ImageLabelAsset> labels;
    std::vector<std::string> order;
    size_t total_files = 0, duplicate_names = 0;
    std::vector<std::filesystem::path> failed_files;
};
ImageLabelCollection load_image_labels(const std::vector<std::filesystem::path>& roots);
Json inspect_image_label_collection(const Json& params, const cv::Mat& frame);
}

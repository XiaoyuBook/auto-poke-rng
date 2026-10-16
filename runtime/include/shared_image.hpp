#pragma once
#include "common.hpp"
#include <opencv2/core.hpp>

namespace poke {
// An immutable, request-scoped BGR snapshot. The publisher lives until the
// reply; a reader's mapping also keeps the pixels alive if the request stops.
// This is transport storage, not a new camera observation or timestamp.
class SharedImage {
    Handle mapping_;
    void* view_ = nullptr;
    cv::Mat image_;
    std::string name_;
public:
    explicit SharedImage(const cv::Mat& image);
    explicit SharedImage(const Json& descriptor);
    ~SharedImage();
    SharedImage(const SharedImage&) = delete;
    SharedImage& operator=(const SharedImage&) = delete;
    const cv::Mat& image() const { return image_; }
    Json descriptor() const;
};
}

#pragma once
#include "common.hpp"
#include <opencv2/core.hpp>

namespace poke::automation {
struct DialogIo {
    std::function<cv::Mat()> capture, second_capture;
    std::function<Json(const cv::Mat&)> read, second_read;
    std::function<double()> monotonic;
    std::function<void(double)> sleep;
    std::function<bool()> stopped, script_done;
    Emit event;
    std::function<void(const std::string&, double, const Json&)> debug;
};
struct DialogOptions {
    std::vector<std::string> first = {"出现了！"}, second = {"去吧", "上吧"};
    double timeout = 30, poll = 0.1, grace = 30, hard_timeout = 120;
};
struct DialogFailure : Error {
    Json detail;
    DialogFailure(const std::string& type, const std::string& message, Json extra = Json::object());
};
Json dialog_error(const std::exception& error);
std::string normalize_dialog_text(const Json& text);
bool contains_zoom_overlay(const std::string& text);
double suggested_shiny_threshold(double interval, double multiplier = 1.2);
Json measure_keyword_interval(const DialogIo& io, const DialogOptions& options = {});
// The caller supplies shared-frame/first-stage OCR and starter-battle OCR.
Json calibrate_dialog(int species, DialogIo io);
bool recover_zoom_overlay(const DialogIo& io, const std::function<void(const std::string&, const std::string&)>& script);
}

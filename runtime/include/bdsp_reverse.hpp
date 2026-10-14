#pragma once
#include "common.hpp"

namespace poke::automation {
using AutomationRequest = std::function<Json(const std::string&, const Json&)>;
Json search_rows(const Json& seed, const Json& lead, const Json& nature, const Json& reverse, const AutomationRequest& request);
std::string compute_characteristic(const Json& ec, const Json& ivs);
struct ReverseIo {
    AutomationRequest request;
    // Captures one fresh frame and requests the existing OCR business service.
    std::function<Json(const std::string&, int)> ocr;
    std::function<void(double)> sleep;
    Emit emit;
};
Json reverse_lookup(const Json& script, const Json& seed, const Json& target, const Json& fixed_delay, const ReverseIo& io);
}

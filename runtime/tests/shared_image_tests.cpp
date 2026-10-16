#include "shared_image.hpp"
#include <iostream>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)
int main() {
    using namespace poke;
    try {
        cv::Mat input(30,40,CV_8UC3); cv::randu(input,0,255);
        const auto roi=input(cv::Rect(3,4,20,15)), expected=roi.clone();
        CHECK(!roi.isContinuous());
        auto publisher=std::make_unique<SharedImage>(roi);
        const auto descriptor=publisher->descriptor();
        input.setTo(cv::Scalar(0,0,0));
        auto reader=std::make_unique<SharedImage>(descriptor);
        CHECK(cv::norm(reader->image(),expected,cv::NORM_INF)==0);
        publisher.reset();
        CHECK(cv::norm(reader->image(),expected,cv::NORM_INF)==0);
        for(const auto& patch:std::vector<Json>{{{"version",2}},{{"width",19}},{{"height",0}},{{"width",8193}},{{"mapping","Local\\missing-image-snapshot"}}}) {
            auto bad=descriptor; bad.update(patch); bool failed=false;
            try { SharedImage invalid(bad); } catch(const Error&) { failed=true; }
            CHECK(failed);
        }
        reader.reset(); bool expired=false;
        try { SharedImage invalid(descriptor); } catch(const Error&) { expired=true; }
        CHECK(expired);
        std::cout<<"Snapshot pixels, ROI stride, immutable copy, reader lifetime, invalid descriptors and release: passed\n";
    } catch(const std::exception& e) { std::cerr<<e.what()<<'\n'; return 1; }
}

#include "shared_image.hpp"
#include <cstring>

namespace poke {
namespace {
struct Header { char magic[8]; uint32_t version, width, height; };
size_t payload_size(int width, int height) {
    if (width < 1 || height < 1 || width > 8192 || height > 8192 || uint64_t(width)*height*3 > 128*1024*1024)
        throw Error("INVALID_ARGUMENT", "Invalid shared image dimensions");
    return size_t(width)*height*3;
}
}
SharedImage::SharedImage(const cv::Mat& image) {
    if (image.empty() || image.type() != CV_8UC3) throw Error("INVALID_ARGUMENT", "Shared image requires BGR24 pixels");
    const auto size = sizeof(Header) + payload_size(image.cols, image.rows);
    name_ = "Local\\AutoPokeImage-" + uuid();
    mapping_.reset(CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, DWORD(size), wide(name_).c_str()));
    if (!mapping_.get()) throw Error("SHARED_MEMORY", "Cannot create image snapshot");
    view_ = MapViewOfFile(mapping_.get(), FILE_MAP_ALL_ACCESS, 0, 0, size);
    if (!view_) throw Error("SHARED_MEMORY", "Cannot map image snapshot");
    const Header header{{'P','K','I','M','A','G','E','1'},1,uint32_t(image.cols),uint32_t(image.rows)};
    std::memcpy(view_, &header, sizeof(header));
    auto pixels = static_cast<unsigned char*>(view_) + sizeof(header);
    for (int row=0; row<image.rows; ++row) std::memcpy(pixels+size_t(row)*image.cols*3, image.ptr(row), size_t(image.cols)*3);
    image_ = cv::Mat(image.rows, image.cols, CV_8UC3, pixels);
}
SharedImage::SharedImage(const Json& descriptor) {
    if (descriptor.value("version",0) != 1) throw Error("INVALID_ARGUMENT", "Unsupported shared image version");
    const auto width = integer(descriptor,"width",0,1,8192), height = integer(descriptor,"height",0,1,8192);
    const auto size = sizeof(Header) + payload_size(width,height);
    name_ = descriptor.at("mapping").get<std::string>();
    mapping_.reset(OpenFileMappingW(FILE_MAP_READ,FALSE,wide(name_).c_str()));
    if (!mapping_.get()) throw Error("SHARED_MEMORY", "Cannot open image snapshot");
    void* view = MapViewOfFile(mapping_.get(),FILE_MAP_READ,0,0,size);
    if (!view) throw Error("SHARED_MEMORY", "Cannot map image snapshot");
    Header header; std::memcpy(&header,view,sizeof(header));
    if (std::memcmp(header.magic,"PKIMAGE1",8) || header.version != 1 || header.width != uint32_t(width) || header.height != uint32_t(height)) {
        UnmapViewOfFile(view); throw Error("INVALID_ARGUMENT", "Invalid shared image layout");
    }
    view_ = view;
    image_ = cv::Mat(height,width,CV_8UC3,static_cast<unsigned char*>(view_)+sizeof(Header));
}
SharedImage::~SharedImage() { if (view_) UnmapViewOfFile(view_); }
Json SharedImage::descriptor() const { return {{"version",1},{"mapping",name_},{"width",image_.cols},{"height",image_.rows}}; }
}

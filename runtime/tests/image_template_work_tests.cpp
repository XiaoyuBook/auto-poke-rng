#include "image_labels.hpp"
#include <opencv2/imgcodecs.hpp>
#include <wincrypt.h>
#include <iostream>
#include <atomic>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)
class TemplateAllocator:public cv::MatAllocator {
    cv::MatAllocator* inner_=cv::Mat::getDefaultAllocator();
public:
    int width=0,height=0;
    mutable std::atomic<size_t> allocations=0;
    cv::UMatData* allocate(int dims,const int* sizes,int type,void* data,size_t* step,cv::AccessFlag flags,cv::UMatUsageFlags usage)const override {
        if(!data&&dims==2&&sizes[0]==height&&sizes[1]==width&&CV_MAT_CN(type)==1)++allocations;
        return inner_->allocate(dims,sizes,type,data,step,flags,usage);
    }
    bool allocate(cv::UMatData* data,cv::AccessFlag flags,cv::UMatUsageFlags usage)const override {return inner_->allocate(data,flags,usage);}
    void deallocate(cv::UMatData* data)const override {inner_->deallocate(data);}
};
std::string encode(const cv::Mat& image) {
    std::vector<unsigned char> bytes;cv::imencode(".png",image,bytes);
    DWORD length=0;constexpr DWORD flags=CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF;
    CryptBinaryToStringA(bytes.data(),DWORD(bytes.size()),flags,nullptr,&length);
    std::string text(length,'\0');CryptBinaryToStringA(bytes.data(),DWORD(bytes.size()),flags,text.data(),&length);
    if(text.back()=='\0')text.pop_back();return text;
}
int main(int argc,char** argv) {
    using namespace poke;
    const bool benchmark=argc>1&&std::string(argv[1])=="--benchmark";
    try {
        cv::setNumThreads(1);
        cv::Mat frame(720,1280,CV_8UC3);cv::RNG random(42);random.fill(frame,cv::RNG::UNIFORM,0,255);
        TemplateAllocator counter;auto* original=cv::Mat::getDefaultAllocator();cv::Mat::setDefaultAllocator(&counter);
        struct Restore {cv::MatAllocator* value;~Restore(){cv::Mat::setDefaultAllocator(value);}} restore{original};
        Json report=Json::array();bool cached=true;
        for(auto size:{cv::Size(120,60),cv::Size(640,360)}) {
            counter.width=size.width;counter.height=size.height;
            ImageLabel label{"template",encode(frame(cv::Rect(50,40,size.width,size.height))),11,{0,0,frame.cols,frame.rows},{50,40,size.width,size.height}};
            for(int method:{11,12}) {
                label.method=method;label.preflight(frame);const auto expected=label.search(frame);
                counter.allocations=0;const auto began=Clock::now();
                for(int i=0;i<12;++i){const auto value=label.search(frame);CHECK(value.score==expected.score&&value.location==expected.location&&value.match_rect==expected.match_rect);}
                report.push_back({{"method",method},{"templateSize",{size.width,size.height}},{"meanMs",std::chrono::duration<double,std::milli>(Clock::now()-began).count()/12},
                                  {"templateAllocations",counter.allocations.load()},{"score",expected.score}});
                cached=cached&&counter.allocations==0;
            }
            // A changed template under the same name must not reuse old edges.
            label.image_base64=encode(frame(cv::Rect(80,70,size.width,size.height)));
            const auto changed=label.search(frame);CHECK(changed.location!=cv::Point(50,40));
        }
        std::cout<<report.dump(2)<<'\n';if(!benchmark)CHECK(cached);
    } catch(const std::exception& e) {std::cerr<<e.what()<<'\n';return 1;}
}

#include "shared_frames.hpp"
#include "script_video.hpp"
#include <opencv2/imgcodecs.hpp>
#include <wincrypt.h>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <thread>
#include <atomic>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)
namespace {
class CountingAllocator:public cv::MatAllocator {
    cv::MatAllocator* inner_=cv::Mat::getDefaultAllocator();
public:
    mutable std::atomic<size_t> allocations=0;
    cv::UMatData* allocate(int dims,const int* sizes,int type,void* data,size_t* step,cv::AccessFlag flags,cv::UMatUsageFlags usage)const override {
        if(!data)++allocations;return inner_->allocate(dims,sizes,type,data,step,flags,usage);
    }
    bool allocate(cv::UMatData* data,cv::AccessFlag flags,cv::UMatUsageFlags usage)const override {return inner_->allocate(data,flags,usage);}
    void deallocate(cv::UMatData* data)const override {inner_->deallocate(data);}
};
}
int main(int argc,char** argv) {
    using namespace poke;
    const bool benchmark=argc>1&&std::string(argv[1])=="--benchmark";
    try {
        auto root=std::filesystem::path(POKE_TEST_ROOT);
        auto dir=root/"node_modules/.tmp"/std::filesystem::path("image-frame-"+uuid());
        std::filesystem::create_directories(dir/"ImgLabel");
        struct Cleanup { std::filesystem::path dir;~Cleanup(){std::error_code ignored;std::filesystem::remove_all(dir,ignored);} } cleanup{dir};
        auto image=cv::imread((root/"tests/fixtures/ocr/layout-en-light24.png").string());CHECK(!image.empty());
        std::vector<unsigned char> png;cv::imencode(".png",image(cv::Rect(20,10,120,60)),png);
        DWORD length=0;constexpr DWORD flags=CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF;
        CryptBinaryToStringA(png.data(),DWORD(png.size()),flags,nullptr,&length);
        std::string encoded(length,'\0');CryptBinaryToStringA(png.data(),DWORD(png.size()),flags,encoded.data(),&length);if(encoded.back()=='\0')encoded.pop_back();
        Json label={{"searchMethod",5},{"ImgBase64",encoded},{"RangeX",0},{"RangeY",0},{"RangeWidth",image.cols},{"RangeHeight",image.rows},
                    {"TargetX",20},{"TargetY",10},{"TargetWidth",120},{"TargetHeight",60}};
        std::ofstream(dir/"ImgLabel/sample.IL")<<label.dump();
        Frame frame{uuid(),1,now_ns(),image};auto publisher=std::make_unique<SharedFrames>(frame);publisher->publish(frame);
        SharedFrameReader reader(publisher->descriptor());
        const auto first=reader.latest().frame, second=reader.latest().frame;
        CHECK(first&&second&&first->sequence==second->sequence);
        const bool reused_pixels=first->bgr.data==second->bgr.data;
        CHECK(!reader.read(true).frame);
        std::jthread refresh([&](std::stop_token stop){while(!stop.stop_requested()){auto tick=frame;tick.timestamp_ns=now_ns();publisher->publish(tick);std::this_thread::sleep_for(10ms);}});
        std::vector<Json> events,diagnostics;
        ScriptVideo video({{"video",{{"sharedMemory",publisher->descriptor()}}}},{{"has_ocr",true},{"external_labels",{"sample"}}},dir,
                          [&](const Json& row){events.push_back(row);},[&](const Json& row){diagnostics.push_back(row);});
        refresh.request_stop();refresh.join();
        ecs::RuntimeOptions options;video.bind(options);
        CountingAllocator counter;auto* original=cv::Mat::getDefaultAllocator();cv::Mat::setDefaultAllocator(&counter);
        struct Restore {cv::MatAllocator* original;~Restore(){cv::Mat::setDefaultAllocator(original);}} restore{original};
        Json report={{"sameFramePixelsReused",reused_pixels}};
        auto sample=[&](const std::string& name,const std::function<Json()>& action,int repeats){
            frame.timestamp_ns=now_ns();publisher->publish(frame);
            counter.allocations=0;const auto began=Clock::now();const auto expected=action();
            const auto first_ms=std::chrono::duration<double,std::milli>(Clock::now()-began).count();const auto first_alloc=counter.allocations.load();
            counter.allocations=0;const auto again=Clock::now();for(int i=0;i<repeats;++i)CHECK(action()==expected);
            report[name]={{"firstMs",first_ms},{"repeatMs",std::chrono::duration<double,std::milli>(Clock::now()-again).count()/repeats},
                          {"firstAllocations",first_alloc},{"repeatAllocations",counter.allocations.load()},{"result",expected}};
        };
        sample("label",options.external_getters.at("sample"),10);
        const Json args={0,0,image.cols,image.rows,"eng"};
        sample("ocr",[&]{return options.extern_functions.at("OCR")(args);},3);
        CHECK(events.size()==11);
        CHECK(std::count_if(diagnostics.begin(),diagnostics.end(),[](const Json& e){return e.at("kind")=="ocr.inference.end";})==4);
        auto invalidate=[&](bool next_sequence){
            if(next_sequence)++frame.sequence;frame.timestamp_ns=now_ns();publisher->publish(frame);counter.allocations=0;
            options.external_getters.at("sample")();CHECK(counter.allocations>0);
            options.extern_functions.at("OCR")(args);
        };
        invalidate(true);invalidate(false);
        auto different=args;different[4]="zh";counter.allocations=0;options.extern_functions.at("OCR")(different);CHECK(counter.allocations>0);
        different=args;different[0]=1;different[2]=image.cols-1;counter.allocations=0;options.extern_functions.at("OCR")(different);CHECK(counter.allocations>0);
        frame.bgr=cv::Mat::zeros(image.size(),CV_8UC3);++frame.sequence;frame.timestamp_ns=now_ns();publisher->publish(frame);
        CHECK(options.extern_functions.at("OCR")(args)=="");
        const auto next=reader.read(true);CHECK(next.frame&&next.frame->sequence==2&&next.skipped==0);
        CHECK(reader.read(true).frame->sequence==3);CHECK(!reader.read(true).frame);
        frame.sequence+=4;frame.timestamp_ns=now_ns();publisher->publish(frame);
        const auto gap=reader.read(true);CHECK(gap.frame&&gap.skipped==3);
        auto bad=args;bad[2]=image.cols+1;bool invalid=false;try{options.extern_functions.at("OCR")(bad);}catch(const std::exception&){invalid=true;}CHECK(invalid);
        frame.timestamp_ns=now_ns()-5'000'000'000ULL;publisher->publish(frame);
        bool stale=false;try{options.external_getters.at("sample")();}catch(const Error& e){stale=e.code=="FRAME_STOPPED";}CHECK(stale);
        frame.timestamp_ns=now_ns();publisher->publish(frame);options.external_getters.at("sample")();publisher.reset();
        bool stopped=false;try{options.external_getters.at("sample")();}catch(const Error& e){stopped=e.code=="FRAME_STOPPED";}CHECK(stopped);
        std::cout<<report.dump(2)<<'\n';
        if(!benchmark){CHECK(reused_pixels);CHECK(report["label"]["repeatAllocations"]==0);CHECK(report["ocr"]["repeatAllocations"]==0);}
    } catch(const std::exception& e) {std::cerr<<e.what()<<'\n';return 1;}
}

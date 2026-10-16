// Only clocks, camera reads and scheduling are injected. No workflow, OCR
// protocol, reverse, search-row decoding or timer implementation is replaced.
#include "automation_host.hpp"
#include "shared_image.hpp"
#include <wincrypt.h>
#include <opencv2/imgcodecs.hpp>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <timeapi.h>

using namespace poke;
using namespace poke::automation;
namespace {
class InlineScript final:public ShinyScript {
    std::function<void()> action_;std::function<void(bool)> completed_;std::exception_ptr error_;bool done_=false;
public:
    InlineScript(std::function<void()> action,std::function<void(bool)> completed):action_(action),completed_(completed){}
    void start()override{try{action_();}catch(...){error_=std::current_exception();}completed_(bool(error_));done_=true;}
    bool done()const override{return done_;}bool failed()const override{return bool(error_);}
    void rethrow()const override{if(error_)std::rethrow_exception(error_);}
    bool wait(double)override{return done_;}bool join(double)override{return done_;}void join()override{}
};
}
int wmain(int argc,wchar_t** argv){
    std::filesystem::path fixture;bool threaded=false;
    for(int i=1;i<argc;++i){if(std::wstring(argv[i])==L"--fixture"&&i+1<argc)fixture=argv[++i];else if(std::wstring(argv[i])==L"--real-threads")threaded=true;}
    if(fixture.empty())return 2;
    std::ifstream file(fixture,std::ios::binary);const auto data=Json::parse(file);std::map<std::string,cv::Mat> images;
    const auto pace=data.value("pace_ms",0);if(pace)timeBeginPeriod(1);
    struct TimerResolution{bool active;~TimerResolution(){if(active)timeEndPeriod(1);}} resolution{pace!=0};
    for(const auto& [name,path]:data.at("images").items()){
        std::ifstream image(std::filesystem::path(wide(path)),std::ios::binary);const std::vector<unsigned char> bytes((std::istreambuf_iterator<char>(image)),{});
        images[name]=cv::imdecode(bytes,cv::IMREAD_COLOR);if(images.at(name).empty())return 3;
    }
    size_t reads=0,service_reads=0,opens=0,closes=0,index=0;double clock=100,perf=0,offset=0;Json sleeps=Json::array();const auto& sequence=data.at("frames");
    std::mutex fixture_mutex;
    std::atomic<bool> pace_active=false;
    HostServices services;services.monotonic=[&]{std::lock_guard lock(fixture_mutex);return clock;};services.perf_counter=[&]{std::lock_guard lock(fixture_mutex);return perf;};services.wall_time=[&]{std::lock_guard lock(fixture_mutex);return 10000.0+clock;};
    services.capture_id=services.script_id=[]{return "fixed-id";};
    services.sleep=[&](double seconds){{std::lock_guard lock(fixture_mutex);sleeps.push_back(seconds);clock+=std::max(0.0,seconds);perf+=std::max(0.0,seconds);}if(pace&&pace_active)std::this_thread::sleep_for(std::chrono::milliseconds(pace));};
    services.frame_open=[&]{std::lock_guard lock(fixture_mutex);++opens;index=0;offset=clock-100;};services.frame_close=[&]{std::lock_guard lock(fixture_mutex);++closes;};
    services.latest_frame=[&]{std::lock_guard lock(fixture_mutex);++opens;++closes;const auto index=service_reads++;
        if(data.contains("service_images")){const auto& sequence=data.at("service_images");return images.at(sequence[std::min(index,sequence.size()-1)]);}
        return cv::Mat(16,20,CV_8UC3,cv::Scalar(173,173,173));};
    services.frame_read=[&]()->FrameRead{
        std::lock_guard lock(fixture_mutex);
        ++reads;if(index>=sequence.size())throw Error("AssertionError","Capture replay exhausted");const auto& row=sequence[index++];
        clock=row.at("now").get<double>()+offset;perf=double(row.at("timestamp_ns").get<uint64_t>())/1e9+offset;
        auto frame=std::make_shared<Frame>();frame->sequence=index;frame->timestamp_ns=row.at("timestamp_ns").get<uint64_t>()+uint64_t(offset*1e9);frame->bgr=images.at(row.at("image"));return {std::move(frame),0};
    };
    if(!threaded)services.shiny_script=[](std::function<void()> action,std::function<void(bool)> completed){return std::make_shared<InlineScript>(std::move(action),std::move(completed));};
    std::mutex output;Emit emit=[&](const Json& event){
        if(event.value("event",std::string())=="progress"){
            // Let the real observer publish while dialogue is being recognised.
            // Its reads are paused during timer-only stages, which can use the
            // virtual clock without paying a Windows scheduling tick per sleep.
            const auto stage=event.at("progress").value("starter_stage",Json(nullptr));
            pace_active=stage=="start"||stage=="doctor"||stage=="second"||stage=="balls";
        }
        if(data.value("controller_seconds",false)&&event.value("event",std::string())=="request"&&event.at("method")=="starter_action"){
            const auto& params=event.at("params");const auto action=params.at("action");
            const double seconds=action=="press"?params.at("durationMs").get<double>()/1000:action=="position"?.44:.09;
            std::lock_guard lock(fixture_mutex);clock+=seconds;perf+=seconds;
        }
        auto normalized=event;
        if(event.value("event",std::string())=="request"&&event.at("method")=="ocr") {
            // Compare captured pixels with the frozen Python PNG oracle. Only
            // the test adapter restores its wire format; production uses SHM.
            SharedImage snapshot(event.at("params").at("sharedImage"));
            std::vector<unsigned char> png;cv::imencode(".png",snapshot.image(),png);
            DWORD length=0;constexpr DWORD flags=CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF;
            CryptBinaryToStringA(png.data(),DWORD(png.size()),flags,nullptr,&length);
            std::string encoded(length,'\0');CryptBinaryToStringA(png.data(),DWORD(png.size()),flags,encoded.data(),&length);
            if(!encoded.empty()&&encoded.back()=='\0')encoded.pop_back();
            normalized["params"].erase("sharedImage");normalized["params"]["imageBase64"]=encoded;
        }
        std::lock_guard lock(output);std::cout<<normalized.dump()<<std::endl;
    };
    emit({{"event","runtime.ready"},{"role","automation"},{"protocol",1}});std::string line;if(!std::getline(std::cin,line))return 2;
    run_host(std::cin,emit,Json::parse(line),services);
    emit({{"event","replay.stats"},{"state",{{"reads",reads},{"service_reads",service_reads},{"opens",opens},{"closes",closes}}},{"clock",{clock,perf}},{"sleeps",sleeps}});
}

#include "blink.hpp"
#include "shared_frames.hpp"
#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <wincrypt.h>
#include <algorithm>

namespace poke {
namespace {
void validate_eye_base64(const std::string& data) {
    auto fail=[](const std::string& message){throw Error("BLINK_ERROR",message);};
    if(std::any_of(data.begin(),data.end(),[](unsigned char c){return c>127;}))fail("string argument should contain only ASCII characters");
    size_t digits=0;int quad=0,pads=0;bool padding=false;
    for(size_t i=0;i<data.size();++i) {
        const char c=data[i];
        if(c=='=') {
            if(quad==0)fail(digits?"Excess padding not allowed":"Leading padding not allowed");
            padding=true;
            if(quad>=2&&quad+(++pads)>=4){if(i+1!=data.size())fail("Excess data after padding");return;}
        }else {
            if(!((c>='A'&&c<='Z')||(c>='a'&&c<='z')||(c>='0'&&c<='9')||c=='+'||c=='/'))fail("Only base64 data is allowed");
            if(padding)fail("Discontinuous padding not allowed");++digits;quad=(quad+1)%4;
        }
    }
    if(quad==1)fail("Invalid base64-encoded string: number of data characters ("+std::to_string(digits)+") cannot be 1 more than a multiple of 4");
    if(quad)fail("Incorrect padding");
}
}
cv::Mat decode_blink_eye(const std::string& encoded) {
    const auto comma=encoded.find(',');const auto data=encoded.substr(comma==std::string::npos?0:comma+1);
    validate_eye_base64(data);
    DWORD length=0;
    if(data.size()>1500000||!CryptStringToBinaryA(data.data(),DWORD(data.size()),CRYPT_STRING_BASE64|CRYPT_STRING_STRICT,nullptr,&length,nullptr,nullptr))
        throw Error("BLINK_ERROR","Only base64 data is allowed");
    std::vector<uint8_t> bytes(length);
    if(length&&!CryptStringToBinaryA(data.data(),DWORD(data.size()),CRYPT_STRING_BASE64|CRYPT_STRING_STRICT,bytes.data(),&length,nullptr,nullptr))throw Error("BLINK_ERROR","Only base64 data is allowed");
    cv::Mat eye;if(!bytes.empty())eye=cv::imdecode(bytes,cv::IMREAD_GRAYSCALE);
    if(eye.empty()||std::min(eye.rows,eye.cols)<2||std::max(eye.rows,eye.cols)>512)throw Error("BLINK_ERROR","眼睛模板无效，请重新框选（2–512 像素）。");
    cv::Scalar mean,deviation;cv::meanStdDev(eye,mean,deviation);
    if(deviation[0]<1)throw Error("BLINK_ERROR","眼睛模板缺少图像细节，请框选睁开的眼睛。");return eye;
}
EyeMatch match_blink_eye(const cv::Mat& frame,const cv::Mat& eye,const Json& roi) {
    const auto x=roi.at("x").get<int64_t>(),y=roi.at("y").get<int64_t>(),w=roi.at("width").get<int64_t>(),h=roi.at("height").get<int64_t>();
    if(x<0||y<0||w<eye.cols||h<eye.rows||w>frame.cols||h>frame.rows||x>frame.cols-w||y>frame.rows-h)
        throw Error("BLINK_ERROR","ROI 超出画面或小于眼睛模板，请重新框选。");
    cv::Mat gray,scores;cv::cvtColor(frame(cv::Rect(int(x),int(y),int(w),int(h))),gray,cv::COLOR_BGR2GRAY);
    cv::matchTemplate(gray,eye,scores,cv::TM_CCOEFF_NORMED);double score;cv::Point location;cv::minMaxLoc(scores,nullptr,&score,nullptr,&location);
    return {score,{{"x",x+location.x},{"y",y+location.y},{"width",eye.cols},{"height",eye.rows}},gray};
}
BlinkCapture::BlinkCapture(Json config,Emit emit):config_(std::move(config)),emit_(std::move(emit)),eye_(decode_blink_eye(config_.at("eye"))) {
    const auto mode=config_.at("mode").get<std::string>();
    count_=mode=="munchlax"?64:mode=="reidentify"?(config_.value("noisy",false)?20:7):40;
    emit_({{"event","ready"},{"target",count_}});
}
void BlinkCapture::feed(const Frame& frame,uint64_t skipped,const std::function<double()>& clock,std::stop_token stop) {
    if(tracker)throw Error("BLINK_STATE","Capture already completed");
    const auto mode=config_.at("mode").get<std::string>();const bool preview=mode=="preview";
    const double timestamp=double(frame.timestamp_ns)/1000000000;
    if(last_time_&&timestamp-*last_time_>.2&&!preview)throw Error("BLINK_ERROR","视频帧间隔超过 200 毫秒，可能漏掉眨眼，请重新捕获。");
    if(frame.bgr.cols!=config_.at("sourceWidth")||frame.bgr.rows!=config_.at("sourceHeight"))throw Error("BLINK_ERROR","视频分辨率已改变，请重新框选眼睛与 ROI。");
    last_time_=timestamp;skipped_+=skipped;
    if(!detector_)detector_=std::make_unique<BlinkDetector>(mode,config_.at("threshold"),count_,timestamp);
    const auto match=match_blink_eye(frame.bgr,eye_,config_.at("roi"));
    const bool changed=previous_gray_.empty()||cv::norm(previous_gray_,match.gray,cv::NORM_INF)!=0;previous_gray_=match.gray;
    const auto before=std::pair{detector_->intervals.size(),detector_->state};
    if(!preview)detector_->feed(match.score,timestamp,changed);
    if(clock()-last_update_>=.1||before!=std::pair{detector_->intervals.size(),detector_->state}||detector_->done()) {
        emit_({{"event","progress"},{"score",match.score},{"location",match.location},{"captured",detector_->intervals.size()},{"target",count_},
               {"blinks",detector_->blinks},{"intervals",detector_->intervals},{"skipped",skipped_}});last_update_=clock();
    }
    if(!preview&&detector_->done()) {
        emit_({{"event","solving"}});auto recovered=recover_blink(config_,detector_->blinks,detector_->intervals,stop);
        const auto raw=recovered.result["words"];std::optional<int64_t> advance;if(!recovered.result["matchedAdvance"].is_null())advance=recovered.result["matchedAdvance"];
        tracker=std::make_unique<BlinkTracking>(recovered.rng,config_,advance,detector_->offset,clock());
        auto result=recovered.result;result.update(tracker->initial);
        result.update({{"rawWords",raw},{"mode",mode},{"capturedAt",detector_->offset},{"blinks",detector_->blinks},{"intervals",detector_->intervals}});
        if(!stop.stop_requested())emit_({{"event","result"},{"result",result}});
    }
}
BlinkService::~BlinkService(){worker_.request_stop();}
Json BlinkService::command(const std::string& method,const Json& params) {
    if(method=="blink.recover")return recover_blink(params.at("config"),params.at("blinks").get<std::vector<int>>(),params.at("intervals").get<std::vector<double>>()).result;
    if(method=="blink.stop"){worker_.request_stop();if(worker_.joinable())worker_.join();running_=false;timeline_requested_=false;return Json::object();}
    if(method=="blink.timeline"){if(!running_)throw Error("BLINK_STATE","Blink task is not running");timeline_requested_=true;return {{"accepted",true}};}
    if(method!="blink.start")throw Error("UNKNOWN_METHOD","Unknown blink method: "+method);
    if(running_.exchange(true))throw Error("BLINK_BUSY","Blink task is already running");
    timeline_requested_=false;
    worker_=std::jthread([this,config=params](std::stop_token stop){
        try {
            const Emit emit=[&](const Json& event){if(!stop.stop_requested())emit_(event);};
            BlinkCapture capture(config,emit);
            {
                SharedFrameReader frames(config.at("video").at("sharedMemory"));
                while(!stop.stop_requested()&&!capture.tracker) {
                    const auto read=frames.read(true,250);
                    if(!read.frame){std::this_thread::sleep_for(3ms);continue;}
                    capture.feed(*read.frame,read.skipped,[]{return double(now_ns())/1000000000;},stop);
                }
            }
            while(!stop.stop_requested()) {
                if(timeline_requested_.exchange(false))capture.tracker->request_timeline();
                emit({{"event","tracking"},{"tracking",capture.tracker->update(double(now_ns())/1000000000)}});
                // Bound graceful cancellation latency without changing 100ms updates.
                for(int i=0;i<10&&!stop.stop_requested();++i)std::this_thread::sleep_for(10ms);
            }
        }catch(const std::exception& error){if(!stop.stop_requested())emit_({{"event","error"},{"message",error.what()}});}
        running_=false;
    });
    return Json::object();
}
}

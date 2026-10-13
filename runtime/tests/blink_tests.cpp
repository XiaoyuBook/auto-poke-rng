#include "blink.hpp"
#include "shared_frames.hpp"
#include <opencv2/imgcodecs.hpp>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <sstream>
#include <iomanip>
#include <wincrypt.h>
#include <bcrypt.h>

namespace {
std::string base64(const std::vector<uint8_t>& bytes) {
    DWORD length=0;CryptBinaryToStringA(bytes.data(),DWORD(bytes.size()),CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF,nullptr,&length);
    std::string result(length,0);CryptBinaryToStringA(bytes.data(),DWORD(bytes.size()),CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF,result.data(),&length);result.resize(length);return result;
}
std::string hash(const cv::Mat& image) {
    BCRYPT_ALG_HANDLE algorithm=nullptr;if(BCryptOpenAlgorithmProvider(&algorithm,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0)throw std::runtime_error("SHA256 unavailable");
    unsigned char digest[32];const auto status=BCryptHash(algorithm,nullptr,0,image.data,ULONG(image.total()*image.elemSize()),digest,32);BCryptCloseAlgorithmProvider(algorithm,0);
    if(status<0)throw std::runtime_error("SHA256 failed");std::ostringstream stream;for(auto byte:digest)stream<<std::hex<<std::setfill('0')<<std::setw(2)<<int(byte);return stream.str();
}
template<class T> poke::Json optional(const std::optional<T>& value){return value?poke::Json(*value):poke::Json(nullptr);}
}
int main(int argc,char** argv) {
    using namespace poke;
    if(argc!=2)return 2;Json fixture;const std::filesystem::path filename=argv[1];std::ifstream(filename)>>fixture;int failures=0;
    auto bytes=[&](const std::string& name){std::ifstream input(filename.parent_path()/fixture["assets"][name]["file"].get<std::string>(),std::ios::binary);return std::vector<uint8_t>(std::istreambuf_iterator<char>(input),{});};
    auto compare=[&](const Json& expected,const Json& actual,const std::string& name){if(expected!=actual){++failures;std::cerr<<name<<" "<<Json::diff(expected,actual).dump().substr(0,5000)<<"\n";}};
    for(const auto& row:fixture["cases"]) {
        const auto& p=row["params"];const auto kind=row["kind"].get<std::string>();Json actual;
        try {
            Json result;
            if(kind=="rng") {
                BlinkRng rng(p["seed"].get<std::array<uint32_t,4>>());rng.advance(p["advance"]);result["state"]=rng.payload();result["values"]=Json::array();
                for(int i=0;i<16;++i)result["values"].push_back(rng.next());result["float"]=rng.range_float(3,12);result["after"]=rng.payload();
            }else if(kind=="recover")result=recover_blink(p["config"],p["blinks"].get<std::vector<int>>(),p["intervals"].get<std::vector<double>>()).result;
            else if(kind=="detector") {
                BlinkDetector detector(p["mode"],p["threshold"],p["count"],p["started"]);result=Json::array();
                for(const auto& point:p["points"]){detector.feed(point[0],point[1],point[2]);result.push_back({{"state",detector.state},{"blinks",detector.blinks},{"intervals",detector.intervals},{"offset",detector.offset},{"previous",detector.previous},{"done",detector.done()}});}
            }else if(kind=="tracking") {
                std::optional<int64_t> advance;if(!p["matchedAdvance"].is_null())advance=p["matchedAdvance"];
                BlinkTracking tracker(BlinkRng(p["seed"].get<std::array<uint32_t,4>>()),p["config"],advance,p["offset"],p["now"]);
                result={{"initial",tracker.initial},{"updates",Json::array()}};
                for(const auto& command:p["commands"]){auto value=command.contains("request")?Json{{"accepted",tracker.request_timeline()}}:tracker.update(command["now"]);
                    result["updates"].push_back({{"value",value},{"countdownZeroAt",optional(tracker.countdown_zero_at)},
                        {"delay2ZeroAt",tracker.timeline?optional(tracker.timeline->delay2_zero_at):Json(nullptr)},{"delay2At",tracker.timeline?optional(tracker.timeline->delay2_at):Json(nullptr)}});}
            }else if(kind=="decode") {
                auto eye=decode_blink_eye(p.contains("data")?p["data"].get<std::string>():"data:image/png;base64,"+base64(bytes(p["asset"])));result={eye.rows,eye.cols};
            }else if(kind=="match") {
                auto frame=cv::imdecode(bytes(p["image"]),cv::IMREAD_COLOR);auto eye=decode_blink_eye(base64(bytes(p["eye"])));
                const auto found=match_blink_eye(frame,eye,p["roi"]);result={{"score",found.score},{"location",found.location},{"graySha256",hash(found.gray)}};
            }else if(kind=="frames") {
                auto config=p["config"];config["eye"]=base64(bytes(config["eyeAsset"]));config.erase("eyeAsset");result=Json::array();
                BlinkCapture capture(config,[&](const Json& event){result.push_back(event);});
                std::map<std::string,cv::Mat> images;
                for(const auto& value:p["frames"]) {
                    const auto name=value["image"].get<std::string>();if(!images.contains(name))images[name]=cv::imdecode(bytes(name),cv::IMREAD_COLOR);
                    const Frame frame{"replay",value["sequence"],value["timestamp_ns"],images[name]};
                    const double now=value["now"];capture.feed(frame,value["skipped"],[&]{return now;});
                }
            }else throw std::runtime_error("Unknown fixture kind");
            actual={{"result",result}};
        }catch(const std::exception& error){actual={{"error",error.what()}};}
        compare(row.contains("error")?Json{{"error",row["error"]["message"]}}:Json{{"result",row["result"]}},actual,row["id"]);
    }
    // The copied frame remains valid after overwrite; next-frame filters stale
    // slots independently of the fresh header, exactly like the old ABI reader.
    try {
        Frame frame{"reader-"+uuid(),1,now_ns()-2000000000,cv::Mat(4,8,CV_8UC3,cv::Scalar(2,3,4))};
        SharedFrames writer(frame);writer.publish(frame);SharedFrameReader a(writer.descriptor()),b(writer.descriptor());
        frame.sequence=2;frame.timestamp_ns=now_ns();writer.publish(frame);
        auto first=a.read(true,250);if(!first.frame||first.frame->sequence!=2)throw std::runtime_error("Stale slot selected");
        auto other=b.read(true,250);if(!other.frame||other.frame->sequence!=2)throw std::runtime_error("Reader cursors were shared");
        if(a.read(true,250).frame)throw std::runtime_error("Duplicate frame selected");
        frame.bgr.setTo(cv::Scalar(99,99,99));frame.sequence=12;frame.timestamp_ns=now_ns();writer.publish(frame);
        auto next=a.read(true,250);if(!next.frame||next.skipped!=9||first.frame->bgr.at<cv::Vec3b>(0,0)[0]!=2)throw std::runtime_error("Owned copy or skipped count mismatch");
        frame.timestamp_ns=now_ns()-2000000000;frame.sequence=13;writer.publish(frame);
        bool failed=false;try{a.read();}catch(const Error& error){failed=std::string(error.what())=="Video source stopped or frame is stale";}if(!failed)throw std::runtime_error("Stale writer accepted");
        std::stop_source stop;stop.request_stop();
        failed=false;try{recover_blink(Json::object(),{},{},stop.get_token());}catch(const Error& error){failed=error.code=="CANCELLED";}if(!failed)throw std::runtime_error("Cancellation ignored");
    }catch(const std::exception& error){++failures;std::cerr<<error.what()<<"\n";}
    std::cout<<fixture["cases"].size()<<" frozen blink cases, shared-frame and cancellation checks; "<<failures<<" failures\n";
    return failures?1:0;
}

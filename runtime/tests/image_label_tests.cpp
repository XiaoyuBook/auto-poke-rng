#include "image_labels.hpp"
#include <opencv2/imgcodecs.hpp>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <wincrypt.h>

int main(int argc,char** argv) {
    using namespace poke;
    if(argc!=2)return 2;
    const std::filesystem::path filename=argv[1];Json fixture;std::ifstream(filename)>>fixture;
    int failures=0;
    auto asset=[&](const Json& data){
        const auto path=filename.parent_path()/fixture["assets"][data.at("imageAsset").get<std::string>()]["file"].get<std::string>();
        std::ifstream stream(path,std::ios::binary);return std::vector<uint8_t>(std::istreambuf_iterator<char>(stream),{});
    };
    auto compare=[&](const Json& expected,const Json& actual,const std::string& id){if(expected!=actual){++failures;std::cerr<<id<<"\nexpected "<<expected.dump()<<"\nactual   "<<actual.dump()<<"\n";}};
    for(const auto& row:fixture["cases"]) {
        if(!row.contains("script"))continue;
        const auto& params=row["params"];const auto& data=params["label"];
        auto image=cv::imdecode(asset(params),cv::IMREAD_COLOR);const auto original=image.clone();
        auto rect=[&](const char* key)->LabelRect {const auto& r=data[key];return {r["x"],r["y"],r["width"],r["height"]};};
        std::string encoded;
        if(data.contains("imageBase64"))encoded=data["imageBase64"];
        else {const auto bytes=asset(data);DWORD size=0;CryptBinaryToStringA(bytes.data(),DWORD(bytes.size()),CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF,nullptr,&size);encoded.resize(size);CryptBinaryToStringA(bytes.data(),DWORD(bytes.size()),CRYPT_STRING_BASE64|CRYPT_STRING_NOCRLF,encoded.data(),&size);encoded.resize(size);}
        ImageLabel label{"preview",encoded,data["searchMethod"],rect("range"),rect("target")};
        Json preflight,actual,trace=Json::array();
        try {label.preflight(image);preflight={{"ok",true}};}catch(const std::exception& error){preflight={{"error",error.what()}};}
        try {
            auto result=label.search(image,[&](const cv::Mat& crop){
                const auto a=crop.at<cv::Vec3b>(0,0),b=crop.at<cv::Vec3b>(crop.rows-1,crop.cols-1);
                trace.push_back({{"width",crop.cols},{"height",crop.rows},{"first",{a[0],a[1],a[2]}},{"last",{b[0],b[1],b[2]}}});return std::pair<std::string,double>{"　固执🙂  ",.91};
            });
            actual["result"]={{"label_name",result.label_name},{"score",result.score},{"location",{result.location.x,result.location.y}},{"range_rect",result.range_rect},
                              {"match_rect",result.match_rect},{"recognized_text",result.recognized_text?Json(*result.recognized_text):Json(nullptr)},{"script_value",result.script_value()}};
        }catch(const std::exception& error){actual={{"error",error.what()}};}
        compare(row["preflight"],preflight,row["id"].get<std::string>()+"/preflight");
        compare(row["script"],actual,row["id"].get<std::string>()+"/script");
        compare(row["ocr_trace"],trace,row["id"].get<std::string>()+"/ocr-trace");
        if(cv::norm(image,original,cv::NORM_INF)!=0){++failures;std::cerr<<"Input frame was modified\n";}
    }
    for(const auto& row:fixture["strings"])compare(row["result"],string_match_simple(row["left"],row["right"]),row.dump());
    std::cout<<fixture["cases"].size()<<" image cases + "<<fixture["strings"].size()<<" strings; "<<failures<<" failures\n";
    return failures?1:0;
}

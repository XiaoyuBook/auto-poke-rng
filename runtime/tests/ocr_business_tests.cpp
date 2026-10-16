#include "ocr.hpp"
#include <fstream>
#include <iostream>

int main(int argc,char** argv) {
    using namespace poke;
    if(argc!=2)return 2;
    Json fixture;std::ifstream(argv[1])>>fixture;
    cv::Mat image(240,320,CV_8UC3);for(int y=0;y<image.rows;++y)for(int x=0;x<image.cols;++x)image.at<cv::Vec3b>(y,x)={uint8_t(x%256),uint8_t(y%256),uint8_t((x+y)%256)};
    int failures=0;
    for(const auto& row:fixture.at("cases")) {
        Json trace=Json::array(),actual;
        OcrProvider provider=[&](const cv::Mat& crop) {
            const auto first=crop.at<cv::Vec3b>(0,0),last=crop.at<cv::Vec3b>(crop.rows-1,crop.cols-1);const auto index=trace.size();
            trace.push_back({{"width",crop.cols},{"height",crop.rows},{"first",{first[0],first[1],first[2]}},{"last",{last[0],last[1],last[2]}}});
            OcrLines lines;if(index>=row["outputs"].size())return lines;
            for(const auto& value:row["outputs"][index]) {
                OcrLine line;line.text=value["text"];line.confidence=value["confidence"];
                for(size_t i=0;i<4;++i)line.box[i]={value["box"][i][0].get<double>(),value["box"][i][1].get<double>()};lines.push_back(line);
            }
            return lines;
        };
        try {actual["result"]=inspect_ocr_business(image,row["params"],provider);}
        catch(const std::exception& error){actual["error"]=error.what();}
        Json expected=row.contains("result")?Json{{"result",row["result"]}}:Json{{"error",row["error"]["message"]}};
        actual["trace"]=trace;expected["trace"]=row["trace"];
        if(actual!=expected){++failures;std::cerr<<row["id"]<<"\nexpected "<<expected.dump()<<"\nactual   "<<actual.dump()<<"\n";}
    }
    std::cout<<fixture["cases"].size()<<" frozen OCR business cases; "<<failures<<" failures\n";
    size_t calls=0;
    const auto partial=inspect_ocr_business(image,{{"operation","fields"},{"fields",{"hp","attack","defense"}},
        {"regions",{{"hp",{0,0,20,10}},{"attack",{0,10,20,10}},{"defense",{0,20,20,10}}}}},[&](const cv::Mat&)->OcrLines {
        if(++calls==2)throw Error("OCR_RUNTIME","fixture failure");return {};
    });
    if(calls!=2||partial.at("results")!=Json::array({{{"field","hp"},{"text",""}}})||partial.at("error").at("message")!="fixture failure") {
        ++failures;std::cerr<<"Multi-region inference must preserve order and stop at the first error\n";
    }
    return failures?1:0;
}

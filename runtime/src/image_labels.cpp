// Compatibility adapter for the frozen EasyCon .IL format. Image operators are
// OpenCV 4.12; the nonstandard score mappings and legacy enum behavior are kept.
#include "image_labels.hpp"
#include "image_label_assets.hpp"
#include "ecs_text.hpp"
#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <wincrypt.h>
#include <algorithm>
#include <cmath>
#include <list>
#include <numeric>

namespace poke {
namespace {
[[noreturn]] void invalid(const std::string& message) { throw Error("IMAGE_LABEL_ERROR",message); }
std::string rect_text(const LabelRect& r) {
    return "("+std::to_string(r[0])+", "+std::to_string(r[1])+", "+std::to_string(r[2])+", "+std::to_string(r[3])+")";
}
cv::Rect validate_rect(const LabelRect& r,const cv::Mat& frame,const char* field) {
    if(r[2]<=0||r[3]<=0)invalid(std::string(field)+" width and height must be positive");
    // Subtraction avoids overflowing coordinates supplied by an old .IL file.
    if(r[0]<0||r[1]<0||r[2]>frame.cols||r[3]>frame.rows||r[0]>frame.cols-r[2]||r[1]>frame.rows-r[3])
        invalid(std::string(field)+" "+rect_text(r)+" is outside frame "+std::to_string(frame.cols)+"x"+std::to_string(frame.rows));
    return {int(r[0]),int(r[1]),int(r[2]),int(r[3])};
}
std::vector<uint8_t> decode_base64(const std::string& text,const std::string& message) {
    // Windows' official decoder supplies the binary conversion; validation
    // retains Python's strict base64 boundary rather than accepting whitespace.
    const auto padding=text.find('=');const auto end=padding==std::string::npos?text.size():padding;
    bool valid=text.size()%4==0&&text.size()<=16*1024*1024;
    for(size_t i=0;i<end;++i){const auto c=text[i];valid=valid&&((c>='A'&&c<='Z')||(c>='a'&&c<='z')||(c>='0'&&c<='9')||c=='+'||c=='/');}
    if(padding!=std::string::npos){valid=valid&&text.size()-padding<=2;for(size_t i=padding;i<text.size();++i)valid=valid&&text[i]=='=';}
    DWORD length=0;if(!valid||!CryptStringToBinaryA(text.data(),DWORD(text.size()),CRYPT_STRING_BASE64,nullptr,&length,nullptr,nullptr))invalid(message);
    std::vector<uint8_t> bytes(length);
    if(length&&!CryptStringToBinaryA(text.data(),DWORD(text.size()),CRYPT_STRING_BASE64,bytes.data(),&length,nullptr,nullptr))invalid(message);
    return bytes;
}
cv::Mat edge_detect(const cv::Mat& image,int method);
struct Template {
    cv::Mat image, alpha;
    std::array<cv::Mat,2> edges;
    size_t bytes() const {size_t total=image.total()*image.elemSize()+alpha.total()*alpha.elemSize();for(const auto& edge:edges)total+=edge.total()*edge.elemSize();return total;}
    void prepare(int method) {if((method==11||method==12)&&edges[method-11].empty())edges[method-11]=edge_detect(image,method);}
};
Template decode_template(const std::string& encoded,const std::string& name,int method=0) {
    struct Entry {std::string encoded,name;Template value;};
    static std::mutex mutex;static std::list<Entry> cache;static size_t bytes=0;
    std::lock_guard lock(mutex);
    const auto trim=[&]{while(cache.size()>128||bytes>64*1024*1024){bytes-=cache.back().value.bytes();cache.pop_back();}};
    const auto found=std::find_if(cache.begin(),cache.end(),[&](const Entry& entry){return entry.encoded==encoded&&entry.name==name;});
    if(found!=cache.end()){
        const auto before=found->value.bytes();found->value.prepare(method);bytes+=found->value.bytes()-before;
        cache.splice(cache.begin(),cache,found);auto value=cache.front().value;trim();return value;
    }
    const auto quoted_name=ecs::repr(Json(name));
    auto decoded=decode_base64(encoded,"Image label "+quoted_name+" has invalid base64 data");
    cv::Mat image;if(!decoded.empty())image=cv::imdecode(decoded,cv::IMREAD_UNCHANGED);
    if(image.empty())invalid("Image label "+quoted_name+" contains an invalid image");
    Template value;
    if(image.channels()==1)cv::cvtColor(image,value.image,cv::COLOR_GRAY2BGR);
    else if(image.channels()==3)value.image=image;
    else if(image.channels()==4){cv::cvtColor(image,value.image,cv::COLOR_BGRA2BGR);cv::extractChannel(image,value.alpha,3);}
    else invalid("Image label "+quoted_name+" has unsupported channels");
    value.prepare(method);cache.push_front({encoded,name,value});bytes+=value.bytes();trim();return value;
}
cv::Mat edge_detect(const cv::Mat& image,int method) {
    cv::Mat gray,result;cv::cvtColor(image,gray,cv::COLOR_BGR2GRAY);
    if(method==11) {
        cv::Mat gx,gy,combined;cv::Sobel(gray,gx,CV_16S,1,0,-1);cv::Sobel(gray,gy,CV_16S,0,1,-1);
        cv::addWeighted(gx,.5,gy,.5,0,combined);combined.convertTo(result,CV_8U);
    }else {
        cv::Mat blurred,laplacian,absolute;cv::GaussianBlur(gray,blurred,{5,5},1.5);
        cv::Laplacian(blurred,laplacian,CV_16S,3);cv::convertScaleAbs(laplacian,absolute);
        cv::threshold(absolute,result,30,255,cv::THRESH_BINARY);
    }
    return result;
}
std::u32string codepoints(const std::string& text) {
    const auto ws=wide(text);std::u32string result;
    for(size_t i=0;i<ws.size();++i){char32_t c=ws[i];if(c>=0xd800&&c<=0xdbff&&i+1<ws.size()&&ws[i+1]>=0xdc00&&ws[i+1]<=0xdfff)c=0x10000+((c-0xd800)<<10)+(ws[++i]-0xdc00);result+=c;}
    return result;
}
std::string strip(const std::string& text) {
    auto value=wide(text);
    const auto space=[](wchar_t c){return (c>=9&&c<=13)||(c>=0x1c&&c<=0x20)||c==0x85||c==0xa0||c==0x1680||(c>=0x2000&&c<=0x200a)||c==0x2028||c==0x2029||c==0x202f||c==0x205f||c==0x3000;};
    size_t begin=0,end=value.size();while(begin<end&&space(value[begin]))++begin;while(end>begin&&space(value[end-1]))--end;return utf8(value.substr(begin,end-begin));
}
ImageLabel preview_label(const Json& data) {
    const int method=data.at("searchMethod").get<int>();
    if(!((method>=0&&method<=9)||(method>=11&&method<=14)||method==107))
        throw Error("INVALID_ARGUMENT",std::to_string(method)+" is not a valid SearchMethod");
    auto rect=[&](const char* key)->LabelRect{const auto& r=data.at(key);return {r.at("x").get<int64_t>(),r.at("y").get<int64_t>(),r.at("width").get<int64_t>(),r.at("height").get<int64_t>()};};
    return {"preview",data.at("imageBase64").get<std::string>(),method,rect("range"),rect("target")};
}
cv::Mat preview_frame(const Json& params) {
    auto bytes=decode_base64(params.at("imageBase64").get<std::string>(),"Only base64 data is allowed");
    cv::Mat image;if(!bytes.empty())image=cv::imdecode(bytes,cv::IMREAD_COLOR);
    if(image.empty())throw Error("INVALID_ARGUMENT","测试画面无效");return image;
}
}
double ImageSearchResult::script_value() const {return std::ceil(score);}
double string_match_simple(const std::string& left,const std::string& right) {
    if(left==right)return 1.0;if(left.empty()||right.empty())return 0.0;
    const auto a=codepoints(left),b=codepoints(right);std::vector<size_t> previous(b.size()+1),current(b.size()+1);
    std::iota(previous.begin(),previous.end(),0);
    for(size_t i=0;i<a.size();++i){current[0]=i+1;for(size_t j=0;j<b.size();++j)current[j+1]=std::min({previous[j+1]+1,current[j]+1,previous[j]+size_t(a[i]!=b[j])});previous.swap(current);}
    return std::max(0.0,1.0-double(previous.back())/double(std::max(a.size(),b.size())));
}
void ImageLabel::preflight(const cv::Mat& frame) const {
    validate_rect(range_rect,frame,"Range");validate_rect(target_rect,frame,"Target");
    if(method==107)return;
    const auto value=decode_template(image_base64,name);
    if(value.image.rows>range_rect[3]||value.image.cols>range_rect[2])invalid("Search image is smaller than the EasyCon template: "+name);
    if(method==14&&value.alpha.empty())invalid("EasyCon method 14 requires an alpha mask: "+name);
}
ImageSearchResult ImageLabel::search(const cv::Mat& frame,const LabelOcrReader& ocr) const {
    if(frame.type()!=CV_8UC3)invalid("EasyCon image search requires a uint8 BGR frame");
    if(target_rect[2]>range_rect[2]||target_rect[3]>range_rect[3])invalid("EasyCon target image is larger than its search range");
    if(method==107) {
        const auto crop=frame(validate_rect(target_rect,frame,"Target")).clone();
        if(!ocr)invalid("OCR reader is unavailable");const auto [recognized,confidence]=ocr(crop);const auto text=strip(recognized);
        return {name,string_match_simple(text,image_base64)*confidence*100.0,{int(target_rect[0]-range_rect[0]),int(target_rect[1]-range_rect[1])},range_rect,target_rect,text};
    }
    auto search_image=frame(validate_rect(range_rect,frame,"Range"));
    const auto value=decode_template(image_base64,name,method);auto pattern=value.image;
    cv::Point location(-1,-1);double fraction=0;
    if(method==14||method<=5||method==11||method==12) {
        if(method==14&&value.alpha.empty())invalid("EasyCon method 14 requires an alpha mask");
        if(pattern.rows>search_image.rows||pattern.cols>search_image.cols)invalid("Search image is smaller than the EasyCon template");
        if(method==11||method==12){search_image=edge_detect(search_image,method);pattern=value.edges[method-11];}
        cv::Mat result;
        const int cv_method=method==14?cv::TM_SQDIFF_NORMED:method>5?cv::TM_CCOEFF_NORMED:method;
        cv::matchTemplate(search_image,pattern,result,cv_method,method==14?value.alpha:cv::Mat());
        if(method==14)for(int y=0;y<result.rows;++y)for(int x=0;x<result.cols;++x){auto& v=result.at<float>(y,x);v=std::isfinite(v)?std::clamp(v,0.0f,1.0f):1.0f;}
        double minimum,maximum;cv::Point min_location,max_location;cv::minMaxLoc(result,&minimum,&maximum,&min_location,&max_location);
        if(method==0||method==1||method==14){location=min_location;fraction=1.0-minimum;}
        else {location=max_location;fraction=method==2||method==3?maximum:(maximum+1.0)/2.0;}
    }
    return {name,fraction*100.0,location,range_rect,{range_rect[0]+location.x,range_rect[1]+location.y,pattern.cols,pattern.rows},std::nullopt};
}
Json preview_image_label(const Json& params) {
    auto frame=preview_frame(params);auto label=preview_label(params.at("label"));
    if(label.method==107)throw Error("INVALID_ARGUMENT","OCR 标签请使用 OCR 服务");
    const auto result=label.search(frame);const auto& r=result.match_rect;
    return {{"score",result.score},{"scriptValue",result.script_value()},{"matched",result.script_value()>=params["label"].at("threshold").get<double>()},
            {"unit",label.method==0||label.method==2||label.method==4?"score":"percent"},{"x",r[0]},{"y",r[1]},{"width",r[2]},{"height",r[3]}};
}
Json image_label_command(const std::string& method,const Json& params) {
    if(method=="image.load_labels")return inspect_image_label_collection(params,preview_frame(params));
    if(method=="image.preview")return preview_image_label(params);
    if(method=="image.preflight"){auto frame=preview_frame(params);auto label=preview_label(params.at("label"));label.preflight(frame);return Json::object();}
    throw Error("UNKNOWN_METHOD","Unknown image method: "+method);
}
}

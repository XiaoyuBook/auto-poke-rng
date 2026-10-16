// Copyright (c) 2020 PaddlePaddle Authors. RapidOCR adapters by SWHL/RapidAI.
// Compatibility port of RapidOCR 3.9.2 (Apache-2.0); modified for this runtime.
// Image operations remain OpenCV; polygon offsetting is unchanged Clipper 6.4.2;
// inference uses Microsoft's official ONNX Runtime C++ API. See THIRD_PARTY.md.
#include "ocr.hpp"
#include "shared_image.hpp"
#include "fingerprint.hpp"
#include "ecs_text.hpp"
#define ORT_API_MANUAL_INIT
#include <onnxruntime_cxx_api.h>
#include <clipper.hpp>
#include <opencv2/imgproc.hpp>
#include <opencv2/imgcodecs.hpp>
#include <algorithm>
#include <fstream>
#include <cmath>
#include <numeric>
#include <sstream>
#include <wincrypt.h>

namespace poke {
namespace {
using Box = std::array<cv::Point2f,4>;
const std::array<const wchar_t*,3> models{L"PP-OCRv6_det_small.onnx", L"PP-OCRv6_rec_small.onnx", L"ch_ppocr_mobile_v2.0_cls_mobile.onnx"};

std::filesystem::path model_root(std::filesystem::path requested) {
    if(requested.empty()) {
        const DWORD count=GetEnvironmentVariableW(L"AUTO_POKE_OCR_MODELS",nullptr,0);
        if(count) {std::wstring value(count,L'\0');GetEnvironmentVariableW(L"AUTO_POKE_OCR_MODELS",value.data(),count);value.resize(count-1);requested=value;}
        else {std::wstring exe(32768,L'\0');exe.resize(GetModuleFileNameW(nullptr,exe.data(),DWORD(exe.size())));requested=std::filesystem::path(exe).parent_path()/L"ocr-models";}
    }
    for(const auto* name:models) if(!std::filesystem::is_regular_file(requested/name))
        throw Error("OCR_RUNTIME","缺少 PP-OCRv6 small 模型，请运行 npm run setup:runtime（需要 PP-OCRv6_det_small.onnx, PP-OCRv6_rec_small.onnx, ch_ppocr_mobile_v2.0_cls_mobile.onnx）");
    return requested;
}

// Python/NumPy use ties-to-even, not C++ round's ties-away-from-zero.
int round_even(double value) {return static_cast<int>(std::nearbyint(value));}
double decimal5(double value) {return std::nearbyint(value*100000.0)/100000.0;}
bool whitespace(wchar_t c) {
    return (c>=9&&c<=13)||(c>=0x1c&&c<=0x20)||c==0x85||c==0xa0||c==0x1680||
        (c>=0x2000&&c<=0x200a)||c==0x2028||c==0x2029||c==0x202f||c==0x205f||c==0x3000;
}
bool nonblank(const std::string& value) {const auto s=wide(value);return std::any_of(s.begin(),s.end(),[](wchar_t c){return !whitespace(c);});}
void validate_language(const Json& language) {
    const auto original=language.is_null()?std::string():language.get<std::string>();
    auto w=wide(original);while(!w.empty()&&whitespace(w.front()))w.erase(w.begin());while(!w.empty()&&whitespace(w.back()))w.pop_back();
    auto normalized=utf8(w);std::transform(normalized.begin(),normalized.end(),normalized.begin(),[](unsigned char c){return c<128?char(std::tolower(c)):char(c);});
    static const std::array<std::string,12> allowed{"","zh","zh-hans","zh-hant","chi_sim","chi_tra","en","eng","frlg_battle","frlg_en_all","ja","jpn"};
    if(std::find(allowed.begin(),allowed.end(),normalized)==allowed.end())
        throw Error("OCR_RUNTIME","OCR 不支持语言 '"+original+"'，可用值：chi_sim, chi_tra, en, eng, frlg_battle, frlg_en_all, ja, jpn, zh, zh-hans, zh-hant");
}

struct Inference {
    Ort::Session session{nullptr};
    std::string input,output;
    Inference(Ort::Env& env,const std::filesystem::path& path,const Ort::SessionOptions& options):session(env,path.c_str(),options) {
        Ort::AllocatorWithDefaultOptions allocator;
        input=session.GetInputNameAllocated(0,allocator).get();output=session.GetOutputNameAllocated(0,allocator).get();
    }
    Ort::Value run(std::vector<float>& values,const std::array<int64_t,4>& shape) {
        const auto memory=Ort::MemoryInfo::CreateCpu(OrtArenaAllocator,OrtMemTypeDefault);
        auto tensor=Ort::Value::CreateTensor<float>(memory,values.data(),values.size(),shape.data(),shape.size());
        const char* in=input.c_str();const char* out=output.c_str();
        auto result=session.Run(Ort::RunOptions{nullptr},&in,&tensor,1,&out,1);
        return std::move(result.front());
    }
};

Box mini_box(const cv::RotatedRect& rectangle) {
    Box points;rectangle.points(points.data());
    std::stable_sort(points.begin(),points.end(),[](auto a,auto b){return a.x<b.x;});
    const int a=points[1].y>points[0].y?0:1,b=points[3].y>points[2].y?2:3;
    return {points[a],points[b],points[5-b],points[1-a]};
}
float short_side(const cv::RotatedRect& rectangle) {return std::min(rectangle.size.width,rectangle.size.height);}
Box clockwise(Box box) {
    std::stable_sort(box.begin(),box.end(),[](auto a,auto b){return a.x<b.x;});
    if(box[0].y>box[1].y)std::swap(box[0],box[1]);
    if(box[2].y>box[3].y)std::swap(box[2],box[3]);
    return {box[0],box[2],box[3],box[1]};
}
double box_score(const cv::Mat& pred,const Box& box) {
    float xmin=box[0].x,xmax=xmin,ymin=box[0].y,ymax=ymin;
    for(auto p:box){xmin=std::min(xmin,p.x);xmax=std::max(xmax,p.x);ymin=std::min(ymin,p.y);ymax=std::max(ymax,p.y);}
    const int left=std::clamp(int(std::floor(xmin)),0,pred.cols-1),right=std::clamp(int(std::ceil(xmax)),0,pred.cols-1);
    const int top=std::clamp(int(std::floor(ymin)),0,pred.rows-1),bottom=std::clamp(int(std::ceil(ymax)),0,pred.rows-1);
    cv::Mat mask=cv::Mat::zeros(bottom-top+1,right-left+1,CV_8UC1);
    std::vector<cv::Point> polygon;for(auto p:box)polygon.emplace_back(int(p.x-left),int(p.y-top));
    cv::fillPoly(mask,std::vector<std::vector<cv::Point>>{polygon},cv::Scalar(1));
    return cv::mean(pred(cv::Rect(left,top,mask.cols,mask.rows)),mask)[0];
}
cv::RotatedRect unclip(const Box& box) {
    const std::vector<cv::Point2f> polygon(box.begin(),box.end());
    double perimeter=0;for(size_t i=0;i<4;++i)perimeter+=std::hypot(double(box[i].x)-box[(i+1)%4].x,double(box[i].y)-box[(i+1)%4].y);
    const double distance=cv::contourArea(polygon)*1.4/perimeter;
    ClipperLib::Path path;for(auto p:box)path.emplace_back(static_cast<ClipperLib::cInt>(p.x),static_cast<ClipperLib::cInt>(p.y));
    ClipperLib::ClipperOffset offset;offset.AddPath(path,ClipperLib::jtRound,ClipperLib::etClosedPolygon);
    ClipperLib::Paths expanded;offset.Execute(expanded,distance);
    std::vector<cv::Point> points;for(const auto& part:expanded)for(auto p:part)points.emplace_back(int(p.X),int(p.Y));
    return cv::minAreaRect(points);
}

float norm32(cv::Point2f a,cv::Point2f b) {const auto delta=a-b;return std::sqrt(delta.x*delta.x+delta.y*delta.y);}
cv::Mat crop_text(const cv::Mat& image,const Box& box) {
    const int width=int(std::max(norm32(box[0],box[1]),norm32(box[2],box[3])));
    const int height=int(std::max(norm32(box[0],box[3]),norm32(box[1],box[2])));
    const Box target{cv::Point2f(0,0),cv::Point2f(float(width),0),cv::Point2f(float(width),float(height)),cv::Point2f(0,float(height))};
    const cv::Mat matrix=cv::getPerspectiveTransform(box.data(),target.data());
    cv::Mat crop;cv::warpPerspective(image,crop,matrix,{width,height},cv::INTER_CUBIC,cv::BORDER_REPLICATE);
    if(double(height)/width>=1.5)cv::rotate(crop,crop,cv::ROTATE_90_COUNTERCLOCKWISE);
    return crop;
}

struct Preprocessed {cv::Mat image;double ratio_h=1,ratio_w=1;int padding=0;};
Preprocessed preprocess(const cv::Mat& original) {
    Preprocessed result{original};
    const auto resize=[&](double ratio) {
        const int h=result.image.rows,w=result.image.cols;
        const int rh=round_even(int(h*ratio)/32.0)*32,rw=round_even(int(w*ratio)/32.0)*32;
        if(rh<=0||rw<=0)throw Error("OCR_RUNTIME","OCR 执行失败: ");
        cv::resize(result.image,result.image,{rw,rh});result.ratio_h=double(h)/rh;result.ratio_w=double(w)/rw;
    };
    if(std::max(result.image.rows,result.image.cols)>2000)resize(2000.0/std::max(result.image.rows,result.image.cols));
    if(std::min(result.image.rows,result.image.cols)<30)resize(30.0/std::min(result.image.rows,result.image.cols));
    const int h=result.image.rows,w=result.image.cols;
    if(h<=30||double(w)/h>8) {
        const int new_h=std::max(int(w/8.0),30)*2;result.padding=int(std::abs(new_h-h)/2.0);
        cv::copyMakeBorder(result.image,result.image,result.padding,result.padding,0,0,cv::BORDER_CONSTANT,cv::Scalar());
    }
    return result;
}
}

struct OcrReader::Impl {
    Ort::Env env{ORT_LOGGING_LEVEL_ERROR,"auto-poke-ocr"};
    Ort::SessionOptions options;
    std::unique_ptr<Inference> detector,recognizer,classifier;
    std::vector<std::string> characters;
    explicit Impl(const std::filesystem::path& root) {
        options.SetIntraOpNumThreads(2);options.SetInterOpNumThreads(1);options.SetGraphOptimizationLevel(ORT_ENABLE_ALL);
        options.DisableCpuMemArena();options.SetLogSeverityLevel(4);
        detector=std::make_unique<Inference>(env,root/models[0],options);
        recognizer=std::make_unique<Inference>(env,root/models[1],options);
        // Preserve initialization/validation, but do not run classification.
        classifier=std::make_unique<Inference>(env,root/models[2],options);
        Ort::AllocatorWithDefaultOptions allocator;
        auto metadata=recognizer->session.GetModelMetadata().LookupCustomMetadataMapAllocated("character",allocator);
        if(!metadata)throw Error("OCR_RUNTIME","PP-OCRv6 small 识别模型缺少 character 元数据");
        characters.push_back("blank");
        std::istringstream stream(metadata.get());std::string value;
        while(std::getline(stream,value)) {if(!value.empty()&&value.back()=='\r')value.pop_back();characters.push_back(value);}
        characters.push_back(" ");
    }
    std::vector<Box> detect(const cv::Mat& image) {
        const int max_side=std::max(image.rows,image.cols),limit=max_side<960?960:max_side<1500?1500:2000;
        const double ratio=max_side>limit?double(limit)/max_side:1;
        const int height=round_even(int(image.rows*ratio)/32.0)*32,width=round_even(int(image.cols*ratio)/32.0)*32;
        if(height<=0||width<=0)return {};
        cv::Mat resized;cv::resize(image,resized,{width,height});
        const size_t area=size_t(width)*height;std::vector<float> input(area*3);
        constexpr std::array<double,3> mean{.485,.456,.406},deviation{.229,.224,.225};
        for(int y=0;y<height;++y)for(int x=0;x<width;++x)for(int c=0;c<3;++c) {
            const float scaled=resized.at<cv::Vec3b>(y,x)[c]*(1.0f/255.0f);
            input[size_t(c)*area+size_t(y)*width+x]=float((double(scaled)-mean[c])/deviation[c]);
        }
        auto output=detector->run(input,{1,3,height,width});const auto shape=output.GetTensorTypeAndShapeInfo().GetShape();
        if(shape.size()!=4||shape[0]!=1||shape[1]!=1)throw Error("OCR_RUNTIME","OCR 检测模型输出尺寸无效");
        cv::Mat pred(int(shape[2]),int(shape[3]),CV_32F,output.GetTensorMutableData<float>()),mask;
        cv::compare(pred,.2f,mask,cv::CMP_GT);cv::dilate(mask,mask,cv::Mat::ones(2,2,CV_8UC1));
        std::vector<std::vector<cv::Point>> contours;cv::findContours(mask,contours,cv::RETR_LIST,cv::CHAIN_APPROX_SIMPLE);
        std::vector<Box> boxes;
        for(size_t i=0;i<std::min(size_t(3000),contours.size());++i) {
            auto rectangle=cv::minAreaRect(contours[i]);if(short_side(rectangle)<3)continue;
            auto box=mini_box(rectangle);if(box_score(pred,box)<.45)continue;
            rectangle=unclip(box);if(short_side(rectangle)<5)continue;
            box=mini_box(rectangle);
            for(auto& p:box) {
                p.x=float(std::clamp(round_even(p.x/float(pred.cols)*float(image.cols)),0,image.cols));
                p.y=float(std::clamp(round_even(p.y/float(pred.rows)*float(image.rows)),0,image.rows));
            }
            box=clockwise(box);
            for(auto& p:box){p.x=std::clamp(p.x,0.f,float(image.cols-1));p.y=std::clamp(p.y,0.f,float(image.rows-1));}
            if(int(norm32(box[0],box[1]))<=3||int(norm32(box[0],box[3]))<=3)continue;
            boxes.push_back(box);
        }
        std::stable_sort(boxes.begin(),boxes.end(),[](const Box& a,const Box& b){return a[0].y<b[0].y;});
        for(size_t start=0;start<boxes.size();) {
            size_t end=start+1;while(end<boxes.size()&&boxes[end][0].y-boxes[end-1][0].y<10)++end;
            std::stable_sort(boxes.begin()+start,boxes.begin()+end,[](const Box& a,const Box& b){return a[0].x<b[0].x;});start=end;
        }
        return boxes;
    }
    void recognize(const std::vector<cv::Mat>& crops,OcrLines& lines) {
        std::vector<size_t> order(crops.size());std::iota(order.begin(),order.end(),0);
        const auto ratio=[&](size_t i){return double(crops[i].cols)/crops[i].rows;};
        std::stable_sort(order.begin(),order.end(),[&](auto a,auto b){return ratio(a)<ratio(b);});
        for(size_t begin=0;begin<order.size();begin+=6) {
            const size_t count=std::min(size_t(6),order.size()-begin);
            double max_ratio=320.0/48;for(size_t j=0;j<count;++j)max_ratio=std::max(max_ratio,ratio(order[begin+j]));
            const int width=int(48*max_ratio);const size_t area=size_t(width)*48;
            std::vector<float> input(count*3*area,0);
            for(size_t j=0;j<count;++j) {
                const auto& crop=crops[order[begin+j]];const int resized_width=std::min(width,int(std::ceil(48*double(crop.cols)/crop.rows)));
                cv::Mat resized;cv::resize(crop,resized,{resized_width,48});
                for(int y=0;y<48;++y)for(int x=0;x<resized_width;++x)for(int c=0;c<3;++c) {
                    float value=resized.at<cv::Vec3b>(y,x)[c]/255.f;value-=.5f;value/=.5f;
                    input[(j*3+c)*area+size_t(y)*width+x]=value;
                }
            }
            auto output=recognizer->run(input,{int64_t(count),3,48,width});const auto shape=output.GetTensorTypeAndShapeInfo().GetShape();
            if(shape.size()!=3||shape[0]!=int64_t(count)||shape[2]!=int64_t(characters.size()))throw Error("OCR_RUNTIME","OCR 识别模型输出或字符表尺寸无效");
            const auto* values=output.GetTensorData<float>();const size_t steps=size_t(shape[1]),classes=size_t(shape[2]);
            for(size_t j=0;j<count;++j) {
                auto& line=lines[order[begin+j]];size_t previous=classes;double total=0;size_t accepted=0;
                for(size_t k=0;k<steps;++k) {
                    const float* probabilities=values+(j*steps+k)*classes;
                    const size_t index=size_t(std::max_element(probabilities,probabilities+classes)-probabilities);
                    if(index&&index!=previous){line.text+=characters[index];total+=decimal5(probabilities[index]);++accepted;}
                    previous=index;
                }
                line.confidence=accepted?decimal5(total/double(accepted)):0;
            }
        }
    }
};

OcrReader::OcrReader(std::filesystem::path root) {
    const auto resolved=model_root(std::move(root));
    root_=resolved;
    static std::once_flag initialized;
    std::call_once(initialized,[]{Ort::InitApi();});
    try {impl_=std::make_unique<Impl>(resolved);}catch(const Error&){throw;}catch(const std::exception& error){throw Error("OCR_RUNTIME",std::string("PP-OCRv6 small 初始化失败: ")+error.what());}
}
OcrReader::~OcrReader()=default;
Json OcrReader::model_files() const {
    std::vector<std::filesystem::path> paths;
    for (const auto& entry : std::filesystem::directory_iterator(root_)) {
        auto extension = entry.path().extension().wstring();
        std::transform(extension.begin(), extension.end(), extension.begin(), towlower);
        if (entry.is_regular_file() && extension == L".onnx") paths.push_back(entry.path());
    }
    std::sort(paths.begin(), paths.end(), [](const auto& a, const auto& b) {
        return ecs::lower(ecs::codepoints(utf8(a.wstring()))) < ecs::lower(ecs::codepoints(utf8(b.wstring())));
    });
    Json files = Json::array();
    for (const auto& path : paths) {
        std::ifstream input(path, std::ios::binary);
        if (!input) throw Error("OCR_RUNTIME", "Cannot fingerprint OCR model");
        files.push_back({{"name", utf8(path.filename().wstring())}, {"sha256", sha256(input)}});
    }
    return files;
}
OcrLines OcrReader::rows(const cv::Mat& image) {
    if(image.type()!=CV_8UC3||image.empty())throw Error("OCR_RUNTIME","OCR 需要 uint8 BGR 图像");
    try {
        auto prepared=preprocess(image);auto boxes=impl_->detect(prepared.image);
        OcrLines lines;std::vector<cv::Mat> crops;
        for(const auto& box:boxes){OcrLine line;std::copy(box.begin(),box.end(),line.box.begin());lines.push_back(std::move(line));crops.push_back(crop_text(prepared.image,box));}
        impl_->recognize(crops,lines);
        for(auto& line:lines)for(auto& p:line.box) {
            p.x=std::clamp(float(p.x)*float(prepared.ratio_w),0.f,float(image.cols));
            p.y=std::clamp((float(p.y)-float(prepared.padding))*float(prepared.ratio_h),0.f,float(image.rows));
        }
        std::erase_if(lines,[](const auto& line){return line.confidence<.5||!nonblank(line.text);});return lines;
    }catch(const Error&){throw;}catch(const std::exception& error){throw Error("OCR_RUNTIME",std::string("OCR 执行失败: ")+error.what());}
}
Json OcrReader::read(const cv::Mat& image,const Json& language) {
    validate_language(language);cv::Mat source=image;
    if(image.rows<64)cv::resize(image,source,{},2,2,cv::INTER_CUBIC);
    auto result=rows(source);std::string text;double confidence=0;
    for(const auto& line:result){if(!text.empty())text+='\n';text+=line.text;confidence=confidence==0?line.confidence:std::min(confidence,line.confidence);}
    return {{"text",text},{"confidence",confidence}};
}
Json ocr_rows_json(const OcrLines& rows) {
    Json boxes=Json::array(),texts=Json::array(),scores=Json::array();
    for(const auto& line:rows){Json points=Json::array();for(auto p:line.box)points.push_back({p.x,p.y});boxes.push_back(points);texts.push_back(line.text);scores.push_back(line.confidence);}
    return {{"boxes",boxes},{"texts",texts},{"scores",scores}};
}
cv::Mat decode_ocr_image(const Json& params) {
    if(!params.contains("imageBase64")||!params["imageBase64"].is_string())throw Error("INVALID_ARGUMENT","OCR 请求无效");
    const auto& text=params["imageBase64"].get_ref<const std::string&>();
    if(text.size()>16*1024*1024)throw Error("INVALID_ARGUMENT","OCR 图像无效或过大。");
    // CryptStringToBinary is the native base64 decoder. Reject whitespace/junk,
    // as Python b64decode(validate=True) does, before calling the system API.
    const auto padding=text.find('=');const size_t end=padding==std::string::npos?text.size():padding;
    bool valid=text.size()%4==0;
    for(size_t i=0;i<end;++i){const auto c=text[i];valid=valid&&((c>='A'&&c<='Z')||(c>='a'&&c<='z')||(c>='0'&&c<='9')||c=='+'||c=='/');}
    if(padding!=std::string::npos){valid=valid&&text.size()-padding<=2;for(size_t i=padding;i<text.size();++i)valid=valid&&text[i]=='=';}
    DWORD length=0;if(!valid||!CryptStringToBinaryA(text.data(),DWORD(text.size()),CRYPT_STRING_BASE64,nullptr,&length,nullptr,nullptr))throw Error("INVALID_ARGUMENT","OCR 图像不是有效的 Base64");
    if(!length)throw Error("INVALID_ARGUMENT","OCR 图像无效");
    std::vector<uint8_t> bytes(length);if(!CryptStringToBinaryA(text.data(),DWORD(text.size()),CRYPT_STRING_BASE64,bytes.data(),&length,nullptr,nullptr))throw Error("INVALID_ARGUMENT","OCR 图像不是有效的 Base64");
    auto image=cv::imdecode(bytes,cv::IMREAD_COLOR);if(image.empty())throw Error("INVALID_ARGUMENT","OCR 图像无效");return image;
}
Json OcrService::command(const std::string& method,const Json& params) {
    if(method=="ocr.rows" || method=="ocr.inspect") {
        std::unique_ptr<SharedImage> snapshot;
        cv::Mat image;
        if(params.contains("sharedImage")) { snapshot=std::make_unique<SharedImage>(params.at("sharedImage")); image=snapshot->image(); }
        else image=decode_ocr_image(params);
        if(method=="ocr.rows")return ocr_rows_json(reader_.rows(image));
        return inspect_ocr_image(image,params,reader_);
    }
    throw Error("UNKNOWN_METHOD","Unknown OCR method: "+method);
}
}

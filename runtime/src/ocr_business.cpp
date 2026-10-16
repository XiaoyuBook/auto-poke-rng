// Project-specific adapter of the frozen auto-bdsp-rng OCR/ROI rules.
// Inference and all image operations live in OcrReader/OpenCV, not here.
#include "ocr.hpp"
#include "ocr_text_data.hpp"
#include <algorithm>
#include <cmath>
#include <optional>
#include <set>
#include <tuple>

namespace poke {
namespace {
using Region=std::array<int64_t,4>;
const std::array<std::string,6> stat_fields{"hp","attack","defense","sp_attack","sp_defense","speed"};
const std::array<std::string,6> stat_names{"HP","攻击","防御","特攻","特防","速度"};
const std::array<std::string,10> fields{"nature","characteristic","hp","attack","defense","sp_attack","sp_defense","speed","shiny_dialog","starter_battle"};

std::u32string codepoints(const std::string& text) {
    const auto ws=wide(text);std::u32string result;
    for(size_t i=0;i<ws.size();++i) {
        char32_t c=ws[i];
        if(c>=0xd800&&c<=0xdbff&&i+1<ws.size()&&ws[i+1]>=0xdc00&&ws[i+1]<=0xdfff)c=0x10000+((c-0xd800)<<10)+(ws[++i]-0xdc00);
        result.push_back(c);
    }
    return result;
}
std::string to_utf8(std::u32string_view text) {
    std::wstring result;for(auto c:text){if(c>0xffff){c-=0x10000;result+=wchar_t(0xd800+(c>>10));result+=wchar_t(0xdc00+(c&1023));}else result+=wchar_t(c);}return utf8(result);
}
bool alpha_numeric(char32_t c) {
    const auto it=std::lower_bound(std::begin(ocr_data::alphanumeric),std::end(ocr_data::alphanumeric),c,[](auto range,char32_t value){return range.second<value;});
    return it!=std::end(ocr_data::alphanumeric)&&c>=it->first;
}
std::u32string normalized(const std::string& text) {
    std::u32string result;for(auto c:codepoints(text)) {
        for(auto [from,to]:ocr_data::simplified)if(c==from){c=to;break;}
        if(alpha_numeric(c))result+=c;
    }
    return result;
}
void replace_all(std::u32string& value,std::u32string_view from) {size_t pos=0;while((pos=value.find(from,pos))!=std::u32string::npos)value.erase(pos,from.size());}
std::string clean_nature(const std::string& text) {
    auto value=normalized(text);replace_all(value,U"的性格");replace_all(value,U"性格");
    for(auto name:ocr_data::natures)if(value==name)return to_utf8(name);
    std::vector<std::u32string_view> names(std::begin(ocr_data::natures),std::end(ocr_data::natures));
    std::stable_sort(names.begin(),names.end(),[](auto a,auto b){return a.size()>b.size();});
    if(value.size()>=2)for(auto name:names)if(value.find(name)!=std::u32string::npos||name.find(value)!=std::u32string::npos)return to_utf8(name);
    return to_utf8(value);
}
bool whitespace(char32_t c) {return (c>=9&&c<=13)||(c>=0x1c&&c<=0x20)||c==0x85||c==0xa0||c==0x1680||(c>=0x2000&&c<=0x200a)||c==0x2028||c==0x2029||c==0x202f||c==0x205f||c==0x3000;}
std::string trim(const std::string& value) {
    auto s=codepoints(value);size_t first=0,last=s.size();while(first<last&&whitespace(s[first]))++first;while(last>first&&whitespace(s[last-1]))--last;
    return to_utf8(std::u32string_view(s).substr(first,last-first));
}
int decimal(char32_t c) {for(auto zero:ocr_data::decimal_zero)if(c>=zero&&c<=zero+9)return int(c-zero);return -1;}
int stat_index(const std::string& field){const auto it=std::find(stat_fields.begin(),stat_fields.end(),field);return it==stat_fields.end()?-1:int(it-stat_fields.begin());}
int match_stat(const std::string& text) {const auto value=normalized(text);for(int i=0;i<6;++i)if(value.find(normalized(stat_names[i]))!=std::u32string::npos)return i;return -1;}

std::optional<int> stat_value(const std::string& text,bool hp) {
    auto value=codepoints(text);
    for(auto& c:value) {
        if(c==U'年'||c==U'月'||c==U'日')return {};
        if((c>=0x3400&&c<=0x4dbf)||(c>=0x4e00&&c<=0x9fff)||(c>=0xf900&&c<=0xfaff))c=U' ';
    }
    struct Number {size_t begin,end;int value;};std::vector<Number> numbers;
    for(size_t i=0;i<value.size();) {
        if(decimal(value[i])<0){++i;continue;}
        const size_t begin=i;int number=0;
        while(i<value.size()&&decimal(value[i])>=0){if(i-begin>=3)return {};number=number*10+decimal(value[i++]);}
        numbers.push_back({begin,i,number});
    }
    for(size_t i=1;i<numbers.size();++i) {
        auto middle=std::u32string_view(value).substr(numbers[i-1].end,numbers[i].begin-numbers[i-1].end);
        size_t begin=0,end=middle.size();while(begin<end&&whitespace(middle[begin]))++begin;while(end>begin&&whitespace(middle[end-1]))--end;
        if(end==begin+1&&(middle[begin]==U'/'||middle[begin]==U'／'))return hp&&numbers.size()==2?std::optional<int>(numbers[i].value):std::nullopt;
    }
    return numbers.size()==1?std::optional<int>(numbers.front().value):std::nullopt;
}
int64_t python_int(const Json& value) {
    if(value.is_boolean())return value.get<bool>()?1:0;
    if(value.is_number_integer())return value.get<int64_t>();
    if(value.is_number_float()) {const auto number=value.get<double>();if(!std::isfinite(number)||number<-1e15||number>1e15)throw std::runtime_error("invalid region integer");return int64_t(number);}
    if(value.is_string()) {const auto text=trim(value.get<std::string>());size_t consumed=0;const auto integer=std::stoll(text,&consumed);if(consumed!=text.size())throw std::runtime_error("invalid region integer");return integer;}
    throw std::runtime_error("invalid region integer");
}
Region clip(const Region& r,int w,int h) {
    const auto left=std::clamp(r[0],int64_t(0),int64_t(w)),top=std::clamp(r[1],int64_t(0),int64_t(h));
    const auto right=std::max(left,int64_t(std::clamp(double(r[0])+double(r[2]),0.,double(w))));
    const auto bottom=std::max(top,int64_t(std::clamp(double(r[1])+double(r[3]),0.,double(h))));return {left,top,right-left,bottom-top};
}
bool valid(const Region& r){return r[2]>0&&r[3]>0;}
void check_field(const std::string& field){if(std::find(fields.begin(),fields.end(),field)==fields.end())throw Error("INVALID_ARGUMENT","'Unknown OCR region field: "+field+"'");}
struct Regions {
    std::map<std::string,Region> values;
    explicit Regions(const Json& params) {
        if(!params.contains("regions")||params["regions"].is_null()||params["regions"].empty())return;
        for(const auto& [field,input]:params["regions"].items()) {
            check_field(field);if(input.is_null())continue;
            try {
                Json parts=input;
                if(parts.is_string()){parts=Json::array();for(auto c:codepoints(input.get<std::string>()))parts.push_back(to_utf8(std::u32string(1,c)));}
                if(!parts.is_array()||parts.size()!=4)continue;
                Region r;for(size_t i=0;i<4;++i)r[i]=python_int(parts[i]);if(valid(r))values[field]=r;
            }catch(const std::exception&){/* The old config discards malformed custom regions. */}
        }
    }
    std::optional<Region> get(const std::string& field)const{const auto it=values.find(field);return it==values.end()?std::nullopt:std::optional<Region>(it->second);}
    std::optional<Region> resolve(const std::string& field,const cv::Mat& image)const {
        check_field(field);const int w=image.cols,h=image.rows;
        if(auto r=get(field)){auto c=clip(*r,w,h);if(valid(c))return c;}
        if(field=="shiny_dialog")return Region{0,h/2,w,h-h/2};
        if(field=="starter_battle") {
            const int left=std::clamp(int(std::nearbyint(w*1540./1920)),0,w-1),top=std::clamp(int(std::nearbyint(h*620./1080)),0,h-1);
            const int right=std::clamp(int(std::nearbyint(w*1710./1920)),left+1,w),bottom=std::clamp(int(std::nearbyint(h*715./1080)),top+1,h);
            return Region{left,top,right-left,bottom-top};
        }
        return {};
    }
};
OcrLines region_rows(const cv::Mat& image,const Region& region,const OcrProvider& provider) {
    const auto r=clip(region,image.cols,image.rows);if(!valid(r))return {};
    // Preserve the old region -> relative bounds -> pixel round trip.
    const int left=int(double(image.cols)*(double(r[0])/image.cols)),right=int(double(image.cols)*(double(r[0]+r[2])/image.cols));
    const int top=int(double(image.rows)*(double(r[1])/image.rows)),bottom=int(double(image.rows)*(double(r[1]+r[3])/image.rows));
    if(right<=left||bottom<=top)return {};
    auto rows=provider(image(cv::Rect(left,top,right-left,bottom-top)));OcrLines result;
    for(auto& row:rows){row.text=trim(row.text);if(row.text.empty())continue;for(auto& p:row.box){p.x+=float(left);p.y+=float(top);}result.push_back(std::move(row));}
    return result;
}
std::string rows_text(const OcrLines& rows) {std::string text;for(const auto& row:rows){const auto part=trim(row.text);if(part.empty())continue;if(!text.empty())text+=' ';text+=part;}return text;}
std::array<double,6> geometry(const OcrLine& row) {
    double left=row.box[0].x,right=left,top=row.box[0].y,bottom=top,x=0,y=0;
    for(auto p:row.box){left=std::min(left,double(p.x));right=std::max(right,double(p.x));top=std::min(top,double(p.y));bottom=std::max(bottom,double(p.y));x+=p.x;y+=p.y;}
    return {left,top,right,bottom,x/4,y/4};
}
std::optional<int> region_number(const OcrLines& rows,int field,const Region& anchor) {
    std::vector<int> labelled;
    using Candidate=std::pair<std::tuple<int,int,double,double>,int>;std::vector<Candidate> candidates;
    for(const auto& row:rows) {
        const int matched=match_stat(row.text);if(matched!=-1&&matched!=field)continue;
        auto value=stat_value(row.text,field==0);if(!value)continue;
        if(matched==field)labelled.push_back(*value);
        const auto g=geometry(row);const double ax=double(anchor[0]),ay=double(anchor[1]),aw=double(anchor[2]),ah=double(anchor[3]);
        if(matched==-1&&!(g[2]>=ax-2&&g[0]<=ax+aw+2&&g[3]>=ay-2&&g[1]<=ay+ah+2))continue;
        const bool inside=g[4]>=ax&&g[4]<=ax+aw&&g[5]>=ay&&g[5]<=ay+ah;
        const double dx=(g[4]-(ax+aw/2))/std::max(1.,aw),dy=(g[5]-(ay+ah/2))/std::max(1.,ah);
        candidates.push_back({{matched==field?0:1,inside?0:1,dx*dx+dy*dy,-row.confidence},*value});
    }
    if(!labelled.empty())return std::all_of(labelled.begin(),labelled.end(),[&](int v){return v==labelled[0];})?std::optional<int>(labelled[0]):std::nullopt;
    if(candidates.empty())return {};
    return std::min_element(candidates.begin(),candidates.end(),[](const auto& a,const auto& b){return a.first<b.first;})->second;
}
std::string normalize_note(const std::string& field,const std::string& text){return field=="nature"?clean_nature(text):to_utf8(normalized(text));}
std::optional<std::string> exact_characteristic(const std::string& text) {
    const auto value=normalized(text);for(auto legal:ocr_data::characteristics)if(value==legal)return to_utf8(legal);return {};
}
std::optional<std::string> full_frame_characteristic(const OcrLines& rows) {
    std::vector<std::string> texts;std::vector<const OcrLine*> positioned;
    for(const auto& row:rows)if(!trim(row.text).empty()&&row.confidence>=.65){texts.push_back(trim(row.text));positioned.push_back(&row);}
    for(size_t i=0;i<positioned.size();++i)for(size_t j=i+1;j<positioned.size();++j) {
        auto first=geometry(*positioned[i]),second=geometry(*positioned[j]);
        const double h1=std::max(1.,first[3]-first[1]),h2=std::max(1.,second[3]-second[1]);
        if(std::min(first[3],second[3])-std::max(first[1],second[1])<std::min(h1,h2)*.5)continue;
        const auto* left=positioned[i];const auto* right=positioned[j];if(first[4]>second[4]){std::swap(first,second);std::swap(left,right);}
        const double gap=second[0]-first[2];if(gap>=-std::min(h1,h2)*.25&&gap<=std::max(12.,std::max(h1,h2)*2))texts.push_back(trim(left->text)+trim(right->text));
    }
    std::set<std::string> matches;
    for(const auto& text:texts){const auto norm=normalized(text);if(norm.empty())continue;for(auto legal:ocr_data::characteristics)if(norm.find(legal)!=std::u32string::npos)matches.insert(to_utf8(legal));}
    return matches.size()==1?std::optional<std::string>(*matches.begin()):std::nullopt;
}
Json nullable(const std::optional<std::string>& value){return value?Json(*value):Json(nullptr);}
std::string string_parameter(const Json& params,const char* key,const std::string& fallback={}) {
    if(!params.contains(key))return fallback;
    return params[key].is_string()?params[key].get<std::string>():std::string();
}
}

Json inspect_ocr_business(const cv::Mat& image,const Json& params,const OcrProvider& provider) {
    const auto operation=string_parameter(params,"operation","text"),field=string_parameter(params,"field");
    if(operation=="field"&&std::find(fields.begin(),fields.end(),field)==fields.end())throw Error("INVALID_ARGUMENT","未知 OCR 项目");
    if(operation=="fields") {
        if(!params.contains("fields")||!params["fields"].is_array()||params["fields"].empty()||params["fields"].size()>32||
           !std::all_of(params["fields"].begin(),params["fields"].end(),[](const Json& value){return value.is_string();}))
            throw Error("INVALID_ARGUMENT","OCR 项目列表无效");
        Json result={{"results",Json::array()}},single={{"operation","field"}};
        if(params.contains("regions"))single["regions"]=params.at("regions");
        for(const auto& item:params.at("fields")) {
            single["field"]=item;
            try {
                auto value=inspect_ocr_business(image,single,provider);value["field"]=item;result["results"].push_back(std::move(value));
            } catch(const Error& error) {
                result["error"]={{"field",item},{"code",error.code},{"message",error.what()}};break;
            }
        }
        return result;
    }
    Regions config(params);
    if(operation=="field") {
        auto region=config.resolve(field,image);if(!region)throw Error("INVALID_ARGUMENT","OCR 区域无效，请重新框选");
        const auto rows=region_rows(image,*region,provider);
        if(field=="nature"||field=="characteristic")return {{"text",normalize_note(field,rows_text(rows))}};
        if(const int index=stat_index(field);index!=-1){const auto number=region_number(rows,index,clip(*region,image.cols,image.rows));return {{"text",number?std::to_string(*number):""}};}
        return {{"text",rows_text(rows)}};
    }
    Json result={{"stats",nullptr},{"nature",nullptr},{"characteristic",nullptr}};
    if(operation=="stats") {
        auto expansion=params.value("expansion",Json(0));
        // Python bool participates in integer equality/arithmetic in the old API.
        if(expansion.is_boolean())expansion=expansion.get<bool>()?1:0;
        if(!expansion.is_number()||(expansion!=0&&expansion!=1&&expansion!=2))throw Error("INVALID_ARGUMENT","能力值区域扩展参数无效");
        const int level=expansion.get<int>();Json stats=Json::object();int min_value=1000,max_value=0;
        for(int i=0;i<6;++i) {
            auto region=config.get(stat_fields[i]);if(!region)return result;
            const auto anchor=clip(*region,image.cols,image.rows);if(!valid(anchor))return result;
            auto expanded=*region;
            if(level>0){const int64_t gx=std::max(int64_t(4*level),int64_t(std::nearbyint((*region)[2]*(.12*level)))),gy=std::max(int64_t(4*level),int64_t(std::nearbyint((*region)[3]*(.12*level))));expanded={(*region)[0]-gx,(*region)[1]-gy,(*region)[2]+gx*2,(*region)[3]+gy*2};}
            const auto number=region_number(region_rows(image,clip(expanded,image.cols,image.rows),provider),i,anchor);if(!number)return result;
            stats[stat_names[i]]=*number;min_value=std::min(min_value,*number);max_value=std::max(max_value,*number);
        }
        if(!(max_value>=50&&min_value<10))result["stats"]=stats;
        return result;
    }
    if(operation=="notes") {
        std::string characteristic;
        for(const auto& name:{"nature","characteristic"})if(auto region=config.get(name)) {
            const auto text=normalize_note(name,rows_text(region_rows(image,*region,provider)));
            if(!text.empty())result[name]=text;
            if(std::string_view(name)=="characteristic")characteristic=text;
        }
        auto match=exact_characteristic(characteristic);if(!match)match=full_frame_characteristic(region_rows(image,{0,0,image.cols,image.rows},provider));
        result["characteristic"]=nullable(match);result["characteristic_match_failed"]=!match.has_value();return result;
    }
    throw Error("INVALID_ARGUMENT","不支持的 OCR 操作");
}
Json inspect_ocr_image(const cv::Mat& image,const Json& params,OcrReader& reader) {
    const auto operation=string_parameter(params,"operation","text");
    if(operation!="text")return inspect_ocr_business(image,params,[&](const cv::Mat& crop){return reader.rows(crop);});
    Regions config(params);const auto field=string_parameter(params,"field");cv::Mat source=image;
    if(!field.empty()) {
        const auto region=config.resolve(field,image);if(!region)throw Error("INVALID_ARGUMENT","判闪区域无效");
        const auto& r=*region;source=image(cv::Rect(int(r[0]),int(r[1]),int(r[2]),int(r[3])));
    }
    return reader.read(source,params.value("language",Json(nullptr)));
}
}

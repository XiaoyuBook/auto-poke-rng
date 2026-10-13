// Compatibility for the frozen frlg_compute_runtime.py (GPL-3.0).
// Canonical RNG words use the unchanged PokeFinder LCRNG and jump table.
// Signed diagnostic inputs and calibration formulas retain ECS INT32 rules.
#include "frlg_script_compute.hpp"
#include "ecs_value.hpp"
#include <Core/RNG/LCRNG.hpp>
#include <fstream>
#include <unordered_map>
#include <limits>
#include <cstdlib>

namespace poke::frlg {
namespace {
using ecs::Integer;
using Arguments = std::vector<Integer>;
using Calculation = std::function<Integer(const Arguments&)>;
Integer wrap(const Integer& value) { return ecs::int32(value); }
Integer divide(const Integer& left, const Integer& right) {
    if (right == 0) throw ecs::ScriptError("ZeroDivisionError", "除数不能为 0");
    return wrap(left / right);
}
Integer remainder(const Integer& left, const Integer& right) {
    if (right == 0) throw ecs::ScriptError("ZeroDivisionError", "除数不能为 0");
    // A wrapped quotient only adds a multiple of 2^32 to the final subtraction.
    return wrap(left % right);
}
bool canonical(const Integer& hi, const Integer& lo) { return hi >= 0 && hi <= 65535 && lo >= 0 && lo <= 65535; }
uint32_t seed(const Integer& hi, const Integer& lo) { return (hi.convert_to<uint32_t>() << 16) | lo.convert_to<uint32_t>(); }
Integer next_lo(const Integer& hi, const Integer& lo) {
    if (canonical(hi,lo)) return PokeRNG(seed(hi,lo)).next() & 65535U;
    return remainder(wrap(wrap(lo) * 20077 + 24691), 65536);
}
Integer next_hi(const Integer& hi, const Integer& lo) {
    if (canonical(hi,lo)) return PokeRNG(seed(hi,lo)).next() >> 16;
    const Integer product = wrap(wrap(lo) * 20077 + 24691);
    const Integer first = remainder(wrap(wrap(hi) * 20077), 65536);
    const Integer second = remainder(wrap(wrap(lo) * 16838), 65536);
    return remainder(wrap(first + second + divide(product,65536)),65536);
}
std::pair<Integer,Integer> advance(Integer hi, Integer lo, Integer steps, const std::function<bool()>& cancelled) {
    hi = wrap(hi); lo = wrap(lo);
    while (steps > 0) {
        if (cancelled && cancelled()) throw ecs::ScriptError("ScriptCancelled", "脚本已取消");
        if (canonical(hi,lo)) {
            const auto result = PokeRNG(seed(hi,lo)).jump((steps & Integer(0xffffffffU)).convert_to<uint32_t>());
            return {result >> 16, result & 65535U};
        }
        // Out-of-range legacy words use truncating signed remainders, so they
        // cannot be reinterpreted as one PokeFinder seed until canonical.
        const Integer following_hi = next_hi(hi,lo), following_lo = next_lo(hi,lo);
        hi = following_hi; lo = following_lo; --steps;
    }
    return {hi,lo};
}
Integer nature_multiplier(const Integer& nature, const Integer& stat) {
    const Integer raised = divide(nature,5), lowered = remainder(nature,5);
    return raised != lowered ? stat == raised ? 110 : stat == lowered ? 90 : 100 : 100;
}
Integer hp_stat(const Arguments& a, const Integer& iv) {
    const Integer inner = wrap(2 * wrap(a[0]) + wrap(iv) + divide(a[1],4));
    return wrap(divide(wrap(inner * wrap(a[2])),100) + wrap(a[2]) + 10);
}
Integer non_hp_stat(const Arguments& a, const Integer& iv) {
    const Integer inner = wrap(2 * wrap(a[0]) + wrap(iv) + divide(a[1],4));
    const Integer value = wrap(divide(wrap(inner * wrap(a[2])),100) + 5);
    return divide(wrap(value * nature_multiplier(a[4],a[5])),100);
}
Integer iv_bound(const Arguments& a, bool hp, bool maximum) {
    Integer result = -1;
    for (int iv=0; iv<32; ++iv) {
        if ((hp ? hp_stat(a,iv) : non_hp_stat(a,iv)) != a[3]) continue;
        result = iv;
        if (!maximum) break;
    }
    return result;
}
Integer round_divide(const Integer& numerator, const Integer& denominator) {
    if (denominator <= 0) return 0;
    if (numerator >= 0) return divide(wrap(wrap(numerator) + divide(denominator,2)),denominator);
    return wrap(-divide(wrap(-wrap(numerator) + divide(denominator,2)),denominator));
}
Integer f2_frame(const Arguments& a) { return wrap(wrap(a[0])-wrap(a[1])-wrap(a[2])-wrap(a[3])+wrap(a[4])); }
}
ScriptCallbacks compute_extern_functions(std::function<bool()> cancelled) {
    ScriptCallbacks result;
    auto add = [&](const std::string& name, size_t count, Calculation calculate) {
        result.emplace(name,[name,count,calculate=std::move(calculate)](const Json& input) {
            if (!input.is_array() || input.size()!=count) throw Error("INVALID_ARGUMENT","Invalid argument count for " + name);
            Arguments args; args.reserve(count);
            for (const auto& value : input) args.push_back(ecs::integer(value));
            return ecs::integer_value(calculate(args));
        });
    };
    add("RNG下一LO",2,[](const auto& a){return next_lo(a[0],a[1]);});
    add("RNG下一HI",2,[](const auto& a){return next_hi(a[0],a[1]);});
    add("RNG前进N_HI",3,[cancelled](const auto& a){return advance(a[0],a[1],a[2],cancelled).first;});
    add("RNG前进N_LO",3,[cancelled](const auto& a){return advance(a[0],a[1],a[2],cancelled).second;});
    int step=0;
    for (const auto* name : {"Static_PIDLO","Static_PIDHI","Static_IV1","Static_IV2"}) {
        ++step; add(name,2,[step,cancelled](const auto& a){return advance(a[0],a[1],step,cancelled).first;});
    }
    add("Static_性格",2,[](const auto& a){return remainder(wrap(remainder(a[0],25)*11+remainder(a[1],25)),25);});
    add("Static_未知图腾形态",2,[](const auto& a) -> Integer {
        const auto hi=uint32_t(ecs::int32(a[0])), lo=uint32_t(ecs::int32(a[1]));
        return (((hi>>2)&192)+((hi&3)*16)+((lo>>6)&12)+(lo&3))%28;
    });
    add("Static_性别",2,[](const auto& a) -> Integer {return a[1]==255 ? 2 : a[1]==254 ? 1 : a[1]==0 ? 0 : remainder(a[0],256)<a[1] ? 1 : 0;});
    for (const auto& [name,shift] : std::map<std::string,int>{{"Static_HPIV",0},{"Static_ATKIV",5},{"Static_DEFIV",10},{"Static_SPEIV",0},{"Static_SPAIV",5},{"Static_SPDIV",10}})
        add(name,1,[shift](const auto& a) -> Integer {return (uint32_t(ecs::int32(a[0]))>>shift)&31;});
    add("取性格倍率",2,[](const auto& a){return nature_multiplier(a[0],a[1]);});
    add("计算HP能力值",4,[](const auto& a){return hp_stat(a,a[3]);});
    add("计算非HP能力值",6,[](const auto& a){return non_hp_stat(a,a[3]);});
    add("计算HP_IV最小",4,[](const auto& a){return iv_bound(a,true,false);});
    add("计算HP_IV最大",4,[](const auto& a){return iv_bound(a,true,true);});
    add("计算非HP_IV最小",6,[](const auto& a){return iv_bound(a,false,false);});
    add("计算非HP_IV最大",6,[](const auto& a){return iv_bound(a,false,true);});
    add("带符号整除四舍五入",2,[](const auto& a){return round_divide(a[0],a[1]);});
    add("模周期归一",2,[](const auto& a) -> Integer {return a[1]<=0 ? a[0] : wrap(wrap(a[0])-wrap(round_divide(a[0],a[1])*wrap(a[1])));});
    add("EWA更新中心",4,[](const auto& a){return wrap(wrap(a[0])+round_divide(wrap(wrap(a[2])*wrap(wrap(a[1])-wrap(a[0]))),a[3]));});
    add("候选MSE评分",4,[](const auto& a){return wrap(wrap(a[2])*wrap(a[0])*wrap(a[0])+wrap(a[3])*wrap(a[1])*wrap(a[1]));});
    add("累加实际执行修正量",2,[](const auto& a){return wrap(wrap(a[0])+wrap(a[1]));});
    add("帧转60FPS毫秒",1,[](const auto& a){return divide(wrap(wrap(a[0])*100),6);});
    add("帧转120FPS毫秒",1,[](const auto& a){return divide(wrap(wrap(a[0])*100),12);});
    add("计算普通F2帧",5,[](const auto& a){return f2_frame(a);});
    add("计算TV帧",6,[](const auto& a){return divide(f2_frame(a),a[5]);});
    add("计算TV模式F2帧",6,[](const auto& a){return remainder(f2_frame(a),a[5]);});
    add("奇偶修正后F1帧",2,[](const auto& a){return wrap(wrap(a[0])+(remainder(a[1],2)!=0 ? 1 : 0));});
    add("奇偶修正后F2帧",1,[](const auto& a){return wrap(wrap(a[0])-(remainder(a[0],2)!=0 ? 1 : 0));});
    return result;
}
Json script_compute_command(const std::string& method, const Json& params) {
    const auto callbacks=compute_extern_functions();
    if (method=="script.compute_run") {
        Json result={{"output",Json::array()}}; ecs::RuntimeOptions options;
        options.extern_functions=callbacks;
        options.print=[&](const std::string& message,bool newline){result["output"].push_back(message+(newline ? "\n" : ""));};
        try {
            const auto program=ecs::compile(params.at("text"),params.value("source",std::string("<script>")));
            ecs::evaluate(program,options);
        } catch (const ecs::ScriptError& error) {
            Json location=nullptr;
            if (error.location) location={{"source",error.location->source},{"line",error.location->line},{"column",error.location->column}};
            result["error"]={{"type",error.type},{"message",error.message},{"location",location}};
        }
        return result;
    }
    Json result=Json::array();
    for (const auto& call : params.at("calls")) {
        try {result.push_back({{"result",callbacks.at(call.at("name").get<std::string>())(call.at("args"))}});}
        catch (const ecs::ScriptError& error) {result.push_back({{"error",{{"type",error.type},{"message",error.message}}}});}
    }
    return result;
}
}

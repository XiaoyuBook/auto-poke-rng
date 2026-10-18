// Compatibility with frozen frlg_main_reverse_runtime.py and the application's
// existing adaptive policy (GPL-3.0). RNG/jumps and stat calculations are reused;
// this module implements only the project's state bridge and candidate rules.
#include "frlg_main_reverse.hpp"
#include "ecs_value.hpp"
#include <Core/RNG/LCRNG.hpp>
#include <algorithm>
#include <array>
#include <set>
#include <unordered_map>

namespace poke::frlg {
namespace {
using N = ecs::Integer;
const std::array<std::string, 6> stats{"HP", "ATK", "DEF", "SPA", "SPD", "SPE"};
const std::array<const char*, 6> iv_fields{"个体HPIV", "个体ATKIV", "个体DEFIV", "个体SPAIV", "个体SPDIV", "个体SPEIV"};
const std::array<const char*, 6> iv_min{"HP最小", "ATK最小", "DEF最小", "SPA最小", "SPD最小", "SPE最小"};
const std::array<const char*, 6> iv_max{"HP最大", "ATK最大", "DEF最大", "SPA最大", "SPD最大", "SPE最大"};
N number(const Json& value) { return ecs::integer(value); }
Json integer(const N& value) { return ecs::integer_value(value); }
N wrap(const N& value) { return ecs::int32(value); }
N absn(N value) { return value < 0 ? -value : value; }
N divn(const N& left, const N& right) {
    if (right == 0) throw ecs::ScriptError("ZeroDivisionError", "除数不能为 0");
    return wrap(left / right);
}
N modn(const N& left, const N& right) {
    if (right == 0) throw ecs::ScriptError("ZeroDivisionError", "除数不能为 0");
    return wrap(left % right);
}
N python_mod(const N& left, const N& right) {
    if (right == 0) throw ecs::ScriptError("ZeroDivisionError", "integer modulo by zero");
    const N result = left % right;
    return result != 0 && (result < 0) != (right < 0) ? N(result + right) : result;
}
const Json& item(const Json& values, std::string_view key) {
    const auto found = values.find(key);
    if (found == values.end()) throw Error("KeyError", ecs::repr(Json(key)));
    return *found;
}
const Json& index(const Json& values, N offset) {
    if (offset < 0) offset += values.size();
    if (offset < 0 || offset >= values.size()) throw Error("IndexError", "list index out of range");
    return values.at(offset.convert_to<size_t>());
}
uint32_t seed_words(const N& high, const N& low) {
    return (((high << 16) | low) & N(0xffffffffU)).convert_to<uint32_t>();
}
}
struct MainReverseSession::Impl {
    Json state = Json::object(), candidates = Json::array(), metrics = Json::object();
    struct KeyHash {
        using is_transparent = void;
        size_t operator()(std::string_view key) const { return std::hash<std::string_view>{}(key); }
    };
    // state is a std::map-backed JSON object: inserts/updates preserve value
    // addresses. It is never replaced or erased during this session.
    std::unordered_map<std::string, Json*, KeyHash, std::equal_to<>> fields;
    std::optional<Json> baseline;
    bool active = false, overflow = false;
    bool independent_refinement = false;
    ScriptCallbacks tables, vote, compute = compute_extern_functions();
    std::shared_ptr<VoteSession> shared_vote;
    Emit emit;
    std::function<void()> checkpoint;
    std::function<void(const Json&)> read_observer;
    std::function<Json()> search_prediction;
    Impl(ScriptCallbacks tables, std::shared_ptr<VoteSession> session, Emit emit, std::function<void()> check)
        : tables(std::move(tables)), vote(session->callbacks()), shared_vote(std::move(session)), emit(std::move(emit)), checkpoint(std::move(check)) {}
    void check() const { if (checkpoint) checkpoint(); }
    void log(const std::string& message) const { if (emit) emit(message); }
    Json& field(std::string_view key, bool create) {
        if (const auto found = fields.find(key); found != fields.end()) return *found->second;
        auto found = state.find(key);
        if (found == state.end()) {
            if (!create) throw Error("KeyError", ecs::repr(Json(key)));
            found = state.emplace(std::string(key), Json()).first;
        }
        fields.emplace(std::string(key), &*found);
        return *found;
    }
    N n(std::string_view key) { return number(field(key, false)); }
    void set(std::string_view key, const N& value) { field(key, true) = integer(value); }
    void set(std::string_view key, int64_t value) { field(key, true) = value; }
    N v(const std::string& key, std::initializer_list<Json> args = {}) { return number(vote.at(key)(Json(args))); }
    N calc(const std::string& key, std::initializer_list<Json> args) { return number(compute.at(key)(Json(args))); }
    void rng_state(uint32_t seed) {
        set("临HI", seed >> 16); set("新HI", seed >> 16); set("临RAND", seed >> 16);
        set("临LO", seed & 65535U); set("新LO", seed & 65535U);
    }
    void step() { rng_state(PokeRNG(seed_words(n("临HI"), n("临LO"))).next()); }
    void generate() {
        const N high = n("候HI"), low = n("候LO"), method = n("当前反查算法");
        PokeRNG rng(seed_words(high, low));
        set("临HI", high); set("临LO", low);
        for (auto key : {"野生遇敌值", "野生等级值", "野生PID尝试"}) set(key, 0);
        set("野生锁定性格", -1); set("野生PID找到", 1);
        if (method != 1 && method != 2 && method != 4 && method != 101 && method != 102 && method != 104) {
            log(""); log("未支持的反查算法:" + method.str()); set("野生PID找到", 0); return;
        }
        uint32_t pidlo = 0, pidhi = 0, iv1 = 0, iv2 = 0;
        if (method >= 101) {
            set("野生遇敌值", rng.nextUShort()); set("野生等级值", rng.nextUShort());
            const uint32_t nature = rng.nextUShort() % 25; set("野生锁定性格", nature);
            set("野生PID找到", 0); set("野生PID尝试", 1);
            const N limit = n("野生PID尝试上限");
            N last_attempt = 1;
            uint32_t pid_nature = 0;
            bool attempted = false, found = false;
            const auto publish_attempt = [&] {
                set("野生PID尝试", last_attempt);
                if (attempted) set("个体性格", pid_nature);
            };
            for (N attempt = 1; attempt <= limit; ++attempt) {
                // A checkpoint can expose a cancellation snapshot. Publish
                // exactly the preceding attempt before that callback.
                if (attempt % 64 == 0) { publish_attempt(); check(); }
                last_attempt = attempt; attempted = true;
                pidlo = rng.nextUShort(); pidhi = rng.nextUShort();
                pid_nature = ((pidhi << 16) | pidlo) % 25;
                if (pid_nature == nature) { found = true; break; }
            }
            publish_attempt();
            if (found) set("野生PID找到", 1);
        } else {
            pidlo = rng.nextUShort(); pidhi = rng.nextUShort(); set("个体性格", ((pidhi << 16) | pidlo) % 25);
        }
        if (n("野生PID找到") != 0) {
            if (method == 2 || method == 102) set("跳过RAND", rng.nextUShort());
            iv1 = rng.nextUShort();
            if (method == 4 || method == 104) set("跳过RAND", rng.nextUShort());
            iv2 = rng.nextUShort();
        } else pidlo = pidhi = iv1 = iv2 = 0;
        set("PIDLO", pidlo); set("PIDHI", pidhi); set("IV1", iv1); set("IV2", iv2); rng_state(rng.getSeed());
        if (n("野生PID找到") == 0) {
            set("个体性格", -1); set("个体性别", -1);
            for (const auto* key : iv_fields) set(key, 0);
            return;
        }
        set("个体性别", calc("Static_性别", {pidlo, item(state, "性别阈值")}));
        const N species = n("目标全国图鉴编号");
        if (species == 243 || species == 244 || species == 245) { iv1 %= 256; iv2 = 0; set("IV1", iv1); set("IV2", iv2); }
        const std::array<uint32_t, 6> values{iv1 & 31, (iv1 >> 5) & 31, (iv1 >> 10) & 31, (iv2 >> 5) & 31, (iv2 >> 10) & 31, iv2 & 31};
        for (size_t i = 0; i < stats.size(); ++i) set(iv_fields[i], values[i]);
    }
    void match() {
        set("匹配", 1);
        if (n("当前反查算法") >= 101 && n("野生槽验证启用") == 1) {
            const N percent = python_mod(n("野生遇敌值"), 100); set("野生遇敌百分值", percent);
            const N slot = number(index(item(state, "当前野生百分槽表"), percent)); set("野生遇敌槽", slot);
            if (slot < 0) set("匹配", 0);
            else {
                const N packed = number(index(item(state, "当前野生槽打包表"), slot)); set("野生候选打包值", packed);
                set("野生候选图鉴编号", modn(packed, 512));
                if (n("野生候选图鉴编号") != n("目标全国图鉴编号")) set("匹配", 0);
                const N low = modn(divn(packed, 512), 128), high = modn(divn(packed, 65536), 128);
                set("野生候选最低等级", low); set("野生候选最高等级", high);
                if (low > 0) {
                    set("野生候选等级范围", high - low + 1); set("野生候选等级", low + modn(n("野生等级值"), n("野生候选等级范围")));
                    if (n("野生候选等级") != n("野生遭遇初始等级")) set("匹配", 0);
                }
            }
        }
        if (n("个体性格") != n("识图性格")) set("匹配", 0);
        if (n("识图性别") != -1 && n("个体性别") != n("识图性别")) set("匹配", 0);
        for (size_t i = 0; i < stats.size(); ++i) {
            const N low = n(iv_min[i]), value = n(iv_fields[i]);
            set("IV在范围", int(low <= value && value <= n(iv_max[i])));
            if (n("IV在范围") == 0) set("匹配", 0);
        }
    }
    void reset() {
        candidates = Json::array(); overflow = false;
        if (n("跨组筛选收集启用") == 1) v("共同区开始扫描");
        for (auto key : {"本轮候选命中计数", "找到个体", "候选同一消耗帧有效", "候选全部同一消耗帧",
            "候选同一Seed有效", "候选同一Seed值", "候选全部同一Seed", "最佳候选有效", "最佳候选离群",
            "当前候选距离", "当前候选Seed距离", "当前候选TV帧距离", "当前候选剩余帧离群", "当前候选Seed离群",
            "当前候选TV帧离群", "最佳候选剩余帧离群", "最佳候选Seed离群", "最佳候选TV帧离群", "命中反查算法",
            "命中差索引", "命中个体性格", "命中个体性别", "命中HPIV", "命中ATKIV", "命中DEFIV", "命中SPAIV",
            "命中SPDIV", "命中SPEIV", "命中野生锁定性格", "命中野生PID尝试"}) set(key, 0);
        for (auto key : {"候选同一消耗帧", "命中SeedMS", "命中消耗帧", "命中Seed索引"}) set(key, -1);
        for (auto key : {"最佳候选距离", "最佳候选Seed距离", "最佳候选TV帧距离", "最佳候选剩余帧距离"}) set(key, 30000);
        set("允许更新SeedMS本轮", 1); set("允许更新消耗帧本轮", 1); state["命中Seed"] = "";
    }
    void record_best() {
        set("最佳候选有效", 1);
        for (const std::string suffix : {"距离", "Seed距离", "TV帧距离", "剩余帧离群", "Seed离群", "TV帧离群", "MSE"})
            state["最佳候选" + suffix] = item(state, "当前候选" + suffix);
        state["最佳候选剩余帧距离"] = item(state, "当前候选距离");
        for (const auto& [target, source] : std::initializer_list<std::pair<const char*, const char*>>{
            {"SeedMS", "当前MS"}, {"消耗帧", "当前消耗帧"}, {"Seed索引", "种子索引"}, {"Seed", "当前Seed"},
            {"反查算法", "当前反查算法"}, {"差索引", "差索引"}, {"个体性格", "个体性格"}, {"个体性别", "个体性别"},
            {"野生锁定性格", "野生锁定性格"}, {"野生PID尝试", "野生PID尝试"}}) state[std::string("命中") + target] = item(state, source);
        for (const auto& stat : stats) state["命中" + stat + "IV"] = item(state, "个体" + stat + "IV");
    }
    void collect() {
        if (n("匹配") != 1) return;
        set("找到个体", 1); set("本轮候选命中计数", wrap(n("本轮候选命中计数") + 1));
        for (const std::string axis : {"消耗帧", "Seed"}) {
            const N value = n(axis == "Seed" ? "差索引" : "当前消耗帧");
            const std::string field = axis == "Seed" ? "候选同一Seed值" : "候选同一消耗帧";
            if (n("候选同一" + axis + "有效") == 0) {
                set(field, value); set("候选同一" + axis + "有效", 1); set("候选全部同一" + axis, 1);
            } else if (value != n(field)) set("候选全部同一" + axis, 0);
        }
        const N raw = wrap(n("当前消耗帧") - n("目标消耗帧")); set("当前候选帧原始", raw);
        const N fc = n("消耗帧实际执行修正量"), sc = n("Seed累计修正索引"), tv = n("进入TV"), period = n("TV单次消耗帧");
        if (n("跨组筛选收集启用") == 1) set("投票忽略", v("共同区收集", {item(state, "游戏版本"), item(state, "种子索引"), integer(sc), item(state, "当前消耗帧"), integer(fc), item(state, "NXSeed平台偏移MS")}));
        set("投票忽略", v("投票投候选", {item(state, "差索引"), integer(raw), integer(sc), integer(fc), item(state, "候选全部同一Seed"), integer(tv), integer(period)}));
        const N absolute = wrap(raw + fc); set("当前候选绝对帧", absolute);
        if (tv == 1) {
            const N phase = python_mod(absolute, period), centre = v("投票取剩余帧中心");
            set("当前候选剩余帧落点", phase); set("当前候选剩余帧中心", centre);
            set("当前候选距离", wrap(absn(calc("模周期归一", {integer(wrap(phase - centre)), integer(period)}))));
            const N ring = calc("带符号整除四舍五入", {integer(absolute), integer(period)}); set("当前候选TV帧落点", ring);
            set("当前候选TV帧距离", wrap(absn(wrap(ring - v("投票取TV帧中心")))));
        } else {
            set("当前候选距离", wrap(absn(wrap(absolute - v("投票取剩余帧中心"))))); set("当前候选TV帧距离", 0);
        }
        set("当前候选Seed距离", wrap(absn(wrap(n("差索引") + sc - n("Seed路径中心")))));
        const N sw = n("候选权重Seed"), fw = n("候选权重帧");
        N mse = calc("候选MSE评分", {item(state, "当前候选Seed距离"), item(state, "当前候选距离"), integer(sw), integer(fw)});
        if (tv == 1) mse = wrap(mse + n("当前候选TV帧距离") * n("当前候选TV帧距离") * fw);
        if (n("御三家严格筛选") == 1) mse = wrap(mse + v("共同区候选加权距离", {integer(wrap(n("种子索引") + sc)), integer(wrap(n("当前消耗帧") + fc)), integer(sw), integer(fw)}));
        set("当前候选MSE", mse);
        set("当前候选剩余帧离群", v("投票候选是否离群", {integer(raw), integer(fc), integer(tv)}));
        set("当前候选Seed离群", v("投票Seed候选是否离群", {item(state, "差索引"), integer(sc)}));
        set("当前候选TV帧离群", v("投票TV帧候选是否离群", {integer(raw), integer(fc), integer(tv)}));
        N outlier = n("当前候选剩余帧离群");
        if (n("当前候选Seed离群") == 1 || n("当前候选TV帧离群") == 1) outlier = 1;
        set("当前候选离群", outlier);
        if (active || independent_refinement) {
            if (candidates.size() >= 4096) overflow = true;
            else {
                Json candidate = Json::object();
                for (const auto& [key, value] : state.items()) if (key.starts_with("当前候选") || key.starts_with("个体") || key.starts_with("野生")) candidate[key] = value;
                for (auto key : {"当前Seed", "当前MS", "当前消耗帧", "种子索引", "差索引", "当前反查算法", "PIDHI", "PIDLO", "IV1", "IV2", "临HI", "临LO", "临RAND", "新HI", "新LO", "候HI", "候LO"}) candidate[key] = item(state, key);
                candidates.push_back(std::move(candidate));
            }
        }
        if (n("最佳候选有效") == 0 || (n("最佳候选离群") == 1 && outlier == 0) || (n("最佳候选离群") == outlier && mse < n("最佳候选MSE"))) {
            record_best(); set("最佳候选离群", outlier);
        }
    }
    int scan() {
        if (active) shared_vote->restore_vote_tables(baseline.value());
        reset(); set("找到候选Seed", 0);
        const N configured_low=n("有效最小消耗帧"),configured_high=n("有效最大消耗帧");
        std::vector<std::pair<N,N>> windows{{configured_low,configured_high}};
        Json prediction=nullptr;
        if(independent_refinement&&search_prediction&&n("进入TV")==1) {
            prediction=search_prediction();
            if(prediction.is_object()) {
                const N offset=number(prediction.at("centre"))-n("目标消耗帧");
                const N low=std::max(N(0),N(configured_low+offset));
                const N high=std::max(low,N(configured_high+offset));
                windows.emplace_back(low,high);std::sort(windows.begin(),windows.end());
                std::vector<std::pair<N,N>> merged;
                for(const auto& w:windows) {
                    if(!merged.empty()&&w.first<=merged.back().second+1)merged.back().second=std::max(merged.back().second,w.second);
                    else merged.push_back(w);
                }
                windows=std::move(merged);
                std::string description;for(const auto& w:windows)description+=(description.empty()?"":" ∪ ")+w.first.str()+".."+w.second.str();
                log("V2 反查窗口："+description+" ADV；观察提示与原目标范围并集，提示不作为命中依据");
            }
        }
        const N first = std::max(N(0), wrap(n("目标索引") - n("有效Seed容差")));
        set("扫描起始索引", first);
        const N last = std::min(n("Seed最大索引"), wrap(n("目标索引") + n("有效Seed容差")));
        set("扫描结束索引", last); set("种子索引", first);
        for (N i = first; i <= last; ++i) {
            check(); set("种子索引", i); set("差索引", wrap(i - n("目标索引"))); set("差索引绝对值", wrap(absn(n("差索引"))));
            if (n("差索引绝对值") > n("有效Seed容差")) continue;
            set("当前MS", wrap(number(tables.at("取MS")(Json::array({item(state, "游戏版本"), integer(i)}))) + n("NXSeed平台偏移MS")));
            state["当前Seed"] = tables.at("取SeedHEX")(Json::array({item(state, "游戏版本"), integer(i), item(state, "Seed模式")}));
            if (state.at("当前Seed").get_ref<const std::string&>().empty()) continue;
            const N value = number(tables.at("HEX转十进制")(Json::array({state.at("当前Seed")}))); set("候选Seed十进制", value);
            if (value < 0) continue;
            set("找到候选Seed", 1);
            for(const auto& [low,high]:windows) {
            PokeRNG rng((value & N(0xffffffffU)).convert_to<uint32_t>());
            if (low > 0) { rng.jump((low & N(0xffffffffU)).convert_to<uint32_t>()); set("预消耗帧", low); set("新HI", rng.getSeed() >> 16); set("新LO", rng.getSeed() & 65535U); }
            set("候HI", rng.getSeed() >> 16); set("候LO", rng.getSeed() & 65535U); set("当前消耗帧", low);
            const std::vector<N> methods = n("反查算法") == 199 ? std::vector<N>{101, 102, 104} : std::vector<N>{n("反查算法")};
            for (N frame = low; frame <= high; ++frame) {
                if ((frame - low) % 128 == 0) check();
                set("当前消耗帧", frame);
                for (const auto& method : methods) { set("当前反查算法", method); generate(); match(); collect(); }
                const auto next = rng.next(); set("新HI", next >> 16); set("新LO", next & 65535U); set("候HI", next >> 16); set("候LO", next & 65535U);
            }
            }
        }
        Json read={{"constraints",state},{"candidates",candidates},{"overflow",overflow}};
        if(prediction.is_object()) {
            Json ranges=Json::array();for(const auto& w:windows)ranges.push_back(Json::array({integer(w.first),integer(w.second)}));
            read["scan_windows"]=ranges;read["search_prediction"]=prediction;
        }
        if(read_observer)read_observer(read);
        if (n("找到候选Seed") == 0) { log(""); log("Seed容差内没有找到候选"); return 0; }
        if (n("本轮候选命中计数") == 0) { log(""); log(independent_refinement?"V2 反查结果：当前范围未匹配，该层结果为空；有剩余层时继续扩窗":"本轮没有找到匹配个体"); return 0; }
        if(independent_refinement)log("V2 反查结果：当前范围找到 "+n("本轮候选命中计数").str()+" 个可行候选，继续独立消歧");
        if (n("调试日志输出") == 1) { log(""); log("候选命中数量:" + n("本轮候选命中计数").str()); }
        return 1;
    }
    void refinement_event(const std::string& status, const std::string& reason, int next = 0) {
        auto metric = [&](const char* key) { return metrics.contains(key) ? number(metrics.at(key)).str() : std::string("0"); };
        log("FRLG_REFINEMENT|V=1|CANDIDATES=" + n("本轮候选命中计数").str() + "|POINTS=" + metric("points") + "|LEVEL=" + metric("level") +
            "|CANDIES=" + metric("candies") + "|NEXT_LEVEL=" + std::to_string(next) + "|STATUS=" + status + "|REASON=" + reason);
    }
    int refinement_stop(const std::string& reason) { v("共同区提交"); active = false; refinement_event("unresolved", reason); return -1; }
    int informative_level(int level, const Json& args) {
        std::set<std::array<N, 6>> vectors;
        for (const auto& candidate : candidates) {
            std::array<N, 6> values; for (size_t i = 0; i < 6; ++i) values[i] = number(item(candidate, "个体" + stats[i] + "IV"));
            vectors.insert(std::move(values));
        }
        if (vectors.size() < 2) return 0;
        for (int future = level + 1; future <= 100; ++future) {
            check(); const std::array<int, 5> order{0, 1, 3, 4, 2};
            auto values = [&](const auto& vector) {
                std::array<N, 6> result;
                result[0] = calc("计算HP能力值", {args.at(6), args.at(12), future, integer(vector[0])});
                for (size_t i = 1; i < 6; ++i) result[i] = calc("计算非HP能力值", {args.at(6 + i), args.at(12 + i), future, integer(vector[i]), args.at(5), order[i - 1]});
                return result;
            };
            const auto first = values(*vectors.begin());
            for (auto it = std::next(vectors.begin()); it != vectors.end(); ++it) if (values(*it) != first) return future;
        }
        return 0;
    }
    int refinement_decide(const Json& args) {
        check(); const N level = number(args.at(0)), candies = number(args.at(1));
        const Json previous_level = metrics.value("level", Json(nullptr)); const N previous_candies = number(metrics.value("candies", Json(0)));
        metrics.update({{"level", integer(level)}, {"candies", integer(candies)}, {"independent", 0}, {"commonTrusted", 0}});
        std::set<std::pair<N, N>> points;
        for (const auto& candidate : candidates) points.emplace(number(item(candidate, "种子索引")), number(item(candidate, "当前消耗帧")));
        metrics["points"] = points.size();
        if (overflow || candidates.empty()) return refinement_stop("候选保存不完整，不能据截断结果校准");
        if (!previous_level.is_null() && candies > previous_candies && level <= number(previous_level)) return refinement_stop("使用糖果后等级未增加，需检查菜单或识图");
        Json chosen = nullptr;
        if (points.size() == 1) { chosen = candidates.front(); metrics["independent"] = 1; }
        else if(!independent_refinement) {
            const N slot = v("共同区选择本轮配对");
            if (slot >= 0) {
                const N adv = v("共同区取本轮ADV", {integer(slot)}), idx = v("共同区取本轮索引", {integer(slot)});
                for (const auto& candidate : candidates) if (number(item(candidate, "种子索引")) + n("Seed累计修正索引") == idx && number(item(candidate, "当前消耗帧")) + n("消耗帧实际执行修正量") == adv) {
                    chosen = candidate; metrics["commonTrusted"] = 1; break;
                }
            }
        }
        if (!chosen.is_null()) {
            state.update(chosen); record_best(); state["最佳候选离群"] = item(chosen, "当前候选离群");
            if (number(metrics.at("commonTrusted")) != 0) for (auto key : {"最佳候选离群", "最佳候选剩余帧离群", "最佳候选Seed离群", "最佳候选TV帧离群"}) set(key, 0);
            v("共同区提交"); active = false;
            refinement_event("resolved", number(metrics.at("independent")) != 0 ? "独立唯一落点" : "跨轮共同区唯一落点"); return 1;
        }
        if (level < 1 || level > 100 || args.size() != 18) return refinement_stop("等级或能力值模型参数无效");
        const int next = informative_level(level.convert_to<int>(), args);
        if (next == 0) return refinement_stop("升级能力值无法区分剩余落点，等待跨轮证据");
        const N budget = number(args.at(2));
        if (budget > 0 && candies + next - level > budget) return refinement_stop("下一有效观测需LV" + std::to_string(next) + "，超出糖果预算");
        if (number(args.at(3)) >= number(args.at(4))) return refinement_stop("达到本只耗时预算，等待跨轮证据");
        refinement_event("refining", "继续升级至有效观测LV" + std::to_string(next), next); return 0;
    }
    Json execute(const std::string& name) {
        check(); int result = 0;
        if (name == "执行反查扫描") result = scan();
        else if (name == "临时RNG前进一次") step();
        else if (name == "按算法生成个体") generate();
        else if (name == "检查是否匹配") match();
        else if (name == "重置本轮候选状态") reset();
        else if (name == "处理匹配候选") collect();
        else if (name == "记录当前候选为最佳候选") record_best();
        else throw Error("KeyError", ecs::repr(Json(name)));
        check(); return result;
    }
};
MainReverseSession::MainReverseSession(ScriptCallbacks tables, std::shared_ptr<VoteSession> vote, Emit emit, std::function<void()> checkpoint)
    : impl_(std::make_shared<Impl>(std::move(tables), std::move(vote), std::move(emit), std::move(checkpoint))) {}
ScriptCallbacks MainReverseSession::callbacks() const {
    ScriptCallbacks result;
    for (const auto& [name, count] : std::map<std::string, size_t>{{"Python反查写整数", 2}, {"Python反查写文本", 2}, {"Python反查写数组", 2},
        {"Python反查读整数", 1}, {"Python反查读文本", 1}, {"Python反查执行入口", 1}, {"IV是否在范围", 3},
        {"Python细分开始", 1}, {"Python细分决策", 18}, {"Python细分中止", 1}, {"Python细分取整数", 1}}) {
        result[name] = [s = impl_, name, count](const Json& args) -> Json {
            if (!args.is_array() || (name == "Python细分决策" ? args.size() < 6 : args.size() != count)) throw Error("INVALID_ARGUMENT", "Invalid argument count for " + name);
            if (name.starts_with("Python反查写")) { s->state[args.at(0).get<std::string>()] = args.at(1); return 0; }
            if (name.starts_with("Python反查读")) return item(s->state, args.at(0).get<std::string>());
            if (name == "Python反查执行入口") return s->execute(args.at(0).get<std::string>());
            if (name == "IV是否在范围") return int(number(args.at(1)) <= number(args.at(0)) && number(args.at(0)) <= number(args.at(2)));
            if (name == "Python细分中止") return s->refinement_stop(args.at(0).get<std::string>());
            if (name == "Python细分取整数") return item(s->metrics, args.at(0).get<std::string>());
            if (name == "Python细分决策") return s->refinement_decide(args);
            s->active = true; s->candidates = Json::array(); s->overflow = false;
            s->metrics = {{"round", args.at(0)}, {"independent", 0}, {"commonTrusted", 0}};
            s->baseline = s->shared_vote->vote_tables(); return 1;
        };
    }
    return result;
}
Json MainReverseSession::snapshot() const {
    const auto& s = *impl_;
    Json refinement = {{"refinement_active", s.active}, {"refinement_candidates", s.candidates}, {"refinement_overflow", s.overflow}, {"refinement_metrics", s.metrics}};
    if (s.baseline) refinement["refinement_vote_baseline"] = *s.baseline;
    return {{"state", s.state}, {"refinement", refinement}, {"vote", s.shared_vote->snapshot()}};
}
Json MainReverseSession::landing_evidence() const {
    const auto& s = *impl_;
    Json candidates = Json::array();
    // Keep every feasible landing, including outliers and alternate methods.
    // Distance/common-region scoring is not independent evidence for V2.
    for (const auto& c : s.candidates) candidates.push_back({
        {"seed_index", c.at("种子索引")}, {"adv", c.at("当前消耗帧")},
        {"method", c.at("当前反查算法")}});
    return {{"candidates",candidates},{"candidate_count",candidates.size()},
        {"overflow",s.overflow},{"independent_candidates",true},{"source","native_reverse_candidates"},{"refinement",s.metrics}};
}
void MainReverseSession::invalidate_landing_evidence() { impl_->candidates=Json::array();impl_->overflow=false; }
void MainReverseSession::set_read_observer(std::function<void(const Json&)> observer) { impl_->read_observer=std::move(observer); }
void MainReverseSession::require_independent_refinement(bool enabled) { impl_->independent_refinement=enabled; }
void MainReverseSession::set_search_prediction(std::function<Json()> prediction) { impl_->search_prediction=std::move(prediction); }
Json main_reverse_command(const Json& params) {
    const std::filesystem::path root(wide(params.at("root")));
    const auto tables = table_extern_functions(root);
    auto vote = std::make_shared<VoteSession>(tables, std::filesystem::is_regular_file(root / L"seed_tables.json"));
    Json logs = Json::array(), results = Json::array(); size_t checks = 0;
    const auto cancel_at = params.value("cancel_at", size_t(0));
    MainReverseSession session(tables, vote, [&](const std::string& message) { logs.push_back(message); }, [&] {
        if (++checks == cancel_at) throw ecs::ScriptError("ScriptCancelled", "test stop");
    });
    session.require_independent_refinement(params.value("independent_refinement",false));
    if(params.contains("search_prediction"))session.set_search_prediction([p=params.at("search_prediction")](){return p;});
    auto callbacks = session.callbacks(); const auto votes = vote->callbacks(); callbacks.insert(votes.begin(), votes.end());
    auto put = [&](const Json& values) { for (const auto& [key, value] : values.items()) callbacks.at("Python反查写整数")(Json::array({key, value})); };
    put(params.at("initial"));
    for (const auto& call : params.at("calls")) {
        if (call.contains("put")) { put(call.at("put")); results.push_back({{"result", 0}}); continue; }
        Json repeated = Json::array();
        for (size_t i = 0; i < call.value("repeat", size_t(1)); ++i) {
            try { repeated.push_back({{"result", callbacks.at(call.at("name").get<std::string>())(call.at("args"))}}); }
            catch (const Error& error) { repeated.push_back({{"error", {{"type", error.code}, {"message", error.what()}}}}); }
            catch (const ecs::ScriptError& error) { repeated.push_back({{"error", {{"type", error.type}, {"message", error.what()}}}}); }
        }
        results.push_back(call.contains("repeat") ? repeated : repeated.at(0));
    }
    auto result = session.snapshot(); result.update({{"results", results}, {"logs", logs}, {"checkpoints", checks}});
    auto safe = [](auto&& self, const Json& value) -> Json {
        if (value.is_number_integer() && absn(number(value)) > N(9007199254740991LL)) return {{"integer", number(value).str()}};
        if (value.is_array()) { Json out = Json::array(); for (const auto& item : value) out.push_back(self(self, item)); return out; }
        if (value.is_object()) { Json out = Json::object(); for (const auto& [key, item] : value.items()) out[key] = self(self, item); return out; }
        return value;
    };
    return safe(safe, result);
}
}

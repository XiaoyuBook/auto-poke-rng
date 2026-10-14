// Frozen FRLG BINGO state/display compatibility (GPL-3.0). JSON, standard
// containers and Boost integers are shared with the existing script runtime.
#include "frlg_bingo.hpp"
#include "frlg_script_compute.hpp"
#include "ecs_value.hpp"
#include <array>

namespace poke::frlg {
namespace {
using N = ecs::Integer;
const std::array<int, 9> axis{-4, -3, -2, -1, 0, 1, 2, 3, 4};
const std::array<std::string, 10> digits{"０", "１", "２", "３", "４", "５", "６", "７", "８", "９"};
const std::array<std::string, 9> circled{"①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨"};
N number(const Json& value) { return ecs::integer(value); }
Json integer(const N& value) { return ecs::integer_value(value); }
N clamp(N value, N low, N high) { return value < low ? low : value > high ? high : value; }
bool in_axis(const N& value) { return value >= -4 && value <= 4; }
size_t slot(const N& value) { return (value + 4).convert_to<size_t>(); }
std::string count_digit(const N& count, bool circle = false) {
    return circle ? circled[(clamp(count, 1, 9) - 1).convert_to<size_t>()] : digits[clamp(count, 0, 9).convert_to<size_t>()];
}
const std::map<std::string, size_t> signatures{
    {"PythonBINGO记录观察", 11}, {"PythonBINGO记录未消歧", 1}, {"PythonBINGOTV观察计入", 0},
    {"设置BINGO上下文", 14}, {"设置BINGO簇", 4}, {"设置BINGOTV帧轴", 4}, {"设置BINGOSeed文本", 9},
    {"记录BINGO命中", 0}, {"记录BINGOTV帧命中", 0}, {"输出BINGO", 0}, {"输出BINGOTV帧轴", 0}, {"输出BINGO行", 0},
    {"更新BINGO行Seed文本", 0}, {"更新BINGO行差文本", 0}, {"更新BINGO格子文本", 0}, {"获取Seed死区", 1},
    {"获取Seed单边死区", 2}, {"BINGO归一化帧差", 1}, {"更新BINGO未命中格子文本", 0}, {"更新BINGO次数文本", 0},
    {"更新BINGO带圈次数文本", 0}, {"更新BINGOTV帧格子", 0}, {"更新BINGOTV帧次数文本", 0}, {"更新BINGOTV帧带圈次数文本", 0},
    {"BINGO当前命中是否在表格", 0}, {"BINGO当前命中是否在死区", 0}, {"累加BINGO死区格次数", 0}, {"读取BINGOTV帧次数", 0},
    {"统计BINGO当前Seed行死区次数", 0}, {"统计BINGO当前帧列死区次数", 0}, {"检查BINGO稳定簇", 0},
    {"输出BINGO稳定簇触发原因", 0}, {"清空BINGO记录", 0}, {"读取BINGO次数", 0}, {"增加BINGO次数", 0}};
}
struct BingoSession::Impl {
    Json state = Json::object();
    Emit emit;
    std::function<void(const Json&)> update;
    std::function<bool()> cancelled;
    Impl(Emit log, std::function<void(const Json&)> gui, std::function<bool()> cancel)
        : emit(std::move(log)), update(std::move(gui)), cancelled(std::move(cancel)) {
        for (auto key : {"seed_difference", "frame_difference", "count", "reverse_count", "outside_count", "row_offset",
            "hit_seed_offset", "hit_frame_error", "frame_dead_zone", "frame_dead_zone_negative", "frame_dead_zone_positive",
            "seed_tolerance", "seed_dead_zone", "seed_dead_zone_negative", "seed_dead_zone_positive", "target_index", "seed_max_index",
            "game", "seed_mode", "enter_tv", "tv_frame_cost", "tv_positive_rounds", "tv_negative_rounds", "cluster_seed_center",
            "cluster_seed_radius", "cluster_frame_center", "cluster_frame_radius", "tv_enabled", "tv_current", "tv_prediction",
            "tv_prediction_radius", "tv_current_in_range", "tv_column", "stable_type", "stable_seed_difference", "stable_frame_difference",
            "stable_count", "stable_result"}) state[key] = 0;
        state["stable_threshold"] = 5; state["observed"] = false;
        state["observation_enabled"] = false;
        reset_observations();
        for (auto key : {"cell", "row_text", "tv_cell"}) state[key] = "";
        state["seed_text"] = std::vector<std::string>(9, "");
        reset_counts();
    }
    N n(const std::string& key) const { return number(state.at(key)); }
    N property(const std::string& key) const { return number(state.value(key, Json(0))); }
    void set(const std::string& key, const N& value) { state[key] = integer(value); }
    void reset_counts() { state["counts"] = std::vector<std::vector<int>>(9, std::vector<int>(9, 0)); state["tv_counts"] = std::vector<int>(9, 0); }
    void reset_observations() {
        state["observation_counts"] = std::vector<std::vector<int>>(9, std::vector<int>(9, 0));
        state["observation_tv_counts"] = std::vector<int>(9, 0);
        for (auto key : {"confirmed_count", "unconfirmed_count", "observation_in_range", "observation_tv_in_range"}) state[key] = 0;
        state["observation_confirmed"] = false; state["observation_has_point"] = true;
        state["observation_reason"] = ""; state["calibration"] = Json::object(); state["last_observation_round"] = nullptr;
    }
    bool observations() const { return state.at("observation_enabled").get<bool>(); }
    N calculate(const std::string& name, const N& first, const N& second) const {
        static const auto calculations = compute_extern_functions();
        return number(calculations.at(name)(Json::array({integer(first), integer(second)})));
    }
    void check() const { if (cancelled && cancelled()) throw ecs::ScriptError("ScriptCancelled", "脚本已取消"); }
    N normalize(const N& raw) const {
        return calculate("模周期归一", raw, n("enter_tv") == 1 ? n("tv_frame_cost") : N(0));
    }
    N cell_count(const N& seed, const N& frame) const {
        return in_axis(seed) && in_axis(frame) ? number(state.at("counts")[slot(seed)][slot(frame)]) : N(0);
    }
    N cell_count() const { return cell_count(n("seed_difference"), n("frame_difference")); }
    N display_count(const N& seed, const N& frame) const {
        if (!observations()) return cell_count(seed, frame);
        return in_axis(seed) && in_axis(frame) ? number(state.at("observation_counts")[slot(seed)][slot(frame)]) : N(0);
    }
    bool inside(const N& seed, const N& frame) const {
        return n("cluster_seed_center") - n("cluster_seed_radius") <= seed && seed <= n("cluster_seed_center") + n("cluster_seed_radius") &&
            n("cluster_frame_center") - n("cluster_frame_radius") <= frame && frame <= n("cluster_frame_center") + n("cluster_frame_radius");
    }
    std::string grid_marker(const N& seed, const N& frame) const {
        const N count = display_count(seed, frame);
        const bool point = !observations() || state.at("observation_has_point").get<bool>();
        if (seed == 0 && frame == 0) {
            if (observations()) return point && n("hit_seed_offset") == 0 && normalize(n("hit_frame_error")) == 0 ? n("observation_in_range") != 0 ? "＠" : "ｘ" : "＋";
            return n("hit_seed_offset") == 0 && n("hit_frame_error") == 0 ? "＠" : "＋";
        }
        if (point && seed == n("hit_seed_offset") && frame == normalize(n("hit_frame_error"))) return property(observations() ? "observation_in_range" : "_current_in_range") != 0 ? count_digit(count, true) : "ｘ";
        if (count > 0) return count_digit(count);
        return inside(seed, frame) ? "ｏ" : "．";
    }
    std::string tv_marker(int frame) const {
        const N count = number(state.at(observations() ? "observation_tv_counts" : "tv_counts")[frame + 4]);
        std::string marker = frame == 0 ? "＋" : "．";
        if (n("tv_prediction") - n("tv_prediction_radius") <= frame && frame <= n("tv_prediction") + n("tv_prediction_radius")) marker = "ｏ";
        if (count > 0) marker = count_digit(count);
        if ((!observations() || state.at("observation_has_point").get<bool>()) && frame == n("tv_current")) marker = n(observations() ? "observation_tv_in_range" : "tv_current_in_range") != 0 ? count_digit(count, true) : "ｘ";
        return marker;
    }
    Json snapshot() const {
        Json grid = Json::array(), tv = Json::array();
        for (int seed : axis) {
            Json row = Json::array();
            for (int frame : axis) row.push_back({{"seed", seed}, {"frame", frame}, {"count", integer(display_count(seed, frame))}, {"marker", grid_marker(seed, frame)}});
            grid.push_back(std::move(row));
        }
        const auto& tv_counts = state.at(observations() ? "observation_tv_counts" : "tv_counts");
        for (int frame : axis) tv.push_back({{"frame", frame}, {"count", tv_counts[frame + 4]}, {"marker", tv_marker(frame)}});
        auto value = [&](const char* key) -> const Json& { return state.at(key); };
        Json result = {{"version", observations() ? 2 : 1}, {"observed", value("observed")}, {"reverseCount", value("reverse_count")}, {"outsideCount", value("outside_count")},
            {"prediction", {{"seed", value("cluster_seed_center")}, {"seedRadius", value("cluster_seed_radius")}, {"frame", value("cluster_frame_center")}, {"frameRadius", value("cluster_frame_radius")}}},
            {"axis", axis}, {"seedText", value("seed_text")}, {"grid", grid},
            {"tv", {{"enabled", n("tv_enabled") != 0}, {"current", value("tv_current")}, {"inRange", n(observations() ? "observation_tv_in_range" : "tv_current_in_range") != 0},
                {"prediction", value("tv_prediction")}, {"radius", value("tv_prediction_radius")}, {"counts", tv_counts}, {"cells", tv}}},
            {"current", {{"seed", value("hit_seed_offset")}, {"frame", integer(normalize(n("hit_frame_error")))}, {"hitSeed", value("hit_seed_offset")},
                {"hitFrame", value("hit_frame_error")}, {"inRange", property(observations() ? "observation_in_range" : "_current_in_range") != 0}, {"inDeadZone", n("stable_result") != 0}}},
            {"context", {{"seedTolerance", value("seed_tolerance")}, {"targetIndex", value("target_index")}, {"seedMaxIndex", value("seed_max_index")},
                {"game", value("game")}, {"seedMode", value("seed_mode")}, {"enterTv", n("enter_tv") != 0}, {"tvFrameCost", value("tv_frame_cost")}}},
            {"stable", {{"type", value("stable_type")}, {"count", value("stable_count")}, {"threshold", value("stable_threshold")},
                {"seed", value("stable_seed_difference")}, {"frame", value("stable_frame_difference")}, {"result", n("stable_result") != 0}}},
            {"count", integer(!observations() || state.at("observation_has_point").get<bool>() ? display_count(n("hit_seed_offset"), normalize(n("hit_frame_error"))) : N(0))}};
        if (observations()) {
            N calibration_count = 0, tv_count = 0;
            for (const auto& row : state.at("counts")) for (const auto& cell : row) calibration_count += number(cell);
            for (const auto& cell : state.at("tv_counts")) tv_count += number(cell);
            result["confirmedCount"] = value("confirmed_count"); result["unconfirmedCount"] = value("unconfirmed_count");
            result["calibrationCount"] = integer(calibration_count); result["calibration"] = value("calibration");
            result["current"]["confirmed"] = value("observation_confirmed"); result["current"]["hasPoint"] = value("observation_has_point");
            result["current"]["reason"] = value("observation_reason"); result["tv"]["calibrationCount"] = integer(tv_count);
        }
        return result;
    }
    void publish() const { if (update) update(snapshot()); }
    void print(const std::string& value = "") const { if (emit && !update) emit(value + "\n"); }
    N read_count() { const N value = cell_count(); set("count", value); return value; }
    N add_count() {
        const N seed = n("seed_difference"), frame = n("frame_difference");
        if (in_axis(seed) && in_axis(frame)) state["counts"][slot(seed)][slot(frame)] = integer(cell_count(seed, frame) + 1);
        return read_count();
    }
    int record_hit() {
        if (!observations()) set("reverse_count", n("reverse_count") + 1);
        if (!observations() && (!in_axis(n("hit_seed_offset")) || !in_axis(normalize(n("hit_frame_error"))))) { set("outside_count", n("outside_count") + 1); publish(); }
        if (!in_axis(n("hit_seed_offset"))) return 0;
        set("seed_difference", n("hit_seed_offset")); set("frame_difference", normalize(n("hit_frame_error")));
        if (!in_axis(n("frame_difference"))) return 0;
        if (n("enter_tv") == 1 && n("hit_frame_error") != n("frame_difference")) {
            print(); print("【BINGO TV归一化】"); print("原始帧误差: " + n("hit_frame_error").str() + " 帧"); print("归一化帧偏移: " + n("frame_difference").str() + " 帧");
        }
        add_count(); set("_current_in_range", 1); publish(); return 1;
    }
    bool start_observation(const N& round) {
        if (!observations()) { state["observation_enabled"] = true; set("reverse_count", 0); set("outside_count", 0); }
        if (!state.at("last_observation_round").is_null() && n("last_observation_round") == round) return false;
        set("last_observation_round", round); set("reverse_count", n("reverse_count") + 1); return true;
    }
    Json record_observation(const Json& args) {
        if (!start_observation(number(args[0]))) return state.at("observation_in_range");
        state["observed"] = true;
        const N seed = number(args[1]), frame = number(args[2]), enter = number(args[3]), period = number(args[4]);
        const bool confirmed = number(args[5]) != 0, seed_trusted = number(args[6]) != 0, frame_trusted = number(args[7]) != 0,
            tv_trusted = number(args[8]) != 0, frozen = number(args[9]) != 0, skipped = number(args[10]) != 0;
        set("hit_seed_offset", seed); set("hit_frame_error", frame); set("enter_tv", enter); set("tv_frame_cost", period);
        set("tv_enabled", enter != 0 ? 1 : 0); set("tv_current", enter != 0 ? calculate("带符号整除四舍五入", frame, period) : N(0));
        state["observation_confirmed"] = confirmed; state["observation_has_point"] = true;
        const N normalized = normalize(frame); const bool inside = in_axis(seed) && in_axis(normalized);
        set("observation_in_range", confirmed && inside ? 1 : 0);
        set("observation_tv_in_range", confirmed && enter != 0 && in_axis(n("tv_current")) ? 1 : 0);
        if (confirmed) {
            set("confirmed_count", n("confirmed_count") + 1);
            if (inside) state["observation_counts"][slot(seed)][slot(normalized)] = integer(display_count(seed, normalized) + 1);
            else set("outside_count", n("outside_count") + 1);
            if (n("observation_tv_in_range") != 0) {
                auto& cell = state["observation_tv_counts"][slot(n("tv_current"))]; cell = integer(number(cell) + 1);
            }
        } else set("unconfirmed_count", n("unconfirmed_count") + 1);
        state["observation_reason"] = n("observation_in_range") != 0 ? "" : !confirmed ? "落点尚未确认" : "落点超出 ±4 图表范围";
        if (skipped) {
            set("_current_in_range", 0); set("tv_current_in_range", 0);
            for (auto key : {"cluster_seed_radius", "cluster_frame_radius", "tv_prediction_radius"}) set(key, -1);
        }
        const std::string reason = skipped ? "路径离群，本轮跳过校准" : frozen ? "非目标 Seed 的小幅剩余帧被冻结" :
            !seed_trusted && !frame_trusted ? "Seed 与帧偏差未通过路径可信判断" : !seed_trusted ? "Seed 偏差未通过路径可信判断" : !frame_trusted ? "帧偏差未通过路径可信判断" : "";
        state["calibration"] = {{"seedTrusted", seed_trusted}, {"frameTrusted", frame_trusted}, {"tvTrusted", tv_trusted},
            {"frameFrozen", frozen}, {"skipped", skipped}, {"inRange", property("_current_in_range") != 0}, {"tvInRange", n("tv_current_in_range") != 0}, {"reason", reason}};
        publish(); return state.at("observation_in_range");
    }
    int record_unresolved(const N& round) {
        if (!start_observation(round)) return 0;
        state["observed"] = true; set("unconfirmed_count", n("unconfirmed_count") + 1);
        state["observation_confirmed"] = false; state["observation_has_point"] = false;
        for (auto key : {"observation_in_range", "observation_tv_in_range", "_current_in_range", "tv_current_in_range"}) set(key, 0);
        for (auto key : {"cluster_seed_radius", "cluster_frame_radius", "tv_prediction_radius"}) set(key, -1);
        state["observation_reason"] = "候选尚未消歧";
        state["calibration"] = {{"inRange", false}, {"tvInRange", false}, {"skipped", true}, {"reason", "候选尚未消歧，本轮未校准"}};
        publish(); return 0;
    }
    int record_tv_hit() {
        const N current = n("tv_current");
        if (n("tv_enabled") == 0 || !in_axis(current)) { set("tv_current_in_range", 0); return 0; }
        state["tv_counts"][slot(current)] = integer(number(state["tv_counts"][slot(current)]) + 1);
        set("tv_current_in_range", 1); publish(); return 1;
    }
    int in_dead_zone() const {
        if (property("_current_in_range") == 0) return 0;
        const N seed = n("hit_seed_offset"), frame = n("hit_frame_error"), low = n("frame_dead_zone_negative"), high = n("frame_dead_zone_positive");
        if (seed < n("seed_dead_zone_negative") || seed > n("seed_dead_zone_positive")) return 0;
        if (frame >= low && frame <= high) return 1;
        if (n("enter_tv") == 1) {
            const N first = -1 - n("tv_negative_rounds"), end = 2 + n("tv_positive_rounds"), cost = n("tv_frame_cost");
            for (N k = first; k < end; ++k) {
                if ((k - first) % 128 == 0) check();
                if (k == 0) continue;
                const N centre = k * cost;
                if (frame >= centre - low && frame <= centre + high) return 1;
            }
        }
        return 0;
    }
    int missed_cell() { state["cell"] = inside(n("seed_difference"), n("frame_difference")) ? "　ｏ" : "　．"; return 1; }
    int counted_cell() { if (n("count") <= 0) return missed_cell(); state["cell"] = "　" + count_digit(n("count")); return 1; }
    int update_cell() {
        read_count();
        if (n("seed_difference") == 0 && n("frame_difference") == 0) { state["cell"] = n("hit_seed_offset") == 0 && n("hit_frame_error") == 0 ? "　＠" : "　＋"; return 1; }
        if (n("seed_difference") == n("hit_seed_offset") && n("frame_difference") == normalize(n("hit_frame_error"))) {
            state["cell"] = property("_current_in_range") != 0 ? "　" + count_digit(n("count"), true) : "　ｘ"; return 1;
        }
        return counted_cell();
    }
    N read_tv_count() {
        const N column = n("tv_column"), value = in_axis(column) ? number(state.at("tv_counts")[slot(column)]) : N(0);
        set("_tv_count", value); return value;
    }
    int update_tv_cell() {
        read_tv_count(); const N column = n("tv_column"), count = property("_tv_count"); std::string cell = column == 0 ? "　＋" : "　．";
        if (n("tv_prediction") - n("tv_prediction_radius") <= column && column <= n("tv_prediction") + n("tv_prediction_radius")) cell = "　ｏ";
        if (count > 0) cell = "　" + count_digit(count);
        if (column == n("tv_current")) cell = "　" + (n("tv_current_in_range") != 0 ? count_digit(count, true) : "ｘ");
        state["tv_cell"] = cell; return 1;
    }
    int row_seed_text() {
        const N row = n("row_offset"); state["seed"] = in_axis(row) ? state.at("seed_text")[slot(row)] : Json(""); return 1;
    }
    int row_difference_text() {
        const N row = n("row_offset");
        state["row_text"] = in_axis(row) && row < 0 ? "－" + digits[(-row).convert_to<size_t>()] :
            in_axis(row) && row > 0 ? "＋" + digits[row.convert_to<size_t>()] : row == 0 ? "　０" : " ?";
        return 1;
    }
    int output_row() {
        row_seed_text(); row_difference_text(); std::string cells;
        for (int frame : axis) { set("seed_difference", n("row_offset")); set("frame_difference", frame); update_cell(); cells += state.at("cell").get<std::string>(); }
        print(state.at("row_text").get<std::string>() + "　　" + cells); return 1;
    }
    int output_tv() {
        if (n("tv_enabled") == 0) return 0;
        print("TV帧　　－４－３－２－１　０＋１＋２＋３＋４"); std::string cells;
        for (int column : axis) { set("tv_column", column); update_tv_cell(); cells += state.at("tv_cell").get<std::string>(); }
        print("TV帧　　" + cells); return 1;
    }
    int output() {
        print(); print("【BINGO】"); if (property("_current_in_range") == 0) { print(); print("命中未进入BINGO范围"); }
        print(); print("横轴: 消耗帧偏移，表格范围 ±4");
        if (n("enter_tv") == 1) print("TV模式: 横轴为距最近死区中心(0/±" + n("tv_frame_cost").str() + " 帧)的偏移");
        print("纵轴: Seed 距离差，表格范围 ±4"); print(); print("图例: ＋目标中心 ＠命中中心 ①本轮命中 ２累计命中 ｘ本轮命中未计入 ｏ剩余帧/TV帧下轮命中预测 ．簇外");
        print(); print("消耗帧　－４－３－２－１　０＋１＋２＋３＋４"); print("Seed");
        for (int row : axis) { set("row_offset", row); output_row(); }
        print(); output_tv(); publish(); return 1;
    }
    N add_dead_zone() {
        if (!(n("seed_dead_zone_negative") <= n("seed_difference") && n("seed_difference") <= n("seed_dead_zone_positive") &&
            n("frame_dead_zone_negative") <= n("frame_difference") && n("frame_difference") <= n("frame_dead_zone_positive"))) return 0;
        set("stable_count", n("stable_count") + cell_count()); return n("stable_count");
    }
    N stats_axis(bool seed_row) {
        set("stable_count", 0);
        if (seed_row) set("seed_difference", n("hit_seed_offset")); else set("frame_difference", normalize(n("hit_frame_error")));
        for (int value : axis) { set(seed_row ? "frame_difference" : "seed_difference", value); add_dead_zone(); }
        return n("stable_count");
    }
    int stable_cluster() {
        set("stable_type", 0); set("stable_seed_difference", n("hit_seed_offset")); set("stable_frame_difference", n("hit_frame_error")); set("stable_count", 0);
        set("stable_result", in_dead_zone());
        if (n("stable_result") == 0) return 0;
        if (n("hit_seed_offset") != 0 && stats_axis(true) >= n("stable_threshold")) { set("stable_type", 1); return 1; }
        if (n("hit_frame_error") != 0 && stats_axis(false) >= n("stable_threshold")) { set("stable_type", 2); return 2; }
        return 0;
    }
    int stable_reason() {
        print(); print("【BINGO稳定校准】");
        if (n("stable_type") == 1) { print("条件: 同Seed行在死区内累计达到 " + n("stable_threshold").str() + " 次"); print("Seed距离: " + n("stable_seed_difference").str()); }
        else if (n("stable_type") == 2) { print("条件: 同消耗帧列在死区内累计达到 " + n("stable_threshold").str() + " 次"); print("消耗帧偏移: " + n("stable_frame_difference").str() + " 帧"); }
        print("累计命中: " + n("stable_count").str()); publish(); return 1;
    }
    Json call(const std::string& name, const Json& args) {
        auto assign = [&](std::initializer_list<const char*> fields) { size_t i = 0; for (auto field : fields) set(field, number(args.at(i++))); };
        if (name == "PythonBINGO记录观察") return record_observation(args);
        if (name == "PythonBINGO记录未消歧") return record_unresolved(number(args[0]));
        if (name == "PythonBINGOTV观察计入") return state.at("observation_tv_in_range");
        if (name == "设置BINGO上下文") {
            assign({"hit_seed_offset", "hit_frame_error", "frame_dead_zone", "frame_dead_zone_negative", "frame_dead_zone_positive", "seed_tolerance",
                "target_index", "seed_max_index", "game", "seed_mode", "enter_tv", "tv_frame_cost", "tv_positive_rounds", "tv_negative_rounds"});
            state["observed"] = true; set("_current_in_range", 0); set("tv_current_in_range", 0);
            set("observation_in_range", 0); set("observation_tv_in_range", 0); publish(); return 1;
        }
        if (name == "设置BINGO簇") { assign({"cluster_seed_center", "cluster_seed_radius", "cluster_frame_center", "cluster_frame_radius"}); publish(); return 1; }
        if (name == "设置BINGOTV帧轴") { assign({"tv_enabled", "tv_current", "tv_prediction", "tv_prediction_radius"}); set("tv_current_in_range", 0); publish(); return 1; }
        if (name == "设置BINGOSeed文本") {
            auto values = Json::array(); for (size_t i = 0; i < 9; ++i) values.push_back(i < args.size() ? ecs::python_string(args[i]) : "");
            state["seed_text"] = values; publish(); return 1;
        }
        if (name == "记录BINGO命中") return record_hit();
        if (name == "记录BINGOTV帧命中") return record_tv_hit();
        if (name == "输出BINGO") return output();
        if (name == "输出BINGOTV帧轴") return output_tv();
        if (name == "输出BINGO行") return output_row();
        if (name == "更新BINGO行Seed文本") return row_seed_text();
        if (name == "更新BINGO行差文本") return row_difference_text();
        if (name == "更新BINGO格子文本") return update_cell();
        if (name == "获取Seed死区") { const N value = number(args[0]); set("seed_dead_zone", value); set("seed_dead_zone_negative", value); set("seed_dead_zone_positive", value); return 0; }
        if (name == "获取Seed单边死区") { const N low = number(args[0]), high = number(args[1]); set("seed_dead_zone", low > high ? low : high); set("seed_dead_zone_negative", low); set("seed_dead_zone_positive", high); return 0; }
        if (name == "BINGO归一化帧差") return integer(normalize(number(args[0])));
        if (name == "更新BINGO未命中格子文本") return missed_cell();
        if (name == "更新BINGO次数文本") return counted_cell();
        if (name == "更新BINGO带圈次数文本") { state["cell"] = "　" + count_digit(n("count"), true); return 1; }
        if (name == "更新BINGOTV帧格子") return update_tv_cell();
        if (name == "更新BINGOTV帧次数文本") { state["tv_cell"] = "　" + count_digit(property("_tv_count")); return 1; }
        if (name == "更新BINGOTV帧带圈次数文本") { state["tv_cell"] = "　" + count_digit(property("_tv_count"), true); return 1; }
        if (name == "BINGO当前命中是否在表格") return integer(property("_current_in_range"));
        if (name == "BINGO当前命中是否在死区") return in_dead_zone();
        if (name == "累加BINGO死区格次数") return integer(add_dead_zone());
        if (name == "读取BINGOTV帧次数") return integer(read_tv_count());
        if (name == "统计BINGO当前Seed行死区次数") return integer(stats_axis(true));
        if (name == "统计BINGO当前帧列死区次数") return integer(stats_axis(false));
        if (name == "检查BINGO稳定簇") return stable_cluster();
        if (name == "输出BINGO稳定簇触发原因") return stable_reason();
        if (name == "清空BINGO记录") {
            state["observed"] = false; reset_counts();
            reset_observations();
            for (auto key : {"reverse_count", "outside_count", "_current_in_range", "tv_current_in_range", "stable_type", "stable_count", "stable_result"}) set(key, 0);
            publish(); return 1;
        }
        if (name == "读取BINGO次数") return integer(read_count());
        if (name == "增加BINGO次数") return integer(add_count());
        throw Error("METHOD_NOT_FOUND", "Unknown BINGO callback: " + name);
    }
};
BingoSession::BingoSession(Emit log, std::function<void(const Json&)> update, std::function<bool()> cancelled)
    : impl_(std::make_shared<Impl>(std::move(log), std::move(update), std::move(cancelled))) {}
ScriptCallbacks BingoSession::callbacks() const {
    ScriptCallbacks callbacks;
    for (const auto& [name, arity] : signatures) callbacks[name] = [state = impl_, name, arity](const Json& args) {
        if (!args.is_array() || (name != "设置BINGOSeed文本" && args.size() != arity)) throw Error("INVALID_ARGUMENT", "Invalid argument count for " + name);
        return state->call(name, args);
    };
    return callbacks;
}
Json BingoSession::state() const { return impl_->state; }
Json bingo_command(const Json& params) {
    Json logs = Json::array(), updates = Json::array(), results = Json::array();
    std::function<void(const Json&)> update;
    if (params.value("structured", true)) update = [&](const Json& value) { updates.push_back(value); };
    BingoSession bingo([&](const std::string& value) { logs.push_back(value); }, update); const auto callbacks = bingo.callbacks();
    for (const auto& call : params.at("calls")) {
        try { results.push_back({{"result", callbacks.at(call.at("name").get<std::string>())(call.at("args"))}}); }
        catch (const Error& error) { results.push_back({{"error", {{"type", error.code}, {"message", error.what()}}}}); }
        catch (const ecs::ScriptError& error) { results.push_back({{"error", {{"type", error.type}, {"message", error.what()}}}}); }
    }
    return {{"results", results}, {"logs", logs}, {"updates", updates}, {"state", bingo.state()}};
}
}

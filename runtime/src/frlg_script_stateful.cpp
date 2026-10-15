#include "frlg_script_stateful.hpp"
#include "frlg_vote.hpp"
#include "frlg_main_reverse.hpp"
#include "frlg_bingo.hpp"
#include "frlg_egg_reverse.hpp"
#include "frlg_calibration.hpp"
#include "ecs_value.hpp"

namespace poke::frlg {
ScriptCallbacks stateful_extern_functions(const std::filesystem::path& root, const Emit& emit_log,
    const std::function<void(const Json&)>& emit_bingo, const std::function<bool()>& cancelled) {
    ScriptCallbacks out;
    auto merge_owned = [&out](const auto& owner, const ScriptCallbacks& values) {
        for (const auto& [name, callback] : values) out[name] = [owner, callback](const Json& input) { return callback(input); };
    };
    const auto tables = table_extern_functions(root);
    std::shared_ptr<VoteSession> vote;
    if (std::filesystem::is_regular_file(root / L"python_vote.json")) {
        vote = std::make_shared<VoteSession>(tables, std::filesystem::is_regular_file(root / L"seed_tables.json"));
        merge_owned(vote, vote->callbacks());
    }
    if (std::filesystem::is_regular_file(root / L"python_bingo.json")) {
        auto bingo = std::make_shared<BingoSession>(emit_log, emit_bingo, cancelled);
        merge_owned(bingo, bingo->callbacks());
    }
    if (std::filesystem::is_regular_file(root / L"python_egg_reverse.json")) {
        auto egg = std::make_shared<EggReverseSession>(tables, cancelled);
        merge_owned(egg, egg->callbacks());
    }
    std::shared_ptr<MainReverseSession> reverse;
    if (std::filesystem::is_regular_file(root / L"python_main_reverse.json")) {
        if (!vote || !std::filesystem::is_regular_file(root / L"seed_tables.json")) throw std::runtime_error("主脚本 Python 反查缺少 Seed 表或投票会话");
        reverse = std::make_shared<MainReverseSession>(tables, vote, emit_log, [cancelled] {
            if (cancelled && cancelled()) throw ecs::ScriptError("ScriptCancelled", "脚本已取消");
        });
        merge_owned(reverse, reverse->callbacks());
    }
    const auto calibration=calibration_extern_functions(root,tables,reverse,emit_log,emit_bingo);
    out.insert(calibration.begin(),calibration.end());
    return out;
}
}

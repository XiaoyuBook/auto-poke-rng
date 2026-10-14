#include "frlg_script_stateful.hpp"
#include "frlg_vote.hpp"
#include "frlg_bingo.hpp"
#include "frlg_egg_reverse.hpp"
#include <array>
#include <filesystem>
#include <iostream>
#include <stdexcept>

using namespace poke;
using namespace poke::frlg;

namespace {
void check(bool condition, const char* expression) {
    if (!condition) throw std::runtime_error(expression);
}

Json call(const ScriptCallbacks& callbacks, const std::string& name, std::initializer_list<Json> values) {
    const auto found = callbacks.find(name);
    if (found == callbacks.end()) throw std::runtime_error("missing callback: " + name);
    return found->second(Json(values));
}
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const auto root = std::filesystem::path(wide(argv[1]));
        auto bingo_updates = Json::array();
        auto callbacks = stateful_extern_functions(root, {}, [&](const Json& state) {
            bingo_updates.push_back(state);
        });
        // This test exercises the calculation kernels. Production registration
        // requires each project's sidecar and is covered by ScriptRunner tests.
        VoteSession vote(table_extern_functions(root), true);
        const auto vote_callbacks = vote.callbacks();
        callbacks.insert(vote_callbacks.begin(), vote_callbacks.end());
        BingoSession bingo({}, [&](const Json& state) { bingo_updates.push_back(state); });
        const auto bingo_callbacks = bingo.callbacks();
        callbacks.insert(bingo_callbacks.begin(), bingo_callbacks.end());
        EggReverseSession egg(table_extern_functions(root));
        const auto egg_callbacks = egg.callbacks();
        callbacks.insert(egg_callbacks.begin(), egg_callbacks.end());

        // Frozen from tests/frlg-stateful-migration.py's Python session probe.
        check(call(callbacks, "投票设置配置", {2, 5, 0, 1, 0, 2, 1, 2, 5, 4, 3}) == 1, "vote config");
        check(call(callbacks, "投票投候选", {0, 1, 0, 0, 1, 0, 0}) == 1, "vote candidate");
        check(call(callbacks, "投票设置帧窗", {1, 0, 0}) == 1, "vote sample");
        check(call(callbacks, "投票决策", {0, 0, 0}) == 1, "vote decide");
        check(call(callbacks, "投票取帧最高堆", {}) == 1, "vote peak");
        check(call(callbacks, "投票取帧领先", {}) == 1, "vote lead");
        check(call(callbacks, "投票取帧中心", {}) == 0, "vote center");
        check(call(callbacks, "投票取联合领先", {}) == 1, "vote joint lead");
        call(callbacks, "投票记真值解", {1, 0});
        call(callbacks, "投票记真值解", {1, 0});
        check(call(callbacks, "投票更新停糖", {}) == 1, "vote truth stop");
        check(call(callbacks, "投票取停糖原因", {}) == 1, "vote stop reason");

        call(callbacks, "共同区设置严格模式", {1});
        const std::array<std::vector<std::array<int, 3>>, 4> rounds{{
            {{100, 10, 1}, {108, 12, 2}},
            {{102, 11, 3}, {111, 15, 4}},
            {{99, 9, 5}, {110, 14, 6}},
            {{200, 99, 7}},
        }};
        for (const auto& round : rounds) {
            call(callbacks, "共同区开始扫描", {});
            for (const auto& pair : round) call(callbacks, "共同区收集配对", {pair[0], pair[1], pair[2]});
            call(callbacks, "共同区提交", {});
        }
        call(callbacks, "共同区开始扫描", {});
        call(callbacks, "共同区收集配对", {104, 13, 8});
        check(call(callbacks, "共同区选择本轮配对", {}) == 0, "common select");
        check(call(callbacks, "共同区预测ADV", {50, 2}) == 8, "common prediction");
        check(call(callbacks, "共同区候选加权距离", {8, 13, 2, 3}) == 30, "common distance");

        call(callbacks, "设置BINGO上下文", {0, 0, 0, 0, 0, 0, 100, 200, 1, 0, 0, 0, 0, 0});
        check(call(callbacks, "记录BINGO命中", {}) == 1, "bingo hit");
        check(!bingo_updates.empty(), "bingo update");
        check(bingo_updates.back().at("count") == 1, "bingo count");
        check(bingo_updates.back().at("current").at("inRange") == true, "bingo range");

        call(callbacks, "孵蛋反查_设置双亲", {31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31, 31});
        check(call(callbacks, "孵蛋反查_设置观察IV", {1, 0, 31, 0, 31, 0, 31, 0, 31, 0, 31, 0, 31}) == 1, "egg observation");
        check(call(callbacks, "孵蛋反查_执行", {0, 0x1234, 0x1234, 0, 2, 0, 2, 0, 0, 11, 70, 5}) == 6, "egg hits");
        check(call(callbacks, "孵蛋反查_取总命中数", {}) == 6, "egg total");
        check(call(callbacks, "孵蛋反查_取结果Held帧", {-1}) == -1, "egg invalid result");
        std::cout << "FRLG stateful Vote/common/BINGO/Egg callbacks: passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}

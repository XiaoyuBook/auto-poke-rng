#include "frlg_main_reverse.hpp"
#include "ecs_runtime.hpp"
#include <algorithm>
#include <iostream>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)

int main() {
    using namespace poke;
    try {
        const Json initial = {{"候HI",0},{"候LO",1144},{"当前反查算法",101},
            {"野生PID尝试上限",500},{"性别阈值",127},{"目标全国图鉴编号",10}};
        auto vote = std::make_shared<frlg::VoteSession>(frlg::ScriptCallbacks{}, false);
        frlg::MainReverseSession session({}, vote);
        auto callbacks = session.callbacks();
        for (const auto& [key,value] : initial.items()) callbacks.at("Python反查写整数")(Json::array({key,value}));
        const auto args = Json::array({"按算法生成个体"});
        const auto generate = callbacks.at("Python反查执行入口");
        generate(args);
        const auto expected = session.snapshot();
        CHECK(expected["state"]["野生PID尝试"] == 205);
        CHECK(expected["state"]["个体性格"] == 1);
        const auto cycles = [&](int limit) {
            callbacks.at("Python反查写整数")(Json::array({"野生PID尝试上限",limit}));
            ULONG64 start{}, end{};
            CHECK(QueryThreadCycleTime(GetCurrentThread(), &start));
            for (int i = 0; i < 500; ++i) generate(args);
            CHECK(QueryThreadCycleTime(GetCurrentThread(), &end));
            return end - start;
        };
        std::vector<ULONG64> short_work, long_work;
        for (int i = 0; i < 5; ++i) { short_work.push_back(cycles(1)); long_work.push_back(cycles(500)); }
        std::sort(short_work.begin(), short_work.end()); std::sort(long_work.begin(), long_work.end());
        CHECK(session.snapshot() == expected);
        std::cout << "205 vs 1 PID-attempt CPU-cycle growth: " << double(long_work[2])/short_work[2] << "x\n";
        // Most published state is identical work; retries should stay local.
        CHECK(long_work[2] < short_work[2] * 8);

        size_t checks = 0;
        frlg::MainReverseSession cancelled({}, vote, {}, [&] { if (++checks == 2) throw ecs::ScriptError("ScriptCancelled", "test stop"); });
        auto stopped = cancelled.callbacks();
        for (const auto& [key,value] : initial.items()) stopped.at("Python反查写整数")(Json::array({key,value}));
        bool caught = false;
        try { stopped.at("Python反查执行入口")(args); }
        catch (const ecs::ScriptError& error) { caught = error.type == "ScriptCancelled"; }
        CHECK(caught);
        const auto state = cancelled.snapshot()["state"];
        CHECK(state["野生PID尝试"] == 63);
        CHECK(state["个体性格"] == 9);
        CHECK(state["野生PID找到"] == 0);
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

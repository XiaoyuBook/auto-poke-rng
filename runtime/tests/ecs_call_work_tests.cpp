#include "ecs_runtime.hpp"
#include <algorithm>
#include <iostream>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)
int main() {
    using namespace poke;
    using namespace poke::ecs;
    try {
        RuntimeOptions options; options.random_word = [] { return 0U; };
        const auto direct = compile("$a=0\nFOR 10000\n$a=$a+1\nNEXT\n", "direct.ecs");
        const auto call = compile("FUNC 增加($x: INT): INT\nRETURN $x+1\nENDFUNC\n$a=0\nFOR 10000\n$a=增加($a)\nNEXT\n", "call.ecs");
        const auto cycles = [&](const Program& program) {
            ULONG64 start{}, end{};
            CHECK(QueryThreadCycleTime(GetCurrentThread(), &start));
            const auto result = evaluate(program, options);
            CHECK(QueryThreadCycleTime(GetCurrentThread(), &end));
            CHECK(result == 10000);
            return end - start;
        };
        std::vector<ULONG64> direct_work, call_work;
        for (int i = 0; i < 5; ++i) { direct_work.push_back(cycles(direct)); call_work.push_back(cycles(call)); }
        std::sort(direct_work.begin(), direct_work.end()); std::sort(call_work.begin(), call_work.end());
        std::cout << "Function vs inline CPU-cycle ratio: " << double(call_work[2])/direct_work[2] << "x\n";
        CHECK(call_work[2] < direct_work[2] * 4);

        const auto nested = compile(
            "FUNC 嵌套($n: INT): INT\nFOR 2\nWHILE $n>0\nIF $n==1\nRETURN 7\nENDIF\n"
            "RETURN 嵌套($n-1)+1\nEND\nNEXT\nRETURN 99\nENDFUNC\n"
            "$a=嵌套(4)\n$b=嵌套(0)\n$c=嵌套(2)\n$result=$a*10000+$b*100+$c\n", "nested.ecs");
        CHECK(evaluate(nested, options) == 109908);
        const auto no_return = compile("FUNC 空(): VOID\n$x=1\nENDFUNC\nCALL 空()\n", "empty.ecs");
        CHECK(evaluate(no_return, options).is_null());
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

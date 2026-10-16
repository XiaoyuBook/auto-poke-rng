#include "stop_wait.hpp"
#include <future>
#include <iostream>

#define CHECK(condition) do { if (!(condition)) throw std::runtime_error(#condition); } while (0)

int main() {
    using namespace poke;
    try {
        { StopWait wait; std::stop_source source; source.request_stop();
          CHECK(wait.wait(source.get_token(), INFINITE) == WAIT_OBJECT_0); }
        { StopWait wait; std::stop_source source; std::promise<void> entered;
          auto result = std::async(std::launch::async, [&] { entered.set_value(); return wait.wait(source.get_token(), INFINITE); });
          entered.get_future().wait(); source.request_stop();
          CHECK(result.wait_for(2s) == std::future_status::ready);
          CHECK(result.get() == WAIT_OBJECT_0); }
        { StopWait wait; std::stop_source source;
          Handle parent(CreateEventW(nullptr, TRUE, FALSE, nullptr)); CHECK(parent.get());
          CHECK(wait.wait(source.get_token(), 0, parent.get()) == WAIT_TIMEOUT);
          SetEvent(parent.get()); CHECK(wait.wait(source.get_token(), INFINITE, parent.get()) == WAIT_OBJECT_0 + 1);
          source.request_stop(); CHECK(wait.wait(source.get_token(), INFINITE, parent.get()) == WAIT_OBJECT_0); }
        std::cout << "Stop before/during wait, timeout, parent signal and stop priority: passed\n";
    } catch (const std::exception& error) { std::cerr << error.what() << '\n'; return 1; }
}

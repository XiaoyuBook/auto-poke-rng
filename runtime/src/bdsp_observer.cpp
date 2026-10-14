#include "bdsp_observer.hpp"
#include "bdsp_starter.hpp"

namespace poke::automation {
StarterObserver::~StarterObserver(){close();join();}
bool StarterObserver::cancelled()const{return io_.cancelled&&io_.cancelled();}
void StarterObserver::start(){thread_=std::thread([this]{run();});}
void StarterObserver::close(){stopped_=true;changed_.notify_all();}
void StarterObserver::join(){if(thread_.joinable())thread_.join();}
void StarterObserver::set_enabled(bool enabled){std::lock_guard lock(mutex_);++generation_;enabled_=enabled;text_.reset();observed_at_=0;}
void StarterObserver::wait(double seconds){
    if(io_.wait){io_.wait(seconds);return;}
    std::unique_lock lock(mutex_);changed_.wait_for(lock,std::chrono::duration<double>(seconds),[&]{return stopped_.load();});
}
std::optional<std::string> StarterObserver::latest()const{
    std::lock_guard lock(mutex_);
    if(error_)try{std::rethrow_exception(error_);}catch(const std::exception& e){std::throw_with_nested(Error("RuntimeError","御三家对话识别失败: "+std::string(e.what())));}
    return io_.monotonic()-observed_at_>2.0?std::nullopt:text_;
}
void StarterObserver::run(){
    struct Completion{std::atomic<bool>& flag;~Completion(){flag=true;}} completion{finished_};
    std::optional<std::string> previous;uint64_t repeated=0;std::optional<uint64_t> previous_generation;
    while(!stopped_&&!cancelled()){
        bool enabled;uint64_t generation;
        {std::lock_guard lock(mutex_);enabled=enabled_;generation=generation_;}
        if(!enabled){wait(.1);continue;}
        std::string current;
        try{current=normalize_starter_dialog(io_.read());}catch(...){
            std::lock_guard lock(mutex_);
            if(generation!=generation_||!enabled_||stopped_||cancelled())continue;
            error_=std::current_exception();return;
        }
        if(stopped_||cancelled())return;
        {
            std::lock_guard lock(mutex_);if(generation!=generation_||!enabled_)continue;
            if(previous_generation!=generation){previous.reset();repeated=0;}
            repeated=previous==current?repeated+1:1;previous=current;previous_generation=generation;
            text_=repeated>=2?std::optional<std::string>(current):std::nullopt;observed_at_=io_.monotonic();
        }
        wait(.1);
    }
}
Json StarterObserver::snapshot()const{
    std::lock_guard lock(mutex_);Json error;
    if(error_)try{std::rethrow_exception(error_);}catch(const std::exception& e){error=e.what();}
    return {{"text",text_?Json(*text_):Json(nullptr)},{"observed_at",observed_at_},{"error",error},{"enabled",enabled_},{"generation",generation_},{"stopped",stopped_.load()}};
}
}

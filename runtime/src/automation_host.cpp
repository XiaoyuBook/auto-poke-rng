#include "automation_host.hpp"
#include "automation_utilities.hpp"
#include "bdsp_dialog.hpp"
#include "bdsp_capture.hpp"
#include "bdsp_tid.hpp"
#include "bdsp_static.hpp"
#include "bdsp_starter.hpp"
#include "bdsp_observer.hpp"
#include "bdsp_reverse.hpp"
#include "bdsp_shiny.hpp"
#include "shared_frames.hpp"
#include "ecs_value.hpp"
#include <wincrypt.h>
#include <opencv2/imgcodecs.hpp>
#include <atomic>
#include <condition_variable>
#include <map>
#include <thread>
#include <format>

namespace poke::automation {
namespace {
const Json& required(const Json& object, const std::string& key) {
    if (object.is_array()) throw Error("TypeError", "list indices must be integers or slices, not str");
    if (object.is_string()) throw Error("TypeError", "string indices must be integers, not 'str'");
    if (!object.is_object()) throw Error("TypeError", "'" + python_type(object) + "' object is not subscriptable");
    if (!object.contains(key)) throw Error("KeyError", ecs::repr(Json(key)));
    return object.at(key);
}
// Specialization of the existing script-host request transport for the BDSP
// request/error/stop contract. It owns no camera, controller or OCR model.
struct Session {
    std::istream& input;
    Emit emit;
    Json config;
    HostServices services;
    std::atomic<bool> cancelled = false;
    std::stop_source cancellation;
    std::string stop_reason = "用户停止";
    std::unique_ptr<TidRunner> tid;
    std::unique_ptr<StaticRunner> fixed;
    const std::thread::id owner=std::this_thread::get_id();
    std::vector<std::unique_ptr<StarterObserver>> observers;
    std::vector<std::shared_ptr<ShinyScript>> scripts;
    std::optional<std::string> battle_script;
    bool battle=false;
    Json terminal;
    std::mutex mutex;
    std::condition_variable changed;
    uint64_t counter = 0;
    struct Reply { bool ready = false; Json response; };
    std::map<uint64_t, std::shared_ptr<Reply>> pending;
    Session(std::istream& input, Emit emit, Json config, HostServices services)
        : input(input), emit(std::move(emit)), config(std::move(config)), services(std::move(services)) {}
    double clock() const { return services.monotonic ? services.monotonic() : monotonic_seconds(); }
    double wall() const { return services.wall_time ? services.wall_time() : wall_time(); }
    std::optional<std::string> cancellation_reason() {
        std::lock_guard lock(mutex); return cancelled ? std::optional<std::string>(stop_reason) : std::nullopt;
    }
    void check() {
        if (cancelled) {
            // OCR and hit scripts also call check(). Only the workflow thread
            // may mutate either runner or publish its final stopped progress.
            if(std::this_thread::get_id()==owner){if(tid)tid->should_stop();if(fixed)fixed->should_stop();}
            throw Error("Cancelled", "自动流程已停止");
        }
    }
    void stop(const std::string& reason = "用户停止") {
        { std::lock_guard lock(mutex); if (!cancelled) stop_reason = reason; cancelled = true; }
        cancellation.request_stop(); changed.notify_all();
    }
    void shutdown(){
        stop();for(auto& observer:observers)observer->close();
        for(auto& observer:observers)observer->join();
        for(auto& script:scripts)script->join();
        observers.clear();scripts.clear();
    }
    void listen() {
        std::string line;
        while (std::getline(input, line)) {
            try {
                const auto message = Json::parse(line);
                if (message.value("command", std::string()) == "stop") {
                    const auto reason = message.value("reason", Json(nullptr)); stop(ecs::truth(reason) ? ecs::python_string(reason) : "用户停止"); continue;
                }
                if(message.value("event",std::string())=="battle"){
                    {std::lock_guard lock(mutex);if(battle_script&&message.value("scriptId",Json(nullptr))==Json(*battle_script))battle=true;}
                    changed.notify_all();continue;
                }
                if (!message.contains("id") || !message.at("id").is_number_unsigned()) continue;
                {
                    std::lock_guard lock(mutex);
                    const auto found = pending.find(message.at("id").get<uint64_t>());
                    if (found != pending.end()) { found->second->response = message; found->second->ready = true; }
                }
                changed.notify_all();
            } catch (const std::exception&) { stop(); }
        }
        stop();
    }
    Json request(const std::string& method, const Json& params) {
        check();
        auto reply = std::make_shared<Reply>(); uint64_t id;
        { std::lock_guard lock(mutex); id = ++counter; pending.emplace(id, reply); }
        try {
            emit({{"event", "request"}, {"id", id}, {"method", method}, {"params", params}});
            std::unique_lock lock(mutex);
            changed.wait(lock, [&] { return reply->ready || cancelled.load(); });
            pending.erase(id); lock.unlock(); check();
            const auto& response = reply->response;
            if (response.contains("error") && ecs::truth(response.at("error"))) throw Error("RuntimeError", ecs::python_string(response.at("error")));
            return response.value("result", Json(nullptr));
        } catch (...) { std::lock_guard lock(mutex); pending.erase(id); throw; }
    }
    void sleep(double seconds) {
        if (services.sleep) { services.sleep(seconds); check(); return; }
        std::unique_lock lock(mutex);
        changed.wait_for(lock, std::chrono::duration<double>(std::max(0.0, seconds)), [&] { return cancelled.load(); });
        lock.unlock();
        check();
    }
    cv::Mat frame() {
        check();
        if(services.latest_frame)return services.latest_frame();
        try {
            SharedFrameReader reader(required(required(config, "video"), "sharedMemory"));
            auto value = reader.read(false, 500).frame;
            if (!value) throw Error("RuntimeError", "公共视频源没有可用的新画面");
            return value->bgr;
        } catch (const SharedFrameSystemError& error) {
            wchar_t buffer[2048]{};
            const auto length = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr,
                error.system_error, MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT), buffer, DWORD(std::size(buffer)), nullptr);
            const auto message = length ? ecs::encode_utf8(ecs::trim(ecs::codepoints(utf8(std::wstring(buffer, length))))) : "Windows error";
            const auto type = error.system_error == ERROR_FILE_NOT_FOUND || error.system_error == ERROR_PATH_NOT_FOUND ? "FileNotFoundError"
                : error.system_error == ERROR_ACCESS_DENIED ? "PermissionError" : "OSError";
            throw Error(type, "[WinError " + std::to_string(error.system_error) + "] " + message);
        }
    }
    Json ocr_operation(const cv::Mat& image, const std::string& operation, Json options=Json::object()) {
        std::vector<unsigned char> png;
        if (!cv::imencode(".png", image, png)) throw Error("RuntimeError", "OCR 图像编码失败");
        DWORD length = 0;
        constexpr DWORD flags = CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF;
        if (!CryptBinaryToStringA(png.data(), DWORD(png.size()), flags, nullptr, &length)) throw Error("RuntimeError", "OCR 图像编码失败");
        std::string encoded(length, '\0');
        if (!CryptBinaryToStringA(png.data(), DWORD(png.size()), flags, encoded.data(), &length)) throw Error("RuntimeError", "OCR 图像编码失败");
        if (!encoded.empty() && encoded.back() == '\0') encoded.pop_back();
        Json params = {{"imageBase64", encoded}, {"operation", operation}};params.update(options);
        return request("ocr", params);
    }
    Json ocr(const cv::Mat& image,const std::string& field){return ocr_operation(image,"text",field.empty()?Json::object():Json{{"field",field}});}
    void log(const std::string& message){emit({{"event","log"},{"message",message}});}
    void progress(const Json& value){emit({{"event","progress"},{"progress",value},{"clock",clock()},{"wall",wall()}});}
    static std::string identifier(){std::string result;for(const auto c:uuid())if(c!='{'&&c!='}'&&c!='-')result+=c>='A'&&c<='F'?char(c-'A'+'a'):c;return result;}
    void calibrate() {
        emit({{"event", "ready"}});
        DialogIo io;
        io.capture = [&] { return frame(); };
        io.read = [&](const cv::Mat& image) { return required(ocr(image, "shiny_dialog"), "text"); };
        io.second_read = [&](const cv::Mat& image) { return required(ocr(image, "starter_battle"), "text"); };
        io.monotonic = [&] { return clock(); };
        io.sleep = [&](double seconds) { sleep(seconds); };
        io.stopped = [&] { return cancelled.load(); };
        emit({{"event", "result"}, {"result", calibrate_dialog(required(config, "species").get<int>(), io)}});
    }
    static double wall_time() {
        FILETIME value; GetSystemTimeAsFileTime(&value);
        const auto ticks = (uint64_t(value.dwHighDateTime) << 32) | value.dwLowDateTime;
        const auto ns = (ticks - 116444736000000000ULL) * 100;
        return ns % 1'000'000'000 == 0 ? static_cast<double>(ns / 1'000'000'000) : static_cast<double>(ns) / 1e9;
    }
    Json capture(const Json& previous = nullptr, bool tid_mode = false, bool exit_scene = false) {
        std::unique_ptr<SharedFrameReader> reader;
        CaptureIo io;
        io.emit = emit;
        io.identifier = [] {
            std::string result;
            for (const char c : uuid()) if (c != '{' && c != '}' && c != '-') result += c >= 'A' && c <= 'F' ? char(c - 'A' + 'a') : c;
            return result;
        };
        if (services.capture_id) io.identifier = services.capture_id;
        io.check = [&] { check(); };
        io.open = [&] { reader = std::make_unique<SharedFrameReader>(required(required(config, "video"), "sharedMemory")); };
        io.close = [&] { reader.reset(); };
        io.read = [&] { return reader->read(true, 250); };
        if (services.frame_open) io.open = services.frame_open;
        if (services.frame_close) io.close = services.frame_close;
        if (services.frame_read) io.read = services.frame_read;
        io.monotonic = [&] { return clock(); };
        io.perf_counter = [] { const auto ns = now_ns(); return ns % 1'000'000'000 == 0 ? double(ns / 1'000'000'000) : double(ns) / 1e9; };
        if (services.perf_counter) io.perf_counter = services.perf_counter;
        io.wall_time = [&] { return wall(); }; io.sleep = [&](double seconds) { sleep(seconds); }; io.stop = cancellation.get_token();
        try { return capture_seed(config, previous, tid_mode, exit_scene, io); }
        catch (const SharedFrameSystemError& error) {
            wchar_t buffer[2048]{};
            const auto length = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr,
                error.system_error, MAKELANGID(LANG_NEUTRAL, SUBLANG_DEFAULT), buffer, DWORD(std::size(buffer)), nullptr);
            const auto message = length ? ecs::encode_utf8(ecs::trim(ecs::codepoints(utf8(std::wstring(buffer, length))))) : "Windows error";
            const auto type = error.system_error == ERROR_FILE_NOT_FOUND || error.system_error == ERROR_PATH_NOT_FOUND ? "FileNotFoundError"
                : error.system_error == ERROR_ACCESS_DENIED ? "PermissionError" : "OSError";
            throw Error(type, "[WinError " + std::to_string(error.system_error) + "] " + message);
        } catch (const Error& error) {
            if (error.code.starts_with("FRAME_")) throw Error("RuntimeError", error.what());
            throw;
        }
    }
    bool recover_zoom() {
        DialogIo io; io.capture = [&] { return frame(); };
        io.read = [&](const cv::Mat& image) { return required(ocr(image, ""), "text"); };
        io.monotonic = [&] { return clock(); }; io.sleep = [&](double seconds) { sleep(seconds); }; io.stopped = [&] { return cancelled.load(); };
        return recover_zoom_overlay(io, [&](const std::string& text, const std::string& name) { request("script", {{"text", text}, {"name", name}, {"scriptId", nullptr}}); });
    }
    Json shiny(const std::string& text,const std::string& name,double threshold,bool selection=false){
        const auto id=services.script_id?services.script_id():identifier();
        {std::lock_guard lock(mutex);battle_script=id;battle=false;}
        auto clear=[&]{std::lock_guard lock(mutex);battle_script.reset();};
        auto action=[this,text,name,id,selection]{
            if(selection)request("starter_action",{{"action","select"},{"scriptId",id}});
            else request("script",{{"text",text},{"name",name},{"scriptId",id}});
        };
        auto completed=[this,id](bool failed){emit({{"event","shiny"},{"scriptId",id},{"kind","script"},{"status",failed?"failed":"done"}});};
        auto script=services.shiny_script?services.shiny_script(action,completed):std::make_shared<AsyncShinyScript>(action,completed);
        scripts.push_back(script);
        ShinyIo io;io.emit=emit;io.check=[&]{check();};
        io.stop_script=[&]{request("stop_script",{{"scriptId",id}});};
        io.battle_wait=[&](double seconds){std::unique_lock lock(mutex);changed.wait_for(lock,std::chrono::duration<double>(seconds),[&]{return battle||cancelled.load();});return battle;};
        io.dialog.capture=[&]{return frame();};io.dialog.read=[&](const cv::Mat& image){return required(ocr(image,"shiny_dialog"),"text");};
        io.dialog.second_read=[&](const cv::Mat& image){return required(ocr(image,"starter_battle"),"text");};
        io.dialog.monotonic=[&]{return clock();};io.dialog.sleep=[&](double seconds){sleep(seconds);};io.dialog.stopped=[&]{return cancelled.load();};
        try{auto result=monitor_shiny(required(config,"species"),threshold,id,*script,io);clear();script->join();scripts.pop_back();return result;}
        catch(...){clear();throw;}
    }
    Json reverse(const Json& seed,const Json& target){
        ReverseIo io;io.emit=emit;io.request=[&](const std::string& method,const Json& params){return request(method,params);};
        io.sleep=[&](double seconds){sleep(seconds);};
        io.ocr=[&](const std::string& operation,int expansion){return ocr_operation(frame(),operation,operation=="stats"?Json{{"expansion",expansion}}:Json::object());};
        return reverse_lookup(config.at("scripts").at("reverse"),seed,target,config.at("parameters").value("fixed_delay",Json(100)),io);
    }
    Json starter(const Json& seed,const Json& target,int64_t delay){
        check();recover_zoom();check();
        std::erase_if(observers,[](const auto& observer){if(!observer->finished())return false;observer->join();return true;});
        ObserverIo observation;observation.cancelled=[&]{return cancelled.load();};observation.monotonic=[&]{return clock();};
        observation.read=[&]{const auto image=crop_starter_dialog(frame());return image.empty()?Json(""):required(ocr(image,""),"text");};
        auto observer=std::make_unique<StarterObserver>(observation);auto* reader=observer.get();observers.push_back(std::move(observer));
        StarterIo io;io.latest=[reader]{return reader->latest();};io.on_balls=[reader]{reader->close();};io.observe=[reader](bool enabled){reader->set_enabled(enabled);};
        io.monotonic=[&]{return clock();};io.sleep=[&](double seconds){sleep(seconds);};io.stopped=[&]{return cancelled.load();};
        io.script=[&](const std::string& text,const std::string&){
            const int duration=text=="A 100\n"?100:text=="A 200\n"?200:0;
            if(!duration)throw Error("ValueError","御三家对白按键无效");request("starter_action",{{"action","press"},{"durationMs",duration}});
        };
        io.position=[&]{check();const auto started=clock();request("starter_action",{{"action","position"}});check();log(std::format("御三家·光标提前定位完成，请求耗时 {:.3f}ms",(clock()-started)*1000));};
        io.on_press=[&](const Json& timing){
            const auto previous=timing.at("since_previous_press_ms");const auto gap=previous.is_null()?std::string("首次"):std::format("{:.3f}ms",previous.get<double>());
            log(std::format("{}：接管后 {:.3f}ms，距上次 A 请求 {}，按住 {}ms，请求耗时 {:.3f}ms，调度迟到 {:.3f}ms",timing.at("name").get<std::string>(),timing.at("elapsed_ms").get<double>(),gap,ecs::python_string(timing.at("hold_ms")),timing.at("controller_request_ms").get<double>(),timing.at("late_ms").get<double>()));
        };
        io.progress=[&](const std::string& stage,const std::string& message,int64_t current){
            if(fixed->should_stop())return;
            Json updates={{"starter_stage",stage},{"current_advances",current},{"remaining_to_trigger",ecs::integer_value(ecs::integer(target.at("raw_target_advances"))-delay-current)},{"activity_kind","starter"}};
            if(fixed->progress.at("starter_stage")!=stage)fixed->set_progress("运行撞闪脚本",message,updates);
            else{updates["log_message"]=message;fixed->progress.update(updates);progress(fixed->progress);}
        };
        reader->start();
        try{StarterFlow flow(seed,target,delay,required(config,"species"),required(config,"blink"),io);const auto text=flow.run();reader->close();check();return shiny(text,"御三家全自动·选择",required(config.at("parameters"),"shiny_threshold_seconds"),true);}
        catch(...){reader->close();throw;}
    }
    void run_static(){
        auto settings=config;auto& parameters=settings["parameters"];const auto& scripts=required(settings,"scripts");
        const auto species=required(config,"species");parameters["target_species"]=species;
        const auto start=required(parameters,"start").get<std::string>();
        if(start!="script"&&start!="capture"&&start!="reidentify")throw Error("KeyError",ecs::repr(Json(start)));
        bool body=false;for(const auto& filter:required(parameters,"filters"))body=body||required(filter,"heightMin")>0||required(filter,"heightMax")<255||required(filter,"weightMin")>0||required(filter,"weightMax")<255;
        parameters["has_body_filters"]=body;
        if(parameters.value("starter_automation",false)){
            if(!starter_species(species)||scripts.value("seed",Json(nullptr)).is_null()||scripts.value("reverse",Json(nullptr)).is_null())throw Error("RuntimeError","御三家全自动内置配置无效");
        }else validate_static_scripts(scripts,parameters);
        std::optional<BlinkRng> current;if(start=="reidentify")current.emplace(seed_words(required(required(config,"blink"),"seed")));
        StaticIo io;
        io.current_seed=[&]{const auto seed=current->payload();const auto pair=seed.at("pair");return static_seed(seed,0,config.at("blink").at("npc"),pair[0].get<std::string>()+" "+pair[1].get<std::string>(),clock());};
        io.capture=[&]{return capture();};io.reidentify=[&](const Json& seed){return capture(seed);};io.exit_reidentify=[&](const Json& seed){return capture(seed,false,true);};
        io.search=[&](const Json& seed,const Json& lead,const Json& nature){return search_rows(seed,lead,nature,nullptr,[&](const std::string& method,const Json& params){return request(method,params);});};io.search_sync=io.search;
        io.script=[&](const std::string& text,const std::string& name){request("script",{{"text",text},{"name",name},{"scriptId",nullptr}});};
        io.shiny=[&](const std::string& text,const std::string& name,double threshold){return shiny(text,name,threshold);};
        io.reverse=[&](const Json& seed,const Json& target){return reverse(seed,target);};io.starter=[&](const Json& seed,const Json& target,int64_t delay){return starter(seed,target,delay);};
        io.delay=[&]{const auto result=estimate_delay_profile(request("delay_profile",Json::object())).at("value");emit({{"event","delay"},{"value",result}});return ecs::integer(result).convert_to<int64_t>();};
        io.record=[&](const Json& values){request("delay_record",{{"candidates",values}});};io.zoom=[&]{return recover_zoom();};
        io.monotonic=[&]{return clock();};io.sleep=[&](double seconds){sleep(seconds);};io.log=[&](const std::string& message){log(message);};io.progress=[&](const Json& value){progress(value);};
        io.history=[&](const std::string& name,const Json& args){emit({{"event","history"},{"name",name},{"args",args}});};io.external_stop=[&]{return cancelled.load();};
        io.debug_time=[] {SYSTEMTIME time;GetLocalTime(&time);return std::format("{:02}:{:02}:{:02}",time.wHour,time.wMinute,time.wSecond);};
        fixed=std::make_unique<StaticRunner>(settings,io);emit({{"event","ready"}});
        while(!cancelled){const auto& value=fixed->run();if(value.at("phase")=="已完成"||value.at("phase")=="失败"){
            terminal={{"event","done"},{"status",value.at("phase")=="失败"?"failed":"completed"},{"message",value.at("log_message")}};return;
        }}check();
    }
    void run_tid() {
        TidIo io;
        io.capture = [&] { return capture(nullptr, true); };
        io.script = [&](const std::string& text, const std::string& name) { request("script", {{"text", text}, {"name", name}, {"scriptId", nullptr}}); };
        io.zoom = [&] { return recover_zoom(); };
        io.monotonic = [&] { return clock(); }; io.wall_time = [&] { return wall(); }; io.sleep = [&](double seconds) { sleep(seconds); };
        io.log = [&](const std::string& message) { emit({{"event", "log"}, {"message", message}}); };
        io.progress = [&](const Json& value) { emit({{"event", "progress"}, {"progress", value}, {"clock", clock()}, {"wall", wall()}}); };
        io.external_stop = [&] { return cancellation_reason(); };
        tid = std::make_unique<TidRunner>(config, io);
        emit({{"event", "ready"}});
        while (!cancelled) {
            const auto& progress = tid->run();
            if (progress.at("phase") == "已完成" || progress.at("phase") == "失败") {
                terminal={{"event", "done"}, {"status", progress.at("phase") == "失败" ? "failed" : "completed"}, {"message", progress.at("log_message")}}; return;
            }
        }
        check();
    }
};
}
void run_host(std::istream& input, const Emit& emit, const Json& config, HostServices services) {
    const auto command = config.value("command", std::string());
    if (command == "tid-preview" || command == "delay-estimate") { run_utility_host(input, emit, config); return; }
    auto session = std::make_shared<Session>(input, emit, config, std::move(services));
    std::thread([session] { session->listen(); }).detach();
    try { if (command == "calibrate") session->calibrate(); else if(config.value("kind",std::string())=="tid")session->run_tid();else session->run_static(); }
    catch (const std::exception& error) { session->terminal={{"event", "done"}, {"status", session->cancelled ? "stopped" : "failed"}, {"message", error.what()}}; }
    session->shutdown();if(!session->terminal.is_null())emit(session->terminal);
}
}

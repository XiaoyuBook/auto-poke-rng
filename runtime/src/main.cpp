#include "capture.hpp"
#include "audio.hpp"
#include "controller.hpp"
#include "pokefinder_static.hpp"
#include "ocr.hpp"
#include "image_labels.hpp"
#include "blink.hpp"
#include "keyboard.hpp"
#include "ecs.hpp"
#include "frlg_script_compute.hpp"
#include "script_host.hpp"
#include "script_logs.hpp"
#include "script_diagnostics.hpp"
#include "frlg_ocr_names.hpp"
#include "frlg_script_flow.hpp"
#include "frlg_vote.hpp"
#include "frlg_main_reverse.hpp"
#include "frlg_bingo.hpp"
#include "frlg_egg_reverse.hpp"
#include "frlg_audio.hpp"
#include "frlg_audio_observer.hpp"
#include "audio_reader.hpp"
#include "automation_utilities.hpp"
#include "automation_host.hpp"
#include <iostream>

int main(int argc,char** argv) {
    using namespace poke;
    bool test_mode=false; DWORD parent=0; std::string role="video";
    bool run_script=false;
    for (int i=1;i<argc;++i) {
        if (std::string(argv[i])=="--test-mode") test_mode=true;
        if (std::string(argv[i])=="--parent-pid" && i+1<argc) parent=std::stoul(argv[++i]);
        if (std::string(argv[i])=="--role" && i+1<argc) role=argv[++i];
        if (std::string(argv[i])=="--run") run_script=true;
    }
    std::mutex output;
    Emit emit=[&](const Json& value) { std::lock_guard lock(output); std::cout<<value.dump()<<std::endl; };
    try {
        if (role!="video" && role!="audio" && role!="controller" && role!="rng" && role!="ocr" && role!="image" && role!="blink" && role!="keyboard" && role!="script" && role!="automation") throw Error("INVALID_ARGUMENT","Unknown runtime role");
        Handle parent_handle(parent ? OpenProcess(SYNCHRONIZE,FALSE,parent) : nullptr);
        if (parent && !parent_handle.get()) throw Error("PARENT_MISSING","Cannot observe parent process");
        std::unique_ptr<CaptureService> capture;
        std::unique_ptr<AudioService> audio;
        std::unique_ptr<ControllerService> controller;
        std::unique_ptr<PokeFinderStaticService> rng;
        std::unique_ptr<OcrService> ocr;
        std::unique_ptr<BlinkService> blink;
        std::unique_ptr<KeyboardService> keyboard;
        if (role=="video") capture=std::make_unique<CaptureService>(emit,test_mode);
        else if (role=="audio") audio=std::make_unique<AudioService>(emit,test_mode);
        else if (role=="controller") controller=std::make_unique<ControllerService>(emit,test_mode);
        else if(role=="rng") rng=std::make_unique<PokeFinderStaticService>();
        else if(role=="ocr") ocr=std::make_unique<OcrService>();
        else if(role=="blink") blink=std::make_unique<BlinkService>(emit);
        else if(role=="keyboard") keyboard=std::make_unique<KeyboardService>(emit);
        if ((role=="script" || role=="automation") && run_script) {
            std::jthread guard([&](std::stop_token stop) {
                while (!stop.stop_requested()) {
                    if (parent_handle.get() && WaitForSingleObject(parent_handle.get(),100)==WAIT_OBJECT_0) ExitProcess(0);
                    if (!parent_handle.get()) std::this_thread::sleep_for(100ms);
                }
            });
            emit({{"event","runtime.ready"},{"protocol",1},{"role",role}});
            std::string startup;
            if (!std::getline(std::cin,startup)) return 0;
            if (role=="script") { ScriptHost host(std::cin,emit); host.run(Json::parse(startup)); }
            else automation::run_host(std::cin,emit,Json::parse(startup));
            return 0;
        }
        std::jthread guard([&](std::stop_token stop) {
            while (!stop.stop_requested()) {
                if (parent_handle.get() && WaitForSingleObject(parent_handle.get(),100)==WAIT_OBJECT_0) {
                    // Best-effort neutral release; an unplugged or wedged controller cannot acknowledge it.
                    if(controller) {
                        std::atomic<bool> released=false;
                        std::thread([&] {controller->emergency_release();released=true;}).detach();
                        auto deadline=Clock::now()+2s;
                        while(!released && Clock::now()<deadline) std::this_thread::sleep_for(10ms);
                        ExitProcess(0); // Also bounds a wedged serial driver during emergency release.
                    }
                    ExitProcess(0);
                }
                if (!parent_handle.get()) std::this_thread::sleep_for(100ms);
            }
        });
        emit({{"event",ocr?"ocr.ready":"runtime.ready"},{"protocol",1},{"role",role}});
        std::string line;
        while (std::getline(std::cin,line)) {
            Json id=nullptr;
            try {
                if (line.size()>(role=="image"?33:ocr?17:role=="script"?7:blink?2:1)*1024*1024) throw Error("INVALID_ARGUMENT","Request too large");
                auto request=Json::parse(line); id=request.at("id");
                if (request.value("version",0)!=1) throw Error("PROTOCOL_VERSION","Unsupported protocol version");
                auto method=ocr?request.value("method",std::string("ocr.inspect")):request.at("method").get<std::string>();
                if (method=="shutdown") { emit({{"id",id},{"ok",true},{"result",Json::object()}}); break; }
                auto params=request.value("params",Json::object());
                if (role == "automation") {
                    if (method != "automation.command") throw Error("UNKNOWN_METHOD", "Unknown automation method: " + method);
                    emit({{"id",id},{"ok",true},{"result",automation::utility_command(params)}}); continue;
                }
                if (role == "script" && method == "script.logs") {
                    emit({{"id",id},{"ok",true},{"result",script_logs_command(params)}}); continue;
                }
                if (role == "script" && method == "script.phases") {
                    emit({{"id",id},{"ok",true},{"result",script_phases_command(params)}}); continue;
                }
                if (role == "script" && method == "script.ocr_names") {
                    emit({{"id",id},{"ok",true},{"result",frlg::ocr_names_command(params)}}); continue;
                }
                if (role == "script" && method == "script.flow") {
                    emit({{"id",id},{"ok",true},{"result",frlg::script_flow_command(params)}}); continue;
                }
                if (role == "script" && method == "script.vote") {
                    emit({{"id",id},{"ok",true},{"result",frlg::vote_command(params)}}); continue;
                }
                if (role == "script" && method == "script.reverse") {
                    emit({{"id",id},{"ok",true},{"result",frlg::main_reverse_command(params)}}); continue;
                }
                if (role == "script" && method == "script.bingo") {
                    emit({{"id",id},{"ok",true},{"result",frlg::bingo_command(params)}}); continue;
                }
                if (role == "script" && method == "script.egg_reverse") {
                    emit({{"id",id},{"ok",true},{"result",frlg::egg_reverse_command(params)}}); continue;
                }
                if (role == "script" && method == "script.audio_diagnostic") {
                    emit({{"id",id},{"ok",true},{"result",frlg_audio::diagnostic_command(params)}}); continue;
                }
                if (role == "script" && method == "script.audio_reader") {
                    emit({{"id",id},{"ok",true},{"result",audio_reader_command(params)}}); continue;
                }
                if (role == "script" && method == "script.audio_trace") {
                    emit({{"id",id},{"ok",true},{"result",frlg_audio::audio_trace_command(params)}}); continue;
                }
                auto result=capture ? capture->command(method,params) : audio ? audio->command(method,params) : controller ? controller->command(method,params) : ocr ? ocr->command(method,params) : blink ? blink->command(method,params) : keyboard ? keyboard->command(method,params) : role=="image" ? image_label_command(method,params) : role=="script" ? ((method=="script.compute"||method=="script.compute_run") ? frlg::script_compute_command(method,params) : method=="script.tables" ? frlg::script_tables_command(method,params) : ecs::compiler_command(method,params)) : rng->command(method,params);
                emit({{"id",id},{"ok",true},{"result",std::move(result)}});
            } catch (const ecs::ScriptError& error) { auto details=error.json();details["code"]=error.type;emit({{"id",id},{"ok",false},{"error",details}}); }
              catch (const Error& error) { emit({{"id",id},{"ok",false},{"error",{{"code",error.code},{"message",error.what()}}}}); }
              catch (const std::exception& error) { emit({{"id",id},{"ok",false},{"error",{{"code","INVALID_ARGUMENT"},{"message",error.what()}}}}); }
        }
    } catch (const std::exception& error) { emit({{"event",role=="ocr"?"ocr.error":"runtime.fatal"},{"message",error.what()}}); return 1; }
    return 0;
}

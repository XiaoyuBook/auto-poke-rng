#include "script_host.hpp"
#include "script_logs.hpp"
#include "script_diagnostics.hpp"
#include "fingerprint.hpp"
#include "ecs_runtime.hpp"
#include "ecs_value.hpp"
#include "frlg_script_compute.hpp"
#include "frlg_script_stateful.hpp"
#include "image_label_assets.hpp"
#include "ocr.hpp"
#include "shared_frames.hpp"
#include <atomic>
#include <condition_variable>
#include <fstream>
#include <map>
#include <sstream>
#include <thread>

namespace poke {
namespace {
struct Reply {
    std::mutex mutex;
    std::condition_variable changed;
    bool ready=false;
    Json value;
    std::string error;
};
struct Channel {
    std::istream* input;
    Emit emit;
    Emit diagnostic;
    std::atomic<bool> cancelled=false;
    std::atomic<uint64_t> next_id=1;
    std::mutex mutex;
    std::map<uint64_t,std::shared_ptr<Reply>> pending;
    void wake_cancelled() {
        std::lock_guard lock(mutex);
        for (auto& [id,reply]:pending) { std::lock_guard reply_lock(reply->mutex); reply->ready=true; reply->error="脚本已停止"; reply->changed.notify_all(); }
    }
    void listen() {
        std::string line;
        while (std::getline(*input,line)) {
            try {
                const auto message=Json::parse(line);
                if (message.value("command",std::string())=="stop") { cancelled=true; wake_cancelled(); continue; }
                if (!message.contains("id")) continue;
                const auto id=message.at("id").get<uint64_t>(); std::shared_ptr<Reply> reply;
                { std::lock_guard lock(mutex); auto found=pending.find(id); if(found!=pending.end())reply=found->second; }
                if (!reply) continue;
                { std::lock_guard lock(reply->mutex); reply->ready=true; if(message.contains("error")) reply->error=message["error"].is_string()?message["error"].get<std::string>():message["error"].dump(); else reply->value=message.value("result",Json(nullptr)); }
                reply->changed.notify_all();
            } catch (...) { cancelled=true; wake_cancelled(); }
        }
        cancelled=true; wake_cancelled();
    }
    Json call(const std::string& method,const Json& params) {
        if (cancelled) throw ecs::ScriptError("ScriptCancelled","脚本已取消");
        const auto id=next_id.fetch_add(1); auto reply=std::make_shared<Reply>();
        { std::lock_guard lock(mutex); pending.emplace(id,reply); }
        emit({{"event","request"},{"id",id},{"method",method},{"params",params}});
        const auto started = now_ns();
        diagnostic({{"kind", "controller.request"}, {"requestId", id}, {"method", method}, {"params", params}});
        std::unique_lock lock(reply->mutex);
        while (!reply->ready && !cancelled) reply->changed.wait_for(lock,std::chrono::milliseconds(50));
        const auto error = reply->error;
        const auto value = reply->value;
        lock.unlock(); // Cancellation takes the channel lock before a reply lock.
        { std::lock_guard guard(mutex); pending.erase(id); }
        if (cancelled) throw ecs::ScriptError("ScriptCancelled","脚本已取消");
        Json result = {{"kind", "controller.reply"}, {"requestId", id}, {"elapsedMs", diagnostic_milliseconds(double(now_ns() - started) / 1e6)}};
        if (!error.empty()) result["error"] = error;
        diagnostic(result);
        if (!error.empty()) throw std::runtime_error(error);
        return value;
    }
};
std::string source_name(const std::string& source,const std::filesystem::path& root) {
    const std::filesystem::path path(wide(source));
    if (!root.empty()) { const auto relative=path.lexically_relative(root); if(!relative.empty() && *relative.begin()!=L"..") return utf8(relative.generic_wstring()); }
    return source;
}
void preflight(const Json& node) {
    if (node.is_object()) {
        const auto kind = node.value("node", std::string());
        if ((kind == "Call" || kind == "CallStatement") && ecs::upper(ecs::codepoints(node.at("name"))) == U"AMIIBO")
            throw std::runtime_error("当前公共运行时尚未接入 AMIIBO，脚本未执行任何按键");
        for (const auto& value : node) preflight(value);
    } else if (node.is_array()) for (const auto& value : node) preflight(value);
}
Json point_event(const ecs::ExecutionPoint& point,const std::filesystem::path& root,
                const std::map<std::string,std::vector<std::string>>& source_lines) {
    Json loops=Json::array(); for(const auto& loop:point.loops) loops.push_back({{"source",source_name(loop.location.source,root)},{"line",loop.location.line},{"column",loop.location.column},{"iteration",loop.iteration},{"total",loop.total}});
    Json result={{"event","script.progress"},{"source",source_name(point.location.source,root)},{"line",point.location.line},{"column",point.location.column},{"action",point.action},{"loops",loops},{"text",""}};
    if (const auto found=source_lines.find(point.location.source); found!=source_lines.end() && point.location.line>0 && static_cast<size_t>(point.location.line)<=found->second.size()) result["text"]=found->second[point.location.line-1];
    if(point.caller) result["caller"]={{"source",source_name(point.caller->source,root)},{"line",point.caller->line}}; else result["caller"]=nullptr;
    return result;
}
std::shared_ptr<const Frame> latest_frame(SharedFrameReader& reader,std::shared_ptr<const Frame>& previous) {
    if(auto result=reader.read(false,1000).frame) previous=result;
    if(!previous) throw Error("FRAME_STOPPED","视频帧暂不可用");
    return previous;
}
}
void ScriptHost::run(const Json& config) {
    ScriptLogs logs(config, emit_);
    auto channel=std::make_shared<Channel>(); channel->input=&input_; channel->emit=emit_;
    std::thread([channel]{channel->listen();}).detach();
    const auto name=config.value("name",std::string("<script>"));
    const auto root=std::filesystem::path(wide(config.value("rootDirectory",std::string())));
    const auto script_dir=std::filesystem::path(wide(config.value("scriptDir",std::string())));
    Json done={{"event","script.done"},{"status","completed"}};
    bool acquired=false;
    std::map<std::string,std::vector<std::string>> source_lines;
    std::mutex trace_mutex;
    std::optional<ecs::ExecutionPoint> latest_point;
    uint64_t trace_generation = 0, published_generation = 0;
    std::atomic<bool> trace_finished = false;
    std::thread reporter;
    std::unique_ptr<ScriptPhases> phases;
    Emit diagnostic = [&](const Json& data) {
        if (config.value("diagnostics", Json(false)) != true) return;
        auto event = data;
        event.update({{"event", "script.diagnostic"},
            {"hostTimestamp", std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count()},
            {"monotonicNs", std::to_string(now_ns())}});
        {
            std::lock_guard lock(trace_mutex);
            if (latest_point) event["location"] = {{"source", source_name(latest_point->location.source, root)},
                {"line", latest_point->location.line}, {"column", latest_point->location.column}, {"action", latest_point->action}};
        }
        emit_(event);
    };
    channel->diagnostic = diagnostic;
    bool compiled = false;
    try {
        const auto original_text = config.at("text").get<std::string>();
        const auto program=ecs::compile(ecs::preview_aliases(original_text),name,script_dir);
        compiled = true;
        for (const auto& library : program.libraries) source_lines[library.source] = ecs::split_lines(library.text);
        source_lines[name] = ecs::split_lines(original_text);
        const auto metadata=program.metadata();
        if (config.value("diagnostics", Json(false)) == true) {
            Json sources = Json::array();
            auto record_source = [&](const std::string& source) {
                std::string joined;
                bool first = true;
                for (const auto& line : source_lines.at(source)) { if (!first) joined += '\n'; joined += line; first = false; }
                sources.push_back({{"source", source_name(source, root)}, {"sha256", sha256(joined)}});
            };
            for (const auto& library : program.libraries) record_source(library.source);
            record_source(name);
            auto fields = [&](const char* section, std::initializer_list<const char*> keys) {
                const auto value = config.value(section, Json::object()); Json result = Json::object();
                for (const auto key : keys) result[key] = value.is_object() ? value.value(key, Json(nullptr)) : Json(nullptr);
                return result;
            };
            diagnostic({{"kind", "script.preflight"}, {"name", name}, {"sources", sources}, {"runtimeFiles", script_runtime_files()},
                {"video", fields("video", {"status", "session", "width", "height"})},
                {"audio", fields("audio", {"status", "session", "sampleRate", "channels"})}});
        }
        preflight(program.json());
        std::unique_ptr<SharedFrameReader> frames;
        std::shared_ptr<const Frame> cached_frame;
        ImageLabelCollection labels;
        std::map<std::string,ImageLabel> materialized;
        std::unique_ptr<OcrReader> ocr;
        if (metadata.value("requires_video",false)) {
            const auto video=config.value("video",Json::object());
            if(!video.contains("sharedMemory")) throw Error("VIDEO_REQUIRED","脚本需要搜图或 OCR，请先连接视频源");
            frames=std::make_unique<SharedFrameReader>(video.at("sharedMemory"));
            labels=load_image_labels({script_dir});
            const auto first=latest_frame(*frames,cached_frame);
            for(const auto& name_value:metadata.at("external_labels")) {
                const auto label_name=name_value.get<std::string>(); auto found=labels.labels.find(label_name);
                if(found==labels.labels.end()) throw Error("IMAGE_LABEL_ERROR","找不到搜图标签: "+label_name);
                materialized.emplace(label_name,found->second.preflight(first->bgr));
            }
            if(metadata.value("has_ocr",false) || std::any_of(materialized.begin(),materialized.end(),[](const auto& item){return item.second.method==107;})) ocr=std::make_unique<OcrReader>();
        }
        auto externs=frlg::all_script_extern_functions(script_dir,[channel]{return channel->cancelled.load();});
        auto stateful=frlg::stateful_extern_functions(script_dir,
            [&logs](const std::string& message){ logs.consume(message); },
            [this](const Json& state){ emit_({{"event","script.bingo"},{"state",state}}); },
            [channel]{ return channel->cancelled.load(); });
        externs.insert(stateful.begin(),stateful.end());
        ecs::RuntimeOptions options; options.extern_functions=externs;
        options.cancelled=[channel]{return channel->cancelled.load();};
        options.print=[&logs](const std::string& message,bool newline){logs.consume(message+(newline?"\n":""));};
        options.alert=[&logs](const std::string& message){logs.consume(message);};
        options.wait=[channel](int64_t milliseconds){
            if (milliseconds < 0) throw std::invalid_argument("等待时间不能小于 0");
            channel->call("controller.sequence",{{"actions",Json::array({{{"kind","wait"},{"duration_ms",milliseconds}}})}});
        };
        options.beep=[](int64_t frequency,int64_t duration){if(!::Beep(DWORD(frequency),DWORD(std::max<int64_t>(0,duration)))) throw std::runtime_error("Failed to beep");};
        options.trace=[&](const ecs::ExecutionPoint& point){
            { std::lock_guard lock(trace_mutex); latest_point=point; ++trace_generation; }
            if (phases) phases->observe(point);
        };
        options.device=[channel](const std::string& operation,const Json& args){
            if(operation=="press_buttons"||operation=="release_buttons") { channel->call("controller.key",{{"key",args.at(0)},{"down",operation=="press_buttons"}}); return; }
            if(operation=="set_stick") { channel->call("controller.stick",{{"side",args.at(0)},{"x",args.at(1)},{"y",args.at(2)}}); return; }
            if(operation=="click_buttons") { channel->call("controller.sequence",{{"actions",Json::array({{{"kind","button"},{"key",args.at(0)},{"down",true}},{{"kind","wait"},{"duration_ms",args.at(1)}},{{"kind","button"},{"key",args.at(0)},{"down",false}}})}}); return; }
            if(operation=="click_stick") { channel->call("controller.sequence",{{"actions",Json::array({{{"kind","stick"},{"side",args.at(0)},{"x",args.at(1)},{"y",args.at(2)}},{{"kind","wait"},{"duration_ms",args.at(3)}},{{"kind","stick"},{"side",args.at(0)},{"x",128},{"y",128}}})}}); return; }
            throw std::runtime_error("当前运行时未提供 Amiibo 切换");
        };
        if(frames) {
            for(auto& [label_name,label]:materialized) options.external_getters[label_name]=[&,label_name]{
                const auto frame=latest_frame(*frames,cached_frame); LabelOcrReader reader;
                if(ocr) reader=[&](const cv::Mat& image){const auto result=ocr->read(image);return std::pair<std::string,double>{result.value("text",std::string()),result.value("confidence",0.0)};};
                const auto result=materialized.at(label_name).search(frame->bgr,reader); emit_({{"event","script.image-result"},{"labelName",result.label_name},{"score",result.score},{"scriptValue",result.script_value()},{"location",{result.location.x,result.location.y}},{"rangeRect",result.range_rect},{"matchRect",result.match_rect},{"videoFrame",{{"sequence",frame->sequence},{"timestampNs",std::to_string(frame->timestamp_ns)},{"width",frame->bgr.cols},{"height",frame->bgr.rows}}}}); return int64_t(result.script_value());
            };
            if(metadata.value("has_ocr",false)) options.extern_functions["OCR"]=[&,frames_ptr=frames.get()](const Json& args){
                if(!ocr) throw std::runtime_error("OCR reader is unavailable");
                const auto frame=latest_frame(*frames_ptr,cached_frame);
                const int x=ecs::int32(ecs::integer(args[0]));
                const int y=ecs::int32(ecs::integer(args[1]));
                const int w=ecs::int32(ecs::integer(args[2]));
                const int h=ecs::int32(ecs::integer(args[3]));
                if(x<0||y<0||w<=0||h<=0||x+w>frame->bgr.cols||y+h>frame->bgr.rows) throw std::runtime_error("OCR 区域超出视频帧范围");
                return ocr->read(frame->bgr(cv::Rect(x,y,w,h)).clone(),args[4]).value("text",std::string());
            };
        }
        channel->call("script.acquire",Json::object()); acquired=true;
        emit_({{"event","script.started"},{"requiresVideo",metadata.value("requires_video",false)},{"videoSession",metadata.value("requires_video",false)?config.value("video",Json::object()).value("session",Json(nullptr)):Json(nullptr)}});
        if (config.value("diagnostics", Json(false)) == true) phases = std::make_unique<ScriptPhases>(source_lines, diagnostic);
        reporter=std::thread([&] {
            while (!trace_finished.load()) {
                std::this_thread::sleep_for(100ms);
                std::optional<ecs::ExecutionPoint> point;
                { std::lock_guard lock(trace_mutex); if (latest_point && trace_generation != published_generation) { point=latest_point; published_generation=trace_generation; } }
                if (point) emit_(point_event(*point,root,source_lines));
            }
        });
        ecs::evaluate(program,options);
    } catch(const ecs::ScriptError& error) {
        done["status"]=(error.type=="ScriptCancelled"?"cancelled":"failed");
        if (error.type != "ScriptCancelled") {
            done["message"]=error.what();
            if(error.location) done.update({{"source",source_name(error.location->source,root)},{"line",error.location->line},{"column",error.location->column}});
        }
        if (!compiled && error.type != "ScriptCancelled") done["phase"]="compile";
    } catch(const std::exception& error) { done["status"]="failed"; done["message"]=error.what(); }
    trace_finished.store(true);
    if (reporter.joinable()) reporter.join();
    std::optional<ecs::ExecutionPoint> final_point;
    { std::lock_guard lock(trace_mutex); if (latest_point && trace_generation != published_generation) { final_point=latest_point; published_generation=trace_generation; } }
    if (final_point) emit_(point_event(*final_point,root,source_lines));
    if (phases) phases->close();
    channel->cancelled.store(true); channel->wake_cancelled();
    emit_(done);
    (void)acquired;
}
}

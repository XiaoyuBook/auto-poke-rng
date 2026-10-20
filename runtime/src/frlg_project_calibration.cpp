#include "frlg_project_internal.hpp"
#include "frlg_data.hpp"

namespace poke::frlg::project::detail {
namespace {
std::string replace_function(std::string text,const std::string& name,const std::string& replacement) {
    const auto old=function_block(text,name);return once(std::move(text),old,replacement,"V2 缺少唯一函数: "+name);
}
std::string instrument_waits(const std::string& text,bool main) {
    std::vector<std::string> output;
    std::string function;
    for(const auto& line:lines(text)) {
        const auto stripped=trim(line);std::string axis;
        if(stripped.starts_with("FUNC "))function=stripped;
        const auto indent=line.substr(0,line.find_first_not_of(' '));
        if(stripped.find("= 执行时间轴等待到(")!=std::string::npos) {
            axis=stripped.find("F1时间轴结果")!=std::string::npos?"f1":stripped.find("$Seed时间轴开始")!=std::string::npos?"tv":"seed";
            output.push_back(indent+"$V2等待忽略 = V2标记等待轴(\""+axis+"\")");
        }
        axis.clear();
        if(stripped.starts_with("WAIT ")) {
            const auto wait=stripped.substr(5);
            if(wait=="$F1等待MS")axis="f1";
            else if(wait=="$TV等待"||wait=="$TV等待MS")axis="tv";
            else if(wait=="$普通等待MS"||wait=="$野生目标时间轴剩余"||wait=="$静态目标时间轴剩余")axis="f2";
            else if(main&&(wait=="$SeedMS"||wait=="$SeedMS_Blackout"))axis="seed";
            else if(function.find("FUNC 执行时间轴等待到(")==0)axis="active_axis";
            if(!axis.empty())output.push_back(indent+"$V2等待忽略 = V2记录等待(\""+axis+"\", "+wait+")");
        }
        output.push_back(line);
    }
    return join(output,"\n");
}
}
void calibration_v2(const Path& main,const Json& plan,const Json& options,const Path& store) {
    auto text=read_text(main);
    const int species=data().species_id(plan.at("request").at("pokemon").get<std::string>());
    // Apply last, after the preserved generator's compatibility transformations.
    // These functions replace (rather than layer over) the old controller.
    text=replace_function(std::move(text),"执行自动校准与等待更新",R"(FUNC 执行自动校准与等待更新(): INT
    # V2 已在反查出口完成本轮决策。旧投票器只服务消歧，不再调参。
    RETURN 1
ENDFUNC)");
    text=replace_function(std::move(text),"重新计算等待参数",R"(FUNC 重新计算等待参数(): INT
    IF $V2已初始化 == 0
        $V2初始预算 = 计算普通F2帧($目标消耗帧, 0, $F1阶段脚本固定帧, $F2阶段脚本固定帧, $总消耗帧基础补偿)
        $V2墙钟预算 = $V2初始预算
        IF $进入TV == 1
            $V2墙钟预算 -= $TV帧基础补偿
        ENDIF
        $V2启动模型 = 0
        $当前TV路线基线 = 取当前TV路线基线()
        IF $进入TV == 1 and $当前TV路线基线 != $TV路线基线未配置
            $V2初始预算 = $目标消耗帧 - $当前TV路线基线
            PRINT V2 初值：使用本路线观测基线，仍需实际落点验证
            $V2启动模型 = 2
        ELIF $进入TV == 1
            # TV 固定段不能仅按第 0 轮墙钟的普通推进率估算。
            # 模板路线补偿只作冷启动先验；2 圈 + 47 按当前 K 重算且仅扣一次。
            $V2初始预算 -= $TV首轮固定推进帧
            $V2启动模型 = 1
            PRINT V2 初值：测时 + TV路线先验，固定段 & $TV首轮固定推进帧 & " ADV；初始预算 " & $V2初始预算 & "，等待实际落点验证"
        ENDIF
        $V2启动先验 = $V2初始预算 - $V2墙钟预算
        $V2Seed最短 = 1
        IF $Seed模式 >= 4 and $Seed模式 <= 9
            $V2Seed最短 = 4700 + 25820 + $NXSeed平台偏移MS
        ENDIF
        $V2已初始化 = V2初始化($目标索引, $SeedMS, $V2初始预算, $进入TV, $游戏版本, $V2Seed最短, $V2墙钟预算, $V2启动先验, $V2启动模型)
    ENDIF
    $SeedMS = V2取整数("seed_ms")
    $Seed累计修正索引 = V2取整数("seed_correction")
    $Seed精细修正MS = V2取整数("seed_fine_ms")
    $F1等待帧 = V2取整数("f1")
    $TV等待帧 = V2取整数("tv")
    $F2等待帧 = V2取整数("f2")
    $F1等待MS = V2取整数("f1_ms")
    $TV等待MS = V2取整数("tv_ms")
    $F2等待MS = V2取整数("f2_ms")
    $帧轴菜单奇偶开关 = V2取整数("menu")
    RETURN 1
ENDFUNC)");
    text=replace_function(std::move(text),"输出下一轮等待参数",R"(FUNC 输出下一轮等待参数
    PRINT V2 本轮请求：Seed & $SeedMS & " ms，F1 " & $F1等待帧 & " 游戏帧，TV " & $TV等待帧 & " 游戏帧，F2 " & $F2等待帧 & " ADV，菜单 " & $帧轴菜单奇偶开关
    PRINT 实际等待：F1 & $F1等待MS & " ms，TV " & $TV等待MS & " ms，F2 " & $F2等待MS & " ms"
ENDFUNC)");
    const auto startup=function_block(text,"输出启动前检测结果");auto startup_v2=startup;
    const auto old_start=startup_v2.find("    IF $Seed校准方案 == 0\n"),old_end=startup_v2.find("    PRINT 【目标】");
    require(old_start!=std::string::npos&&old_end!=std::string::npos&&old_end>old_start,"V2 启动显示缺少控制器区");
    startup_v2.replace(old_start,old_end-old_start,"");
    startup_v2=replace(std::move(startup_v2),"FUNC 输出启动前检测结果\n","FUNC 输出启动前检测结果\n    PRINT V2 校准：controller_version=2，policy_version=3，tv_adv_per_frame=313\n");
    startup_v2=replace(std::move(startup_v2),"    PRINT Seed校准方案编号: & $Seed校准方案\n","");
    startup_v2=replace(std::move(startup_v2),"    PRINT 帧奇偶修正方案编号: & $帧奇偶修正方案\n","");
    text=once(std::move(text),startup,startup_v2,"V2 启动显示不唯一");
    text=once(std::move(text),"$TV单次消耗帧 = 314","$TV单次消耗帧 = 313","V2 TV 计时常数不唯一");
    // Re-derive the only recorded route baseline from its original observations.
    // Template offsets remain uncertain cold-start priors, never restored exact
    // success scalars. The fixed circle count is re-evaluated with K=313 above.
    text=once(std::move(text),"$狩猎区入口草丛TV路线基线 = -4643","$狩猎区入口草丛TV路线基线 = 28728 - 106 * $TV单次消耗帧 - 86 - 1","V2 狩猎基线不匹配");
    for(const char* key:{"Seed预校准索引_NS1","Seed预校准索引_NS2"}) {
        auto [next,n]=substitute(text,"^\\$"+std::string(key)+" = [^\\n]+$","$"+std::string(key)+" = 0");
        require(n==1,"V2 初始量不唯一: "+std::string(key));text=std::move(next);
    }
    text=replace(std::move(text),"IF $帧奇偶修正方案 == 1 and $帧轴菜单奇偶开关 == 1","IF $帧轴菜单奇偶开关 == 1");
    // Only unreachable egg paths used literal arithmetic; keep one K in the file.
    text=replace(std::move(text),"$孵蛋流程TV可分配帧 >= 314","$孵蛋流程TV可分配帧 >= $TV单次消耗帧");
    text=replace(std::move(text),"$孵蛋流程TV可分配帧 / 314","$孵蛋流程TV可分配帧 / $TV单次消耗帧");
    // Legacy commentary is not a description of this controller.
    std::vector<std::string> clean;
    for(auto line:lines(text)) {
        if(trim(line).starts_with('#')&&line.find("314")!=std::string::npos)continue;
        line=replace(std::move(line),"×314","×313");line=replace(std::move(line),"±314","±313");clean.push_back(std::move(line));
    }
    text=join(clean,"\n");
    const std::string attempt="        $本轮流程结果 = 执行RNG启动与目标获取()";
    text=once(std::move(text),attempt,R"(        IF $循环计数 > 0
            $V2准备结果 = 重新计算等待参数()
            $V2尝试执行中 = V2开始尝试()
            IF $V2尝试执行中 == 0
                RETURN
            ENDIF
        ENDIF
)"+attempt+R"(
        IF $V2尝试执行中 == 1
            CALL V2记录目标成功
            IF V2取整数("success") == 1
                RETURN
            ENDIF
            IF $本轮流程结果 != 1
                $V2完成结果 = V2完成尝试(0, 0, "acquisition_incomplete")
                $V2尝试执行中 = 0
                $循环计数 = V2取整数("attempts") + 1
                $V2准备结果 = 重新计算等待参数()
            ENDIF
        ENDIF)","V2 目标获取入口不唯一");
    const std::string reverse="        $反查细分成功 = 执行识图反查直到候选唯一()";
    const auto reverse_end=text.find(reverse)+reverse.size();
    const auto legacy_decision=text.find("        $校准成功 = 执行自动校准与等待更新()",reverse_end);
    require(count(text,reverse)==1&&legacy_decision!=std::string::npos,"V2 反查后决策区不唯一");
    // V2 already consumes all feasible candidates. Do not subsequently apply a
    // legacy common-region winner or increment a second round counter.
    text.erase(reverse_end,legacy_decision-reverse_end);
    text=once(std::move(text),reverse,reverse+R"(
        IF $V2尝试执行中 == 1
            CALL V2记录目标成功
            IF V2取整数("success") == 1
                RETURN
            ENDIF
            $V2允许证据 = 0
            IF $反查细分成功 == 1 or $反查细分成功 == 3
                $V2允许证据 = 1
            ENDIF
            $V2完成结果 = V2完成尝试(0, $V2允许证据, "reverse_candidates")
            $V2尝试执行中 = 0
            $循环计数 = V2取整数("attempts") + 1
            $V2准备结果 = 重新计算等待参数()
        ENDIF
        IF $反查细分成功 == -1 or $反查细分成功 == 0
            PRINT V2 识图反查失败或结束，保留检查点后停止
            RETURN
        ENDIF
)","V2 反查出口不唯一");
    // Summary-page detection executes inside OCR, before any reverse scan.
    const std::string summary="        $能力页闪光策略 = 应用普通闪光策略($目标全国图鉴编号)";
    text=once(std::move(text),summary,summary+"\n        CALL V2记录目标成功","V2 能力页成功入口不唯一");
    text+="\n\nFUNC V2记录目标成功\n    IF $V2尝试执行中 == 1 and 读取最近出闪检测结果() == 1 and 读取最近出闪检测图鉴编号() == "+std::to_string(species)+
        "\n        $V2完成结果 = V2完成尝试(1, 0, \"confirmed_target_shiny\")\n        $V2尝试执行中 = 0\n    ENDIF\nENDFUNC\n";
    text=R"(# FRLG_CALIBRATION_V2 controller_version=2 policy_version=3 tv_adv_per_frame=313
EXTERN FUNC V2初始化($idx: INT, $seed: INT, $budget: INT, $tv: INT, $game: INT, $minimum: INT, $elapsed: INT, $prior: INT, $model: INT): INT FROM "native:frlg_calibration_v2"
EXTERN FUNC V2取整数($key: STRING): INT FROM "native:frlg_calibration_v2"
EXTERN FUNC V2开始尝试(): INT FROM "native:frlg_calibration_v2"
EXTERN FUNC V2完成尝试($shiny: INT, $valid: INT, $source: STRING): INT FROM "native:frlg_calibration_v2"
EXTERN FUNC V2标记等待轴($axis: STRING): INT FROM "native:frlg_calibration_v2"
EXTERN FUNC V2记录等待($axis: STRING, $milliseconds: INT): INT FROM "native:frlg_calibration_v2"
$V2已初始化 = 0
$V2尝试执行中 = 0
$V2完成结果 = 0
$V2准备结果 = 0
$V2允许证据 = 0
$V2初始预算 = 0
$V2墙钟预算 = 0
$V2启动先验 = 0
$V2启动模型 = 0
$V2Seed最短 = 1
)"+text;
    text=instrument_waits(text,true);
    Json library_hashes=Json::object();
    for(const auto& entry:std::filesystem::directory_iterator(main.parent_path()/L"lib")) {
        if(!entry.is_regular_file()||entry.path().extension()!=L".ecs")continue;
        const auto old=read_text(entry.path());
        if(old.find("FUNC 野生目标等待F2(")==std::string::npos&&old.find("FUNC 静态目标等待F2(")==std::string::npos)continue;
        const auto instrumented=instrument_waits(old,false);write_bytes(entry.path(),instrumented);
        library_hashes[utf8(entry.path().filename().wstring())]=sha256(instrumented);
    }
    for(const auto& entry:std::filesystem::directory_iterator(main.parent_path()/L"lib"))
        if(entry.is_regular_file()&&entry.path().extension()==L".ecs")library_hashes[utf8(entry.path().filename().wstring())]=sha256(read_bytes(entry.path()));
    const auto manifest_path=main.parent_path()/L"plan.json";
    auto manifest=Json::parse(read_text(manifest_path));
    const Json seed_identity={{"game_language",plan.at("request").at("game")},{"nx_model",options.at("nx_model")},
        {"seed_mode",options.at("japanese_starter")==true?Json(10):plan.at("execution").at("seed_mode")},
        {"startup",options.at("seed_startup_scheme")},{"seed_table_hash",sha256(read_bytes(main.parent_path()/L"seed_tables.json"))},
        {"startup_timing_version",2},{"transport",options.at("calibration_transport_id")}};
    Json frame_identity={{"startup",seed_identity},{"entry",options.value("entry",manifest.at("precalibration").at("context").at("entry"))},
        {"route",plan.at("request")},{"scene",options.at("calibration_scene_id")},{"timing_version",2},
        {"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",313},{"script_sha256",sha256(text)},{"timing_libraries",library_hashes}};
    // The request includes target/method/IV plan: no cross-target exact wait reuse.
    Json context={{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",313},
        {"seed_key",sha256(seed_identity.dump())},{"frame_key",sha256(frame_identity.dump())},
        {"seed_identity",seed_identity},{"frame_identity",frame_identity},{"plan_sha256",sha256(plan.dump())}};
    const auto native_store=std::filesystem::absolute(Path(store.wstring()+L".v2.json")).lexically_normal();
    Json config={{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",313},{"phase_evidence_version",2},
        {"target_adv",plan.at("initial_seed").at("advances")},{"target_species_id",species},
        {"seed_mode",seed_identity.at("seed_mode")},{"context",context},{"store",utf8(native_store.wstring())},
        {"persist",options.at("update_precalibration")},{"max_attempts",options.at("calibration_max_attempts")},
        {"f1_probe_enabled",options.at("calibration_f1_probe")},
        {"menu_probe_enabled",options.at("calibration_menu_probe")==true && !std::set<int>{1,4,7}.contains(species)},
        {"initial_model","measured_time_with_unvalidated_tv_route_prior_or_rederived_route_baseline"}};
    write_bytes(main,text);write_json(main.parent_path()/L"calibration_v2.json",config);
    if(manifest.at("runtime_overrides").contains("non_target_shiny")) {
        auto& hashes=manifest["runtime_overrides"]["non_target_shiny"]["files"];
        for(auto it=hashes.begin();it!=hashes.end();++it)it.value()=sha256(read_bytes(main.parent_path()/wide(it.key())));
    }
    manifest["runtime_overrides"]["calibration_v2"]=config;
    manifest["precalibration"]["controller_version"]=2;
    write_json(manifest_path,manifest);
}
}

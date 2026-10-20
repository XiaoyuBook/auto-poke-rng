#include "frlg_calibration.hpp"
#include "frlg_main_reverse.hpp"
#include "frlg_precalibration.hpp"
#include "frlg_project.hpp"
#include "ecs_value.hpp"
#include <fstream>
#include <iomanip>
#include <sstream>

namespace poke::frlg {
namespace {
struct Bridge {
    std::filesystem::path root,store;
    Json config,context;
    std::shared_ptr<CalibrationSession> session;
    ScriptCallbacks tables;
    std::shared_ptr<MainReverseSession> reverse;
    Emit log;
    std::string wait_axis="seed";
    void persist(bool completed) {
        if(!session)return;
        const auto snapshot=session->snapshot();
        // This file is a checkpoint, never a success scalar for the old controller.
        precalibration::write_v2_checkpoint(root/L"calibration_v2_checkpoint.json",snapshot);
        if(config.value("persist",false))precalibration::write_v2_record(store,context,snapshot);
        if(completed) {
            std::ofstream file(root/L"calibration_v2_rounds.jsonl",std::ios::binary|std::ios::app);
            if(!file)throw Error("IO_ERROR","无法保存 V2 原始轮次证据");
            file << Json{{"round",snapshot.at("records").back()},{"decision",session->decision()}}.dump() << '\n';
            file.flush();if(!file)throw Error("IO_ERROR","V2 原始轮次证据写入失败");
        }
    }
    void report() {
        if(!log||!session)return;
        const auto d=session->decision();
        log("FRLG_CALIBRATION_V2|"+d.dump());
        if(d.contains("observation")&&d.at("state")!="SUCCESS") {
            const auto& e=d.at("observation");
            if(e.at("joint_known").get<bool>()) {
                std::string seed="索引 "+e.at("seed_index").dump();
                const auto id=e.value("seed_identity",std::string());
                if(id.starts_with("seed:")){std::ostringstream hex;hex<<std::uppercase<<std::hex<<std::setw(4)<<std::setfill('0')<<std::stoul(id.substr(5));seed=hex.str();}
                log("V2 实际落点：Seed "+seed+"，ADV "+e.at("adv").dump()+"；目标误差 "+e.at("adv_error").dump()+" ADV，q="+e.at("q").dump()+"，r="+e.at("r").dump());
            } else if(e.contains("frame_bounds")) {
                const auto& b=e.at("frame_bounds");
                log("V2 候选界限：ADV 误差 "+b.at("adv_error_min").dump()+".."+b.at("adv_error_max").dump()
                    +"，圈位 "+b.at("q_min").dump()+".."+b.at("q_max").dump()+"；非唯一 ADV，仅作有界覆盖证据");
            } else log("V2 反查结果：Seed／ADV 尚未独立确定；保留未知，不计零误差");
        }
        log("V2 校准："+d.at("reason").get<std::string>()+"（"+d.at("state").get<std::string>()+"，本次尝试 "+
            std::to_string(d.at("run_attempts").get<int>())+"，累计 "+std::to_string(d.at("attempts").get<int>())+"）");
    }
};
}
ScriptCallbacks calibration_extern_functions(const std::filesystem::path& root,const ScriptCallbacks& tables,
    const std::shared_ptr<MainReverseSession>& reverse,const Emit& emit_log,const std::function<void(const Json&)>&) {
    if(!std::filesystem::is_regular_file(root/L"calibration_v2.json"))return {};
    auto bridge=std::make_shared<Bridge>();bridge->root=root;bridge->tables=tables;bridge->reverse=reverse;bridge->log=emit_log;
    bridge->config=Json::parse(project::read_bytes(root/L"calibration_v2.json"));
    bridge->context=bridge->config.at("context");
    auto& frame=bridge->context["frame_identity"];
    frame["script_sha256"]=project::sha256(project::read_bytes(root/L"main.ecs"));
    for(auto it=frame["timing_libraries"].begin();it!=frame["timing_libraries"].end();++it)
        it.value()=project::sha256(project::read_bytes(root/L"lib"/wide(it.key())));
    bridge->context["frame_key"]=project::sha256(frame.dump());
    bridge->config["context"]=bridge->context;
    bridge->store=std::filesystem::path(wide(bridge->config.at("store").get<std::string>()));
    if(reverse)reverse->require_independent_refinement(true);
    if(reverse)reverse->set_search_prediction([owner=std::weak_ptr<Bridge>(bridge)]() -> Json {
        const auto b=owner.lock();return b&&b->session?b->session->search_prediction():Json(nullptr);
    });
    if(reverse)reverse->set_read_observer([owner=std::weak_ptr<Bridge>(bridge)](const Json& read) {
        const auto b=owner.lock();if(!b||!b->session)return;
        const auto round=b->session->last_round();if(round.is_null())return;
        if(round.at("completed").get<bool>())return;
        std::ofstream file(b->root/L"calibration_v2_reads.jsonl",std::ios::binary|std::ios::app);
        if(!file)throw Error("IO_ERROR","无法保存 V2 OCR／糖果原始反查证据");
        file << Json{{"round_id",round.at("id")},{"request",round.at("request")},{"read",read}}.dump() << '\n';
        file.flush();if(!file)throw Error("IO_ERROR","V2 原始反查证据写入失败");
    });
    ScriptCallbacks out;
    out["V2标记等待轴"]=[b=bridge](const Json& a)->Json {
        if(a.size()!=1||!a.at(0).is_string())throw Error("INVALID_ARGUMENT","V2 等待轴参数无效");
        b->wait_axis=a.at(0);return 0;
    };
    out["V2记录等待"]=[b=bridge](const Json& a)->Json {
        if(a.size()!=2)throw Error("INVALID_ARGUMENT","V2 等待参数无效");
        if(b->session)b->session->record_wait(a.at(0)=="active_axis"?b->wait_axis:a.at(0).get<std::string>(),
            ecs::integer(a.at(1)).convert_to<int>());
        return 0;
    };
    out["V2初始化"]=[b=bridge](const Json& args)->Json {
        // Within a supported policy, six arguments still omit provenance only.
        // Old policy projects are rejected by the host guard before execution.
        if(!args.is_array()||(args.size()!=6&&args.size()!=9))throw Error("INVALID_ARGUMENT","V2初始化 参数数目无效");
        if(b->session)return 1;
        Json config=b->config;
        const auto n=[&](size_t i){return ecs::integer(args.at(i)).convert_to<int>();};
        config["target_seed_index"]=n(0);config["seed_base_ms"]=n(1);config["tv_enabled"]=n(3)!=0;config["seed_min_ms"]=n(5);
        const int budget=n(2),period=config.at("tv_adv_per_frame");
        const bool detailed=args.size()==9;
        if(detailed&&(budget!=n(6)+n(7)||n(8)<0||n(8)>2))throw Error("INVALID_ARGUMENT","V2 启动预算来源或分解无效");
        if(budget<0)throw Error("INVALID_ARGUMENT","V2 初始路线预算为负，不能发送等待");
        config["initial_request"]={{"seed_ms",n(1)},{"f1",0},{"tv",n(3)?budget/period:0},{"f2",n(3)?budget%period:budget},{"menu",false}};
        const int maximum=ecs::integer(b->tables.at("取Seed最大索引")(Json::array({n(4)}))).convert_to<int>();
        Json times=Json::array(),values=Json::array();
        for(int i=0;i<=maximum;++i) {
            const auto ms=b->tables.at("取MS")(Json::array({n(4),i}));
            const auto seed=b->tables.at("取SeedHEX")(Json::array({n(4),i,config.at("seed_mode")}));
            times.push_back(seed.is_string()&&!seed.get<std::string>().empty()?ms:Json(nullptr));
            values.push_back(seed.is_string()&&!seed.get<std::string>().empty()?seed:Json(nullptr));
        }
        config["seed_times"]=times;
        config["seed_values"]=values;
        b->session=std::make_shared<CalibrationSession>(config);
        bool restored=false;
        if(config.value("persist",false)) {
            const auto saved=precalibration::read_v2_record(b->store,b->context);
            if(!saved.is_null()){b->session->restore(saved);restored=true;}
        }
        if(b->log) {
            b->log("FRLG_CALIBRATION_INIT|"+Json{{"controller_version",2},{"policy_version",3},{"tv_adv_per_frame",period},
                {"phase_evidence_version",b->session->decision().at("phase_evidence_version")},
                {"evidence_epoch_start",b->session->decision().at("evidence_epoch_start")},
                {"initial_budget",budget},{"elapsed_budget",detailed?Json(n(6)):Json(nullptr)},{"startup_prior",detailed?Json(n(7)):Json(nullptr)},
                {"startup_model",!detailed?"six_arg_budget_only":n(8)==1?"legacy_tv_route_prior_unvalidated":n(8)==2?"observed_route_rederived_for_K313":"elapsed_time_unvalidated"},
                {"restored",restored},{"first_request",b->session->next_request().json()},
                {"frame_key",b->context.at("frame_key")}}.dump());
            b->log(std::string("V2 原生初始化完成：policy=3，K=313；")+(restored?"直接恢复已有实际请求，不叠加首轮基线；重新验证落点":"使用测时与路线先验预算开始观察，尚未实机验证"));
        }
        b->persist(false);b->report();return 1;
    };
    out["V2取整数"]=[b=bridge](const Json& a)->Json {
        if(!b->session||a.size()!=1)throw Error("INVALID_ARGUMENT","V2 请求尚未初始化");
        const auto key=a.at(0).get<std::string>();
        if(key=="attempts")return b->session->last_round().at("run_seq");
        if(key=="success")return int(b->session->decision().at("state")=="SUCCESS");
        const auto request=b->session->next_request().json();
        if(!request.contains(key))throw Error("INVALID_ARGUMENT","未知 V2 请求字段: "+key);
        return request.at(key).is_boolean()?Json(int(request.at(key).get<bool>())):request.at(key);
    };
    out["V2开始尝试"]=[b=bridge](const Json& a)->Json {
        if(!b->session||!a.empty())throw Error("INVALID_ARGUMENT","V2 尝试尚未初始化");
        if(!b->session->begin()){b->persist(false);b->report();return 0;}
        if(b->reverse)b->reverse->invalidate_landing_evidence();
        b->persist(false);
        if(b->log)b->log("FRLG_CALIBRATION_REQUEST|"+b->session->last_round().dump());
        return 1;
    };
    out["V2完成尝试"]=[b=bridge](const Json& a)->Json {
        if(!b->session||a.size()!=3)throw Error("INVALID_ARGUMENT","V2 完成参数无效");
        const bool shiny=ecs::truth(a.at(0));
        Json obs=Json::object();
        // The success branch never asks the reverse session for any evidence.
        if(!shiny&&ecs::truth(a.at(1))&&b->reverse)obs=b->reverse->landing_evidence();
        obs["target_shiny"]=shiny;obs["source"]=a.at(2);
        b->session->complete(obs);b->persist(true);b->report();return shiny?2:1;
    };
    return out;
}
}

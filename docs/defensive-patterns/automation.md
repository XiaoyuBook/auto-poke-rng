# 防御性模式：自动流程

自动流程按帧计时、靠一个手柄和一路视频与游戏交互。这一领域的事故大多是“检查时成立、用到时已经不成立”：可达性在阻塞之后过期，识别结果来自旧帧，手柄在交接空档被别人用了，下一轮读到的参数绕过了启动时的检查。路由见 [README](README.md)。

## AUT.1：发出首个游戏键前，在最后一个可能阻塞的交接之后复核可达性

**适用**：脚本首键前的检查；取名、定拍、撞闪等按目标帧发键的路径；在发键前加入接管手柄、等待旧写完成、扫描搜索等耗时步骤。
**防止**：`G06a`、`G06b`、`AN07b`、`AN08`、`X85`、`X104`、`X106`、`X107`
**评审时问**：
- 可达性是在取得手柄（`acquire_neutral`，会等旧写结算）之后才读时钟判断的吗？
- 首键只能落在一帧内时（撞闪、TID 取名、御三家选球），串口线程写出前是否用同一时钟再复核（`write_before`）？声明 `_闪帧` 的撞闪、有 150 ms 容差的倒计时和手动脚本不适用。
- 做首键复核的撞闪脚本，首键没有写出而判闪已给出结论时，是否未知才停机，明确未闪则按错过顺延，不记成未出闪？
- 判断“还来得及”时用的是此刻的时钟，而不是更早算出的余量或扫描开始时的帧号？
- 已经迟到时，是只释放手柄，还是会额外写出归中报文或读取视频？
- 余量比较是否严格计入准备耗时（如御三家的首拍已在测量时消耗）？

**验证**：用可控时钟让交接或扫描恰好跨过目标帧，断言窗口内串口零字节、报告为迟到；再把时钟拨回边界内一帧，断言正常发键。可控时钟同一时刻只能由一个线程推进：判闪等后台线程在运行线程执行脚本时只等待（见 `Harness::judge_waits_for_runner`），否则推进量取决于调度，用例会偶发判迟到。
**依据**：R.4、`SPEC-07`、`SPEC-08`、`SPEC-14`、`SPEC-LOCK`
**现有回归**：[`naming_slow_handoff_crosses_frame_without_sending_any_bytes_in_window`](../../crates/core_scenarios/tests/tid.rs)、[`first_input_guard_releases_without_extra_report_or_video_access`](../../crates/bdsp_automation/tests/preflight_and_scripts.rs)、[`spec07_and_17_search_results_follow_the_clock_at_the_end_of_the_window`](../../crates/bdsp_automation/src/hunt/tests/search_clock.rs)、[`nineteenth_tick_is_late_from_starter_adv_one`](../../crates/bdsp_automation/tests/spec08_starter.rs)、[`spec04_escape_restores_tracking_and_normal_template_before_second_transition`](../../crates/bdsp_automation/src/hunt/tests/round.rs)、[`spec07_serial_handoff_never_writes_the_first_key_past_the_trigger_frame`](../../crates/bdsp_automation/src/hunt/tests/search.rs)、[`spec14_serial_handoff_never_names_past_the_trigger`](../../crates/bdsp_automation/tests/spec_tid_flow.rs)、[`managed_starter_never_confirms_past_the_selection_frame`](../../crates/core_scenarios/tests/starter.rs)、[`spec12_unknown_during_handoff_is_not_a_missed_frame`](../../crates/bdsp_automation/src/hunt/tests/judgment.rs)、[`spec07_not_shiny_judgment_before_the_first_key_defers_without_escape`](../../crates/bdsp_automation/src/hunt/tests/judgment.rs)

## AUT.2：手柄由任务独占到收尾结束，发键前复核设备，换端口先归中

**适用**：网关的启动准入与运行线程收尾；虚拟手柄、编辑器和录制等手动输入入口；串口断开、更换端口；新增发游戏键的路径。
**防止**：`B01`、`G07a`、`AN06a`、`H24`、`H27`、`X96`
**评审时问**：
- 自动任务是否在准入之前就预留手柄（`reserve_automation_controller`），并一直持有到保护、归中和停机排空完成？
- 任务进行中重开虚拟手柄或按默认键，能否绕过预留把输入混进本轮？开关只看浮窗或按 `Esc` 会不会写串口、停下本轮？
- 每次发游戏键前，是否复核视频源和手柄的代数与故障状态，而不只是在启动时检查一次？
- 断开或更换端口时，是否先让旧端点写出中立报告，再关闭？
- 停止请求是否绑定运行编号，准备期与运行期都只结束那一次？归中之前能否混入下一次运行？火叶等归中后才出回执、空出运行槽；珍钻的运行槽先空出，靠手柄预留和运行登记挡住。
- 断线重连握手后，是否在公告已连接前写出归中帧，并在归中写失败时保持未连接？

**验证**：在倒计时、准备和收尾各阶段注入手动输入、视频断流和换端口，断言手动输入计数为零、旧端口最后一帧为中立、视频故障后不再发游戏键并完成归中、HOME 和通知。
**依据**：R.4、`SPEC-06`、`SPEC-LOCK`
**现有回归**：[`reopening_virtual_pad_during_hunt_countdown_blocks_default_l`](../../crates/core_scenarios/tests/spec_lock.rs)、[`disconnect_and_replacement_neutralize_a_held_editor_key`](../../crates/core_scenarios/tests/script.rs)、[`source_lost_during_wait_blocks_the_next_game_button`](../../crates/bdsp_automation/tests/spec06_video_fault.rs)、[`video_fault_parks_controller_and_notifies_during_preparation_and_wait`](../../crates/core_scenarios/tests/hunt.rs)、[`video_loss_stops_the_run_before_the_next_key`](../../crates/bdsp_core_gateway/src/frlg.rs)、[`stop_while_saving_native_failure_preserves_error`](../../crates/bdsp_core_gateway/src/frlg.rs)、[`stopping_at_any_check_ends_only_that_run_and_leaves_a_receipt`](../../crates/bdsp_core_gateway/src/frlg/tests/lifecycle.rs)、[`numbered_stop_ends_only_the_bound_task`](../../crates/bdsp_core_gateway/src/automation.rs)、[`slow_writes_keep_full_pulses_and_absolute_releases`](../../crates/frlg_automation/tests/flow.rs)、[`stopping_at_any_moment_releases_everything_and_sends_no_more_keys`](../../crates/frlg_automation/tests/flow.rs)、[`issue7_reconnect_neutralizes_after_failed_release_before_automation_reuses_state`](../../crates/controller_port/tests/easycon.rs)

## AUT.3：识别结果绑定采集帧；新鲜度和间隔按采集时刻，等待期限按识别完成时刻

**适用**：后台 OCR 或模板识别线程；“连续 N 次稳定”这类计数；观察阶段切换；判闪对话的间隔与等待期限；识别耗时可能超过一帧的路径。
**防止**：`G08a`、`G08b`、`H08`、`H09`、`H11`、`H16`、`H18`、`H19`、`H20`、`H21`、`H22`、`H25`、`H28`、`H29`、`H30`、`FR78`、`FR79`、`FR80`、`FR81`、`FR82`
**评审时问**：
- 同一帧（视频代数和帧序号相同）是否只计一次，即使跨了观察阶段？
- 判断结果是否过期、计算两次对话的间隔时，用的是帧的采集时刻，而不是推理结束的时刻？
- 判断是否超过等待期限、为下一段等待起算时，用的是识别完成的时刻？画面在期限前到达但推理跨过期限，按超时处理。
- 观察阶段或视频代数已变时，迟到的旧结果是否被丢弃，且不会阻塞新阶段？

**验证**：让视频停在一帧、OCR 延迟返回，断言不会凑出稳定计数；在推理期间切换阶段或视频代数，断言旧结果被丢弃。普通判闪用可控时钟把采集时刻和推理耗时分别放在 30 秒期限两侧，断言间隔按采集时刻、超时按完成时刻。
**依据**：R.1、R.4、`SPEC-06`、`SPEC-08`、`SPEC-11`
**现有回归**：[`managed_starter_rejects_one_stopped_frame_with_delayed_ocr`](../../crates/core_scenarios/tests/starter.rs)、[`observer_rejects_stale_generation_and_detaches_blocked_ocr`](../../crates/bdsp_automation/src/starter.rs)、[`spec11_ordinary_hit_uses_two_timeout_origins`](../../crates/bdsp_automation/src/hunt/tests/judgment.rs)、[`signal_needs_fresh_frames_from_one_continuous_interval`](../../crates/bdsp_core_gateway/src/frlg/startup.rs)、[`wait_out_pre_banner_map_after_loading`](../../crates/frlg_automation/tests/initialization.rs)、[`delayed_frames_cannot_authorize_new_input`](../../crates/bdsp_core_gateway/src/frlg/native.rs)、[`recorded_encounter_requires_visible_species`](../../crates/bdsp_core_gateway/src/frlg/native/reader.rs)、[`every_game_page_restarts_from_home_before_inspection`](../../crates/frlg_automation/tests/initialization.rs)、[`submitted_home_waits_through_residual_game_frames`](../../crates/frlg_automation/tests/initialization.rs)、[`dim_home_wakes_once_and_rechecks_the_lit_page`](../../crates/frlg_automation/tests/initialization.rs)

## AUT.4：重开游戏进入下一轮时，重新读取的参数复用启动时的同一套校验；同轮动作沿用本轮冻结参数

**适用**：多轮流程中每轮从配置读取的参数（判闪阈值、Delay、目标条件）；重开游戏进入下一轮的分支；新增每轮可变的参数；改同轮动作（逃跑续搜、错过首帧顺延、分段过帧、原地补救重测）。
**防止**：`C04e`、`C04f`、`H23`、`FR76`
**评审时问**：
- 下一轮读到的参数是否经过与首轮相同的校验函数（定点流程为 `validate_round`），而不是直接使用？
- 玩家在运行中把必需条件改成关闭（如判闪阈值改为 0）时，流程是停下并报告，还是带着关闭的条件重开下一轮？
- 校验失败是否在重开游戏之前发现？
- 同轮动作是否沿用本轮开始时冻结的参数，没有在中途重新读取配置？哪些动作属于同轮，以 `SPEC-LOOP` 为准。

**验证**：首轮参数合法，第二轮由配置提供非法值，断言在重开前以脚本错误停止；对不要求该条件的模式断言可以继续。
**依据**：R.3、R.5、`SPEC-LOOP`、`SPEC-12`、`SPEC-19`
**现有回归**：[`next_round_cannot_disable_judgment_required_at_launch`](../../crates/bdsp_automation/src/hunt/tests/round.rs)、[`escape_stops_before_restarting_with_zero_threshold`](../../crates/bdsp_automation/src/hunt/tests/round.rs)、[`verification_uses_a_unique_ordinary_observation`](../../crates/frlg_automation/src/grass.rs)、[`tv_calibration_replays_both_captured_individuals`](../../crates/frlg_automation/src/grass.rs)、[`steady_device_offsets_converge_and_ambiguous_or_shiny_samples_stop`](../../crates/frlg_automation/src/grass.rs)、[`invalid_next_budget_keeps_the_previous_timing`](../../crates/frlg_automation/src/grass.rs)、[`adjacent_votes_use_the_right_seed_and_wait`](../../crates/frlg_automation/src/grass.rs)、[`recorded_continuous_run_reaches_the_shiny_golbat`](../../crates/bdsp_core_gateway/src/frlg/native/reader.rs)

## AUT.5：冻结的脚本按次复制，注入值覆盖入口全文

**适用**：向冻结脚本注入本次推进量、换队首、地下过帧、瞬移槽位或撞闪帧数，新增注入参数或改脚本运行时的参数覆盖语义。
**防止**：`G09a`、`AN05b`、`X20`、`X34a`、`X34b`、`X37`、`X44a`、`X70a`、`X70b`、`H12`、`H13`、`H20`、`FR71`、`FR72`、`FR73`
**评审时问**：
- 是否只对本次模式需要的参数检查固定整数、最外层位置、只读名称冲突及允许的重复写回？预检、换轮筛选与执行复核是否共用冻结结果？
- 注入是否只改本次执行的副本，原脚本、导入库和下一次执行仍使用冻结时的原值？
- 是否整条替换入口所有同名直接赋值的右值，包括函数、循环和分支中带正负号的写回？普通参数覆盖是否仍先求原式？
- 注入是否在首键准备复核之前完成，不占用下一次候选的时钟？
- 正常结束时是否复核本次必需的入口赋值？漏执行、报错、取消或设备丢失时能否保留实际队首？

**验证**：非法声明经网关预检和启动均拒绝且零报文。交替执行默认、注入和再次默认的副本，核对时钟、实发按键、归中、队首与源文件。隔离运行跳过声明的副本，验证完成时复核。
**依据**：R.1、R.3、R.5、`SPEC-05`、`SPEC-09`、`SPEC-31`
**现有回归**：[`spec05_preflight_and_start_agree_with_zero_reports`](../../crates/core_scenarios/tests/advance_parameters.rs)、[`one_frozen_advance_script_gets_current_frames_and_selects_the_recovery_route`](../../crates/bdsp_automation/src/hunt/tests/timing.rs)、[`spec05_advance_clears_legacy_underground_variable_for_each_post_transition_segment`](../../crates/bdsp_automation/src/hunt/tests/timing.rs)、[`spec05_and_09_every_entry_switch_write_matches_the_actual_lead`](../../crates/bdsp_automation/src/hunt/tests/timing.rs)、[`spec05_and_09_skipped_task_inputs_cannot_finish_as_success`](../../crates/bdsp_automation/src/hunt/tests/timing.rs)、[`spec31_adjusts_flash_in_the_entry_function_before_home`](../../crates/core_scenarios/tests/advance_parameters.rs)、[`native_order_and_values_match_single_steps`](../../crates/frlg_automation/src/scan/tests.rs)、[`measured_cycles_confirm_both_timing_axes`](../../crates/frlg_automation/src/grass.rs)

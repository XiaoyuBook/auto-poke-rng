//! 闪光音效识别（附录 B.4、B.5、B.7）对照测试与不完整数据属性测试。
//!
//! 从归档仓库原样搬入的 `tests/fixtures/frlg-audio-reference.zip` 装载全部 71 个用例，
//! 跳过 12 个与脚本行号绑定的 `gates-*`，严格验证其余 59 个适用用例（分数与特征误差 <= 2e-6）。

use frlg_automation::{
    content_digest,
    sound::{
        AudioPacket, Pcm, ReferenceTemplates, SHINY_ENHANCED_THRESHOLD, SoundErrorKind,
        SoundOutcome, WindowRequest, builtin_references, evaluate_window, load_reference_wav_bytes,
        load_reference_wav_path, round_decimal, spectral_features, template_score,
    },
};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use zip::ZipArchive;

const SCORE_TOLERANCE: f64 = 2e-6;
const FEATURE_TOLERANCE: f64 = 2e-6;

struct FixtureZip {
    archive: ZipArchive<File>,
    cache: HashMap<String, Vec<u8>>,
}

impl FixtureZip {
    fn open() -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("frlg-audio-reference.zip");
        let file = File::open(&path).expect("缺少对照夹具 frlg-audio-reference.zip");
        let archive = ZipArchive::new(file).expect("无法打开对照夹具 zip");
        Self {
            archive,
            cache: HashMap::new(),
        }
    }

    fn read_entry(&mut self, name: &str) -> &[u8] {
        if !self.cache.contains_key(name) {
            let mut entry = self
                .archive
                .by_name(name)
                .unwrap_or_else(|e| panic!("zip 缺少条目 {name}: {e}"));
            let mut data = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut data).expect("读取 zip 条目失败");
            self.cache.insert(name.to_string(), data);
        }
        self.cache.get(name).unwrap()
    }

    fn read_blob(&mut self, hash: &str) -> &[u8] {
        let path = format!("blobs/{hash}");
        self.read_entry(&path)
    }

    fn read_f32_blob(&mut self, hash: &str) -> Vec<f32> {
        let bytes = self.read_blob(hash);
        assert_eq!(bytes.len() % 4, 0, "f32 blob 长度必须是 4 的倍数: {hash}");
        bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    }

    fn read_pcm(&mut self, obj: &Value) -> Pcm {
        let sample_rate = obj["sample_rate"].as_u64().unwrap() as u32;
        let channels = obj["channels"].as_u64().unwrap() as u32;
        let blob = obj["blob"].as_str().unwrap();
        let samples = self.read_f32_blob(blob);
        Pcm {
            sample_rate,
            channels,
            samples,
        }
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    content_digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn f32_slice_sha256(values: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for &v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    hex_digest(&bytes)
}

#[derive(Clone)]
struct OwnedPacket {
    timestamp_ns: i64,
    sample_rate: u32,
    channels: u32,
    samples: Vec<f32>,
    skipped: u64,
    discontinuity: bool,
    timestamp_error: bool,
    silent: bool,
}

impl OwnedPacket {
    fn as_ref(&self) -> AudioPacket<'_> {
        AudioPacket {
            timestamp_ns: self.timestamp_ns,
            sample_rate: self.sample_rate,
            channels: self.channels,
            samples: &self.samples,
            skipped: self.skipped,
            discontinuity: self.discontinuity,
            timestamp_error: self.timestamp_error,
            silent: self.silent,
        }
    }
}

fn packetize(pcm: &Pcm, origin_ns: i64) -> Vec<OwnedPacket> {
    let packet_frames = (pcm.sample_rate as usize) / 100;
    let channels = pcm.channels as usize;
    let total_frames = pcm.frames();
    let mut packets = Vec::new();
    let mut first = 0usize;
    while first < total_frames {
        let last = total_frames.min(first + packet_frames);
        let timestamp_ns =
            origin_ns + ((first as i128 * 1_000_000_000_i128) / pcm.sample_rate as i128) as i64;
        packets.push(OwnedPacket {
            timestamp_ns,
            sample_rate: pcm.sample_rate,
            channels: pcm.channels,
            samples: pcm.samples[first * channels..last * channels].to_vec(),
            skipped: 0,
            discontinuity: false,
            timestamp_error: false,
            silent: false,
        });
        first += packet_frames;
    }
    packets
}

/// 11 个有“听到 / 没听到”结论的窗口用例按新阈值（`enhanced >= 0.25`）重算后的预期结果。
/// 每个条目记录：(用例 ID, 旧结论, 新结论)。
const RECOMPUTED_WINDOW_OUTCOMES: &[(&str, &str, SoundOutcome)] = &[
    ("opponent-with-comparison", "candidate", SoundOutcome::Heard),
    ("noise", "not_detected", SoundOutcome::NotHeard),
    ("late-opponent", "candidate", SoundOutcome::Heard),
    ("post-cutoff-excluded", "not_detected", SoundOutcome::NotHeard),
    ("periodic-tone-100", "not_detected", SoundOutcome::NotHeard),
    ("periodic-tone-1000", "not_detected", SoundOutcome::NotHeard),
    ("periodic-tone-2000", "not_detected", SoundOutcome::NotHeard),
    ("threshold-0.849998", "not_detected", SoundOutcome::Heard),
    ("window-threshold-0.849998", "not_detected", SoundOutcome::Heard),
    ("threshold-0.8500019999999999", "not_detected", SoundOutcome::Heard),
    ("window-threshold-0.8500019999999999", "candidate", SoundOutcome::Heard),
];

#[test]
fn reference_59_applicable_cases_pass_within_2e_6() {
    let mut zip = FixtureZip::open();
    let reference_json: Value =
        serde_json::from_slice(zip.read_entry("reference.json")).expect("解析 reference.json 失败");

    let orig_hash = reference_json["references"]["shiny-effect-original.wav"]
        .as_str()
        .unwrap()
        .to_string();
    let enh_hash = reference_json["references"]["shiny-effect-enhanced.wav"]
        .as_str()
        .unwrap()
        .to_string();
    let original_pcm = load_reference_wav_bytes(zip.read_blob(&orig_hash)).unwrap();
    let enhanced_pcm = load_reference_wav_bytes(zip.read_blob(&enh_hash)).unwrap();
    let references = ReferenceTemplates::from_pcm(&original_pcm, &enhanced_pcm).unwrap();

    let cases = reference_json["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 71, "归档参考用例总数应为 71");

    let mut features_count = 0usize;
    let mut score_count = 0usize;
    let mut reference_count = 0usize;
    let mut window_count = 0usize;
    let mut gates_skipped = 0usize;
    let mut recomputed_checked = 0usize;
    let mut max_feature_err = 0.0_f64;
    let mut max_score_err = 0.0_f64;

    for case in cases {
        let id = case["id"].as_str().unwrap();
        let kind = case["kind"].as_str().unwrap();
        let params = &case["params"];
        let expected = &case["expected"];

        match kind {
            "gates" => {
                gates_skipped += 1;
            }
            "features" => {
                features_count += 1;
                let pcm = zip.read_pcm(params);
                let result = spectral_features(&pcm);
                if let Some(err) = expected.get("error") {
                    let actual_err = result.expect_err(&format!("{id}: 预期失败却成功"));
                    assert_eq!(err["type"].as_str().unwrap(), "ValueError", "{id}");
                    assert_eq!(actual_err.kind, SoundErrorKind::ValueError, "{id}");
                    assert_eq!(actual_err.message, err["message"].as_str().unwrap(), "{id}");
                } else {
                    let actual = result.unwrap_or_else(|e| panic!("{id}: 意外失败 {e}"));
                    let exp_res = &expected["result"];
                    let exp_shape = exp_res["shape"].as_array().unwrap();
                    assert_eq!(actual.rows, exp_shape[0].as_u64().unwrap() as usize, "{id}");
                    assert_eq!(actual.cols, exp_shape[1].as_u64().unwrap() as usize, "{id}");
                    let exp_vals = zip.read_f32_blob(exp_res["blob"].as_str().unwrap());
                    assert_eq!(actual.values.len(), exp_vals.len(), "{id}");
                    for (idx, (&a, &b)) in actual.values.iter().zip(exp_vals.iter()).enumerate() {
                        let diff = (a as f64 - b as f64).abs();
                        max_feature_err = max_feature_err.max(diff);
                        assert!(
                            diff <= FEATURE_TOLERANCE,
                            "{id}[{idx}]: actual={a}, expected={b}, diff={diff}"
                        );
                    }
                }
            }
            "score" => {
                score_count += 1;
                let actual_pcm = zip.read_pcm(&params["actual"]);
                let matched = template_score(&actual_pcm, &original_pcm)
                    .unwrap_or_else(|e| panic!("{id}: 意外失败 {e}"));
                let exp_arr = expected["result"].as_array().unwrap();
                let exp_score = exp_arr[0].as_f64().unwrap();
                let exp_offset = exp_arr[1].as_f64().unwrap();
                let diff = (matched.score - exp_score).abs();
                max_score_err = max_score_err.max(diff);
                assert!(
                    diff <= SCORE_TOLERANCE,
                    "{id}: score actual={}, expected={exp_score}, diff={diff}",
                    matched.score
                );
                assert!(
                    (matched.offset_seconds - exp_offset).abs() <= 1e-9,
                    "{id}: offset actual={}, expected={exp_offset}",
                    matched.offset_seconds
                );
            }
            "reference" => {
                reference_count += 1;
                let blob_opt = params.get("blob").and_then(Value::as_str);
                let result = match blob_opt {
                    None | Some("") => {
                        let missing = Path::new("__nonexistent_frlg_audio_reference__.wav");
                        load_reference_wav_path(missing)
                    }
                    Some(blob) => load_reference_wav_bytes(zip.read_blob(blob)).map(Some),
                };

                if let Some(err) = expected.get("error") {
                    let actual_err = result.expect_err(&format!("{id}: 预期失败却成功"));
                    let expected_kind = match err["type"].as_str().unwrap() {
                        "ValueError" => SoundErrorKind::ValueError,
                        _ => SoundErrorKind::FormatError,
                    };
                    assert_eq!(actual_err.kind, expected_kind, "{id}");
                    assert_eq!(actual_err.message, err["message"].as_str().unwrap(), "{id}");
                } else if expected["result"].is_null() {
                    assert!(result.unwrap().is_none(), "{id}: 预期返回 None");
                } else {
                    let pcm = result
                        .unwrap_or_else(|e| panic!("{id}: 意外失败 {e}"))
                        .expect("预期解析出 PCM");
                    let exp_res = &expected["result"];
                    assert_eq!(pcm.sample_rate, exp_res["sample_rate"].as_u64().unwrap() as u32, "{id}");
                    assert_eq!(pcm.channels, exp_res["channels"].as_u64().unwrap() as u32, "{id}");
                    assert_eq!(pcm.frames(), exp_res["frames"].as_u64().unwrap() as usize, "{id}");
                    assert_eq!(
                        f32_slice_sha256(&pcm.samples),
                        exp_res["blob"].as_str().unwrap(),
                        "{id}: PCM 样本字节摘要不一致"
                    );
                }
            }
            "window" => {
                window_count += 1;
                let actual_pcm = zip.read_pcm(&params["actual"]);
                let mut packets = packetize(&actual_pcm, 1_000_000_000);

                for edit in params["edits"].as_array().unwrap() {
                    let index = edit["index"].as_u64().unwrap() as usize;
                    let changes = edit["changes"].as_object().unwrap();
                    let entry = &mut packets[index];
                    if let Some(v) = changes.get("skipped") {
                        entry.skipped = v.as_u64().unwrap();
                    }
                    if let Some(v) = changes.get("discontinuity") {
                        entry.discontinuity = v.as_bool().unwrap();
                    }
                    if let Some(v) = changes.get("timestamp_error") {
                        entry.timestamp_error = v.as_bool().unwrap();
                    }
                    if let Some(v) = changes.get("sample_rate") {
                        entry.sample_rate = v.as_u64().unwrap() as u32;
                    }
                    if let Some(v) = changes.get("channels") {
                        entry.channels = v.as_u64().unwrap() as u32;
                    }
                    if let Some(v) = changes.get("timestamp_ns") {
                        entry.timestamp_ns = v.as_i64().unwrap();
                    }
                }

                if let Some(drop) = params["drop"].as_array() {
                    let low = drop[0].as_u64().unwrap() as usize;
                    let high = drop[1]
                        .as_u64()
                        .map(|v| v as usize)
                        .unwrap_or(packets.len());
                    packets = packets[low..high].to_vec();
                }

                let views: Vec<AudioPacket<'_>> = packets.iter().map(OwnedPacket::as_ref).collect();
                let use_ref = params.get("reference").and_then(Value::as_bool).unwrap_or(true);
                let failure = params.get("failure").and_then(Value::as_str);
                let eval = evaluate_window(
                    &views,
                    WindowRequest {
                        start_ns: params["start"].as_i64().unwrap(),
                        end_ns: params["end"].as_i64().unwrap(),
                        planned_duration_ns: None,
                        failure,
                    },
                    if use_ref { Some(&references) } else { None },
                );

                let exp_res = &expected["result"];
                let exp_kind = exp_res["result"].as_str().unwrap();
                let log = eval.log_fields();

                if let Some(exp_sec) = exp_res.get("seconds").and_then(Value::as_f64) {
                    assert_eq!(log.seconds, Some(exp_sec), "{id}: seconds 不一致");
                } else {
                    assert_eq!(log.seconds, None, "{id}: 预期无 seconds");
                }
                if let Some(exp_peak) = exp_res.get("peak").and_then(Value::as_f64) {
                    assert_eq!(log.peak, Some(exp_peak), "{id}: peak 不一致");
                } else {
                    assert_eq!(log.peak, None, "{id}: 预期无 peak");
                }

                if exp_kind == "unknown" {
                    assert_eq!(
                        eval.outcome,
                        SoundOutcome::Inconclusive {
                            reason: exp_res["reason"].as_str().unwrap().to_string(),
                        },
                        "{id}: 没听清原因不一致"
                    );
                } else {
                    let exp_orig_score = exp_res["score"].as_f64().unwrap();
                    let exp_orig_offset = exp_res["offset_seconds"].as_f64().unwrap();
                    let orig = eval.original.expect("有效窗口必须返回 original 分数");
                    let enh = eval.enhanced.expect("有效窗口必须返回 enhanced 分数");
                    let orig_rounded = round_decimal(orig.score, 4);
                    assert!(
                        (orig_rounded - exp_orig_score).abs() <= SCORE_TOLERANCE,
                        "{id}: original score rounded={orig_rounded} (raw={}), expected={exp_orig_score}",
                        orig.score
                    );
                    assert_eq!(log.original_offset_seconds, Some(exp_orig_offset), "{id}: original offset 不一致");

                    if let Some(exp_enh_score) = exp_res.get("enhanced_score").and_then(Value::as_f64) {
                        let enh_rounded = round_decimal(enh.score, 4);
                        assert!(
                            (enh_rounded - exp_enh_score).abs() <= SCORE_TOLERANCE,
                            "{id}: enhanced score rounded={enh_rounded} (raw={}), expected={exp_enh_score}",
                            enh.score
                        );
                    }
                    if let Some(exp_enh_offset) =
                        exp_res.get("enhanced_offset_seconds").and_then(Value::as_f64)
                    {
                        assert_eq!(
                            log.enhanced_offset_seconds,
                            Some(exp_enh_offset),
                            "{id}: enhanced offset 不一致"
                        );
                    }

                    // 核对 11 个按新阈值重算结论的窗口用例。
                    let (_, old_verdict, new_expected) = RECOMPUTED_WINDOW_OUTCOMES
                        .iter()
                        .find(|(case_id, _, _)| *case_id == id)
                        .unwrap_or_else(|| panic!("未登记的窗口判定用例: {id}"));
                    assert_eq!(*old_verdict, exp_kind, "{id}: 登记的旧结论与夹具不符");
                    println!(
                        "RECOMPUTED | {id:<35} | old={exp_kind:<12} | orig={:.6} (r4={:.4}) | enh={:.6} (r4={:.4}) | new={:?}",
                        orig.score,
                        round_decimal(orig.score, 4),
                        enh.score,
                        round_decimal(enh.score, 4),
                        eval.outcome
                    );
                    assert_eq!(
                        eval.outcome, *new_expected,
                        "{id}: enhanced raw={:.6} 新结论不符",
                        enh.score
                    );
                    recomputed_checked += 1;
                }
            }
            other => panic!("未知用例类型: {other}"),
        }
    }

    assert_eq!(gates_skipped, 12, "应跳过 12 个 gates 用例");
    assert_eq!(features_count, 8);
    assert_eq!(score_count, 7);
    assert_eq!(reference_count, 11);
    assert_eq!(window_count, 33);
    assert_eq!(
        features_count + score_count + reference_count + window_count,
        59,
        "适用对照用例应为 59 个"
    );
    assert_eq!(recomputed_checked, 11, "应核对全部 11 个重算结论的窗口用例");
    println!(
        "59 applicable cases passed. max_feature_err={max_feature_err:.3e}, max_score_err={max_score_err:.3e}"
    );
}

/// 属性测试：数据不完整时可以是“听到”或“没听清”，但绝不会是“没听到”（附录 B.5）。
///
/// 覆盖两类不完整情形：
/// 1. 音频块或样本不完整（读取失败、空块、丢块、中断、时间戳错误、采样率/声道变化、
///    块间空隙或重叠 > 50 ms、窗口头尾缺 > 150 ms、静音/低音量、非有限样本、短于参考音效、
///    缺少参考音效）——必须为“没听清”且带非空原因。
/// 2. 计划窗口提前截止超过 0.15 秒（在不同信号强度、不同截止长度与多组随机噪声下）——
///    已听到时保留“听到”，未听到时必为“没听清”，绝不返回“没听到”。
#[test]
fn property_incomplete_data_never_returns_not_heard() {
    let refs = builtin_references();
    let enhanced_pcm = load_reference_wav_bytes(frlg_automation::sound::ENHANCED_REFERENCE_WAV).unwrap();

    // 构造 2 秒完整背景音频（非静音、无闪光）作为基底。
    let rate = 48_000_u32;
    let channels = 2_u32;
    let total_frames = (rate * 2) as usize;
    let mut base_noise = Vec::with_capacity(total_frames * channels as usize);
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..total_frames * channels as usize {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let s = ((seed >> 33) as f32 / (u32::MAX as f32 / 2.0) - 1.0) * 0.15;
        base_noise.push(s);
    }
    let base_pcm = Pcm {
        sample_rate: rate,
        channels,
        samples: base_noise.clone(),
    };
    let base_packets = packetize(&base_pcm, 1_000_000_000);
    let base_views: Vec<AudioPacket<'_>> = base_packets.iter().map(OwnedPacket::as_ref).collect();

    // 基线完整无闪光窗口确认返回 NotHeard，确保后续变异确实测到了防护逻辑。
    let baseline = evaluate_window(
        &base_views,
        WindowRequest {
            start_ns: 1_000_000_000,
            end_ns: 3_000_000_000,
            planned_duration_ns: Some(2_000_000_000),
            failure: None,
        },
        Some(refs),
    );
    assert_eq!(baseline.outcome, SoundOutcome::NotHeard);

    // 1. 块级 / 样本级不完整：遍历多种位置、幅度和变异类型，断言一律返回 Inconclusive 且带原因。
    for trial in 0..64usize {
        let idx = trial % base_packets.len();
        let req = WindowRequest {
            start_ns: 1_000_000_000,
            end_ns: 3_000_000_000,
            planned_duration_ns: Some(2_000_000_000),
            failure: None,
        };

        let cases: Vec<(&str, Vec<OwnedPacket>, Option<&str>, Option<&ReferenceTemplates>)> = vec![
            ("failure", base_packets.clone(), Some("读取失败"), Some(refs)),
            ("empty", Vec::new(), None, Some(refs)),
            ("no_ref", base_packets.clone(), None, None),
            {
                let mut p = base_packets.clone();
                p[idx].skipped = (trial as u64) + 1;
                ("skipped", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                p[idx].discontinuity = true;
                ("discontinuity", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                p[idx].timestamp_error = true;
                ("timestamp_error", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                let target = if idx == 0 { 1 } else { idx };
                p[target].sample_rate = 44_100;
                ("sample_rate_change", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                let target = if idx == 0 { 1 } else { idx };
                p[target].channels = 1;
                ("channels_change", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                let target = 1 + (trial % (p.len() - 20));
                let shift = 50_000_001 + (trial as i64 % 30) * 1_000_000;
                for item in &mut p[target..] {
                    item.timestamp_ns += shift;
                }
                ("gap_over_50ms", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                // 选在窗口中后段，确保回移后该块仍位于窗口内，真实产生 > 50 ms 的块间重叠。
                let target = 20 + (trial % (p.len() - 30));
                let shift = 50_000_001 + (trial as i64 % 30) * 1_000_000;
                p[target].timestamp_ns -= shift;
                ("overlap_over_50ms", p, None, Some(refs))
            },
            {
                let drop_head = 16 + (trial % 20);
                ("head_missing_over_150ms", base_packets[drop_head..].to_vec(), None, Some(refs))
            },
            {
                let keep_len = base_packets.len() - 16 - (trial % 20);
                ("tail_missing_over_150ms", base_packets[..keep_len].to_vec(), None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                for item in &mut p {
                    for s in &mut item.samples {
                        *s = 0.0004 * ((trial % 2) as f32);
                    }
                }
                ("quiet_or_silent", p, None, Some(refs))
            },
            {
                let mut p = base_packets.clone();
                let bad = match trial % 3 {
                    0 => f32::NAN,
                    1 => f32::INFINITY,
                    _ => f32::NEG_INFINITY,
                };
                // 跳过首块第 0 帧（附录 B.4 裁剪起点 +1 会裁掉首块第 0 帧），确保非法值落在窗口内。
                let start_sample = channels as usize;
                let pos = start_sample + (trial % (p[idx].samples.len() - start_sample));
                p[idx].samples[pos] = bad;
                ("non_finite", p, None, Some(refs))
            },
        ];

        for (label, packets, failure, maybe_refs) in cases {
            let views: Vec<AudioPacket<'_>> = packets.iter().map(OwnedPacket::as_ref).collect();
            let eval = evaluate_window(
                &views,
                WindowRequest {
                    failure,
                    ..req
                },
                maybe_refs,
            );
            match &eval.outcome {
                SoundOutcome::Inconclusive { reason } => {
                    assert!(!reason.is_empty(), "{label} trial={trial}: 没听清必须带原因");
                }
                other => panic!("{label} trial={trial}: 数据损坏不应返回 {other:?}"),
            }
        }
    }

    // 2. 计划窗口提前截止（shortfall > 0.15s）：可能 Heard 或 Inconclusive，绝不可 NotHeard。
    let planned_ns = 3_000_000_000_i64;
    let short_durations_ms = [500_i64, 772, 900, 1200, 2000, 2849];
    let gain_levels = [0.0_f32, 0.05, 0.2, 0.5, 1.0];

    for &dur_ms in &short_durations_ms {
        let actual_end = 1_000_000_000 + dur_ms * 1_000_000;
        let frames = (rate as i64 * dur_ms / 1000) as usize;
        for &gain in &gain_levels {
            let mut mixed = vec![0.0_f32; frames * channels as usize];
            for (i, slot) in mixed.iter_mut().enumerate() {
                *slot = base_noise[i % base_noise.len()];
            }
            if gain > 0.0 {
                let copy_len = mixed.len().min(enhanced_pcm.samples.len());
                for i in 0..copy_len {
                    mixed[i] += enhanced_pcm.samples[i] * gain;
                }
            }
            let pcm = Pcm {
                sample_rate: rate,
                channels,
                samples: mixed,
            };
            let packets = packetize(&pcm, 1_000_000_000);
            let views: Vec<AudioPacket<'_>> = packets.iter().map(OwnedPacket::as_ref).collect();
            let eval = evaluate_window(
                &views,
                WindowRequest {
                    start_ns: 1_000_000_000,
                    end_ns: actual_end,
                    planned_duration_ns: Some(planned_ns),
                    failure: None,
                },
                Some(refs),
            );
            assert_ne!(
                eval.outcome,
                SoundOutcome::NotHeard,
                "dur_ms={dur_ms}, gain={gain}: 窗口短于计划超过 0.15 秒绝不能返回 NotHeard"
            );
            if let SoundOutcome::Heard = eval.outcome {
                let enh_score = eval.enhanced.expect("Heard 必须带 enhanced 分数").score;
                assert!(enh_score >= SHINY_ENHANCED_THRESHOLD);
            } else if let SoundOutcome::Inconclusive { reason } = &eval.outcome {
                assert!(!reason.is_empty());
            }
        }
    }
}

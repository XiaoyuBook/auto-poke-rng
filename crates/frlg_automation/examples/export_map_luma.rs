//! 把本机录像帧导出为每帧 150 个亮度值的 JSON 序列（Issue #10 P8）。
//!
//! 依赖本机 `ffmpeg` 与 `ffprobe`，不修改也不提交录像文件。
//! 默认按 [`GameViewport::for_capture`] 自动裁去 16:9 左右黑边（1080p 默认 `1620:1080:150:0`），
//! 并在输出 JSON 的 `viewport` 字段记录实际使用的区域。
//! 用法示例：
//! ```powershell
//! cargo run -p frlg_automation --example export_map_luma -- record.mp4 -o frames.json --fps 10
//! ```

#![forbid(unsafe_code)]

use frlg_automation::map_reference::{ExportedFrame, ExportedSequence, GameViewport, LumaGrid};
use std::{
    env,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

struct Args {
    input: PathBuf,
    output: Option<PathBuf>,
    fps: f64,
    start: Option<String>,
    duration: Option<String>,
    crop: Option<String>,
    source: Option<String>,
}

fn usage() -> &'static str {
    "用法: export_map_luma <录像路径> [-o|--output <输出.json>] [--fps <帧率,默认10>] [--start <起点>] [--duration <时长>] [--crop <w:h:x:y>] [--source <来源标签>]"
}

fn parse_args() -> Result<Args, String> {
    let mut args = env::args().skip(1);
    let mut input = None;
    let mut output = None;
    let mut fps = 10.0f64;
    let mut start = None;
    let mut duration = None;
    let mut crop = None;
    let mut source = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Err(usage().to_string()),
            "-o" | "--output" => {
                let value = args.next().ok_or("--output 缺少文件路径")?;
                output = Some(PathBuf::from(value));
            }
            "--fps" => {
                let value = args.next().ok_or("--fps 缺少数值")?;
                fps = value
                    .parse::<f64>()
                    .map_err(|_| format!("非法帧率: {value}"))?;
                if !fps.is_finite() || fps <= 0.0 {
                    return Err(format!("帧率必须为正数: {value}"));
                }
            }
            "--start" => start = Some(args.next().ok_or("--start 缺少时间值")?),
            "--duration" => duration = Some(args.next().ok_or("--duration 缺少时间值")?),
            "--crop" => crop = Some(args.next().ok_or("--crop 缺少 w:h:x:y 参数")?),
            "--source" => source = Some(args.next().ok_or("--source 缺少标签")?),
            flag if flag.starts_with('-') => return Err(format!("未知参数: {flag}\n{}", usage())),
            positional => {
                if input.is_some() {
                    return Err(format!("重复的输入路径: {positional}\n{}", usage()));
                }
                input = Some(PathBuf::from(positional));
            }
        }
    }

    let input = input.ok_or_else(|| format!("缺少输入录像路径\n{}", usage()))?;
    Ok(Args {
        input,
        output,
        fps,
        start,
        duration,
        crop,
        source,
    })
}

fn parse_crop_viewport(crop: &str) -> Result<GameViewport, String> {
    let mut parts = crop.split(':');
    let width = parts
        .next()
        .ok_or("crop 缺少宽度")?
        .parse::<u32>()
        .map_err(|_| format!("非法 crop 宽度: {crop}"))?;
    let height = parts
        .next()
        .ok_or("crop 缺少高度")?
        .parse::<u32>()
        .map_err(|_| format!("非法 crop 高度: {crop}"))?;
    let x = parts
        .next()
        .ok_or("crop 缺少 x 偏移")?
        .parse::<u32>()
        .map_err(|_| format!("非法 crop x: {crop}"))?;
    let y = parts
        .next()
        .ok_or("crop 缺少 y 偏移")?
        .parse::<u32>()
        .map_err(|_| format!("非法 crop y: {crop}"))?;
    if parts.next().is_some() {
        return Err(format!("crop 格式应为 w:h:x:y: {crop}"));
    }
    Ok(GameViewport {
        x,
        y,
        width,
        height,
    })
}

fn probe_dimensions(input: &Path) -> Result<(u32, u32), String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=s=x:p=0",
        ])
        .arg(input)
        .output()
        .map_err(|err| format!("无法启动 ffprobe（请确认已安装 ffmpeg）: {err}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffprobe 读取视频尺寸失败: {}", stderr.trim()));
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let first = line.lines().next().unwrap_or("").trim();
    let (w, h) = first
        .split_once('x')
        .ok_or_else(|| format!("无法解析 ffprobe 输出尺寸: {first}"))?;
    let width = w
        .parse::<u32>()
        .map_err(|_| format!("非法视频宽度: {first}"))?;
    let height = h
        .parse::<u32>()
        .map_err(|_| format!("非法视频高度: {first}"))?;
    Ok((width, height))
}

fn run(args: Args) -> Result<(), String> {
    let (source_width, source_height) = probe_dimensions(&args.input)?;
    // 未显式传 --crop 时，与识别函数共用 GameViewport::for_capture（R.3）：
    // 1080p 默认裁为 1620:1080:150:0，其他 16:9 等比换算，3:2 用整幅，不支持的比例明确拒绝。
    let viewport = match &args.crop {
        Some(crop) => {
            let vp = parse_crop_viewport(crop)?;
            vp.validate_within(source_width, source_height)
                .map_err(|err| err.to_string())?;
            vp
        }
        None => GameViewport::for_capture(source_width, source_height)
            .map_err(|err| err.to_string())?,
    };
    let frame_bytes = (viewport.width as usize)
        .checked_mul(viewport.height as usize)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or("裁剪区域过大导致字节数溢出")?;

    let vf = format!(
        "crop={}:{}:{}:{},fps={}",
        viewport.width, viewport.height, viewport.x, viewport.y, args.fps
    );

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error"]);
    if let Some(start) = &args.start {
        cmd.args(["-ss", start]);
    }
    if let Some(duration) = &args.duration {
        cmd.args(["-t", duration]);
    }
    cmd.arg("-i")
        .arg(&args.input)
        .args(["-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("无法启动 ffmpeg（请确认已安装 ffmpeg）: {err}"))?;
    let stdout = child.stdout.take().ok_or("无法接管 ffmpeg 标准输出")?;
    let mut reader = BufReader::new(stdout);
    let mut buf = vec![0u8; frame_bytes];
    let mut frames = Vec::new();
    let cropped_full = GameViewport {
        x: 0,
        y: 0,
        width: viewport.width,
        height: viewport.height,
    };

    loop {
        match read_exact_or_eof(&mut reader, &mut buf)? {
            ReadFrame::Eof => break,
            ReadFrame::Full => {
                let luma = LumaGrid::from_rgb_in_viewport(
                    &buf,
                    viewport.width,
                    viewport.height,
                    cropped_full,
                )
                .map_err(|err| format!("第 {} 帧亮度网格计算失败: {err}", frames.len()))?;
                let at_ms = ((frames.len() as f64) * 1000.0 / args.fps).round() as u64;
                frames.push(ExportedFrame { at_ms, luma });
            }
        }
    }

    let output = child
        .wait_with_output()
        .map_err(|err| format!("等待 ffmpeg 结束失败: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg 解码失败: {}", stderr.trim()));
    }

    let source = args.source.unwrap_or_else(|| {
        args.input
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unknown".to_string())
    });
    let sequence = ExportedSequence {
        source,
        fps: args.fps,
        width: source_width,
        height: source_height,
        viewport,
        frames,
    };

    match args.output {
        Some(path) => {
            let file = File::create(&path)
                .map_err(|err| format!("无法创建输出文件 {}: {err}", path.display()))?;
            let mut writer = BufWriter::new(file);
            serde_json::to_writer_pretty(&mut writer, &sequence)
                .map_err(|err| format!("写入 JSON 失败: {err}"))?;
            writer
                .write_all(b"\n")
                .map_err(|err| format!("写入换行失败: {err}"))?;
            eprintln!(
                "已导出 {} 帧（每帧 150 格亮度，裁剪区 {},{}+{}x{}）到 {}",
                sequence.frames.len(),
                viewport.x,
                viewport.y,
                viewport.width,
                viewport.height,
                path.display()
            );
        }
        None => {
            let stdout = io::stdout();
            let mut writer = BufWriter::new(stdout.lock());
            serde_json::to_writer_pretty(&mut writer, &sequence)
                .map_err(|err| format!("输出 JSON 失败: {err}"))?;
            writer
                .write_all(b"\n")
                .map_err(|err| format!("输出换行失败: {err}"))?;
        }
    }
    Ok(())
}

enum ReadFrame {
    Full,
    Eof,
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> Result<ReadFrame, String> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = reader
            .read(&mut buf[filled..])
            .map_err(|err| format!("读取 ffmpeg 帧流失败: {err}"))?;
        if n == 0 {
            if filled == 0 {
                return Ok(ReadFrame::Eof);
            }
            return Err(format!(
                "帧流提前截断：期望 {} 字节，只读到 {} 字节",
                buf.len(),
                filled
            ));
        }
        filled += n;
    }
    Ok(ReadFrame::Full)
}

fn main() -> ExitCode {
    match parse_args().and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

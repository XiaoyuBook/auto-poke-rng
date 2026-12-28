//! 检查新版本。只读取发行页的版本号并与当前版本比较，不下载、不安装。
//!
//! [`check`] 按 GitHub、Gitee 的顺序查询，前一个查不到才查后一个。发行信息由 [`ReleaseSource`]
//! 提供，生产环境用 [`HttpSource`]，测试换成虚拟数据。整个过程会阻塞，须在工作线程调用。
//!
//! 启动时的自动检查和玩家点击的检查都经 [`UpdateChecks::run`] 发起，同一时刻只有一组请求。

use std::{
    cmp::Ordering,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering as Atomic},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Url;
use ureq::{Agent, http::header::LOCATION};

/// PySide6 版的最后一个版本。同一发行页还留着它和更早的版本。
const LAST_PYSIDE6: &str = "3.4.5";
/// 更新说明最多保留的字符数。
const NOTES_LIMIT: usize = 4000;
/// 发行标签的字节数上限。版本号会原样显示在界面上，过长的标签按格式不对处理。
const TAG_LIMIT: usize = 64;

/// 发行页所在的站点。地址都写死在代码里，界面只能选站点，不能给地址。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Site {
    #[default]
    GitHub,
    Gitee,
}

impl Site {
    /// 查询顺序。GitHub 是发布源头，Gitee 是手动同步的镜像，可能更新较晚。
    const ORDER: [Self; 2] = [Self::GitHub, Self::Gitee];

    /// 读取发行列表的接口地址，与 PySide6 版相同。
    fn api_url(self) -> &'static str {
        match self {
            Self::GitHub => {
                "https://api.github.com/repos/XiaoyuBook/auto-bdsp-rng/releases?per_page=100"
            }
            Self::Gitee => {
                "https://gitee.com/api/v5/repos/shekongsk/auto-bdsp-rng/releases?per_page=100"
            }
        }
    }

    /// 在浏览器中打开的发行页地址。
    pub(crate) fn page_url(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com/XiaoyuBook/auto-bdsp-rng/releases/latest",
            Self::Gitee => "https://gitee.com/shekongsk/auto-bdsp-rng/releases",
        }
    }

    /// 提示里的站点名，后面直接接中文，因此英文名自带空格。
    fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub ",
            Self::Gitee => "Gitee 镜像",
        }
    }
}

/// `app.openRelease` 的请求。不传 `site` 时打开 GitHub。
/// 其他字段一律拒绝，发行信息里的链接传不进来。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OpenRelease {
    #[serde(default)]
    pub(crate) site: Site,
}

/// 单个站点查询失败的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SourceError {
    /// 连接或读取超过时限。
    Timeout,
    /// 域名解析、连接或 TLS 失败。
    Unreachable,
    /// HTTP 403 或 429，通常是短时间内访问次数超限。
    Limited,
    /// 其他非成功状态码。
    Status(u16),
    /// 响应正文超过上限。
    TooLarge,
    /// 重定向次数过多，或目标与原地址不是同一个 HTTPS 站点。
    Redirect,
    /// 正文不是发行列表。
    Malformed,
    /// 是发行列表，但没有版本号有效的正式版。
    NoRelease,
}

impl SourceError {
    fn text(&self) -> String {
        match self {
            Self::Timeout => "连接超时".into(),
            Self::Unreachable => "无法连接".into(),
            Self::Limited => "拒绝访问，可能是访问次数超限".into(),
            Self::Status(code) => format!("返回 HTTP {code}"),
            Self::TooLarge => "返回的内容过大".into(),
            Self::Redirect => "跳转到了其他地址".into(),
            Self::Malformed => "返回的内容无法识别".into(),
            Self::NoRelease => "没有找到正式版".into(),
        }
    }
}

/// 发行信息的来源。
pub(crate) trait ReleaseSource {
    /// 返回 `site` 发行列表的原始 JSON。实现可以阻塞，但须有时限。
    fn releases(&self, site: Site) -> Result<Vec<u8>, SourceError>;
}

/// `app.checkUpdate` 的结果。`error` 与 `site` 有且只有一个。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateCheck {
    /// 当前程序的版本。
    pub(crate) current: String,
    /// 发行页上最新的正式版，不带 `v`。查询失败或还没有 Tauri 正式版时不提供。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) latest: Option<String>,
    /// `latest` 是否比 `current` 新。
    pub(crate) has_update: bool,
    /// 新版的更新说明，没有新版或没有说明时为空。
    pub(crate) notes: String,
    /// 给出结果的站点。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) site: Option<Site>,
    /// 全部站点都查不到时给玩家看的说明。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

/// 查询最新的正式版并与 `current` 比较。失败写进返回值的 `error`，不影响其他功能。
pub(crate) fn check(current: &str, source: &dyn ReleaseSource) -> UpdateCheck {
    let result = UpdateCheck {
        current: current.to_owned(),
        ..Default::default()
    };
    let Some(running) = Version::parse(current) else {
        return UpdateCheck {
            error: Some("无法识别当前版本号，不能比较新旧。请前往发行页查看。".into()),
            ..result
        };
    };
    let mut failures = Vec::new();
    for site in Site::ORDER {
        match source.releases(site).and_then(|body| newest(&body)) {
            Ok(release) => {
                let has_update = release.as_ref().is_some_and(|it| it.version > running);
                let (latest, notes) = release.map_or((None, String::new()), |it| {
                    (
                        Some(it.name),
                        if has_update { it.notes } else { String::new() },
                    )
                });
                return UpdateCheck {
                    latest,
                    has_update,
                    notes,
                    site: Some(site),
                    ..result
                };
            }
            // 国内常常连不上 GitHub，限流和内容异常也按查不到处理，改查镜像。
            Err(failure) => failures.push(format!("{}{}", site.label(), failure.text())),
        }
    }
    UpdateCheck {
        error: Some(format!(
            "未能检查更新。{}。其他功能不受影响，可稍后再试，或前往发行页查看。",
            failures.join("；")
        )),
        ..result
    }
}

/// 本次启动内的检查状态，由宿主持有，窗口重载或前端重新挂载都不会重置。
#[derive(Default)]
pub(crate) struct UpdateChecks {
    /// 本次启动还欠一次自动检查。只在读取偏好时置位，领取后清除。
    startup_due: AtomicBool,
    /// 正在进行的检查，结果写入后移除。
    running: Mutex<Option<Arc<OnceLock<UpdateCheck>>>>,
    /// 最近一次查到的新版，供重载后的窗口恢复标记。
    found: Mutex<Option<UpdateCheck>>,
}

impl UpdateChecks {
    /// 记下启动那一刻的开关。运行中再改开关不经过这里，因此只影响下一次启动。
    pub(crate) fn plan_startup(&self, auto_check: bool) {
        self.startup_due.store(auto_check, Atomic::Release);
    }

    /// 领取本次启动的自动检查。开关关闭或已经领取过时返回 `false`。
    pub(crate) fn take_startup(&self) -> bool {
        self.startup_due.swap(false, Atomic::AcqRel)
    }

    /// 执行 `query` 并返回结果。已有检查在进行时不执行 `query`，阻塞到那次检查结束并返回同一份结果。
    /// 等待时长不超过一次检查的时限，须在工作线程调用。
    pub(crate) fn run(&self, query: impl FnOnce() -> UpdateCheck) -> UpdateCheck {
        let current = self
            .running
            .lock()
            .unwrap()
            .get_or_insert_with(Arc::default)
            .clone();
        // `get_or_init` 让后来者等先到者写入结果，联网期间不持有 `running` 锁。
        let result = current
            .get_or_init(|| {
                let result = query();
                if result.has_update {
                    *self.found.lock().unwrap() = Some(result.clone());
                } else if result.error.is_none() {
                    // 确认没有新版时撤下旧结论，查不到则保留。
                    self.found.lock().unwrap().take();
                }
                result
            })
            .clone();
        // 只移除自己等的这一次，不能清掉别的线程随后开始的检查。
        self.running
            .lock()
            .unwrap()
            .take_if(|running| Arc::ptr_eq(running, &current));
        result
    }

    /// 最近一次查到的新版。没有查到过，或后来确认没有新版时为 `None`。
    pub(crate) fn found(&self) -> Option<UpdateCheck> {
        self.found.lock().unwrap().clone()
    }
}

/// 自动检查写进日志的一句话。
pub(crate) fn startup_summary(result: &UpdateCheck) -> String {
    match (&result.error, &result.latest) {
        (Some(error), _) => format!("启动时检查更新没有结果：{error}"),
        (None, Some(latest)) if result.has_update => {
            format!(
                "启动时检查更新：发现新版本 {latest}，当前版本 {}。",
                result.current
            )
        }
        _ => format!("启动时检查更新：没有新版本，当前版本 {}。", result.current),
    }
}

struct Release {
    version: Version,
    /// 去掉 `v` 的标签。
    name: String,
    notes: String,
}

/// 从发行列表选出版本号最大的 Tauri 正式版。列表里只有 PySide6 版时返回 `None`。
fn newest(body: &[u8]) -> Result<Option<Release>, SourceError> {
    let Ok(Value::Array(items)) = serde_json::from_slice(body) else {
        return Err(SourceError::Malformed);
    };
    // 个别条目损坏时跳过它，其余版本照常比较。
    let stable: Vec<Release> = items.iter().filter_map(stable_release).collect();
    if stable.is_empty() {
        return Err(SourceError::NoRelease);
    }
    // 发行页的“最新”可能仍是停止维护的 PySide6 版。把它当新版会让玩家换回旧程序。
    let legacy = Version::parse(LAST_PYSIDE6);
    Ok(stable
        .into_iter()
        .filter(|release| Some(&release.version) > legacy.as_ref())
        .max_by(|a, b| a.version.cmp(&b.version)))
}

/// 草稿、预发布和版本号无效的条目返回 `None`。
/// 发布工作流把带 `-` 的标签标为预发布，这里标记和后缀任一符合都排除。
fn stable_release(item: &Value) -> Option<Release> {
    let flagged =
        |key: &str| !matches!(item.get(key), None | Some(Value::Null | Value::Bool(false)));
    if flagged("draft") || flagged("prerelease") {
        return None;
    }
    let tag = item
        .get("tag_name")?
        .as_str()
        .filter(|tag| tag.len() <= TAG_LIMIT)?;
    // 发行标签以恰好一个小写 `v` 开头，其他标签不是程序版本。
    let name = tag.strip_prefix('v')?;
    let version = Version::parse_bare(name).filter(|version| version.pre.is_empty())?;
    let notes = item
        .get("body")
        .and_then(Value::as_str)
        .map_or_else(String::new, notes_section);
    Some(Release {
        version,
        name: name.to_owned(),
        notes,
    })
}

/// 取正文里「## 本次更新」一节，没有该节时返回空。其余内容是下载方法和镜像校验数据。
fn notes_section(body: &str) -> String {
    let section: Vec<&str> = body
        .lines()
        .skip_while(|line| line.trim_end() != "## 本次更新")
        .skip(1)
        .take_while(|line| !line.starts_with("# ") && !line.starts_with("## "))
        .collect();
    section
        .join("\n")
        .trim()
        .chars()
        .take(NOTES_LIMIT)
        .collect()
}

/// 程序版本号：2～4 段数字，可带 `v` 前缀、`-` 预发布后缀和 `+` 构建信息。
///
/// 数字段少的按 0 补齐，`3.4` 等于 `3.4.0`。预发布比同号正式版旧，后缀按语义化版本逐段比较。
/// 构建信息不参与比较。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    numbers: [u64; 4],
    pre: Vec<Identifier>,
}

/// 预发布后缀的一段。派生的次序即语义化版本的规则：数字段小于文字段。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    Number(u64),
    Text(String),
}

impl Version {
    /// 解析可带一个 `v` 或 `V` 前缀的版本号，格式要求同 [`Self::parse_bare`]。
    fn parse(text: &str) -> Option<Self> {
        Self::parse_bare(text.strip_prefix(['v', 'V']).unwrap_or(text))
    }

    /// 解析不带前缀的版本号。格式不对时返回 `None`，包括空段、多余的前导零和超出范围的数字。
    fn parse_bare(text: &str) -> Option<Self> {
        let (text, build) = split_suffix(text, '+');
        let (core, pre) = split_suffix(text, '-');
        if let Some(build) = build
            && !build.split('.').all(is_identifier)
        {
            return None;
        }
        let parts: Vec<&str> = core.split('.').collect();
        if !(2..=4).contains(&parts.len()) {
            return None;
        }
        let mut numbers = [0; 4];
        for (slot, part) in numbers.iter_mut().zip(parts) {
            *slot = number(part)?;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => pre
                .split('.')
                .map(Identifier::parse)
                .collect::<Option<_>>()?,
        };
        Some(Self { numbers, pre })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.numbers
            .cmp(&other.numbers)
            // 没有后缀的正式版排在带后缀的预发布之后。
            .then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty()))
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Identifier {
    fn parse(text: &str) -> Option<Self> {
        if !is_identifier(text) {
            None
        } else if text.bytes().all(|byte| byte.is_ascii_digit()) {
            number(text).map(Self::Number)
        } else {
            Some(Self::Text(text.to_owned()))
        }
    }
}

fn split_suffix(text: &str, mark: char) -> (&str, Option<&str>) {
    text.split_once(mark)
        .map_or((text, None), |(head, tail)| (head, Some(tail)))
}

fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn number(text: &str) -> Option<u64> {
    // u64 解析会接受 `+1`，这里先限定只有数字。
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let padded = text.len() > 1 && text.starts_with('0');
    if digits && !padded {
        text.parse().ok()
    } else {
        None
    }
}

/// 单次站点查询的限制。
#[derive(Clone, Copy)]
struct Limits {
    /// 域名解析、建立连接各自的时限。
    connect: Duration,
    /// 从发起请求到读完正文的总时限，重定向计算在内。
    total: Duration,
    /// 正文上限，单位字节。
    body: u64,
    /// 允许跟随的重定向次数。仓库改名后 GitHub 接口会跳转一次。
    redirects: u32,
    /// 只允许 HTTPS。测试连接本机明文服务时才关闭。
    https_only: bool,
}

/// 两个站点依次超时，最长等待 30 秒。上限与 PySide6 版相同。
const LIMITS: Limits = Limits {
    connect: Duration::from_secs(5),
    total: Duration::from_secs(15),
    body: 8 * 1024 * 1024,
    redirects: 3,
    https_only: true,
};

/// 通过 HTTPS 读取发行列表。只发 GET，自带的请求头只有应用名加版本和可接受的格式，
/// 不带设备标识、设置或本机路径。
pub(crate) struct HttpSource {
    agent: Agent,
    limits: Limits,
}

impl HttpSource {
    /// `version` 是当前程序版本，写进 User-Agent。
    pub(crate) fn new(version: &str) -> Self {
        Self::with_limits(version, LIMITS)
    }

    fn with_limits(version: &str, limits: Limits) -> Self {
        // 与 QQ 通知使用同一套 ring 实现和 WebPKI 信任库，不另外引入 TLS 依赖。
        #[allow(deprecated, reason = "ring 避免引入 CMake 或 NASM")]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let mut config = Agent::config_builder()
            .tls_config(tls)
            .user_agent(format!("auto-bdsp-rng/{version}"))
            .accept("application/json")
            .timeout_resolve(Some(limits.connect))
            .timeout_connect(Some(limits.connect))
            .https_only(limits.https_only)
            .http_status_as_error(false)
            // 重定向由 `next_hop` 逐次核对。
            .max_redirects(0);
        if !limits.https_only {
            // 本机测试服务不能经过环境变量里的代理。
            config = config.proxy(None);
        }
        Self {
            agent: config.build().into(),
            limits,
        }
    }

    fn get(&self, url: &str) -> Result<Vec<u8>, SourceError> {
        let deadline = Instant::now() + self.limits.total;
        let mut url = Url::parse(url).map_err(|_| SourceError::Unreachable)?;
        for _ in 0..=self.limits.redirects {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(SourceError::Timeout);
            }
            let mut response = self
                .agent
                .get(url.as_str())
                .config()
                .timeout_global(Some(left))
                .build()
                .call()
                .map_err(transport)?;
            let status = response.status().as_u16();
            match status {
                200 => {
                    return response
                        .body_mut()
                        .with_config()
                        .limit(self.limits.body)
                        .read_to_vec()
                        .map_err(transport);
                }
                301 | 302 | 303 | 307 | 308 => {
                    let location = response.headers().get(LOCATION);
                    let location = location.and_then(|value| value.to_str().ok());
                    url = next_hop(&url, location).ok_or(SourceError::Redirect)?;
                }
                403 | 429 => return Err(SourceError::Limited),
                _ => return Err(SourceError::Status(status)),
            }
        }
        Err(SourceError::Redirect)
    }
}

impl ReleaseSource for HttpSource {
    fn releases(&self, site: Site) -> Result<Vec<u8>, SourceError> {
        self.get(site.api_url())
    }
}

/// 重定向只能留在同一协议、主机和端口，因此既不会降为 HTTP，也不会把请求带到其他站点。
fn next_hop(from: &Url, location: Option<&str>) -> Option<Url> {
    let target = from.join(location?).ok()?;
    (target.origin() == from.origin()
        && target.username().is_empty()
        && target.password().is_none())
    .then_some(target)
}

/// 库错误可能带完整地址或代理信息，只保留原因的种类。
fn transport(error: ureq::Error) -> SourceError {
    match error {
        ureq::Error::Timeout(_) => SourceError::Timeout,
        ureq::Error::BodyExceedsLimit(_) => SourceError::TooLarge,
        _ => SourceError::Unreachable,
    }
}

#[cfg(test)]
mod tests;

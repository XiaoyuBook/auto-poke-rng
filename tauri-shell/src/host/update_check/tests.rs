use std::{
    cell::RefCell,
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
};

use serde_json::json;

use super::*;

/// 虚拟的发行信息。记录查询过的站点。
struct Fake {
    reply: Result<Vec<u8>, SourceError>,
    asked: RefCell<Vec<Site>>,
}

impl Fake {
    fn new(reply: Result<Value, SourceError>) -> Self {
        Self {
            reply: reply.map(|value| value.to_string().into_bytes()),
            asked: RefCell::default(),
        }
    }
}

impl ReleaseSource for Fake {
    fn releases(&self, site: Site) -> Result<Vec<u8>, SourceError> {
        self.asked.borrow_mut().push(site);
        self.reply.clone()
    }
}

fn stable(tag: &str) -> Value {
    json!({"tag_name": tag, "draft": false, "prerelease": false, "body": ""})
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap_or_else(|| panic!("{text} 应是有效版本号"))
}

#[test]
fn a_newer_release_is_reported_with_its_notes() {
    let body = "# 标题\n\n## 本次更新\n\n- 甲\n### 细节\n- 乙\n\n## 下载\n\n忽略";
    let source = Fake::new(Ok(json!([
        stable("v4.0.0"),
        {"tag_name": "v4.0.1", "draft": false, "prerelease": false, "body": body, "html_url": "https://evil.example/"},
        // 最大的版本不在首尾，取列表第一项或最后一项都会选错。
        stable("v3.9.0"),
        stable("v3.4.5"),
    ])));
    // 整份结果逐字段核对：响应里的链接不会传给界面。
    assert_eq!(
        json!(check("4.0.0", &source)),
        json!({
            "current": "4.0.0", "latest": "4.0.1", "hasUpdate": true,
            "notes": "- 甲\n### 细节\n- 乙", "site": "github",
        })
    );
    assert_eq!(*source.asked.borrow(), [Site::GitHub]);
}

#[test]
fn the_newest_or_a_newer_build_reports_no_update() {
    for current in ["4.0.1", "4.0.1+local", "4.0.2-rc.1", "4.1.0"] {
        let mut release = stable("v4.0.1");
        release["body"] = json!("## 本次更新\n- 甲");
        let source = Fake::new(Ok(json!([release])));
        assert_eq!(
            json!(check(current, &source)),
            json!({"current": current, "latest": "4.0.1", "hasUpdate": false, "notes": "", "site": "github"})
        );
    }
}

/// GitHub 查不到就按失败处理：只查一次，不改查别的站点，结果里也不提别的站点。
#[test]
fn a_github_failure_is_reported_without_a_second_request() {
    let failures = [
        (Err(SourceError::Timeout), "连接超时"),
        (Err(SourceError::Unreachable), "无法连接"),
        (Err(SourceError::Limited), "拒绝访问，可能是访问次数超限"),
        (Err(SourceError::Status(502)), "返回 HTTP 502"),
        (Err(SourceError::TooLarge), "返回的内容过大"),
        (Err(SourceError::Redirect), "跳转到了其他地址"),
        (Ok(json!({"message": "Not Found"})), "返回的内容无法识别"),
        (Ok(json!([])), "没有找到正式版"),
    ];
    for (reply, reason) in failures {
        let source = Fake::new(reply);
        assert_eq!(
            json!(check("4.0.0", &source)),
            json!({
                "current": "4.0.0", "hasUpdate": false, "notes": "",
                "error": format!("未能检查更新。GitHub {reason}。其他功能不受影响，可稍后再试，或前往发行页查看。"),
            })
        );
        assert_eq!(*source.asked.borrow(), [Site::GitHub]);
    }
}

#[test]
fn malformed_content_is_an_error_instead_of_up_to_date() {
    let bodies: [&[u8]; 6] = [b"", b"<html>", b"\xff\xfe", b"null", b"{}", b"[1, 2"];
    for body in bodies {
        let source = Fake {
            reply: Ok(body.to_vec()),
            asked: RefCell::default(),
        };
        let result = check("4.0.0", &source);
        let error = result.error.expect("格式不对时须给出说明");
        assert!(error.contains("GitHub 返回的内容无法识别"), "{error}");
        assert_eq!(
            (result.latest, result.has_update, result.site),
            (None, false, None)
        );
    }
    // 是列表却没有一个可用的正式版，同样不能当成“已是最新”。
    let source = Fake::new(Ok(json!([1, {}, {"tag_name": 5}, stable("main")])));
    assert!(
        check("4.0.0", &source)
            .error
            .unwrap()
            .contains("没有找到正式版")
    );
}

#[test]
fn an_unreadable_current_version_asks_nobody() {
    let source = Fake::new(Ok(json!([stable("v4.0.0")])));
    assert!(check("开发版", &source).error.is_some());
    assert!(source.asked.borrow().is_empty());
}

#[test]
fn drafts_prereleases_and_bad_tags_are_never_offered() {
    let flagged = |tag: &str, key: &str, value: Value| {
        let mut release = stable(tag);
        release[key] = value;
        release
    };
    let source = Fake::new(Ok(json!([
        flagged("v9.0.0", "draft", json!(true)),
        flagged("v9.0.1", "prerelease", json!(true)),
        flagged("v9.0.2", "draft", json!("false")),
        // 忘了勾预发布时，标签后缀仍能认出来。
        stable("v9.0.3-rc.1"),
        stable("9.0.4"),
        stable("V9.0.4"),
        stable("vv9.0.0"),
        stable("vV9.0.0"),
        stable(&format!("v9.0.0+{}", "a".repeat(TAG_LIMIT))),
        stable("v9"),
        stable("v9.0.0.0.1"),
        stable("v9.0.05"),
        stable("v9.0.x"),
        stable("nightly"),
        null_release(),
        stable("v4.0.1"),
    ])));
    let result = check("4.0.0", &source);
    assert_eq!(
        (result.latest.as_deref(), result.has_update),
        (Some("4.0.1"), true)
    );
}

fn null_release() -> Value {
    json!({"tag_name": null})
}

#[test]
fn pyside6_releases_are_not_offered_to_the_tauri_build() {
    let old = [stable("v3.4.5"), stable("v3.4.4"), stable("v1.0.0")];
    // 发行页只有 PySide6 版时，版本号更小的 Tauri 版也不提示换回去。
    for current in ["0.0.1", "0.1.0", "3.4.5", "4.0.0"] {
        let source = Fake::new(Ok(json!(old)));
        assert_eq!(
            json!(check(current, &source)),
            json!({"current": current, "hasUpdate": false, "notes": "", "site": "github"})
        );
    }
    // `v3.4.5` 的版本号更大，仍要选出并提示 Tauri 的新版。
    let source = Fake::new(Ok(json!([stable("v0.0.2"), old[0], old[2]])));
    let result = check("0.0.1", &source);
    assert_eq!(
        (result.latest.as_deref(), result.has_update),
        (Some("0.0.2"), true)
    );
}

/// 发行页上除 PySide6 的 `v3.4.5` 外只有一个版本时，`0.0.1` 是否提示它。
#[test]
fn only_versions_outside_the_pyside6_range_are_offered() {
    let offered = |tag: &str| {
        let source = Fake::new(Ok(json!([stable("v3.4.5"), stable(tag)])));
        let result = check("0.0.1", &source);
        assert_eq!(result.error, None, "{tag}");
        (result.has_update, result.latest)
    };
    // `v3.4.6` 不在保留的号段里，按普通版本比较。PySide6 已停止维护，不会再发这一号。
    for name in ["0.0.2", "0.1.0", "0.99.0", "3.4.5.1", "3.4.6", "4.0.0"] {
        assert_eq!(offered(&format!("v{name}")), (true, Some(name.to_owned())));
    }
    // 当前版本自身：查得到，但不是更新。
    assert_eq!(offered("v0.0.1"), (false, Some("0.0.1".to_owned())));
    // 号段含两端，补零和构建信息不影响判断。
    for tag in [
        "v1.0", "v1.0.0", "v1.0.0+x", "v2.1.7", "v3.4.5", "v3.4.5+x", "v3.4.5.0",
    ] {
        assert_eq!(offered(tag), (false, None), "{tag}");
    }
}

#[test]
fn notes_are_limited_to_the_update_section() {
    assert_eq!(notes_section("## 下载\n甲"), "");
    assert_eq!(notes_section("## 本次更新\r\n\r\n- 甲\r\n# 其他"), "- 甲");
    let long = format!("## 本次更新\n{}", "长".repeat(NOTES_LIMIT + 1));
    assert_eq!(notes_section(&long).chars().count(), NOTES_LIMIT);
}

#[test]
fn versions_follow_the_documented_order() {
    let ascending = [
        "0.1.0",
        "3.4",
        "3.4.0.1",
        "3.4.4",
        "v3.4.5",
        "3.4.10",
        "3.5.0-alpha",
        "3.5.0-alpha.1",
        "3.5.0-alpha.beta",
        "3.5.0-beta",
        "3.5.0-beta.2",
        "3.5.0-beta.11",
        "3.5.0-rc.1",
        "3.5.0",
        "3.10",
        "V4.0.0",
    ];
    for (i, a) in ascending.iter().enumerate() {
        for (j, b) in ascending.iter().enumerate() {
            assert_eq!(version(a).cmp(&version(b)), i.cmp(&j), "{a} 与 {b}");
        }
    }
    for (a, b) in [
        ("3.4", "v3.4.0"),
        ("3.4.0", "3.4.0.0"),
        ("4.0.0+a", "4.0.0+b.1"),
    ] {
        assert_eq!(version(a), version(b));
    }
    for bad in [
        "",
        "v",
        "4",
        "vv4.0.0",
        "4..0",
        "4.0.",
        ".4.0",
        "4.0.0.0.0",
        "4.0.0-",
        "4.0.0-a..b",
        "4.0.0-01",
        "4.0.0+",
        "04.0.0",
        "+4.0.0",
        "-1.0",
        "4.0.0 ",
        "4.0.0-预览",
        "４.0.0",
        "99999999999999999999.0.0",
    ] {
        assert_eq!(Version::parse(bad), None, "{bad:?}");
    }
}

/// 属性：任意版本号之间是全序，且相等、去前缀、补零与次序一致。
#[test]
fn version_order_is_total() {
    let mut state = 0x5EED_0051_0000_0001_u64;
    let mut next = |bound: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % bound
    };
    // 取值范围刻意很小，让相等、只差后缀、只差位数的组合大量出现。
    let samples: Vec<(String, Version)> = (0..160)
        .map(|_| {
            let count = 2 + next(3);
            let numbers: Vec<String> = (0..count)
                .map(|_| [0, 1, 2, 10][next(4) as usize].to_string())
                .collect();
            let mut text = numbers.join(".");
            if next(2) == 0 {
                let words = ["0", "2", "10", "a", "rc", "rc-1", "RC"];
                let count = 1 + next(2);
                let pre: Vec<&str> = (0..count).map(|_| words[next(7) as usize]).collect();
                text = format!("{text}-{}", pre.join("."));
            }
            let parsed = version(&text);
            (text, parsed)
        })
        .collect();
    for (a_text, a) in &samples {
        assert_eq!(a.cmp(a), Ordering::Equal);
        assert_eq!(&version(&format!("v{a_text}+build")), a);
        if !a.pre.is_empty() {
            let release = Version {
                pre: Vec::new(),
                ..a.clone()
            };
            assert!(a < &release, "{a_text} 应早于同号正式版");
        }
        for (b_text, b) in &samples {
            // 反对称，并与相等一致。
            assert_eq!(a.cmp(b), b.cmp(a).reverse(), "{a_text} {b_text}");
            assert_eq!(a.cmp(b) == Ordering::Equal, a == b, "{a_text} {b_text}");
            for (c_text, c) in &samples {
                // 传递。
                if a <= b && b <= c {
                    assert!(a <= c, "{a_text} {b_text} {c_text}");
                }
            }
        }
    }
}

#[test]
fn only_built_in_release_pages_can_be_opened() {
    let page = |payload: Value| {
        serde_json::from_value::<OpenRelease>(payload).map(|request| request.site.page_url())
    };
    let github = "https://github.com/XiaoyuBook/auto-poke-rng/releases/latest";
    assert_eq!(page(json!({})).unwrap(), github);
    assert_eq!(page(json!({"site": "github"})).unwrap(), github);
    for payload in [
        json!({"site": "gitee"}),
        json!({"site": "https://evil.example/"}),
        json!({"site": null}),
        json!({"url": "https://evil.example/"}),
        json!({"site": "github", "url": "https://evil.example/"}),
    ] {
        assert!(page(payload.clone()).is_err(), "{payload}");
    }
}

// 以下用例只连接本机回环地址上的临时服务，验证真实 HTTP 客户端的限制。

const TEST_LIMITS: Limits = Limits {
    connect: Duration::from_secs(5),
    total: Duration::from_secs(5),
    body: 64,
    redirects: 2,
    https_only: false,
};

/// 逐个连接回应 `replies`，返回服务地址和收到的请求头。回应写完即断开。
fn serve(replies: Vec<String>) -> (String, mpsc::Receiver<String>) {
    serve_slowly(replies, Duration::ZERO)
}

/// 与 [`serve`] 相同，每次回应前先等待 `delay`。
fn serve_slowly(replies: Vec<String>, delay: Duration) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/releases", listener.local_addr().unwrap());
    let (sender, requests) = mpsc::channel();
    thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let _ = sender.send(String::from_utf8(head).unwrap());
            thread::sleep(delay);
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (url, requests)
}

fn reply(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn redirect(location: &str) -> String {
    reply(
        "301 Moved Permanently",
        &format!("Location: {location}\r\n"),
        "",
    )
}

fn fetch(url: &str, limits: Limits) -> Result<Vec<u8>, SourceError> {
    HttpSource::with_limits("4.0.0", limits).get(url)
}

#[test]
fn requests_are_plain_gets_with_only_the_app_name_and_version() {
    let (url, requests) = serve(vec![reply("200 OK", "", "[]")]);
    assert_eq!(fetch(&url, TEST_LIMITS), Ok(b"[]".to_vec()));
    let head = requests.recv().unwrap();
    let mut lines: Vec<String> = head.trim_end().lines().map(str::to_owned).collect();
    assert_eq!(lines.remove(0), "GET /releases HTTP/1.1");
    lines.retain(|line| !line.to_ascii_lowercase().starts_with("host:"));
    lines
        .iter_mut()
        .for_each(|line| line.make_ascii_lowercase());
    lines.sort();
    // 请求头整份核对，多带任何内容都会失败。
    assert_eq!(
        lines,
        [
            "accept: application/json",
            "user-agent: auto-poke-rng/4.0.0"
        ]
    );
}

#[test]
fn http_failures_are_classified() {
    for (status, expected) in [
        ("403 Forbidden", SourceError::Limited),
        ("429 Too Many Requests", SourceError::Limited),
        ("404 Not Found", SourceError::Status(404)),
        ("503 Service Unavailable", SourceError::Status(503)),
    ] {
        let (url, _requests) = serve(vec![reply(status, "", "[]")]);
        assert_eq!(fetch(&url, TEST_LIMITS), Err(expected));
    }
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let refused = fetch(&format!("http://{port}/"), TEST_LIMITS);
    assert!(
        matches!(
            refused,
            Err(SourceError::Unreachable | SourceError::Timeout)
        ),
        "{refused:?}"
    );
}

#[test]
fn oversized_bodies_are_rejected() {
    let fits = "a".repeat(64);
    let (url, _requests) = serve(vec![reply("200 OK", "", &fits)]);
    assert_eq!(fetch(&url, TEST_LIMITS), Ok(fits.into_bytes()));
    let big = "a".repeat(65);
    let (url, _requests) = serve(vec![reply("200 OK", "", &big)]);
    assert_eq!(fetch(&url, TEST_LIMITS), Err(SourceError::TooLarge));
    // 没有声明长度时按实际读到的字节数限制。
    let (url, _requests) = serve(vec![format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{big}"
    )]);
    assert_eq!(fetch(&url, TEST_LIMITS), Err(SourceError::TooLarge));
}

#[test]
fn silent_and_trickling_servers_hit_the_total_time_limit() {
    let limits = Limits {
        total: Duration::from_millis(300),
        body: u64::MAX,
        ..TEST_LIMITS
    };
    for trickle in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            if trickle {
                // 一直有数据到达，单次读取永远不超时，只有总时限能结束它。
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                // 次数有上限：时限失效时用例失败，不会一直挂起。
                for _ in 0..600 {
                    if stream.write_all(b"a").is_err() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            } else {
                // 客户端断开后读取才返回，3 秒仍未断开就关闭连接让用例失败。
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let _ = stream.read_to_end(&mut Vec::new());
            }
        });
        assert_eq!(
            fetch(&url, limits),
            Err(SourceError::Timeout),
            "trickle={trickle}"
        );
    }
}

#[test]
fn slow_redirects_share_one_time_limit() {
    // 两次回应各自都在时限内，合计超时。最后一次请求若重新计时，就会成功返回正文。
    let limits = Limits {
        total: Duration::from_millis(500),
        ..TEST_LIMITS
    };
    let replies = vec![redirect("/releases"), reply("200 OK", "", "[]")];
    let (url, _requests) = serve_slowly(replies, Duration::from_millis(350));
    assert_eq!(fetch(&url, limits), Err(SourceError::Timeout));
}

#[test]
fn redirects_stay_on_the_same_https_site() {
    let (url, requests) = serve(vec![
        redirect("/repositories/1/releases"),
        reply("200 OK", "", "[]"),
    ]);
    assert_eq!(fetch(&url, TEST_LIMITS), Ok(b"[]".to_vec()));
    assert!(requests.recv().unwrap().starts_with("GET /releases "));
    assert!(
        requests
            .recv()
            .unwrap()
            .starts_with("GET /repositories/1/releases ")
    );

    // 跳到其他站点时一个请求也不发出。
    let (elsewhere, reached) = serve(vec![reply("200 OK", "", "[]")]);
    let (url, _requests) = serve(vec![redirect(&elsewhere)]);
    assert_eq!(fetch(&url, TEST_LIMITS), Err(SourceError::Redirect));
    assert!(reached.try_recv().is_err());

    // 循环跳转在上限处停止：1 次原请求加 2 次跳转。
    let (url, requests) = serve(vec![redirect("/releases"); 4]);
    assert_eq!(fetch(&url, TEST_LIMITS), Err(SourceError::Redirect));
    assert_eq!(requests.try_iter().count(), 3);

    let from = Url::parse(Site::GitHub.api_url()).unwrap();
    let hop = |location| next_hop(&from, Some(location)).map(String::from);
    let moved = "https://api.github.com/repositories/1/releases?per_page=100";
    assert_eq!(hop(moved).as_deref(), Some(moved));
    for location in [
        "http://api.github.com/repositories/1/releases",
        "https://github.com/",
        "//evil.example/",
        "https://api.github.com:8443/",
        "https://name:secret@api.github.com/",
        "https://name@api.github.com/",
        "https://:secret@api.github.com/",
        "file:///C:/Windows",
    ] {
        assert_eq!(hop(location), None, "{location}");
    }
    assert_eq!(next_hop(&from, None), None);
}

#[test]
fn production_limits_refuse_plain_http_and_bound_the_wait() {
    let (url, requests) = serve(vec![reply("200 OK", "", "[]")]);
    let source = HttpSource::new("4.0.0");
    assert_eq!(source.get(&url), Err(SourceError::Unreachable));
    assert!(requests.try_recv().is_err());
    let timeouts = source.agent.config().timeouts();
    let connect = Some(Duration::from_secs(5));
    assert_eq!((timeouts.resolve, timeouts.connect), (connect, connect));
    assert_eq!(source.limits.total, Duration::from_secs(15));
    assert_eq!(source.limits.body, 8 * 1024 * 1024);
    assert_eq!(source.limits.redirects, 3);
    assert!(!source.agent.config().tls_config().disable_verification());
    assert_eq!(
        Site::GitHub.api_url(),
        "https://api.github.com/repos/XiaoyuBook/auto-poke-rng/releases?per_page=100"
    );
}

fn found(latest: &str) -> UpdateCheck {
    UpdateCheck {
        current: "0.0.1".into(),
        latest: Some(latest.into()),
        has_update: true,
        site: Some(Site::GitHub),
        ..Default::default()
    }
}

#[test]
fn the_startup_check_is_due_once_and_only_when_switched_on() {
    let checks = UpdateChecks::default();
    assert!(!checks.take_startup(), "没有读取偏好时不检查");
    checks.plan_startup(false);
    assert!(!checks.take_startup());
    checks.plan_startup(true);
    assert_eq!(
        [(); 3].map(|()| checks.take_startup()),
        [true, false, false]
    );
}

#[test]
fn a_check_started_while_another_runs_shares_its_result() {
    let checks = Arc::new(UpdateChecks::default());
    // 断言失败时 `release` 随栈释放，挂起的查询随之返回，不会卡住进程。
    let (release, blocked) = mpsc::channel::<()>();
    let (asked, queries) = mpsc::channel();
    let (done, results) = mpsc::channel();
    let start = |answer: UpdateCheck, blocked: Option<mpsc::Receiver<()>>| {
        let (checks, asked, done) = (checks.clone(), asked.clone(), done.clone());
        thread::spawn(move || {
            let result = checks.run(|| {
                asked.send(()).unwrap();
                if let Some(blocked) = blocked {
                    let _ = blocked.recv();
                }
                answer
            });
            let _ = done.send(result);
        });
    };
    start(found("0.0.2"), Some(blocked));
    queries.recv_timeout(Duration::from_secs(5)).unwrap();
    start(found("9.9.9"), None);
    // 引用数依次来自登记处、先到者和后来者，等到三份即可确认后来者已经加入。
    let deadline = Instant::now() + Duration::from_secs(5);
    let joined = || {
        let running = checks.running.lock().unwrap();
        running.as_ref().map_or(0, Arc::strong_count)
    };
    while joined() < 3 {
        assert!(Instant::now() < deadline, "后来的检查没有加入进行中的检查");
        thread::yield_now();
    }
    release.send(()).unwrap();
    for _ in 0..2 {
        let result = results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(result, found("0.0.2"));
    }
    assert!(queries.try_recv().is_err(), "只能发出一组请求");
    // 结束后再点一次是新的检查，不沿用旧结果。
    assert_eq!(checks.run(|| found("0.0.3")), found("0.0.3"));
}

/// 只记录被查询的站点，对每个站点给出同样的答复。
struct Counting {
    reply: Result<Vec<u8>, SourceError>,
    asked: RefCell<Vec<Site>>,
}

impl ReleaseSource for Counting {
    fn releases(&self, site: Site) -> Result<Vec<u8>, SourceError> {
        self.asked.borrow_mut().push(site);
        self.reply.clone()
    }
}

#[test]
fn one_check_asks_each_site_at_most_once() {
    let online = json!([stable("v0.0.2")]).to_string().into_bytes();
    for reply in [Ok(online), Err(SourceError::Timeout)] {
        let source = Counting {
            reply,
            asked: RefCell::default(),
        };
        let result = UpdateChecks::default().run(|| check("0.0.1", &source));
        assert_eq!(result.has_update, source.reply.is_ok());
        // 只看有没有重复请求，不写死站点的个数和名称。
        let asked = source.asked.borrow();
        assert!(!asked.is_empty());
        for site in asked.iter() {
            assert_eq!(
                asked.iter().filter(|it| *it == site).count(),
                1,
                "{asked:?}"
            );
        }
    }
}

#[test]
fn the_latest_finding_survives_failures_but_not_a_newer_answer() {
    let checks = UpdateChecks::default();
    let failed = UpdateCheck {
        error: Some("未能检查更新。".into()),
        ..Default::default()
    };
    checks.run(|| failed.clone());
    assert_eq!(checks.found(), None);
    checks.run(|| found("0.0.2"));
    checks.run(|| failed.clone());
    assert_eq!(checks.found(), Some(found("0.0.2")));
    checks.run(|| found("0.0.3"));
    assert_eq!(checks.found(), Some(found("0.0.3")));
    checks.run(UpdateCheck::default);
    assert_eq!(checks.found(), None);
}

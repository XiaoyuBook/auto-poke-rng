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
    github: Result<Vec<u8>, SourceError>,
    gitee: Result<Vec<u8>, SourceError>,
    asked: RefCell<Vec<Site>>,
}

impl Fake {
    fn new(github: Result<Value, SourceError>, gitee: Result<Value, SourceError>) -> Self {
        let bytes = |value: Value| value.to_string().into_bytes();
        Self {
            github: github.map(bytes),
            gitee: gitee.map(bytes),
            asked: RefCell::default(),
        }
    }
}

impl ReleaseSource for Fake {
    fn releases(&self, site: Site) -> Result<Vec<u8>, SourceError> {
        self.asked.borrow_mut().push(site);
        match site {
            Site::GitHub => self.github.clone(),
            Site::Gitee => self.gitee.clone(),
        }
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
    let source = Fake::new(
        Ok(json!([
            stable("v4.0.0"),
            {"tag_name": "v4.0.1", "draft": false, "prerelease": false, "body": body, "html_url": "https://evil.example/"},
            // 最大的版本不在首尾，取列表第一项或最后一项都会选错。
            stable("v3.9.0"),
            stable("v3.4.5"),
        ])),
        Err(SourceError::Unreachable),
    );
    // 整份结果逐字段核对：响应里的链接不会传给界面。
    assert_eq!(
        json!(check("4.0.0", &source)),
        json!({
            "current": "4.0.0", "latest": "4.0.1", "hasUpdate": true,
            "notes": "- 甲\n### 细节\n- 乙", "site": "github",
        })
    );
    // GitHub 查得到时不再访问镜像。
    assert_eq!(*source.asked.borrow(), [Site::GitHub]);
}

#[test]
fn the_newest_or_a_newer_build_reports_no_update() {
    for current in ["4.0.1", "4.0.1+local", "4.0.2-rc.1", "4.1.0"] {
        let mut release = stable("v4.0.1");
        release["body"] = json!("## 本次更新\n- 甲");
        let source = Fake::new(Ok(json!([release])), Err(SourceError::Timeout));
        assert_eq!(
            json!(check(current, &source)),
            json!({"current": current, "latest": "4.0.1", "hasUpdate": false, "notes": "", "site": "github"})
        );
    }
}

#[test]
fn the_mirror_answers_whenever_github_cannot() {
    let failures = [
        Err(SourceError::Timeout),
        Err(SourceError::Unreachable),
        Err(SourceError::Limited),
        Err(SourceError::Status(502)),
        Err(SourceError::TooLarge),
        Err(SourceError::Redirect),
        Ok(json!({"message": "Not Found"})),
        Ok(json!([])),
    ];
    for github in failures {
        // Gitee 的发行没有 `draft` 字段。
        let source = Fake::new(
            github.clone(),
            Ok(json!([{"tag_name": "v4.1.0", "prerelease": false}])),
        );
        let result = check("4.0.0", &source);
        assert_eq!(
            (
                result.latest.as_deref(),
                result.has_update,
                result.site,
                result.error
            ),
            (Some("4.1.0"), true, Some(Site::Gitee), None),
            "{github:?}"
        );
        assert_eq!(*source.asked.borrow(), [Site::GitHub, Site::Gitee]);
    }
}

#[test]
fn both_sites_failing_explains_each_reason() {
    let source = Fake::new(Err(SourceError::Timeout), Err(SourceError::Status(500)));
    assert_eq!(
        json!(check("4.0.0", &source)),
        json!({
            "current": "4.0.0", "hasUpdate": false, "notes": "",
            "error": "未能检查更新。GitHub 连接超时；Gitee 镜像返回 HTTP 500。其他功能不受影响，可稍后再试，或前往发行页查看。",
        })
    );
}

#[test]
fn malformed_content_is_an_error_instead_of_up_to_date() {
    let bodies: [&[u8]; 6] = [b"", b"<html>", b"\xff\xfe", b"null", b"{}", b"[1, 2"];
    for body in bodies {
        let source = Fake {
            github: Ok(body.to_vec()),
            gitee: Ok(body.to_vec()),
            asked: RefCell::default(),
        };
        let result = check("4.0.0", &source);
        let error = result.error.expect("格式不对时须给出说明");
        assert!(error.contains("GitHub 返回的内容无法识别"), "{error}");
        assert!(error.contains("Gitee 镜像返回的内容无法识别"), "{error}");
        assert_eq!(
            (result.latest, result.has_update, result.site),
            (None, false, None)
        );
    }
    // 是列表却没有一个可用的正式版，同样不能当成“已是最新”。
    let source = Fake::new(
        Ok(json!([1, {}, {"tag_name": 5}])),
        Ok(json!([stable("main")])),
    );
    assert!(
        check("4.0.0", &source)
            .error
            .unwrap()
            .contains("没有找到正式版")
    );
}

#[test]
fn an_unreadable_current_version_asks_nobody() {
    let source = Fake::new(Ok(json!([stable("v4.0.0")])), Ok(json!([])));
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
    let source = Fake::new(
        Ok(json!([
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
        ])),
        Err(SourceError::Unreachable),
    );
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
    let old = [stable("v3.4.5"), stable("v3.4.4"), stable("v0.0.1")];
    // 发行页只有 PySide6 版时，版本号更小的 Tauri 测试版也不提示换回去。
    for current in ["0.1.0", "3.4.5", "4.0.0"] {
        let source = Fake::new(Ok(json!(old)), Err(SourceError::Unreachable));
        assert_eq!(
            json!(check(current, &source)),
            json!({"current": current, "hasUpdate": false, "notes": "", "site": "github"})
        );
    }
    // 紧接着的下一个版本就会提示。
    let source = Fake::new(
        Ok(json!([stable("v3.4.6"), old[0]])),
        Err(SourceError::Unreachable),
    );
    assert_eq!(check("3.4.5", &source).latest.as_deref(), Some("3.4.6"));
    // 出现更高的版本后，从 v3.4.5 和 Tauri 测试版都能看到。
    for current in ["0.1.0", "v3.4.5"] {
        let source = Fake::new(
            Ok(json!([old[0], stable("v3.5.0"), old[1]])),
            Err(SourceError::Unreachable),
        );
        let result = check(current, &source);
        assert_eq!(
            (result.latest.as_deref(), result.has_update),
            (Some("3.5.0"), true)
        );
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
    let github = "https://github.com/XiaoyuBook/auto-bdsp-rng/releases/latest";
    assert_eq!(page(json!({})).unwrap(), github);
    assert_eq!(page(json!({"site": "github"})).unwrap(), github);
    assert_eq!(
        page(json!({"site": "gitee"})).unwrap(),
        "https://gitee.com/shekongsk/auto-bdsp-rng/releases"
    );
    for payload in [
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
            "user-agent: auto-bdsp-rng/4.0.0"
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
    for site in Site::ORDER {
        assert!(site.api_url().starts_with("https://"));
        assert!(site.page_url().starts_with("https://"));
    }
}

fn found(latest: &str) -> UpdateCheck {
    UpdateCheck {
        current: "4.0.0".into(),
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
    start(found("4.0.1"), Some(blocked));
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
        assert_eq!(result, found("4.0.1"));
    }
    assert!(queries.try_recv().is_err(), "只能发出一组请求");
    // 结束后再点一次是新的检查，不沿用旧结果。
    assert_eq!(checks.run(|| found("4.0.2")), found("4.0.2"));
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
    let online = json!([stable("v4.0.1")]).to_string().into_bytes();
    for reply in [Ok(online), Err(SourceError::Timeout)] {
        let source = Counting {
            reply,
            asked: RefCell::default(),
        };
        let result = UpdateChecks::default().run(|| check("4.0.0", &source));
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
    checks.run(|| found("4.0.1"));
    checks.run(|| failed.clone());
    assert_eq!(checks.found(), Some(found("4.0.1")));
    checks.run(|| found("4.0.2"));
    assert_eq!(checks.found(), Some(found("4.0.2")));
    checks.run(UpdateCheck::default);
    assert_eq!(checks.found(), None);
}

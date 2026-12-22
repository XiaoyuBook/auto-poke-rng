//! 12 月 22 日 T184–228：以退包第一键为零点，黑屏吞掉第二次 B。
use Screen::*;
use frlg_automation::initialization::{Device, Key, Observation, Screen, initialize};

struct Game {
    now: u64,
    screen: Screen,
    pending: Option<(u64, Screen)>,
    delay: u64,
    map_moves: usize,
    stop: u64,
    drop_mask: u32,
    keys: Vec<(Screen, Key)>,
    held: bool,
    seq: u64,
    stable: u32,
    values: [u8; 4],
    jump: bool,
    direct: bool,
    frozen: bool,
    stale: bool,
    recognition_ms: u64,
    review_ms: u64,
    capture_ms: u64,
    queue_ms: u64,
    stable_since: Option<u64>,
    last_capture: u64,
    moving: bool,
    switch_at: Option<(u64, Screen)>,
    pressed_at: Vec<u64>,
}

impl Game {
    fn new(screen: Screen, delay: u64) -> Self {
        Self {
            now: 0,
            screen,
            pending: None,
            delay,
            map_moves: 0,
            stop: u64::MAX,
            drop_mask: 0,
            keys: vec![],
            held: false,
            seq: 0,
            stable: 0,
            values: [0; 4],
            jump: false,
            direct: false,
            frozen: false,
            stale: false,
            recognition_ms: 0,
            review_ms: 0,
            capture_ms: 0,
            queue_ms: 0,
            stable_since: None,
            last_capture: 0,
            moving: false,
            switch_at: None,
            pressed_at: vec![],
        }
    }

    fn frame(&mut self, ms: u64) -> Screen {
        self.now = ms;
        if let Some((at, replacement)) = self.switch_at
            && ms >= at
        {
            self.screen = replacement;
            self.pending = None;
            self.switch_at = None;
        }
        if let Some((due, next)) = self.pending
            && ms >= due
        {
            self.screen = next;
            self.pending = None;
        }
        self.screen
    }

    fn input(&mut self, ms: u64, key: Key) {
        let source = self.frame(ms);
        let next = match (source, key) {
            (Map, Key::Home) => Playing,
            (Playing, Key::X) => Close,
            (Close, Key::A) => Closed,
            (Closed, Key::A) if self.direct => Title,
            (Closed, Key::A) => User,
            (User, Key::A) => Title,
            (Title, Key::A) => Continue,
            (Continue, Key::A) if self.direct => Map,
            (Continue, Key::A) => Recap,
            (Recap, Key::B) => Map,
            (Keys, Key::B) => Menu(2),
            (Menu(_), Key::B | Key::X) => Map,
            (Map, Key::X) => Menu(0),
            (Menu(row), Key::Down) => Menu(row + if self.jump && row == 2 { 2 } else { 1 }),
            (Menu(2), Key::A) => Items,
            (Items, Key::Right) => Keys,
            (Menu(5), Key::A) => Options(0, self.values),
            (Options(row, values), Key::Down) => Options(row + 1, values),
            (Options(row, _), Key::Left | Key::Right) => {
                let index = [0, 1, 3, 4].iter().position(|&r| r == row).unwrap();
                let n = [3, 2, 2, 3][index];
                // 三档的标签序号按回到目标的方向排列，MID、L=A 在目标左侧。
                let delta = if key == Key::Right { n - 1 } else { 1 };
                self.values[index] = (self.values[index] + delta) % n;
                Options(row, self.values)
            }
            (Options(..), Key::B) => Menu(5),
            (Map, Key::Down) => {
                self.map_moves += 1;
                Map
            }
            _ => return,
        };
        self.screen = Unknown;
        self.pending = Some((ms + if source == Keys { self.delay } else { 100 }, next));
    }
}

impl Device for Game {
    fn now_ms(&self) -> u64 {
        self.now
    }
    fn check(&self) -> Result<(), String> {
        if self.now >= self.stop {
            Err("停止".into())
        } else {
            Ok(())
        }
    }
    fn observe(&mut self, after: u64, _: u64) -> Result<Observation, String> {
        let screen = self.frame(self.now + 20);
        let captured = self.now;
        self.now += self.capture_ms;
        if !self.frozen || self.seq == 0 {
            self.seq += 1;
            if screen != Unknown {
                self.stable += 1;
                self.stable_since.get_or_insert(captured);
                self.last_capture = captured;
            }
        }
        let captured_ms = if self.stale { after } else { captured };
        self.now += self.recognition_ms;
        Ok(Observation {
            seq: self.seq,
            captured_ms,
            screen,
        })
    }
    fn latest(&mut self, _: u64) -> Result<Screen, String> {
        let now = self.now;
        let page = self.frame(now - self.capture_ms);
        self.now = now + self.recognition_ms;
        Ok(page)
    }
    fn agrees(&mut self, source: Screen) -> Result<bool, String> {
        // 复核结束时，最新可见帧仍比主机时间落后一个采集延迟。
        let now = self.now + self.review_ms;
        let visible = self.frame(now - self.capture_ms);
        self.now = now;
        self.check()?;
        Ok(!self.moving && visible == source)
    }
    fn fail(&self, _: &str) {}
    fn press(&mut self, source: Screen, key: Key, ms: u64, deadline: u64) -> Result<(), String> {
        frlg_automation::initialization::confirm(self, source, deadline)?;
        assert_eq!(source, self.screen);
        self.frame(self.now);
        assert!(
            self.last_capture - self.stable_since.unwrap() >= 100,
            "转场仍可能到达，过早提交 {:?}",
            self.screen
        );
        self.stable_since = None;
        self.pressed_at.push(self.now);
        assert!(self.now < self.stop && !self.held);
        assert!(self.stable >= if self.screen == Closed { 3 } else { 2 });
        assert_ne!(self.screen, Unknown);
        assert!(
            matches!(
                (self.screen, key),
                (Map, Key::Home | Key::X)
                    | (Playing, Key::X)
                    | (
                        Close | Closed | User | Title | Continue | Menu(2 | 5),
                        Key::A
                    )
                    | (Menu(0..=4), Key::Down)
                    | (Items, Key::Right)
                    | (Recap | Keys | Options(..) | Menu(5), Key::B)
                    | (Options(..), Key::Down | Key::Left | Key::Right)
            ),
            "未确认的动作 {:?} {key:?}",
            self.screen
        );
        self.now += self.queue_ms;
        self.frame(self.now);
        assert_ne!((self.screen, key), (Menu(4), Key::A));
        self.held = true;
        self.stable = 0;
        if self.drop_mask & (1 << self.keys.len()) == 0 {
            let screen = self.screen;
            self.input(self.now, key);
            self.keys.push((screen, key));
        } else {
            self.keys.push((self.screen, key));
        }
        self.now += ms;
        self.check()
    }
    fn neutral(&mut self) -> Result<(), String> {
        self.held = false;
        Ok(())
    }
    fn log(&self, _: &str) {}
}

// FRLG-01：重试时可能仍在上次弹窗或游戏菜单，不能把它们当成本轮按键的响应。
#[test]
fn restarting_in_a_dialog_or_menu_sends_no_keys() {
    for screen in [Close, User, Menu(0), Menu(2), Menu(5)] {
        let mut game = Game::new(screen, 1200);
        assert!(initialize(&mut game, 1, 0).is_err());
        assert!(game.keys.is_empty(), "{screen:?}");
    }
}

// 画面在稳定采样完成、动作提交前变化。最危险的两步是 OPTION→SAVE 和 T203→T204。
#[test]
fn last_moment_screen_change_blocks_every_key() {
    check_changed_source(None);
}

#[test]
fn option_switches_to_save_before_a() {
    check_changed_source(Some((Menu(5), Key::A)));
}

#[test]
fn t203_bag_switches_to_map_before_down() {
    check_changed_source(Some((Menu(2), Key::Down)));
}

fn check_changed_source(filter: Option<(Screen, Key)>) {
    let mut baseline = Game::new(Map, 1200);
    baseline.recognition_ms = 1;
    baseline.review_ms = 7;
    initialize(&mut baseline, 1, 0).unwrap();
    assert!(filter.is_none_or(|step| baseline.keys.contains(&step)));
    for index in (0..baseline.keys.len()).rev() {
        if filter.is_some_and(|step| step != baseline.keys[index]) {
            continue;
        }
        let replacement = match baseline.keys[index] {
            (Menu(5), Key::A) => Menu(4),
            (Menu(2), Key::Down) => Map,
            _ => Unknown,
        };
        for lead in 0..=7 {
            let mut game = Game::new(Map, 1200);
            game.recognition_ms = 1;
            game.review_ms = 7;
            game.switch_at = Some((baseline.pressed_at[index] - lead, replacement));
            assert!(initialize(&mut game, 1, 0).is_err());
            assert_eq!(game.keys, baseline.keys[..index]);
            assert!(!game.held);
        }
    }
}

#[test]
fn moving_pixels_cannot_extend_commit_deadline() {
    let mut game = Game::new(Map, 1200);
    game.recognition_ms = 8;
    game.review_ms = 3;
    game.moving = true;
    let error = initialize(&mut game, 1, 0).unwrap_err();
    assert!(error.contains("复核超时"), "{error}");
    assert!(game.keys.is_empty() && game.now < 4300);
}

#[test]
fn one_pending_key_with_capture_and_queue_latency() {
    for capture in [0, 16, 33, 65] {
        for queue in [0, 7, 30] {
            let mut game = Game::new(Map, 1200);
            game.recognition_ms = 8;
            game.review_ms = 3;
            game.capture_ms = capture;
            game.queue_ms = queue;
            initialize(&mut game, 1, 0).unwrap();
            assert_eq!(game.screen, Map);
            assert!(!game.held);
        }
    }
}

#[test]
fn bag_blackout_t184_to_t228() {
    let mut game = Game::new(Keys, 1200);
    // ECS 4421–4483，裸按 50 ms，摇杆下压 50 ms、回中 100 ms。
    game.input(0, Key::B);
    assert_eq!(game.frame(750), Unknown);
    game.input(750, Key::B);
    assert_eq!(game.frame(1200), Menu(2));
    game.input(1800, Key::X);
    for ms in [2350, 2500, 2650] {
        game.input(ms, Key::Down);
    }
    game.input(2800, Key::A);
    assert_eq!((game.frame(4350), game.map_moves), (Map, 3));

    let mut game = Game::new(Map, 1200);
    initialize(&mut game, 1, 0).unwrap();
    assert_eq!((game.screen, game.map_moves), (Map, 0));
    let exit = game.keys.iter().position(|&e| e == (Keys, Key::B)).unwrap();
    assert_eq!(
        &game.keys[exit..],
        &[
            (Keys, Key::B),
            (Menu(2), Key::Down),
            (Menu(3), Key::Down),
            (Menu(4), Key::Down),
            (Menu(5), Key::A),
            (Options(0, [0; 4]), Key::B),
            (Menu(5), Key::B),
        ]
    );
}

#[test]
fn transition_loss_stop_and_budget_properties() {
    for delay in (0..=4500).step_by(37) {
        for lost in 0..=24 {
            let mut game = Game::new(Map, delay);
            game.drop_mask = 1 << lost;
            let result = initialize(&mut game, 1, 0);
            assert_eq!(
                result.is_ok(),
                // 松键后每 20 ms 采一帧，最后一帧须早于 4000 ms，且覆盖 100 ms 稳定期。
                lost >= game.keys.len() && delay <= 50 + 4000 - 20 - 100
            );
            assert!(!game.held && game.map_moves == 0 && game.now < 70000);
        }
    }
    for stop in 0..7500 {
        let mut game = Game::new(Map, 1200);
        game.stop = stop;
        let result = initialize(&mut game, 1, 0);
        assert_eq!(result.is_ok(), game.now < stop);
        assert!(!game.held);
    }
    for frozen in [false, true] {
        let mut game = Game::new(Map, 1200);
        game.jump = true;
        game.frozen = frozen;
        assert!(initialize(&mut game, 1, 0).is_err());
        assert!(game.keys.is_empty() || game.keys.last() == Some(&(Menu(2), Key::Down)));
    }
}

#[test]
fn stale_capture_or_recognition_at_deadline_cannot_authorize_input() {
    let mut game = Game::new(Map, 1200);
    game.stale = true;
    assert!(initialize(&mut game, 1, 0).is_err());
    assert!(game.keys.is_empty());
    // 首步 4000 ms，采集两帧各 20 ms，第二次识别完成恰好在边界也必须拒绝。
    for recognition_ms in 1979..=1981 {
        let mut game = Game::new(Map, 1200);
        game.recognition_ms = recognition_ms;
        game.stop = 4100;
        assert!(initialize(&mut game, 1, 0).is_err());
        assert_eq!(game.keys.len(), usize::from(recognition_ms < 1980));
        assert!(!game.held);
    }
}

#[test]
fn settings_only_change_differences_and_stop_before_save() {
    for mode in 0..10 {
        for n in 0..36 {
            let mut game = Game::new(Closed, 500);
            game.direct = true;
            game.values = [n % 3, n / 3 % 2, n / 6 % 2, n / 12];
            let target = [0, 0, u8::from(matches!(mode, 1 | 3 | 6 | 7)), 0];
            let changes = game
                .values
                .iter()
                .zip(target)
                .filter(|(a, b)| **a != *b)
                .count();
            let result = initialize(&mut game, 0, mode);
            assert_eq!(game.values, target);
            assert_eq!(
                game.keys
                    .iter()
                    .filter(|(_, key)| matches!(key, Key::Left | Key::Right))
                    .count(),
                changes
            );
            if changes == 0 {
                result.unwrap();
                assert_eq!(game.screen, Map);
            } else {
                assert!(result.unwrap_err().contains("手动存档"));
                assert_eq!(game.screen, Options(0, target));
            }
        }
    }
    for shortcut in [2, 3] {
        let mut game = Game::new(Map, 0);
        assert!(initialize(&mut game, shortcut, 0).is_err());
        assert!(game.keys.is_empty());
    }
}

// 原生画面仅验证英文火红 Switch 2 普通草丛。其余组合由原有资格与 ECS 路径处理。
#[test]
fn only_english_fire_red_switch_two_grass_uses_native_initialization() {
    use frlg_automation::initialization::applies;
    use frlg_automation::project::{PlanSummary, RunOptions};

    for game in frlg_rng::planner::SUPPORTED_GAMES {
        for method in ["All Wild Methods", "Wild 1", "Static 1"] {
            for category in [
                "Grass", "OldRod", "GoodRod", "SuperRod", "Surfing", "Starter",
            ] {
                let mut plan = PlanSummary {
                    game: game.into(),
                    method: method.into(),
                    category: category.into(),
                    location: "Cerulean Cave 1F".into(),
                    species_id: 42,
                    seed: "7422".into(),
                    advances: 25296,
                    seed_mode: 0,
                    can_start: true,
                    route_summary: String::new(),
                };
                let expected = game == "fr_nx2" && method != "Static 1" && category == "Grass";
                assert_eq!(applies(&plan, &RunOptions::default()), expected, "{plan:?}");
                for options in [
                    RunOptions {
                        nx_model: Some(1),
                        ..Default::default()
                    },
                    RunOptions {
                        item_rng_mode: true,
                        ..Default::default()
                    },
                    RunOptions {
                        mystery_gift_enabled: true,
                        ..Default::default()
                    },
                ] {
                    assert!(!applies(&plan, &options), "{plan:?} {options:?}");
                }
                for location in ["Safari Zone West", "Safari Zone Center"] {
                    plan.location = location.into();
                    assert!(!applies(&plan, &RunOptions::default()), "{plan:?}");
                }
            }
        }
    }
}

const ENTRY: &str = r#"$普通帧轴菜单额外推进帧 = 114
# 第0轮游戏设置检查：
$第0轮游戏设置检查 = 1
$孵蛋使用绝对时间轴 = 0
# ============================进阶设置============================
# 唤醒设备
FOR 5
    LCLICK 120
    100
NEXT

# 运行前必要要求
IF $目标全国图鉴编号 != 1 and $目标全国图鉴编号 != 4 and $目标全国图鉴编号 != 7
    PRINT 第0轮会按当前流程自动检查并切换快捷登记
    PRINT 重要道具第1项放Teachy TV，第0轮自动登记第1项
    WAIT 10000
ENDIF

$执行睡眠麻痹点到为止配置 = 麻痹点到为止配置($麻痹, $点到为止)
$预检结果 = 启动前合法性与支持检测()

$SeedMS = $目标SeedMS - $SeedMS实际执行修正量 + $Seed基础补偿 + $Seed精细修正MS

$F1等待MS = 0
$TV等待MS = 0
$F2等待MS = 0
FUNC 执行RNG启动与目标获取(): INT
    PRINT ""
    CALL 准备Seed启动原点
    IF $循环计数 == 0
        $第0轮Seed等待请求 = $SeedMS
    ENDIF
ENDFUNC
"#;

#[test]
fn probe_prompts_manual_registration() {
    let probe = frlg_automation::project::split_initialization(&mut ENTRY.to_owned()).unwrap();
    assert!(probe.contains("手动登记"));
    assert!(!probe.contains("自动登记") && !probe.contains("切换快捷登记"));
}

#[test]
fn ambiguous_or_misplaced_initialization_anchors_fail_closed() {
    use frlg_automation::project::split_initialization;
    let field = "$第0轮游戏设置检查 = 1";
    let mut good = ENTRY.to_owned();
    split_initialization(&mut good).unwrap();
    assert!(good.contains("$第0轮游戏设置检查 = 0"));
    for mut bad in [
        ENTRY.replace(field, "$第0轮游戏设置检查 == 1"),
        ENTRY.replace(field, "$第0轮游戏设置检查 = 1 + 1"),
        ENTRY.replace(field, &format!("IF 1\n{field}\nENDIF")),
        ENTRY.replace(field, &format!("FUNC 错位()\n{field}\nENDFUNC")),
        ENTRY.replace(field, &format!("{field}\n{field}")),
        format!("$F1等待MS = 0\n\n{ENTRY}"),
        format!("\n    WAIT 10000\nENDIF\n{ENTRY}"),
        ENTRY.replace("    PRINT \"\"", "ENDFUNC\nFUNC 错位()"),
        ENTRY.replace("$TV等待MS = 0", "A"),
    ] {
        let before = bad.clone();
        assert!(split_initialization(&mut bad).is_err(), "误接受：{before}");
        assert_eq!(bad, before);
    }
}

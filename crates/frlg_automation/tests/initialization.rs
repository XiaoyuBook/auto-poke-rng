//! 12 月 22 日 T184–228：以退包第一键为零点，黑屏吞掉第二次 B。
use Screen::*;
use frlg_automation::{
    initialization::{Device, Key, Observation, Screen, initialize, vision},
    map_reference::{FallbackReason, GRID_CELLS, LearnOutcome, LumaGrid, is_excluded_cell},
};

/// 一处地图。相邻格有明暗差，`plate` 时左上角盖着地名牌。
fn map_luma(plate: bool) -> LumaGrid {
    let mut cells = [0; GRID_CELLS];
    for (index, cell) in cells.iter_mut().enumerate() {
        *cell = 60 + (index * 37 % 160) as u8;
        if plate && is_excluded_cell(index % 15, index / 15) {
            *cell = 240;
        }
    }
    LumaGrid::from_cells(cells)
}

struct Game {
    now: u64,
    screen: Screen,
    pending: Option<(u64, Screen)>,
    delay: u64,
    map_moves: usize,
    menu_row: u8,
    bag_page: Screen,
    game_visible: bool,
    banner_lead: u64,
    banner_end: u64,
    stop: u64,
    drop_mask: u32,
    keys: Vec<(Screen, Key)>,
    held: bool,
    seq: u64,
    stable: u32,
    values: [u8; 4],
    jump: bool,
    direct: bool,
    skip_user: bool,
    unexpected: u64,
    intro: bool,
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
    known: Option<LumaGrid>,
    shown: LumaGrid,
    /// 从回忆或继续菜单读档的黑屏时长。
    load: u64,
    /// 按 B 关菜单后仍送来旧菜单画面的时长。
    residue: u64,
    /// 地图一直浮动，站不稳。
    afloat: bool,
    /// 浮动时每个明暗档停留的毫秒数，共四档。
    wave_ms: u64,
    /// 地名牌区域一直有动画。
    busy_corner: bool,
    /// 关闭菜单后地图变成另一个样子。
    changed_after_menu: bool,
}

impl Game {
    fn new(screen: Screen, delay: u64) -> Self {
        Self {
            now: 0,
            screen,
            pending: None,
            delay,
            map_moves: 0,
            menu_row: 0,
            bag_page: Items,
            game_visible: false,
            banner_lead: 0,
            banner_end: 0,
            stop: u64::MAX,
            drop_mask: 0,
            keys: vec![],
            held: false,
            seq: 0,
            stable: 0,
            values: [0; 4],
            jump: false,
            direct: false,
            skip_user: false,
            unexpected: 0,
            intro: false,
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
            known: None,
            shown: LumaGrid::from_cells([0; GRID_CELLS]),
            load: 100,
            residue: 0,
            afloat: false,
            wave_ms: 200,
            busy_corner: false,
            changed_after_menu: false,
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
        // H21：退电视时约 336 ms 出现暗色菜单，随后才全黑、回地图。
        if let Some((due, Map)) = self.pending
            && self.keys.last() == Some(&(TeachyTv, Key::B))
            && ms >= self.pressed_at.last().unwrap() + 300
            && ms < due.min(self.pressed_at.last().unwrap() + 420)
        {
            return DimTeachyTv;
        }
        if self.banner_end > ms && ms >= self.banner_end - 2400 {
            return Unknown;
        }
        self.screen
    }

    // 画面的亮度网格。地名牌只盖住左上角，其余仍是完整的地图。
    fn luma_of(&self, screen: Screen) -> LumaGrid {
        let plate = self.banner_end > self.now && self.now >= self.banner_end - 2400;
        if screen != Map && !plate {
            return LumaGrid::from_cells([0; GRID_CELLS]);
        }
        let corner = plate || self.busy_corner && (self.now / 200).is_multiple_of(2);
        let mut cells = *map_luma(corner).cells();
        let wave = if self.afloat {
            (self.now / self.wave_ms % 4) as u8 * 12
        } else if self.changed_after_menu && self.keys.last() == Some(&(Menu(5), Key::B)) {
            20
        } else {
            0
        };
        cells
            .iter_mut()
            .for_each(|cell| *cell += wave.min(255 - *cell));
        LumaGrid::from_cells(cells)
    }

    // H28：模拟采集只在起步阶段将游戏画幅归为同一类，保留真实页面核对首键。
    fn classify(&self, screen: Screen, home_only: bool) -> Screen {
        match screen {
            DimHome | Playing | Closed | Close | User => screen,
            Unknown if !self.game_visible => Unknown,
            _ if home_only => InGame,
            Map => {
                vision::with_map(Unknown, self.known.as_ref(), || Ok(self.luma_of(Map))).unwrap()
            }
            _ => screen,
        }
    }

    fn input(&mut self, ms: u64, key: Key) {
        let source = self.frame(ms);
        let next = match (source, key) {
            (_, Key::Home) => Playing,
            (DimHome, Key::LClick) => Playing,
            (Close, Key::B) => Playing,
            (User, Key::B) => Closed,
            (User, Key::A) if self.intro => Intro,
            (Playing, Key::X) => Close,
            (Close, Key::A) => Closed,
            (Closed, Key::A) if self.skip_user => Title,
            (Closed, Key::A) => User,
            (User | Intro, Key::A) => Title,
            (Title, Key::A) => Continue,
            (Continue, Key::A) if self.direct => Map,
            (Continue, Key::A) => Recap,
            (Recap, Key::B) => {
                if self.banner_lead > 0 {
                    self.banner_end = ms + 100 + self.banner_lead + 2400;
                }
                Map
            }
            (TeachyTv, Key::B) => Map,
            (Keys | Items, Key::B) => Menu(2),
            (Keys, Key::Left) => Items,
            (Menu(_), Key::B | Key::X) => Map,
            (Map, Key::X) if ms < self.banner_end => return,
            (Map, Key::X) => Menu(self.menu_row),
            (Menu(row), Key::Up) => Menu(row - 1),
            (Menu(row), Key::Down) => Menu(row + if self.jump && row == 2 { 2 } else { 1 }),
            (Menu(2), Key::A) => self.bag_page,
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
        if self.residue > 0 && next == Map && matches!(source, Menu(_)) {
            self.pending = Some((ms + self.residue, next));
            return;
        }
        self.screen = Unknown;
        self.pending = Some((
            ms + if matches!(source, Keys | TeachyTv) {
                self.delay
            } else if next == Map && matches!(source, Continue | Recap) {
                self.load
            } else {
                100
            },
            next,
        ));
    }
}

/// 正常存档走完检查学到的参照。
fn learned() -> LearnOutcome {
    let map = initialize(&mut Game::new(Playing, 1200), 1, 0).unwrap();
    assert!(map.map_reference().is_some());
    map
}

// H28：战斗停在 Wild GOLBAT appeared!，游戏画幅有效，但具体页面未知。
#[test]
fn round_zero_returns_home_from_unrecognized_battle() {
    for capture in [0, 16, 33, 65, 120] {
        let mut game = Game::new(Unknown, 1200);
        game.game_visible = true;
        game.capture_ms = capture;
        initialize(&mut game, 1, 0).unwrap();
        assert_eq!(game.keys[0], (Unknown, Key::Home));
        assert!(game.pressed_at[0] < 500);
        assert_eq!(game.screen, Map);
        assert!(!game.held);
    }
}

// H28：包括待机、菜单任意行和动画，进入游戏后检查完全相同的存档。
#[test]
fn every_game_page_restarts_from_home_before_inspection() {
    let mut normal = Game::new(Playing, 1200);
    initialize(&mut normal, 1, 0).unwrap();
    assert_eq!(
        &normal.keys[..4],
        &[
            (Playing, Key::X),
            (Close, Key::A),
            (Closed, Key::A),
            (User, Key::A)
        ]
    );
    for page in [
        Intro,
        DimTitle,
        Title,
        Continue,
        Recap,
        TeachyTv,
        DimTeachyTv,
        Map,
        Items,
        Keys,
    ]
    .into_iter()
    .chain((0..=6).flat_map(|row| [Menu(row), Options(row, [0; 4])]))
    {
        for capture in [0, 16, 33, 65, 120] {
            let mut game = Game::new(page, 1200);
            game.capture_ms = capture;
            initialize(&mut game, 1, 0).unwrap();
            assert_eq!(game.keys[0], (page, Key::Home));
            assert_eq!(game.keys[1..], normal.keys);
            assert_eq!((game.screen, game.map_moves), (Map, 0));
            assert!(!game.held);
            let mut lost = Game::new(page, 1200);
            lost.capture_ms = capture;
            lost.drop_mask = 1;
            assert!(initialize(&mut lost, 1, 0).is_err());
            assert_eq!(lost.keys, [(page, Key::Home)]);
            assert!(!lost.held);
        }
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
    fn observe(&mut self, after: u64, _: u64, home_only: bool) -> Result<Observation, String> {
        let page = self.frame(self.now + 20);
        let screen = if self.unexpected > 0 && self.keys.last() == Some(&(Closed, Key::A)) {
            self.unexpected -= 1;
            Menu(2)
        } else {
            self.classify(page, home_only)
        };
        let captured = self.now;
        self.now += self.capture_ms;
        if !self.frozen || self.seq == 0 {
            self.seq += 1;
            self.shown = self.luma_of(page);
            if screen != Unknown || page == Map {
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
    fn latest(&mut self, _: u64, home_only: bool) -> Result<Screen, String> {
        let now = self.now;
        let page = self.frame(now - self.capture_ms);
        self.now = now + self.recognition_ms;
        Ok(self.classify(page, home_only))
    }
    fn agrees(&mut self, source: Screen, _: u64) -> Result<bool, String> {
        // 复核结束时，最新可见帧仍比主机时间落后一个采集延迟。
        let now = self.now + self.review_ms;
        let visible = self.frame(now - self.capture_ms);
        self.now = now;
        self.check()?;
        if source == Field {
            return Ok(visible == Map);
        }
        Ok(!self.moving && self.classify(visible, source == InGame) == source)
    }
    fn luma(&self) -> Result<LumaGrid, String> {
        Ok(self.shown)
    }
    fn set_map(&mut self, map: LumaGrid) {
        self.known = Some(map);
    }
    fn fail(&self, _: &str) {}
    fn press(&mut self, source: Screen, key: Key, ms: u64, deadline: u64) -> Result<(), String> {
        frlg_automation::initialization::confirm(self, source, deadline)?;
        if source == Field {
            assert_eq!(self.screen, Map);
        } else {
            assert_eq!(source, self.classify(self.screen, source == InGame));
        }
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
        assert_ne!(source, Unknown);
        assert!(
            matches!(
                (source, key),
                (InGame, Key::Home)
                    | (DimHome, Key::LClick)
                    | (Close | User, Key::B)
                    | (Map | Field, Key::Home | Key::X)
                    | (Playing, Key::X)
                    | (
                        Close | Closed | User | Intro | Title | Continue | Menu(2 | 5),
                        Key::A
                    )
                    | (Menu(3..=6), Key::Up)
                    | (Menu(0..=4), Key::Down)
                    | (Items, Key::Right)
                    | (Keys, Key::Left)
                    | (
                        TeachyTv | Recap | Keys | Items | Options(..) | Menu(0 | 5),
                        Key::B
                    )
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

// H30：待机桌面只允许一次唤醒，丢键时停在原页，唤醒后按真实状态选择 X 或 A。
#[test]
fn dim_home_wakes_once_and_rechecks_the_lit_page() {
    for page in [DimHome, Playing, Closed] {
        for delay in [320, 600, 1800, 3000] {
            let mut game = Game::new(DimHome, 1200);
            game.drop_mask = 1;
            game.switch_at = Some((delay, page));
            let result = initialize(&mut game, 1, 0);
            assert_eq!(game.keys[0], (DimHome, Key::LClick));
            if page == DimHome {
                assert!(result.is_err());
                assert_eq!(game.keys.len(), 1);
            } else {
                result.unwrap();
                assert_eq!(
                    game.keys[1],
                    (page, if page == Playing { Key::X } else { Key::A })
                );
                assert!(game.pressed_at[1] >= delay + 100);
            }
            assert!(!game.held);
        }
    }
}

// H28 / AUT.3：确认画幅后，发 HOME 前若用户已返回桌面，不能切回游戏。
#[test]
fn changing_to_home_before_submission_blocks_home_toggle() {
    for replacement in [Playing, Closed, Close, User, Unknown] {
        let mut game = Game::new(Title, 1200);
        game.review_ms = 7;
        game.switch_at = Some((125, replacement));
        assert!(initialize(&mut game, 1, 0).is_err());
        assert!(game.keys.is_empty() && !game.held);
    }
}

// FRLG-01：重开后逐行检查所有记忆光标，主菜单只有 BAG 与 OPTION 可以按 A。
#[test]
fn inspect_after_restart_from_map_and_menu_rows() {
    for row in 0..=6 {
        for shortcut in 0..=1 {
            for screen in [Map, Menu(row)] {
                let mut game = Game::new(screen, 1200);
                game.menu_row = row;
                initialize(&mut game, shortcut, 0).unwrap();
                assert_eq!((game.screen, game.map_moves), (Map, 0));
                assert_eq!(game.keys[0], (screen, Key::Home));
                let confirms: Vec<_> = game
                    .keys
                    .iter()
                    .filter_map(|&(page, k)| {
                        (matches!(page, Menu(_)) && k == Key::A).then_some(page)
                    })
                    .collect();
                assert_eq!(
                    confirms,
                    if shortcut == 1 {
                        vec![Menu(2), Menu(5)]
                    } else {
                        vec![Menu(5)]
                    }
                );
                let mut lost = Game::new(screen, 1200);
                lost.menu_row = row;
                lost.drop_mask = 1;
                assert!(initialize(&mut lost, shortcut, 0).is_err());
                assert_eq!(lost.keys, game.keys[..1]);
            }
        }
    }
}

// H10 / H28：纯黑或错源零输入。重开后允许完整片头，标题稳定即向前推进。
#[test]
fn intro_can_reach_title_without_waiting_out_the_budget() {
    let mut missing = Game::new(Unknown, 1200);
    assert!(initialize(&mut missing, 1, 0).unwrap_err().contains("超时"));
    assert!(missing.keys.is_empty() && missing.now <= 4020);
    for at in [4100, 9000, 30000, 59000] {
        let mut game = Game::new(Closed, 1200);
        // FR-79：先确认选人页，用户确认后的片头可直接跳到标题。
        game.drop_mask = 2;
        game.switch_at = Some((at, Title));
        initialize(&mut game, 1, 0).unwrap();
        assert_eq!(
            game.keys[..3],
            [(Closed, Key::A), (User, Key::A), (Title, Key::A)]
        );
        assert!((at + 100..=at + 120).contains(&game.pressed_at[2]));
    }
}

// H29：正式轮已按 HOME，松键后 12 ms 仍采到游戏。只等桌面稳定，不能再次按 HOME。
#[test]
fn submitted_home_waits_through_residual_game_frames() {
    use frlg_automation::initialization::launch_for_measurement;
    for delay in [32, 100, 930, 1500, 5800, 6000] {
        for page in [Unknown, Menu(1), Map, Title] {
            let mut game = Game::new(page, 1200);
            game.game_visible = true;
            game.switch_at = Some((delay, Playing));
            let result = launch_for_measurement(&mut game, None);
            if delay >= 6000 {
                assert!(result.is_err() && game.keys.is_empty());
            } else {
                result.unwrap();
                assert_eq!(game.keys[0], (Playing, Key::X));
                assert!(game.pressed_at[0] >= delay + 100);
                assert!(!game.keys.iter().any(|(_, key)| *key == Key::Home));
            }
            assert!(!game.held);
        }
    }
}

// FRLG-01：地图首轮和已回 HOME 的测量轮共用重开。任一步吞键不能触发后续确认。
#[test]
fn calibrated_restart_waits_for_the_correct_user_and_close_focus() {
    use frlg_automation::initialization::launch_for_measurement;
    for from_map in [true, false] {
        for delay in [80, 400, 1000] {
            let sequence = [
                (Map, Key::Home),
                (Playing, Key::X),
                (Close, Key::A),
                (Closed, Key::A),
                (User, Key::A),
            ];
            let keys = &sequence[usize::from(!from_map)..];
            for dropped in 0..keys.len() {
                let mut game = Game::new(keys[0].0, delay);
                if from_map {
                    // 第一次重开接在设置检查确认地图之后，保留同一设备已经看到的稳定帧。
                    for _ in 0..6 {
                        game.observe(0, 4000, false).unwrap();
                    }
                }
                if dropped + 1 < keys.len() {
                    game.drop_mask = 1 << dropped;
                }
                let map = learned();
                let outcome = launch_for_measurement(&mut game, from_map.then_some(&map));
                assert_eq!(outcome.is_ok(), dropped + 1 == keys.len(), "{outcome:?}");
                assert_eq!(game.keys, keys[..=dropped]);
                assert!(!game.held);
            }
        }
    }
}

// H15：实机星光动画可跳过。即使模拟吞键，等待自然播放也只跳一次。
#[test]
fn skip_the_recognized_intro_once() {
    for delay in [0, 32, 100] {
        for dropped in [false, true] {
            let mut game = Game::new(Closed, 1200);
            game.intro = true;
            game.capture_ms = delay;
            if dropped {
                game.drop_mask = 1 << 2;
                game.switch_at = Some((25000, Title));
            }
            initialize(&mut game, 1, 0).unwrap();
            assert_eq!(&game.keys[2..4], &[(Intro, Key::A), (Title, Key::A)]);
            assert_eq!(game.pressed_at[3] >= 25000, dropped);
            assert_eq!(game.screen, Map);
        }
    }
}

// H10：退包后游戏可能记住重要道具页。糖果和快捷两项都必须确认才能前往设置。
#[test]
fn remembered_pocket_and_open_settings_still_check_both_items() {
    for start in [Menu(2), Items, Keys, Options(0, [0; 4]), Options(6, [0; 4])] {
        for page in [Items, Keys] {
            for shortcut in 0..=1 {
                let mut game = Game::new(start, 1200);
                game.bag_page = page;
                initialize(&mut game, shortcut, 0).unwrap();
                assert_eq!((game.screen, game.map_moves), (Map, 0));
                assert_eq!(
                    game.keys
                        .windows(2)
                        .any(|w| w == [(Items, Key::Right), (Keys, Key::B)]),
                    shortcut == 1
                );
                assert!(!game.keys.contains(&(Menu(4), Key::A)));
            }
        }
    }
}

// 实录约 800 ms 的空档里人物与上下景物已清晰，X 会被读档转场吞掉。
#[test]
fn wait_out_pre_banner_map_after_loading() {
    for screen in [Continue, Recap] {
        for lead in [100, 300, 650, 800, 900] {
            for capture in [0, 33, 65] {
                let mut game = Game::new(screen, 1200);
                game.capture_ms = capture;
                game.banner_lead = lead;
                initialize(&mut game, 1, 0).unwrap();
                let open = game
                    .keys
                    .iter()
                    .position(|&pair| pair == (Map, Key::X))
                    .unwrap();
                assert!(game.pressed_at[open] >= game.banner_end + 100);
                assert_eq!(game.screen, Map);
            }
        }
    }
}

// FRLG-01：遗留系统弹窗只取消，确认回到对应桌面后才能继续。
#[test]
fn restarting_in_a_dialog_cancels_before_any_confirmation() {
    for (screen, next) in [(Close, (Playing, Key::X)), (User, (Closed, Key::A))] {
        for dropped in [false, true] {
            let mut game = Game::new(screen, 1200);
            game.drop_mask = u32::from(dropped);
            let result = initialize(&mut game, 1, 0);
            assert_eq!(result.is_err(), dropped);
            assert_eq!(game.keys[0], (screen, Key::B));
            if dropped {
                assert_eq!(game.keys.len(), 1);
            } else {
                assert_eq!(game.keys[1], next);
            }
        }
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
    let mut baseline = Game::new(Playing, 1200);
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
            let mut game = Game::new(Playing, 1200);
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
    assert!(game.keys.is_empty() && game.now < 6200);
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
    let mut whole = Game::new(Map, 1200);
    initialize(&mut whole, 1, 0).unwrap();
    // 一直覆盖到检查正常结束之后，两种结论都要出现。
    for stop in 0..whole.now + 100 {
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
    // 回 HOME 的入口限时 4000 ms，采集两帧各 20 ms，第二次识别恰在边界也须拒绝。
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

#[test]
fn fr77_to_79_initialization_requires_a_stable_screen_and_user_selection() {
    for frames in 1..=8 {
        let mut game = Game::new(Closed, 180);
        game.unexpected = frames;
        let result = initialize(&mut game, 1, 0);
        if frames < 6 {
            result.unwrap();
        } else {
            assert!(result.unwrap_err().contains("意外画面"));
            assert_eq!(game.keys, [(Closed, Key::A)]);
        }
    }
    for delay in [60, 500, 1000] {
        let mut game = Game::new(Closed, delay);
        game.skip_user = true;
        assert!(
            initialize(&mut game, 1, 0)
                .unwrap_err()
                .contains("跳过选择用户")
        );
        assert_eq!(game.keys, [(Closed, Key::A)]);
    }
    let mut game = Game::new(Unknown, 100);
    let error = initialize(&mut game, 1, 0).unwrap_err();
    assert!(error.contains("简体中文") && error.contains("浅色"));
    assert!(game.keys.is_empty());
}

// Issue #32：读档后顺带学参照，不多按键。采用的是关闭菜单后的画面，地名牌不影响结论。
#[test]
fn the_settings_check_learns_the_map_on_the_way() {
    for start in [Continue, Recap] {
        for lead in [0, 300, 800] {
            let mut game = Game::new(start, 1200);
            game.banner_lead = lead;
            let outcome = initialize(&mut game, 1, 0).unwrap();
            let map = outcome.map_reference().expect("应学到参照");
            assert_eq!(map.grid(), &map_luma(false));
            assert!(map.is_map(&map_luma(true)));
            assert!(!map.is_map(&LumaGrid::from_cells([0; GRID_CELLS])));
        }
    }
}

// Issue #32：读档黑屏同样一动不动。黑屏再久也不能当成站定的地图去按 X，更不能学成参照。
#[test]
fn a_long_black_screen_is_not_a_settled_map() {
    for direct in [false, true] {
        for load in [100, 1500, 4000, 8000] {
            let mut game = Game::new(Continue, 1200);
            (game.direct, game.load) = (direct, load);
            let outcome = initialize(&mut game, 1, 0).unwrap();
            let map = outcome.map_reference().expect("应学到参照");
            assert_eq!(map.grid(), &map_luma(false));
            let open = (game.keys.iter().position(|pair| *pair == (Map, Key::X))).unwrap();
            let waited = game.pressed_at[open] - game.pressed_at[open - 1];
            assert!(waited >= load + 1000, "{direct} {load}：{waited}");
        }
    }
}

// Issue #32：左上角一直有动画（花、水面）时不参与比对，等待用完前仍要学到参照。
#[test]
fn an_animated_corner_does_not_prevent_learning() {
    let mut game = Game::new(Continue, 1200);
    game.busy_corner = true;
    let outcome = initialize(&mut game, 1, 0).unwrap();
    assert!(outcome.map_reference().is_some());
}

// Issue #32：画面一直浮动（冲浪）或关菜单后变了样，都退回固定等待并说明原因。
// 按键与正常存档相同，按 X 看到菜单就是确认；X 被吞仍停机。
#[test]
fn a_map_that_never_settles_falls_back_to_the_menu() {
    let mut usual = Game::new(Continue, 1200);
    initialize(&mut usual, 1, 0).unwrap();
    let open = usual
        .keys
        .iter()
        .position(|pair| *pair == (Map, Key::X))
        .unwrap();
    for (direct, residue) in [(false, 0), (true, 0), (false, 100), (true, 100)] {
        let mut game = Game::new(Continue, 1200);
        game.afloat = true;
        game.direct = direct;
        game.residue = residue;
        let outcome = initialize(&mut game, 1, 0).unwrap();
        assert!(
            matches!(
                outcome,
                LearnOutcome::Fallback(FallbackReason::Unstable { .. })
            ),
            "{outcome:?}"
        );
        let expected: Vec<_> = usual
            .keys
            .iter()
            .filter(|pair| !direct || **pair != (Recap, Key::B))
            .copied()
            .collect();
        assert_eq!(game.keys, expected);
        assert_eq!(game.screen, Map);
        assert!(!game.held);
    }
    let mut game = Game::new(Continue, 1200);
    game.changed_after_menu = true;
    let outcome = initialize(&mut game, 1, 0).unwrap();
    assert!(
        matches!(
            outcome,
            LearnOutcome::Fallback(FallbackReason::ChangedAfterMenuClose { .. })
        ),
        "{outcome:?}"
    );
    assert_eq!(game.keys, usual.keys);
    let mut lost = Game::new(Continue, 1200);
    lost.afloat = true;
    lost.drop_mask = 1 << open;
    assert!(initialize(&mut lost, 1, 0).unwrap_err().contains("主菜单"));
    assert_eq!(lost.keys.last(), Some(&(Map, Key::X)));
}

// Issue #38：水面起伏快慢不同，有时能站稳 1 秒而学到参照，有时学不到。两种结论下检查都要走完，按键相同。
#[test]
fn any_floating_rhythm_finishes_the_inspection() {
    let mut usual = Game::new(Continue, 1200);
    initialize(&mut usual, 1, 0).unwrap();
    let mut learned = [0, 0];
    for wave_ms in (50..4000).step_by(37) {
        let mut game = Game::new(Continue, 1200);
        game.afloat = true;
        game.wave_ms = wave_ms;
        let outcome = initialize(&mut game, 1, 0).unwrap_or_else(|e| panic!("{wave_ms}：{e}"));
        learned[usize::from(outcome.map_reference().is_some())] += 1;
        assert_eq!(game.keys, usual.keys, "{wave_ms}");
        assert!(!game.held);
    }
    assert!(learned.iter().all(|&count| count > 0), "{learned:?}");
}

// Issue #32：没有参照也能从地图重开。只要求游戏画幅还在，黑屏时不发 HOME。
#[test]
fn restarting_without_a_reference_only_needs_the_game_picture() {
    use frlg_automation::initialization::launch_for_measurement;
    let none = LearnOutcome::Fallback(FallbackReason::NoFrames);
    for (screen, allowed) in [(Map, true), (Unknown, false)] {
        let mut game = Game::new(screen, 1200);
        game.afloat = true;
        game.review_ms = 7;
        for _ in 0..6 {
            game.observe(0, 4000, false).unwrap();
        }
        let result = launch_for_measurement(&mut game, Some(&none));
        assert_eq!(result.is_ok(), allowed, "{result:?}");
        assert_eq!(game.keys.first() == Some(&(Map, Key::Home)), allowed);
        assert!(!game.held);
    }
}

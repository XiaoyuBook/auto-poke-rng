//! 议题 #101：同一批合成画面分别交给模板读法与产品 OCR 引擎，逐条输出原始读数。
//!
//! 由 `run.sh` 复制到临时工作树的 `frlg/native/reader/`，作为 `reader` 的子模块编译，
//! 因此直接调用仓库里的 `Reader`、`number`、`winner`，不复制它们的实现。
use super::*;
use frlg_automation::builtin_images::{builtin_labels, find_label, species_name_labels};
use std::{fmt::Write as _, io::Write as _, time::Instant};
use vision_ops::{
    ocr::{OcrBackend, OcrConstraint, OcrEngine, OcrPath, OrtPaddleOcrEngine},
    pixel::{PixelFormat, Plane, RgbaImage, decode_image, encode_jpeg, encode_png},
};

const W: usize = 1920;
const H: usize = 1080;
/// 一个 GBA 像素在 1080p 画面里的边长，由模板的像素网格量出（240×160 → 1560×1040，左右黑边 180、上下 20）。
const CELL: f64 = 6.5;
type Rgb = [f32; 3];

#[derive(Clone, Copy)]
struct Ink {
    back: Rgb,
    shade: Rgb,
    ink: Rgb,
}
const STAT: Ink = Ink { back: [255., 255., 221.], shade: [225., 228., 195.], ink: [74., 74., 72.] };
const LEVEL: Ink = Ink { back: [209., 178., 245.], shade: [107., 103., 104.], ink: [255., 255., 255.] };
const NAME: Ink = Ink { back: [41., 90., 115.], shade: [112., 98., 126.], ink: [255., 255., 255.] };
const NATURE: Ink = Ink { back: [252., 248., 237.], shade: [218., 219., 198.], ink: [66., 66., 66.] };

// 字形取自内置图片的像素网格，阴影统一由前景向右、向下、向右下各错一格得到。
// `/` 与小写 `u` 不在图库里，按同字体笔画自绘。
#[rustfmt::skip]
const GLYPHS: &[(char, &str)] = &[
    ('0', ".###.|#...#|#...#|#...#|#...#|#...#|#...#|#...#|.###."),
    ('1', "..#|.##|..#|..#|..#|..#|..#|..#|.###"),
    ('2', ".###.|#...#|#...#|....#|...#.|..#..|.#...|#....|#####"),
    ('3', ".###.|#...#|....#|....#|..##.|....#|....#|#...#|.###."),
    ('4', "..##.|.#.#.|.#.#.|#..#.|#..#.|#..#.|#####|...#.|...#."),
    ('5', "#####|#....|#....|#....|####.|....#|....#|#...#|.###."),
    ('6', ".###.|#...#|#....|#....|####.|#...#|#...#|#...#|.###."),
    ('7', "#####|....#|....#|....#|...#.|...#.|..#..|..#..|..#.."),
    ('8', ".###.|#...#|#...#|#...#|.###.|#...#|#...#|#...#|.###."),
    ('9', ".###.|#...#|#...#|#...#|.####|....#|....#|#...#|.###."),
    ('/', "....#|....#|...#.|...#.|..#..|.#...|.#...|#....|#...."),
    ('A', ".###.|#...#|#...#|#...#|#####|#...#|#...#|#...#"),
    ('B', "####.|#...#|#...#|####.|#...#|#...#|#...#|####."),
    ('C', ".###.|#...#|#....|#....|#....|#....|#...#|.###."),
    ('D', "####.|#...#|#...#|#...#|#...#|#...#|#...#|####."),
    ('E', "#####|#....|#....|####.|#....|#....|#....|#####"),
    ('F', "#####|#....|#....|####.|#....|#....|#....|#...."),
    ('G', ".###.|#...#|#...#|#....|#..##|#...#|#...#|.###."),
    ('H', "#...#|#...#|#...#|#####|#...#|#...#|#...#|#...#"),
    ('I', "#####|..#..|..#..|..#..|..#..|..#..|..#..|#####"),
    ('J', "....#|....#|....#|....#|....#|....#|#...#|.###."),
    ('K', "#...#|#..#.|#.#..|##...|##...|#.#..|#..#.|#...#"),
    ('L', "#....|#....|#....|#....|#....|#....|#....|#####"),
    ('M', "#...#|##.##|##.##|#.#.#|#.#.#|#...#|#...#|#...#"),
    ('N', "#...#|##..#|##..#|#.#.#|#.###|#..##|#...#|#...#"),
    ('O', ".###.|#...#|#...#|#...#|#...#|#...#|#...#|.###."),
    ('P', "####.|#...#|#...#|#...#|####.|#....|#....|#...."),
    ('Q', ".###.|#...#|#...#|#...#|#...#|###.#|#..##|.####"),
    ('R', "####.|#...#|#...#|#...#|####.|#..#.|#...#|#...#"),
    ('S', ".###.|#...#|#....|.##..|...#.|....#|#...#|.###."),
    ('T', "#####|..#..|..#..|..#..|..#..|..#..|..#..|..#.."),
    ('U', "#...#|#...#|#...#|#...#|#...#|#...#|#...#|.###."),
    ('V', "#...#|#...#|#...#|#...#|.#.#.|.#.#.|..#..|..#.."),
    ('W', "#...#|#...#|#.#.#|#.#.#|#.#.#|##.##|##.##|#...#"),
    ('X', "#...#|#...#|.#.#.|..#..|..#..|.#.#.|#...#|#...#"),
    ('Y', "#...#|#...#|#...#|.#.#.|..#..|..#..|..#..|..#.."),
    ('Z', "#####|....#|....#|...#.|..#..|.#...|#....|#####"),
    ('♂', "#.#.#|..#..|..#..|.###.|#...#|#...#|#...#|.###."),
    ('♀', "#...#|#...#|.###.|..#..|#####|..#..|..#..|..#.."),
    ('n', "|||#.##.|##..#|#...#|#...#|#...#"),
    ('a', "|||.####|#...#|#...#|#..##|.##.#"),
    ('t', "..#..|..#..|.####|..#..|..#..|..#..|..#..|...##"),
    ('u', "|||#...#|#...#|#...#|#..##|.##.#"),
    ('r', "|||#.##|##..|#...|#...|#..."),
    ('e', "|||.###.|#...#|#####|#....|.####"),
    (',', "||||||||.#|.#|#."),
];

/// 局部画布，坐标为整页像素。只渲染并处理要读的区域及其四周，再贴回整页。
#[derive(Clone)]
struct Canvas {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    /// 识别区域，整页坐标。贴回整页时只写它及四周 20 像素，不覆盖相邻各项。
    core: [i32; 4],
    px: Vec<Rgb>,
}

impl Canvas {
    fn around(r: [i32; 4], back: Rgb) -> Self {
        // 边界取 48 的倍数：同时对齐 JPEG 宏块和 720p 的 3:2 网格。
        let lo = |v: i32| (v as usize).saturating_sub(48) / 48 * 48;
        let hi = |v: i32, m: usize| ((v as usize + 48).div_ceil(48) * 48).min(m);
        let (x, y) = (lo(r[0]), lo(r[1]));
        let (w, h) = (hi(r[0] + r[2], W) - x, hi(r[1] + r[3], H) - y);
        Self { x, y, w, h, core: r, px: vec![back; w * h] }
    }
    fn at(&self, x: i64, y: i64) -> Rgb {
        self.px[y.clamp(0, self.h as i64 - 1) as usize * self.w + x.clamp(0, self.w as i64 - 1) as usize]
    }
    fn sample(&self, x: f64, y: f64) -> Rgb {
        let (fx, fy) = (x.floor(), y.floor());
        let (a, b) = ((x - fx) as f32, (y - fy) as f32);
        let (x, y) = (fx as i64, fy as i64);
        let (p, q, r, s) = (self.at(x, y), self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1));
        std::array::from_fn(|c| (p[c] * (1. - a) + q[c] * a) * (1. - b) + (r[c] * (1. - a) + s[c] * a) * b)
    }
    /// 贴一张内置图片，在标注区域内居中，与现有用例的合成方式相同。
    fn paste(&mut self, label: &str) {
        let item = find_label(label).unwrap_or_else(|| panic!("{label}"));
        let image = decode_image(item.bytes).unwrap();
        let [x, y, aw, ah] = item.area.map(|v| v as usize);
        let (w, h) = (image.width() as usize, image.height() as usize);
        let (x, y) = (x + (aw - w) / 2 - self.x, y + (ah - h) / 2 - self.y);
        for (row, line) in image.bytes().chunks_exact(w * 4).enumerate() {
            for (col, p) in line.chunks_exact(4).enumerate() {
                if p[3] > 0 {
                    self.px[(y + row) * self.w + x + col] = [p[0], p[1], p[2]].map(f32::from);
                }
            }
        }
    }
    /// 以 GBA 像素坐标画一行字，每字宽 6 格，按覆盖面积放大 6.5 倍。
    fn text(&mut self, text: &str, left: f64, top: f64, ink: Ink) {
        let mut cells = BTreeMap::new();
        for (i, ch) in text.chars().enumerate().filter(|(_, c)| *c != ' ') {
            let glyph = GLYPHS.iter().find(|g| g.0 == ch).unwrap_or_else(|| panic!("{ch}")).1;
            for (y, row) in glyph.split('|').enumerate() {
                for (x, c) in row.chars().enumerate() {
                    if c == '#' {
                        let x = x + i * 6;
                        cells.insert((x, y), true);
                        for s in [(x + 1, y), (x, y + 1), (x + 1, y + 1)] {
                            cells.entry(s).or_insert(false);
                        }
                    }
                }
            }
        }
        for ((x, y), solid) in cells {
            let color = if solid { ink.ink } else { ink.shade };
            let (x0, y0) = (180. + (left + x as f64) * CELL - self.x as f64, 20. + (top + y as f64) * CELL - self.y as f64);
            for py in y0.floor() as usize..(y0 + CELL).ceil() as usize {
                for px in x0.floor() as usize..(x0 + CELL).ceil() as usize {
                    let cover = |p: usize, o: f64| ((p as f64 + 1.).min(o + CELL) - (p as f64).max(o)).clamp(0., 1.);
                    let part = (cover(px, x0) * cover(py, y0)) as f32;
                    if px < self.w && py < self.h {
                        let to = &mut self.px[py * self.w + px];
                        // 相邻两格各占边界像素的一部分，按覆盖面积叠加。
                        for c in 0..3 {
                            to[c] += (color[c] - ink.back[c]) * part;
                        }
                    }
                }
            }
        }
    }
    fn map(&mut self, f: impl Fn(Rgb) -> Rgb) {
        for p in &mut self.px {
            *p = f(*p).map(|v| v.clamp(0., 255.));
        }
    }
    fn blur(&mut self, sigma: f64) {
        let r = (sigma * 3.).ceil() as i64;
        let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f64 / (2. * sigma * sigma)).exp() as f32).collect();
        let sum: f32 = k.iter().sum();
        for (dx, dy) in [(1, 0), (0, 1)] {
            let old = self.clone();
            for y in 0..self.h as i64 {
                for x in 0..self.w as i64 {
                    let mut v = [0f32; 3];
                    for (i, w) in k.iter().enumerate() {
                        let d = i as i64 - r;
                        let p = old.at(x + d * dx, y + d * dy);
                        for c in 0..3 {
                            v[c] += p[c] * w / sum;
                        }
                    }
                    self.px[y as usize * self.w + x as usize] = v;
                }
            }
        }
    }
    fn sharpen(&mut self, amount: f32) {
        let old = self.clone();
        self.blur(1.5);
        for (p, o) in self.px.iter_mut().zip(old.px) {
            *p = std::array::from_fn(|c| (o[c] + amount * (o[c] - p[c])).clamp(0., 255.));
        }
    }
    /// 输出像素 (x, y) 取自 `from(x, y)`，坐标均为整页像素。
    fn warp(&mut self, from: impl Fn(f64, f64) -> (f64, f64)) {
        let old = self.clone();
        for y in 0..self.h {
            for x in 0..self.w {
                let (sx, sy) = from((x + self.x) as f64, (y + self.y) as f64);
                self.px[y * self.w + x] = old.sample(sx - self.x as f64, sy - self.y as f64);
            }
        }
    }
    /// 缩到原高度的 `num/den` 再双线性放大，缩小时取面积平均。
    fn rescale(&mut self, num: usize, den: usize) {
        let (w, h) = (self.w * num / den, self.h * num / den);
        let s = den as f64 / num as f64;
        let mut small = Self { x: 0, y: 0, w, h, core: [0; 4], px: vec![[0.; 3]; w * h] };
        for y in 0..h {
            for x in 0..w {
                let (mut v, mut n) = ([0f32; 3], 0.);
                let (x0, y0) = (x as f64 * s, y as f64 * s);
                for py in y0 as usize..((y0 + s).ceil() as usize).min(self.h) {
                    for px in x0 as usize..((x0 + s).ceil() as usize).min(self.w) {
                        let c = |p: usize, o: f64| (p as f64 + 1.).min(o + s) - (p as f64).max(o);
                        let a = (c(px, x0) * c(py, y0)) as f32;
                        let p = self.px[py * self.w + px];
                        for c in 0..3 {
                            v[c] += p[c] * a;
                        }
                        n += a;
                    }
                }
                small.px[y * w + x] = v.map(|v| v / n);
            }
        }
        for y in 0..self.h {
            for x in 0..self.w {
                self.px[y * self.w + x] = small.sample((x as f64 + 0.5) / s - 0.5, (y as f64 + 0.5) / s - 0.5);
            }
        }
    }
    fn rgba(&self) -> RgbaImage {
        let bytes = self.px.iter().flat_map(|p| [p[0].round() as u8, p[1].round() as u8, p[2].round() as u8, 255]).collect();
        RgbaImage::new(self.w as u32, self.h as u32, bytes).unwrap()
    }
    fn jpeg(&mut self, quality: u8) {
        let image = decode_image(&encode_jpeg(&self.rgba(), quality).unwrap()).unwrap();
        for (p, b) in self.px.iter_mut().zip(image.bytes().chunks_exact(4)) {
            *p = [b[0], b[1], b[2]].map(f32::from);
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn int(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
    fn gauss(&mut self) -> f32 {
        ((-2. * (1. - self.unit()).ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()) as f32
    }
}

// 名称的格式是“种类:档位”。
const LEVELS: &[&str] = &[
    "基线:0", "模糊:0.8", "模糊:1.5", "模糊:2.5", "模糊:3.5", "模糊:5", "锐化:0.5", "锐化:1", "锐化:2", "锐化:4",
    "亮度:0.4", "亮度:0.6", "亮度:0.8", "亮度:1.2", "亮度:1.5", "偏色:0.1", "偏色:0.2", "偏色:0.4", "有限范围:1", "范围拉伸:1",
    "JPEG:80", "JPEG:50", "JPEG:30", "JPEG:15", "平移:1", "平移:2", "平移:4", "平移:6", "缩放:2", "缩放:4", "缩放:8",
    "720p:1", "540p:1", "480p:1", "组合720p+JPEG50:1", "组合720p+锐化1+JPEG50:1",
];

/// 采集噪声（每样本亮度 ±2%、逐像素 σ=2）始终加入，使同一个字的多次取样并不相同。
fn degrade(c: &mut Canvas, level: &str, rng: &mut Rng) {
    let (kind, value) = level.split_once(':').unwrap();
    let v: f64 = value.parse().unwrap();
    let sign = |rng: &mut Rng| if rng.next() & 1 == 0 { 1. } else { -1. };
    match kind {
        "基线" | "无噪声" => {}
        "模糊" => c.blur(v),
        "锐化" => c.sharpen(v as f32),
        "亮度" => c.map(|p| p.map(|x| x * v as f32)),
        "偏色" => {
            let k = v as f32 * sign(rng) as f32;
            c.map(|p| [p[0] * (1. + k), p[1], p[2] * (1. - k)]);
        }
        "有限范围" => c.map(|p| p.map(|x| 16. + x * 219. / 255.)),
        "范围拉伸" => c.map(|p| p.map(|x| (x - 16.) * 255. / 219.)),
        "JPEG" => {}
        "平移" => {
            let (dx, dy) = (v * sign(rng), v * sign(rng));
            c.warp(|x, y| (x - dx, y - dy));
        }
        // 整页横向多出或少掉 v 个像素，绕中心等比缩放。
        "缩放" => {
            let s = 1. + v * sign(rng) / W as f64;
            c.warp(|x, y| (960. + (x - 960.) / s, 540. + (y - 540.) / s));
        }
        "720p" | "组合720p+JPEG50" => c.rescale(2, 3),
        "540p" => c.rescale(1, 2),
        "480p" => c.rescale(4, 9),
        "组合720p+锐化1+JPEG50" => {
            c.rescale(2, 3);
            c.sharpen(1.);
        }
        _ => panic!("{level}"),
    }
    if kind != "无噪声" {
        let gain = 1. + (rng.unit() as f32 - 0.5) * 0.04;
        for p in &mut c.px {
            *p = p.map(|x| (x * gain + rng.gauss() * 2.).clamp(0., 255.));
        }
    }
    match kind {
        "JPEG" => c.jpeg(v as u8),
        "组合720p+JPEG50" | "组合720p+锐化1+JPEG50" => c.jpeg(50),
        _ => {}
    }
}

/// 整页画面。只有读取区域附近有内容，信息页或能力页的页签按需点亮。
struct Page(Vec<u8>);
impl Page {
    fn new() -> Self {
        let mut p = Self([255u8, 255, 255, 255].repeat(W * H));
        // `summary_page` 看左上角的黑底和三个页签的相对亮度，这里点亮能力页。
        for (x, w, v) in [(0, 200, 0u8), (870, 24, 120), (972, 24, 255), (1080, 24, 0)] {
            for y in 0..100 {
                for x in x..x + w {
                    let at = (y * W + x) * 4;
                    p.0[at..at + 3].fill(v);
                }
            }
        }
        p
    }
    fn put(&mut self, c: &Canvas) {
        let image = c.rgba();
        for (row, line) in image.bytes().chunks_exact(c.w * 4).enumerate() {
            let y = (c.y + row) as i32;
            if (c.core[1] - 20..c.core[1] + c.core[3] + 20).contains(&y) {
                let x0 = ((c.core[0] - 20) as usize).max(c.x);
                let x1 = ((c.core[0] + c.core[2] + 20) as usize).min(c.x + c.w);
                let at = (y as usize * W + x0) * 4;
                let line = &line[(x0 - c.x) * 4..(x1 - c.x) * 4];
                self.0[at..at + line.len()].copy_from_slice(line);
            }
        }
    }
    fn view(&self) -> ImageView<'_> {
        ImageView::new(&self.0, W as u32, H as u32, PixelFormat::Rgba8, Plane { offset: 0, stride: W * 4 }, None).unwrap()
    }
}

fn area(label: &str) -> [i32; 4] {
    find_label(label).unwrap().area
}
/// 若干标签区域的外接矩形。
fn union<'a>(names: impl IntoIterator<Item = &'a str>) -> [i32; 4] {
    let mut r = [i32::MAX, i32::MAX, 0, 0];
    for name in names {
        let a = area(name);
        r = [r[0].min(a[0]), r[1].min(a[1]), r[2].max(a[0] + a[2]), r[3].max(a[1] + a[3])];
    }
    [r[0], r[1], r[2] - r[0], r[3] - r[1]]
}
fn field_area(field: &str) -> [i32; 4] {
    match field {
        "性格" => union(data::NATURES.iter().map(|n| format!("性格{n}")).collect::<Vec<_>>().iter().map(String::as_str)),
        "名称" => union(["抓捕名称第01位_A", "抓捕名称第10位_A"]),
        "LV" => union(["LV_十位_1", "LV_个位_1"]),
        _ => union([format!("{field}_百位_1").as_str(), &format!("{field}_十位_1"), &format!("{field}_个位_1")]),
    }
}

/// 画一项内容。`set` 为“拼图”（内置图片居中贴入）或“重绘”（还原的整字形）。
/// 重绘的位置由 `calibrate` 以模板得分校准。`extra` 是同一行里读取目标以外的文字。
fn draw(set: &str, field: &str, truth: &str, extra: &str) -> Canvas {
    let mut r = field_area(field);
    if extra == "nature" {
        r[2] += 400;
    }
    let ink = match field { "性格" => NATURE, "名称" => NAME, "LV" => LEVEL, _ => STAT };
    let mut c = Canvas::around(r, ink.back);
    let digits: Vec<char> = truth.chars().collect();
    if set == "拼图" {
        match field {
            "性格" => c.paste(&format!("性格{truth}")),
            "名称" => {
                for (i, ch) in digits.iter().enumerate() {
                    let ch = match ch { '♀' => '母', '♂' => '公', c => *c };
                    c.paste(&format!("抓捕名称第{:02}位_{ch}", i + 1));
                }
            }
            "LV" => digits.iter().zip(["十", "个"]).for_each(|(d, p)| c.paste(&format!("LV_{p}位_{d}"))),
            _ => digits.iter().rev().zip(["个", "十", "百"]).for_each(|(d, p)| c.paste(&format!("{field}_{p}位_{d}"))),
        }
        return c;
    }
    let (left, top) = origin(field);
    match field {
        "性格" => c.text(&format!("{}{}", truth.to_uppercase(), if extra == "nature" { " nature," } else { "" }), left, top, ink),
        "名称" | "LV" => c.text(truth, left, top, ink),
        _ => {
            let shown = if extra == "slash" { format!("/{truth}") } else { truth.to_owned() };
            let shift = 3 - shown.chars().count() as i32;
            c.text(&shown, left + 6. * f64::from(shift), top, ink);
        }
    }
    c
}

/// 六项能力行的相位：上移 2 像素。由 `phase` 扫出，只有上移 1.5～2.5 像素时六项的模板全部命中。
const PHASE: f64 = 2. / CELL;

/// 首字左上角的 GBA 像素坐标，能力值指百位。
fn origin(field: &str) -> (f64, f64) {
    match field {
        "HP" => (219., 20. - PHASE),
        "ATK" => (219., 38. - PHASE),
        "DEF" => (219., 51. - PHASE),
        "SPA" => (219., 64. - PHASE),
        "SPD" => (219., 77. - PHASE),
        "SPE" => (219., 90. - PHASE),
        "LV" => (14., 17.75),
        "性格" => (8., 115.5),
        "名称" => (37., 123.),
        _ => panic!("{field}"),
    }
}

fn all_labels() -> Reader {
    let images = Images::embedded().unwrap();
    let mut reader = Reader::load(&images, &frlg_automation::flow::ROUTES[0]).unwrap();
    for item in builtin_labels().iter().filter(|l| l.name.starts_with("抓捕名称")) {
        reader.labels.insert(item.name.to_owned(), images.template(item.name).unwrap());
    }
    reader
}

/// 模板读法。数字与性格用产品的 `number` 和 `winner`。名称在产品里只核对已知物种，这里另按同一门槛逐位取胜者。
fn by_template(reader: &Reader, page: &Page, field: &str) -> Option<String> {
    let score = |k: &str| reader.score(page.view(), k, || Ok(()));
    match field {
        "性格" => winner(data::NATURES.iter().map(|n| (score(&format!("性格{n}")).unwrap(), *n))).map(str::to_owned),
        "名称" => {
            let mut out = String::new();
            let mut ended = false;
            for i in 1..=10 {
                let marks = if i == 8 { "公母" } else { "" };
                let group: Vec<_> = ('A'..='Z').chain(marks.chars()).map(|c| (score(&format!("抓捕名称第{i:02}位_{c}")).unwrap(), c)).collect();
                if group.iter().all(|g| g.0 < THRESHOLD) {
                    ended = true;
                    continue;
                }
                let ch = winner(group)?;
                if ended {
                    return None;
                }
                out.push(match ch { '公' => '♂', '母' => '♀', c => c });
            }
            (!out.is_empty()).then_some(out)
        }
        _ => number(field, score).unwrap().map(|v| v.to_string()),
    }
}

/// 产品 `Reader::battle` 对名称的核对：该物种每一位都过门槛。
fn name_accepts(reader: &Reader, page: &Page, id: u16) -> bool {
    species_name_labels(id).unwrap().iter().all(|k| reader.score(page.view(), k, || Ok(())).unwrap() >= THRESHOLD)
}

fn engine() -> OrtPaddleOcrEngine {
    let dir = std::path::PathBuf::from(std::env::var_os("VISION_TEST_MODEL_DIR").expect("VISION_TEST_MODEL_DIR"));
    let lib = std::env::var_os("VISION_TEST_ORT_LIB").expect("VISION_TEST_ORT_LIB");
    OrtPaddleOcrEngine::open(dir, lib, OcrBackend::Cpu).unwrap()
}

/// 只跑识别模型，返回原文与置信度，约束和门槛留给统计脚本。读空时置信度记 0。
fn ocr(engine: &OrtPaddleOcrEngine, page: &Page, r: [i32; 4], margin: i32, path: OcrPath) -> (String, f64) {
    let rect = Rect { x: (r[0] - margin) as u32, y: (r[1] - margin) as u32, width: (r[2] + 2 * margin) as u32, height: (r[3] + 2 * margin) as u32 };
    let image = page.view().crop_rgba(rect).unwrap();
    match engine.recognize_owned(image, path, OcrConstraint::FreeText, 0.) {
        Ok(read) => (read.text.replace(['\t', '\n'], " "), read.confidence),
        Err(vision_ops::ocr::OcrError::Unreadable) => (String::new(), 0.),
        Err(e) => panic!("{e}"),
    }
}
use vision_ops::pixel::Rect;

/// 火叶只有前 386 种。
fn species() -> Vec<(u16, String)> {
    let names = data::species_names();
    (1..=386u16).filter(|&id| species_name_labels(id).is_ok()).map(|id| (id, names[usize::from(id)].to_uppercase())).collect()
}

struct Case {
    field: &'static str,
    truth: String,
    extra: &'static str,
}

fn stat_max(field: &str) -> u64 {
    if field == "HP" { 499 } else { 399 }
}

/// 每档一次的抽样：能力值 1～3 位各占三分之一，等级一半是个位数，性格每词等量，名称含两只尼多兰。
fn sampled(rng: &mut Rng, scale: usize) -> Vec<Case> {
    let mut out = Vec::new();
    for field in STATS {
        for i in 0..100 * scale {
            let v = match i % 3 { 0 => rng.int(1, 9), 1 => rng.int(10, 99), _ => rng.int(100, stat_max(field)) };
            out.push(Case { field, truth: v.to_string(), extra: "" });
        }
    }
    for i in 0..200 * scale {
        let v = if i % 2 == 0 { rng.int(1, 9) } else { rng.int(10, 99) };
        out.push(Case { field: "LV", truth: v.to_string(), extra: "" });
    }
    for _ in 0..10 * scale {
        out.extend(data::NATURES.iter().map(|n| Case { field: "性格", truth: (*n).to_owned(), extra: "" }));
    }
    let all = species();
    for i in 0..200 * scale {
        let name = match i % 20 { 0 => "NIDORAN♀".to_owned(), 1 => "NIDORAN♂".to_owned(), _ => all[rng.int(0, all.len() as u64 - 1) as usize].1.clone() };
        out.push(Case { field: "名称", truth: name, extra: "" });
    }
    out
}

fn shard() -> (usize, usize) {
    let s = std::env::var("BENCH_SHARD").unwrap_or("0/1".into());
    let (a, b) = s.split_once('/').unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}
fn output(name: &str) -> std::io::BufWriter<std::fs::File> {
    let dir = std::path::PathBuf::from(std::env::var_os("BENCH_OUT").expect("BENCH_OUT"));
    std::io::BufWriter::new(std::fs::File::create(dir.join(format!("{name}-{}.tsv", shard().0))).unwrap())
}

/// 识别框外扩的像素数。0 是标注区域的外接矩形。
const MARGINS: [i32; 3] = [0, 8, 16];

fn read_case(reader: &Reader, engine: &OrtPaddleOcrEngine, page: &mut Page, set: &str, level: &str, case: &Case, rng: &mut Rng, margins: &[i32], line: &mut String) {
    let mut canvas = draw(set, case.field, &case.truth, case.extra);
    degrade(&mut canvas, level, rng);
    page.put(&canvas);
    let read = by_template(reader, page, case.field);
    write!(line, "{set}\t{level}\t{}\t{}\t{}\t{}", case.field, case.extra, case.truth, read.unwrap_or_default()).unwrap();
    let mut r = field_area(case.field);
    if case.extra == "nature" {
        r[2] += 340;
    }
    for &m in margins {
        let (text, conf) = ocr(engine, page, r, m, OcrPath::RecOnly);
        write!(line, "\t{text}\t{conf:.4}").unwrap();
    }
    line.push('\n');
}

/// 重绘字形与真实模板的吻合程度：正确标签的得分，以及落点偏移一格时的变化。
#[test]
#[ignore]
fn calibrate() {
    let reader = all_labels();
    let mut page = Page::new();
    for field in STATS.into_iter().chain(["LV", "性格", "名称"]) {
        let words: Vec<String> = match field {
            "性格" => data::NATURES.iter().map(|s| s.to_string()).collect(),
            "名称" => ["ABCDEFGHIJ", "KLMNOPQRST", "UVWXYZABCD", "NIDORAN♀", "NIDORAN♂"].map(String::from).to_vec(),
            "LV" => ["1", "23", "45", "67", "89", "90"].map(String::from).to_vec(),
            _ => ["111", "222", "333", "145", "267", "389", "200"].map(String::from).to_vec(),
        };
        let mut scores = Vec::new();
        let mut hit = 0;
        for word in &words {
            page.put(&draw("重绘", field, word, ""));
            hit += usize::from(by_template(&reader, &page, field).as_deref() == Some(word));
            let labels: Vec<String> = match field {
                "性格" => vec![format!("性格{word}")],
                "名称" => word.chars().enumerate().map(|(i, c)| format!("抓捕名称第{:02}位_{}", i + 1, match c { '♀' => '母', '♂' => '公', c => c })).collect(),
                "LV" => word.chars().zip(["十", "个"]).map(|(d, p)| format!("LV_{p}位_{d}")).collect(),
                _ => word.chars().rev().zip(["个", "十", "百"]).map(|(d, p)| format!("{field}_{p}位_{d}")).collect(),
            };
            scores.extend(labels.into_iter().map(|l| (reader.score(page.view(), &l, || Ok(())).unwrap(), l)));
        }
        scores.sort();
        println!("{field}\t读对 {hit}/{}\t最低 {:?}\t中位 {}", words.len(), &scores[..scores.len().min(6)], scores[scores.len() / 2].0);
    }
    if let Some(dir) = std::env::var_os("BENCH_OUT") {
        for (set, extra) in [("拼图", ""), ("重绘", "")] {
            let mut page = Page::new();
            for (f, t) in [("HP", "57"), ("ATK", "8"), ("DEF", "106"), ("SPA", "239"), ("SPD", "40"), ("SPE", "31"), ("LV", "5"), ("性格", "Quiet")] {
                page.put(&draw(set, f, t, extra));
            }
            let image = RgbaImage::new(W as u32, H as u32, page.0).unwrap();
            std::fs::write(std::path::Path::new(&dir).join(format!("page-{set}.png")), encode_png(&image).unwrap()).unwrap();
        }
    }
}

/// 落点扫描：首字偏移 -1～1 格（0.25 格一档）时正确标签的最低分和平均分，用来确定 `origin`。
#[test]
#[ignore]
fn locate() {
    let reader = all_labels();
    let mut page = Page::new();
    for field in STATS.into_iter().chain(["LV", "性格", "名称"]) {
        let ink = match field { "性格" => NATURE, "名称" => NAME, "LV" => LEVEL, _ => STAT };
        let words: Vec<(String, Vec<String>)> = match field {
            "性格" => data::NATURES.iter().map(|n| (n.to_uppercase(), vec![format!("性格{n}")])).collect(),
            "名称" => ["ABCDEFGHIJ", "KLMNOPQRST", "UVWXYZABCD"].iter().map(|w| ((*w).to_owned(), w.chars().enumerate().map(|(i, c)| format!("抓捕名称第{:02}位_{c}", i + 1)).collect())).collect(),
            "LV" => (10..100).step_by(11).map(|v: u32| (v.to_string(), v.to_string().chars().zip(["十", "个"]).map(|(d, p)| format!("LV_{p}位_{d}")).collect())).collect(),
            _ => ["111", "222", "333", "144", "255", "366", "177", "288", "399", "200"].iter().map(|w| ((*w).to_owned(), w.chars().rev().zip(["个", "十", "百"]).map(|(d, p)| format!("{field}_{p}位_{d}")).collect())).collect(),
        };
        let (left, top) = origin(field);
        let mut found = Vec::new();
        for i in -4..=4 {
            for j in -4..=4 {
                let (dx, dy) = (f64::from(i) / 4., f64::from(j) / 4.);
                let mut scores = Vec::new();
                for (word, labels) in &words {
                    let mut c = Canvas::around(field_area(field), ink.back);
                    c.text(word, left + dx, top + dy, ink);
                    page.put(&c);
                    scores.extend(labels.iter().map(|l| reader.score(page.view(), l, || Ok(())).unwrap()));
                }
                let sum: i32 = scores.iter().sum();
                found.push((*scores.iter().min().unwrap(), sum as f64 / scores.len() as f64, dx, dy));
            }
        }
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        println!("{field}\t(最低分, 平均分, dx, dy) {:.2?}", &found[..3]);
    }
}

/// 六项能力共用一个相位时，以 0.5 像素为步长扫描落点，数出每个位置有多少个数读对。
/// 真实画面上这些模板都能命中，所以取六项同时全部读对的位置作为 `origin` 的相位。
#[test]
#[ignore]
fn phase() {
    let reader = all_labels();
    let mut page = Page::new();
    let words = ["111", "222", "333", "144", "255", "366", "177", "288", "399", "200", "8", "19"];
    for i in -6..=4 {
        for j in -4..=4 {
            let (dy, dx) = (f64::from(i) * 0.5, f64::from(j) * 0.5);
            let mut line = String::new();
            let mut total = 0;
            for field in STATS {
                let row = match field { "HP" => 20., "ATK" => 38., "DEF" => 51., "SPA" => 64., "SPD" => 77., _ => 90. };
                let ok = words.iter().filter(|w| {
                    let mut c = Canvas::around(field_area(field), STAT.back);
                    c.text(w, 219. + dx / CELL + 6. * (3 - w.len()) as f64, row + dy / CELL, STAT);
                    page.put(&c);
                    by_template(&reader, &page, field).as_deref() == Some(**w)
                }).count();
                total += ok;
                write!(line, " {field} {ok}").unwrap();
            }
            println!("相位\t{dy}\t{dx}\t{total}/72\t{line}");
        }
    }
}

/// 无噪声穷举：能力值 1～399（HP 到 499）、等级 1～100 以内、25 种性格、图库支持的全部名称。
#[test]
#[ignore]
fn exhaustive() {
    let (reader, engine, mut page) = (all_labels(), engine(), Page::new());
    let mut cases = Vec::new();
    for field in STATS {
        cases.extend((1..=stat_max(field)).map(|v| Case { field, truth: v.to_string(), extra: "" }));
    }
    cases.extend((1..=99).map(|v| Case { field: "LV", truth: v.to_string(), extra: "" }));
    cases.extend(data::NATURES.iter().map(|n| Case { field: "性格", truth: (*n).into(), extra: "" }));
    cases.extend(species().into_iter().map(|(_, n)| Case { field: "名称", truth: n, extra: "" }));
    // 真实画面里可能与目标同处一个框的文字：HP 前面的斜杠、性格后面的 nature。
    cases.extend((1..=99).map(|v| Case { field: "HP", truth: v.to_string(), extra: "slash" }));
    cases.extend(data::NATURES.iter().map(|n| Case { field: "性格", truth: (*n).into(), extra: "nature" }));
    let (k, n) = shard();
    let mut out = output("exhaustive");
    for set in ["拼图", "重绘"] {
        for case in cases.iter().skip(k).step_by(n).filter(|c| set == "重绘" || c.extra.is_empty()) {
            let mut line = String::new();
            read_case(&reader, &engine, &mut page, set, "无噪声:0", case, &mut Rng(1), &MARGINS, &mut line);
            out.write_all(line.as_bytes()).unwrap();
        }
    }
}

/// 逐档抗干扰。同一画面先后交给两种读法，每档重新抽样，种子固定。
#[test]
#[ignore]
fn degraded() {
    let (reader, engine, mut page) = (all_labels(), engine(), Page::new());
    let (k, n) = shard();
    let margin: i32 = std::env::var("BENCH_MARGIN").unwrap_or("8".into()).parse().unwrap();
    let mut out = output("degraded");
    for (s, set) in ["拼图", "重绘"].into_iter().enumerate() {
        for (l, level) in LEVELS.iter().enumerate() {
            let cases = sampled(&mut Rng(101_000 + (s * 100 + l) as u64), if l == 0 { 3 } else { 1 });
            for (i, case) in cases.iter().enumerate().skip(k).step_by(n) {
                let mut line = String::new();
                let mut rng = Rng(((s * 100 + l) as u64) << 32 | i as u64);
                read_case(&reader, &engine, &mut page, set, level, case, &mut rng, &[margin], &mut line);
                out.write_all(line.as_bytes()).unwrap();
            }
        }
    }
}

/// 整页：随机个体的六项能力由种族值、个体值、等级、性格算出，经真实的 `Reader::stats` 读回。
/// OCR 六项读完后套用同样的取值范围校验，置信度取六项最低，门槛留给统计脚本。
#[test]
#[ignore]
fn pages() {
    let (reader, engine) = (all_labels(), engine());
    let (k, n) = shard();
    let mut out = output("pages");
    let mut page = Page::new();
    for (s, set) in ["拼图", "重绘"].into_iter().enumerate() {
        for (l, level) in ["基线:0", "模糊:1.5", "模糊:2.5", "JPEG:30", "平移:1", "平移:2", "720p:1", "组合720p+锐化1+JPEG50:1"].into_iter().enumerate() {
            for i in (k..300).step_by(n) {
                let mut rng = Rng(202_000 + ((s * 10 + l) * 1000 + i) as u64);
                let (id, header, truth) = loop {
                    let id = rng.int(1, 386) as u16;
                    let lv = match i % 3 { 0 => rng.int(2, 9), 1 => rng.int(10, 49), _ => rng.int(50, 100) } as u8;
                    let nature = rng.int(0, 24) as u8;
                    let personal = data::personal(id, Some(reader.route.game));
                    let v: [u16; 6] = std::array::from_fn(|j| stat_value(j, personal.stats[j], rng.int(0, 31) as u8, 0, lv, Some(nature.into())));
                    if v[0] <= 499 && v[1..].iter().all(|&v| v <= 399) {
                        break (id, Header { nature, gender: 0, level: lv }, v);
                    }
                };
                // 同一页六项共用一个种子：平移方向和亮度整页一致。
                let seed = rng.next();
                for (j, stat) in STATS.iter().enumerate() {
                    let mut c = draw(set, stat, &truth[j].to_string(), "");
                    degrade(&mut c, level, &mut Rng(seed));
                    page.put(&c);
                }
                let read = reader.stats(page.view(), id, header, || Ok(())).unwrap();
                let personal = data::personal(id, Some(reader.route.game));
                let mut seen = Vec::new();
                for (j, stat) in STATS.iter().enumerate() {
                    let (text, conf) = ocr(&engine, &page, field_area(stat), 8, OcrPath::RecOnly);
                    let valid = text.parse::<u16>().is_ok_and(|v| (0..=31).any(|iv| stat_value(j, personal.stats[j], iv, 0, header.level, Some(header.nature.into())) == v));
                    seen.push(format!("{text}|{conf:.4}|{}", u8::from(valid)));
                }
                writeln!(out, "{set}\t{level}\t{id}\t{}\t{truth:?}\t{}\t{}", header.level, read.map(|r| format!("{r:?}")).unwrap_or_default(), seen.join("\t")).unwrap();
            }
        }
    }
}

/// 名称核对：画面是甲，产品的逐位门槛会不会同时认可另一个物种乙。
#[test]
#[ignore]
fn name_check() {
    let (reader, mut page) = (all_labels(), Page::new());
    let all = species();
    let (k, n) = shard();
    let mut out = output("names");
    for set in ["拼图", "重绘"] {
        for (id, name) in all.iter().skip(k).step_by(n) {
            page.put(&draw(set, "名称", name, ""));
            let own = name_accepts(&reader, &page, *id);
            let others: Vec<&str> = all.iter().filter(|o| o.0 != *id && name_accepts(&reader, &page, o.0)).map(|o| o.1.as_str()).collect();
            writeln!(out, "{set}\t{name}\t{}\t{}", u8::from(own), others.join(",")).unwrap();
        }
    }
}

/// 导出一部分识别框，供 Python 脚本用同一模型做字符集受限的解码。
#[test]
#[ignore]
fn export_crops() {
    let mut page = Page::new();
    let dir = std::path::PathBuf::from(std::env::var_os("BENCH_OUT").unwrap()).join("crops");
    std::fs::create_dir_all(&dir).unwrap();
    let (reader, engine) = (all_labels(), engine());
    let mut index = std::fs::File::create(dir.join("index.tsv")).unwrap();
    let mut n = 0;
    for (l, level) in ["基线:0", "模糊:2.5", "JPEG:30", "480p:1"].into_iter().enumerate() {
        for case in sampled(&mut Rng(303_000 + l as u64), 1) {
            let mut c = draw("重绘", case.field, &case.truth, "");
            degrade(&mut c, level, &mut Rng(n));
            page.put(&c);
            let r = field_area(case.field);
            let image = page.view().crop_rgba(Rect { x: r[0] as u32 - 8, y: r[1] as u32 - 8, width: r[2] as u32 + 16, height: r[3] as u32 + 16 }).unwrap();
            std::fs::write(dir.join(format!("{n}.png")), encode_png(&image).unwrap()).unwrap();
            let (text, conf) = ocr(&engine, &page, r, 8, OcrPath::RecOnly);
            let tmpl = by_template(&reader, &page, case.field).unwrap_or_default();
            writeln!(index, "{n}\t{level}\t{}\t{}\t{text}\t{conf:.4}\t{tmpl}", case.field, case.truth).unwrap();
            n += 1;
        }
    }
}

/// 单线程依次读一页。单独运行，避免与其他分片争用处理器。
#[test]
#[ignore]
fn timing() {
    let reader = all_labels();
    let started = Instant::now();
    let engine = engine();
    println!("引擎加载 {:.0} ms", started.elapsed().as_secs_f64() * 1e3);
    let mut page = Page::new();
    for (f, t) in [("HP", "157"), ("ATK", "82"), ("DEF", "106"), ("SPA", "239"), ("SPD", "40"), ("SPE", "31"), ("LV", "35"), ("性格", "Quiet")] {
        page.put(&draw("重绘", f, t, ""));
    }
    let time = |name: &str, f: &dyn Fn()| {
        let mut ms: Vec<f64> = (0..60).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f64() * 1e3 }).collect();
        ms.drain(..10);
        ms.sort_by(f64::total_cmp);
        println!("{name}\t中位 {:.2} ms\tp95 {:.2} ms", ms[25], ms[47]);
    };
    let tm = |fields: &[&str]| fields.iter().for_each(|f| { std::hint::black_box(by_template(&reader, &page, f)); });
    let oc = |fields: &[&str]| fields.iter().for_each(|f| { std::hint::black_box(ocr(&engine, &page, field_area(f), 8, OcrPath::RecOnly)); });
    time("模板 能力页六项", &|| tm(&STATS));
    time("OCR 能力页六项", &|| oc(&STATS));
    time("模板 性格+等级", &|| tm(&["性格", "LV"]));
    time("OCR 性格+等级", &|| oc(&["性格", "LV"]));
    // 名称框与性格框重叠，它们在游戏里属于不同画面，这里也换一页。
    let mut page = Page::new();
    page.put(&draw("重绘", "名称", "NIDORAN♀", ""));
    let tm = |fields: &[&str]| fields.iter().for_each(|f| { std::hint::black_box(by_template(&reader, &page, f)); });
    let oc = |fields: &[&str]| fields.iter().for_each(|f| { std::hint::black_box(ocr(&engine, &page, field_area(f), 8, OcrPath::RecOnly)); });
    time("模板 名称逐位", &|| tm(&["名称"]));
    time("模板 名称核对(产品)", &|| { std::hint::black_box(name_accepts(&reader, &page, 29)); });
    time("OCR 名称", &|| oc(&["名称"]));
}

/// 对照：不给区域，把一整块交给检测加识别。
#[test]
#[ignore]
fn detect() {
    let engine = engine();
    let mut page = Page::new();
    for (f, t) in [("HP", "157"), ("ATK", "82"), ("DEF", "106"), ("SPA", "239"), ("SPD", "40"), ("SPE", "31"), ("LV", "35"), ("性格", "Quiet")] {
        page.put(&draw("重绘", f, t, ""));
    }
    let column = [1590, 135, 136, 535];
    let started = Instant::now();
    (0..20).for_each(|_| { std::hint::black_box(ocr(&engine, &page, column, 0, OcrPath::DetRec)); });
    println!("检测+识别平均 {:.1} ms", started.elapsed().as_secs_f64() * 50.);
    println!("检测+识别原文 {:?}", ocr(&engine, &page, column, 0, OcrPath::DetRec));
    println!("性格框 检测+识别原文 {:?}", ocr(&engine, &page, field_area("性格"), 8, OcrPath::DetRec));
}

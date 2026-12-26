//! 글자 배치와 글리프 비트맵. 윤곽선은 skrifa 가 읽고, 채우기와 배치는 여기서 한다.
//!
//! 글꼴 순서는 라틴(Ubuntu 또는 Hack), 이모지, 아이콘, 한글이다. 앞에서부터 찾아 처음 가진
//! 글꼴을 쓴다. 이모지와 아이콘은 필요한 글자가 나올 때만 압축을 푼다.

use std::collections::HashMap;

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{
    DrawSettings, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target,
};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use super::paint::{vec2, Canvas, Color32, Mask, Vec2};

include!(concat!(env!("OUT_DIR"), "/fonts.rs"));

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Proportional,
    Monospace,
}

const UBUNTU: usize = 0;
const HACK: usize = 1;
const KOREAN: usize = 4;
/// 글꼴마다 크기 보정. 이모지 글꼴은 같은 크기에서 라틴보다 커 보인다.
const TWEAK: [f32; 5] = [1.0, 1.0, 0.81, 0.90, 1.0];

struct Face {
    font: FontRef<'static>,
    hint: Option<HintingInstance>,
    /// 글꼴 단위를 em 비율로 바꾸는 값.
    unit: f32,
    ascent: f32,
    descent: f32,
    leading: f32,
}

/// 줄 높이 값을 1/32 논리 픽셀에 맞춘다. 배율이 달라도 줄 간격이 같게 나온다.
fn snap(v: f32) -> f32 {
    (v * 32.0).round() / 32.0
}

impl Face {
    fn new(data: &'static [u8], tweak: f32) -> Option<Self> {
        let font = FontRef::from_index(data, 0).ok()?;
        let m = font.metrics(Size::unscaled(), LocationRef::default());
        let unit = tweak / m.units_per_em as f32;
        Some(Face {
            hint: HintingInstance::new(
                &font.outline_glyphs(),
                Size::unscaled(),
                LocationRef::default(),
                HINTING,
            )
            .ok(),
            font,
            unit,
            ascent: m.ascent * unit,
            descent: m.descent * unit,
            leading: m.leading * unit,
        })
    }

    /// 크기 `size` 에서 (기준선까지의 높이, 줄 높이).
    fn line(&self, size: f32) -> (f32, f32) {
        let ascent = snap(self.ascent * size);
        let height = ascent - snap(self.descent * size) + snap(self.leading * size);
        (ascent, height)
    }

    /// `kern` 표의 두 글자 간격 보정(em 비율).
    fn kern(&self, left: GlyphId, right: GlyphId) -> f32 {
        let Ok(kern) = self.font.kern() else {
            return 0.0;
        };
        let sum: i32 = kern
            .subtables()
            .flatten()
            .filter(|t| t.is_horizontal())
            .filter_map(|t| match t.kind().ok()? {
                skrifa::raw::tables::kern::SubtableKind::Format0(t) => t.kerning(left, right),
                _ => None,
            })
            .sum();
        sum as f32 * self.unit
    }
}

const HINTING: HintingOptions = HintingOptions {
    engine: skrifa::outline::Engine::AutoFallback,
    target: Target::Smooth {
        mode: SmoothMode::Normal,
        symmetric_rendering: true,
        preserve_linear_metrics: true,
    },
};

enum Slot {
    /// 아직 압축을 풀지 않은 내장 글꼴.
    Packed(&'static [u8], usize),
    Ready(Box<Face>),
    Missing,
}

/// 글리프 하나를 가리키는 값: 글꼴, 글리프 번호, 픽셀 크기(비트), 가로 1/4 픽셀 칸.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    face: u8,
    id: u16,
    size: u32,
    bin: u8,
}

/// 비트맵 위치는 펜 위치(기준선) 기준 픽셀.
#[derive(Clone, Copy)]
struct Bitmap {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    start: usize,
}

/// 글자에 맞는 글꼴 번호, 글리프 번호, 글자 폭(em 비율).
type Found = (u8, GlyphId, f32);

struct Glyph {
    key: Option<GlyphKey>,
    /// 배치 왼쪽 위에서 펜 위치까지의 픽셀 거리.
    x: i32,
    y: i32,
}

/// 배치가 끝난 글. 크기와 글자 경계는 논리 좌표.
#[derive(Default)]
pub struct Galley {
    glyphs: Vec<Glyph>,
    pub size: Vec2,
    /// 첫 줄의 글자 경계 x 좌표(글자 수 + 1 개). 입력창과 선택 영역이 쓴다.
    pub stops: Vec<f32>,
}

impl Galley {
    /// 첫 줄에서 `x` 에 가장 가까운 글자 경계.
    pub fn stop_at(&self, x: f32) -> usize {
        let dist = |i: &usize| (self.stops[*i] - x).abs();
        (0..self.stops.len())
            .min_by(|a, b| dist(a).total_cmp(&dist(b)))
            .unwrap_or(0)
    }
}

pub struct Text {
    slots: [Slot; 5],
    chars: HashMap<(Family, char), Option<Found>>,
    bitmaps: HashMap<GlyphKey, Bitmap>,
    pixels: Vec<u8>,
    /// 논리 좌표 1 이 차지하는 픽셀 수.
    pub scale: f32,
}

/// 확대를 되풀이해도 비트맵이 끝없이 쌓이지 않게 하는 상한.
const MAX_PIXELS: usize = 4 << 20;

impl Text {
    pub fn new(korean: Option<&'static [u8]>) -> Self {
        let [ubuntu, hack, emoji, icons] = PACKED_FONTS.map(|(data, len)| Slot::Packed(data, len));
        let korean = korean.and_then(|data| Face::new(data, TWEAK[KOREAN]));
        Text {
            slots: [
                ubuntu,
                hack,
                emoji,
                icons,
                korean.map_or(Slot::Missing, |f| Slot::Ready(Box::new(f))),
            ],
            chars: HashMap::new(),
            bitmaps: HashMap::new(),
            pixels: Vec::new(),
            scale: 1.0,
        }
    }

    fn face(&mut self, i: usize) -> Option<&mut Face> {
        if let Slot::Packed(data, len) = self.slots[i] {
            let mut out = vec![0; len];
            let read = miniz_oxide::inflate::decompress_slice_iter_to_slice(
                &mut out,
                std::iter::once(data),
                false,
                true,
            );
            // 압축을 푼 글꼴은 프로세스 끝까지 쓴다
            let face = (read == Ok(len)).then(|| Face::new(out.leak(), TWEAK[i]));
            self.slots[i] = match face.flatten() {
                Some(f) => Slot::Ready(Box::new(f)),
                None => Slot::Missing,
            };
        }
        match &mut self.slots[i] {
            Slot::Ready(face) => Some(face),
            _ => None,
        }
    }

    /// 글자를 가진 첫 글꼴을 찾는다. 어디에도 없으면 네모, 그것도 없으면 물음표.
    fn lookup(&mut self, family: Family, ch: char) -> Option<Found> {
        if let Some(&found) = self.chars.get(&(family, ch)) {
            return found;
        }
        // 한글과 한자는 이모지 글꼴에 없으니 압축을 풀지 않고 건너뛴다
        let cjk = matches!(ch, '\u{1100}'..='\u{11ff}' | '\u{3131}'..='\u{318e}'
            | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7ff}');
        let order: &[usize] = match (family, cjk) {
            (Family::Proportional, false) => &[UBUNTU, 2, 3, KOREAN],
            (Family::Monospace, false) => &[HACK, UBUNTU, 2, 3, KOREAN],
            (Family::Proportional, true) => &[UBUNTU, KOREAN],
            (Family::Monospace, true) => &[HACK, UBUNTU, KOREAN],
        };
        let mut found = None;
        for &i in order {
            let hit = self.face(i).and_then(|f| {
                let id = f.font.charmap().map(ch).filter(|&g| g != GlyphId::NOTDEF)?;
                let m = f
                    .font
                    .glyph_metrics(Size::unscaled(), LocationRef::default());
                Some((i as u8, id, m.advance_width(id).unwrap_or(0.0) * f.unit))
            });
            if hit.is_some() {
                found = hit;
                break;
            }
        }
        if found.is_none() && ch != '?' {
            let substitute = if ch == '◻' { '?' } else { '◻' };
            found = self.lookup(family, substitute);
        }
        self.chars.insert((family, ch), found);
        found
    }

    /// 한 줄 높이(논리 좌표). 라틴 글꼴이 정하고 픽셀에 맞춘다.
    pub fn row_height(&mut self, family: Family, size: f32) -> f32 {
        (self.main_height(family, size) * self.scale).round() / self.scale
    }

    fn main_height(&mut self, family: Family, size: f32) -> f32 {
        let i = if family == Family::Proportional {
            UBUNTU
        } else {
            HACK
        };
        self.face(i).map_or(1.2 * size, |f| f.line(size).1)
    }

    /// 글을 배치한다. 줄바꿈 문자와 `max_width` 에서 줄을 나눈다.
    pub fn layout(&mut self, text: &str, family: Family, size: f32, max_width: f32) -> Galley {
        let scale = self.scale;
        let row_height = self.row_height(family, size);
        let mut g = Galley::default();
        let mut lines = 0;
        for line in text.split('\n') {
            let mut chars: Vec<char> = line.chars().collect();
            loop {
                let from = g.glyphs.len();
                let row_y = lines as f32 * row_height * scale;
                let stops = self.row(&chars, family, size, row_y, &mut g.glyphs);
                let limit = max_width * scale;
                let fit = stops.iter().take_while(|&&x| x <= limit).count() - 1;
                let end = if fit < chars.len() {
                    break_at(&chars, fit.max(1))
                } else {
                    chars.len()
                };
                g.glyphs.truncate(from + end);
                g.size.x = g.size.x.max(stops[end] / scale);
                if lines == 0 {
                    g.stops = stops[..=end].iter().map(|x| x / scale).collect();
                }
                lines += 1;
                if end == chars.len() {
                    break;
                }
                chars.drain(..end);
            }
        }
        g.size.y = lines as f32 * row_height;
        g
    }

    /// 한 줄을 놓고 글자 경계(픽셀)를 돌려준다.
    fn row(
        &mut self,
        chars: &[char],
        family: Family,
        size: f32,
        row_y: f32,
        out: &mut Vec<Glyph>,
    ) -> Vec<f32> {
        let (px, scale) = (size * self.scale, self.scale);
        let main_height = self.main_height(family, size);
        let slack = self.row_height(family, size) - main_height;
        let mut stops = vec![0.0];
        let mut x = 0.0f32;
        let mut prev: Option<(u8, GlyphId)> = None;
        for &ch in chars {
            let (shown, times) = if ch == '\t' { (' ', 4.0) } else { (ch, 1.0) };
            let found = if invisible(shown) {
                None
            } else {
                self.lookup(family, shown)
            };
            let Some((face, id, advance)) = found else {
                out.push(Glyph {
                    key: None,
                    x: 0,
                    y: 0,
                });
                stops.push(x);
                prev = None;
                continue;
            };
            let mut top = 0.0;
            if let Some(f) = self.face(face as usize) {
                if let Some((_, left)) = prev.filter(|p| p.0 == face) {
                    x += f.kern(left, id) * px;
                }
                let (ascent, height) = f.line(size);
                top = ascent + slack + 0.5 * (main_height - height);
            }
            // 한자와 가나는 획이 많아 정수 픽셀에 맞춘다
            let whole = matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}');
            let quarters = if whole {
                x.round() * 4.0
            } else {
                (x * 4.0 + 0.5).floor()
            } as i32;
            out.push(Glyph {
                key: Some(GlyphKey {
                    face,
                    id: id.to_u32() as u16,
                    size: (px * TWEAK[face as usize]).to_bits(),
                    bin: quarters.rem_euclid(4) as u8,
                }),
                x: quarters.div_euclid(4),
                y: (row_y + top * scale).round() as i32,
            });
            x += advance * px * times;
            stops.push(x);
            prev = Some((face, id));
        }
        stops
    }

    fn bitmap(&mut self, key: GlyphKey) -> Bitmap {
        if let Some(&b) = self.bitmaps.get(&key) {
            return b;
        }
        if self.pixels.len() > MAX_PIXELS {
            self.pixels = Vec::new();
            self.bitmaps.clear();
        }
        let mut pen = Pen::new(key.bin as f32 / 4.0);
        if let Some(face) = self.face(key.face as usize) {
            face.outline(
                GlyphId::new(key.id as u32),
                f32::from_bits(key.size),
                &mut pen,
            );
        }
        let b = pen.rasterize(&mut self.pixels);
        self.bitmaps.insert(key, b);
        b
    }

    /// 배치한 글을 `pos`(왼쪽 위, 논리 좌표)에 그린다.
    pub fn draw(&mut self, c: &mut Canvas, pos: Vec2, g: &Galley, color: Color32) {
        self.draw_colored(c, pos, g, |_| color);
    }

    /// 글자 순서마다 색을 달리해 그린다.
    pub fn draw_colored(
        &mut self,
        c: &mut Canvas,
        pos: Vec2,
        g: &Galley,
        color: impl Fn(usize) -> Color32,
    ) {
        let o = (pos * self.scale).round();
        for (i, glyph) in g.glyphs.iter().enumerate() {
            let Some(key) = glyph.key else { continue };
            let b = self.bitmap(key);
            let mask = mask(&self.pixels, &b);
            let (x, y) = (o.x as i32 + glyph.x + b.x, o.y as i32 + glyph.y + b.y);
            c.mask(x, y, &mask, color(i));
        }
    }

    /// 배치한 글을 왼쪽 위 `pos` 를 축으로 돌려 그린다.
    pub fn draw_rotated(
        &mut self,
        c: &mut Canvas,
        pos: Vec2,
        angle: f32,
        g: &Galley,
        color: Color32,
    ) {
        for glyph in &g.glyphs {
            let Some(key) = glyph.key else { continue };
            let b = self.bitmap(key);
            let at = vec2((glyph.x + b.x) as f32, (glyph.y + b.y) as f32);
            c.mask_rotated(pos * self.scale, at, angle, &mask(&self.pixels, &b), color);
        }
    }
}

fn mask<'a>(pixels: &'a [u8], b: &Bitmap) -> Mask<'a> {
    Mask {
        w: b.w,
        h: b.h,
        data: &pixels[b.start..b.start + b.w * b.h],
    }
}

/// 줄을 `fit` 글자 안에서 끊을 자리: 공백 뒤, 없으면 문장 부호 뒤, 없으면 그 자리.
fn break_at(chars: &[char], fit: usize) -> usize {
    let after = |f: fn(&char) -> bool| chars[..fit].iter().rposition(f).map(|i| i + 1);
    after(|c| c.is_whitespace())
        .or_else(|| after(|c| c.is_ascii_punctuation()))
        .unwrap_or(fit)
}

/// 폭이 없고 그리지 않는 글자.
fn invisible(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{a}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{ad}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}

impl Face {
    fn outline(&mut self, id: GlyphId, size: f32, pen: &mut Pen) {
        let glyphs = self.font.outline_glyphs();
        let Some(outline) = glyphs.get(id) else {
            return;
        };
        let size = Size::new(size);
        if let Some(hint) = &mut self.hint {
            if hint.size() != size
                && hint
                    .reconfigure(&glyphs, size, LocationRef::default(), HINTING)
                    .is_err()
            {
                self.hint = None;
            }
        }
        let settings = match &self.hint {
            Some(hint) => DrawSettings::hinted(hint, false),
            None => DrawSettings::unhinted(size, LocationRef::default()),
        };
        // 깨진 글리프는 빈 비트맵이 된다
        if outline.draw(settings, pen).is_err() {
            pen.lines.clear();
        }
    }
}

/// 윤곽선을 선분으로 펴서 모은다. y 는 아래로 갈수록 커진다.
struct Pen {
    dx: f32,
    start: Vec2,
    at: Vec2,
    lines: Vec<(Vec2, Vec2)>,
}

impl Pen {
    fn new(dx: f32) -> Self {
        Pen {
            dx,
            start: Vec2::default(),
            at: Vec2::default(),
            lines: Vec::new(),
        }
    }

    fn point(&self, x: f32, y: f32) -> Vec2 {
        vec2(x + self.dx, -y)
    }

    fn line(&mut self, to: Vec2) {
        self.lines.push((self.at, to));
        self.at = to;
    }

    /// 덮는 넓이를 픽셀마다 누적해 비트맵을 만들고 `out` 끝에 붙인다.
    fn rasterize(&self, out: &mut Vec<u8>) -> Bitmap {
        /// 이보다 큰 글리프는 그리지 않는다. 이 화면의 글자는 확대해도 이 안에 든다.
        const MAX_SIDE: f32 = 2048.0;
        let points = || self.lines.iter().flat_map(|l| [l.0, l.1]);
        let min = |f: fn(Vec2) -> f32| points().map(f).fold(f32::INFINITY, f32::min).floor();
        let max = |f: fn(Vec2) -> f32| points().map(f).fold(f32::NEG_INFINITY, f32::max).ceil();
        let (x0, y0) = (min(|p| p.x), min(|p| p.y));
        let (fw, fh) = (max(|p| p.x) - x0, max(|p| p.y) - y0);
        let start = out.len();
        if !(fw > 0.0 && fh > 0.0 && fw <= MAX_SIDE && fh <= MAX_SIDE) {
            return Bitmap {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
                start,
            };
        }
        let (w, h) = (fw as usize, fh as usize);
        // 오른쪽 끝에 닿은 선이 다음 칸에 남기는 값까지 담도록 두 칸을 더 둔다
        let stride = w + 2;
        let mut acc = vec![0.0f32; stride * h];
        let origin = vec2(x0, y0);
        for &(a, b) in &self.lines {
            accumulate(&mut acc, stride, a - origin, b - origin);
        }
        for row in acc.chunks_exact(stride) {
            let mut sum = 0.0;
            out.extend(row[..w].iter().map(|v| {
                sum += v;
                let c = sum.abs().min(1.0);
                // 어두운 바탕의 밝은 글자가 얇아 보이지 않게 덮는 정도를 올린다
                ((2.0 * c - c * c) * 255.0 + 0.5) as u8
            }));
        }
        Bitmap {
            x: x0 as i32,
            y: y0 as i32,
            w,
            h,
            start,
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.at = self.point(x, y);
        self.start = self.at;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.line(self.point(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (a, c, b) = (self.at, self.point(cx, cy), self.point(x, y));
        let n = curve_steps((a - c * 2.0 + b).length());
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let (p, q) = (a + (c - a) * t, c + (b - c) * t);
            self.line(p + (q - p) * t);
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (a, c, d, b) = (
            self.at,
            self.point(cx0, cy0),
            self.point(cx1, cy1),
            self.point(x, y),
        );
        let bend = (a - c * 2.0 + d).length().max((c - d * 2.0 + b).length());
        let n = curve_steps(bend * 3.0);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let (p, q, r) = (a + (c - a) * t, c + (d - c) * t, d + (b - d) * t);
            let (p, q) = (p + (q - p) * t, q + (r - q) * t);
            self.line(p + (q - p) * t);
        }
    }

    fn close(&mut self) {
        if self.at != self.start {
            self.line(self.start);
        }
    }
}

/// 곡선이 직선에서 벗어난 정도(픽셀)에 맞춘 선분 수.
fn curve_steps(bend: f32) -> usize {
    ((bend * 4.0).sqrt().ceil() as usize).clamp(1, 64)
}

/// 선분 하나가 줄마다 덮는 넓이의 변화량을 더한다(왼쪽에서 오른쪽으로 합하면 덮는 정도).
fn accumulate(acc: &mut [f32], stride: usize, a: Vec2, b: Vec2) {
    if a.y == b.y {
        return;
    }
    let (dir, a, b) = if a.y < b.y { (1.0, a, b) } else { (-1.0, b, a) };
    let slope = (b.x - a.x) / (b.y - a.y);
    let last = acc.len() / stride;
    for y in a.y as usize..(b.y.ceil() as usize).min(last) {
        let (top, bottom) = (a.y.max(y as f32), b.y.min(y as f32 + 1.0));
        let area = (bottom - top) * dir;
        let (p, q) = (a.x + (top - a.y) * slope, a.x + (bottom - a.y) * slope);
        let (l, r) = (p.min(q).max(0.0), p.max(q).max(0.0));
        let row = &mut acc[y * stride..(y + 1) * stride];
        let first = (l as usize).min(stride - 2);
        let end = (r.ceil() as usize).clamp(first + 1, stride - 1);
        // 0..x 에서 선의 오른쪽에 놓이는 넓이. 이웃한 두 값의 차가 그 칸이 덮이는 정도다
        let area_to = |x: f32| {
            if x <= l {
                0.0
            } else if x < r {
                (x - l) * (x - l) / (2.0 * (r - l))
            } else {
                x - (l + r) / 2.0
            }
        };
        let (mut before, mut cover) = (0.0, 0.0);
        for (x, v) in row.iter_mut().enumerate().take(end).skip(first) {
            let now = area_to(x as f32 + 1.0);
            *v += area * (now - before - cover);
            cover = now - before;
            before = now;
        }
        row[end] += area * (1.0 - cover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raster(points: &[(f32, f32)]) -> (Bitmap, Vec<u8>) {
        let mut pen = Pen::new(0.0);
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 {
                pen.move_to(x, y);
            } else {
                pen.line_to(x, y);
            }
        }
        pen.close();
        let mut out = Vec::new();
        (pen.rasterize(&mut out), out)
    }

    #[test]
    fn whole_pixels_are_full_and_half_pixels_are_partial() {
        let (b, px) = raster(&[(0.0, 0.0), (2.5, 0.0), (2.5, 2.0), (0.0, 2.0)]);
        assert_eq!((b.x, b.y, b.w, b.h), (0, -2, 3, 2));
        // 절반 덮인 칸은 2c - c^2 = 0.75
        assert_eq!(px, [255, 255, 191, 255, 255, 191]);
    }

    #[test]
    fn slanted_edge_covers_half_of_the_diagonal() {
        let (_, px) = raster(&[(0.0, 0.0), (2.0, 0.0), (0.0, 2.0)]);
        assert_eq!(px, [191, 0, 255, 191]);
    }

    #[test]
    fn stops_grow_and_wrapping_keeps_width() {
        let mut t = Text::new(None);
        let g = t.layout("abc def", Family::Proportional, 13.0, f32::INFINITY);
        assert_eq!(g.stops.len(), 8);
        assert!(g.stops.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(g.stop_at(-5.0), 0);
        assert_eq!(g.stop_at(1e6), 7);
        let row = t.row_height(Family::Proportional, 13.0);
        let w = t.layout("abc def", Family::Proportional, 13.0, 30.0);
        assert_eq!(w.size.y, 2.0 * row);
        // 한 글자보다 좁아도 끝난다
        assert_eq!(
            t.layout("abc", Family::Monospace, 13.0, 0.0).glyphs.len(),
            3
        );
    }

    #[test]
    fn embedded_fonts_cover_latin_and_symbols() {
        let mut t = Text::new(None);
        for ch in ['a', 'я', '↑', '…', '📁', '⭐'] {
            let (face, id, _) = t.lookup(Family::Proportional, ch).unwrap();
            assert!(face as usize != KOREAN && id != GlyphId::NOTDEF, "{ch}");
        }
        // 가진 글꼴이 없는 글자는 네모로 바뀐다
        assert_eq!(
            t.lookup(Family::Proportional, '가'),
            t.lookup(Family::Proportional, '◻')
        );
    }
}

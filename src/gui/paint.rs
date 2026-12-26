//! 픽셀 버퍼(0x00RRGGBB)에 직접 그리는 최소 도형: 사각형, 둥근 사각형, 다각형, 닫힌 선, 비트맵.
//!
//! 좌표는 모두 논리 좌표(point)로 받고 `Canvas::scale` 을 곱해 픽셀로 바꾼다.

use std::ops::{Add, Div, Mul, Sub};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub fn angled(a: f32) -> Self {
        vec2(a.cos(), a.sin())
    }
    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }
    pub fn round(self) -> Self {
        vec2(self.x.round(), self.y.round())
    }
}
impl Add for Vec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        vec2(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        vec2(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        vec2(self.x * k, self.y * k)
    }
}
impl Div<f32> for Vec2 {
    type Output = Self;
    fn div(self, k: f32) -> Self {
        vec2(self.x / k, self.y / k)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn from_min_size(min: Vec2, size: Vec2) -> Self {
        Rect {
            min,
            max: min + size,
        }
    }
    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }
    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }
    pub fn center(&self) -> Vec2 {
        (self.min + self.max) / 2.0
    }
    pub fn contains(&self, p: Vec2) -> bool {
        self.distance(p) == 0.0
    }
    /// 사각형 밖의 점까지의 거리. 안이면 0.
    pub fn distance(&self, p: Vec2) -> f32 {
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        dx.hypot(dy)
    }
    pub fn expand(&self, d: f32) -> Self {
        self.expand2(vec2(d, d))
    }
    pub fn expand2(&self, d: Vec2) -> Self {
        Rect {
            min: self.min - d,
            max: self.max + d,
        }
    }
    pub fn translate(&self, d: Vec2) -> Self {
        Rect {
            min: self.min + d,
            max: self.max + d,
        }
    }
    fn px(&self, scale: f32) -> Self {
        Rect {
            min: self.min * scale,
            max: self.max * scale,
        }
    }
    fn round(&self) -> Self {
        Rect {
            min: self.min.round(),
            max: self.max.round(),
        }
    }
}

/// 알파를 미리 곱한 sRGB 색.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Color32([u8; 4]);

impl Color32 {
    pub const WHITE: Self = Self::from_gray(255);
    pub const LIGHT_RED: Self = Self::from_rgb(255, 128, 128);
    pub const LIGHT_YELLOW: Self = Self::from_rgb(255, 255, 224);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }
    pub const fn from_gray(v: u8) -> Self {
        Self([v, v, v, 255])
    }
    pub const fn from_white_alpha(a: u8) -> Self {
        Self([a, a, a, a])
    }
    pub const fn from_black_alpha(a: u8) -> Self {
        Self([0, 0, 0, a])
    }
    pub fn gamma_multiply(self, k: f32) -> Self {
        Self(self.0.map(|c| (c as f32 * k + 0.5) as u8))
    }
    /// `cover`(0~255) 만큼만 덮어 `dst` 위에 얹는다.
    fn over(self, dst: u32, cover: u8) -> u32 {
        let mul = |a: u8, b: u8| (a as u32 * b as u32 + 127) / 255;
        let keep = 255 - mul(self.0[3], cover) as u8;
        let ch = |i: usize, shift: u32| {
            (mul(self.0[i], cover) + mul((dst >> shift) as u8, keep)).min(255) << shift
        };
        ch(0, 16) | ch(1, 8) | ch(2, 0)
    }
}

/// 덮는 정도만 담은 비트맵(글리프). 원점은 왼쪽 위.
pub struct Mask<'a> {
    pub w: usize,
    pub h: usize,
    pub data: &'a [u8],
}

impl Mask<'_> {
    fn at(&self, x: i32, y: i32) -> f32 {
        let inside = x >= 0 && y >= 0 && x < self.w as i32 && y < self.h as i32;
        if inside {
            self.data[y as usize * self.w + x as usize] as f32
        } else {
            0.0
        }
    }
    /// 픽셀 중심이 정수+0.5 인 좌표에서 이웃 넷을 섞어 읽는다.
    fn sample(&self, x: f32, y: f32) -> u8 {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let top = self.at(x0, y0) * (1.0 - fx) + self.at(x0 + 1, y0) * fx;
        let bottom = self.at(x0, y0 + 1) * (1.0 - fx) + self.at(x0 + 1, y0 + 1) * fx;
        (top * (1.0 - fy) + bottom * fy + 0.5) as u8
    }
}

/// 둥근 사각형을 칠하는 방법. 폭은 논리 좌표.
#[derive(Clone, Copy)]
pub enum Paint {
    Fill,
    /// 안쪽 테두리.
    Stroke(f32),
    /// 가장자리가 이 폭으로 흐려지는 그림자.
    Blur(f32),
}

pub struct Canvas<'a> {
    buf: &'a mut [u32],
    width: i32,
    height: i32,
    /// 그릴 수 있는 픽셀 범위 [x0, y0, x1, y1).
    clip: [i32; 4],
    /// 논리 좌표 1 이 차지하는 픽셀 수.
    pub scale: f32,
}

impl<'a> Canvas<'a> {
    /// `buf` 의 길이는 `width * height` 여야 한다.
    pub fn new(buf: &'a mut [u32], width: u32, height: u32, scale: f32) -> Self {
        assert_eq!(buf.len(), width as usize * height as usize);
        let (width, height) = (width as i32, height as i32);
        Canvas {
            buf,
            width,
            height,
            clip: [0, 0, width, height],
            scale,
        }
    }

    /// 화면 전체의 논리 크기.
    pub fn size(&self) -> Vec2 {
        vec2(self.width as f32, self.height as f32) / self.scale
    }

    /// `rect` 안에만 그리도록 하고 `f` 를 부른 뒤 되돌린다.
    pub fn clipped(&mut self, rect: Rect, f: impl FnOnce(&mut Self)) {
        let saved = self.clip;
        self.clip = self.bounds(rect.px(self.scale).round());
        f(self);
        self.clip = saved;
    }

    /// 픽셀 사각형을 덮는 정수 범위. 자르기 범위를 벗어나지 않는다.
    fn bounds(&self, r: Rect) -> [i32; 4] {
        let [x0, y0, x1, y1] = self.clip;
        [
            (r.min.x.floor() as i32).clamp(x0, x1),
            (r.min.y.floor() as i32).clamp(y0, y1),
            (r.max.x.ceil() as i32).clamp(x0, x1),
            (r.max.y.ceil() as i32).clamp(y0, y1),
        ]
    }

    fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u32] {
        let start = y as usize * self.width as usize;
        &mut self.buf[start + x0 as usize..start + x1.max(x0) as usize]
    }

    /// 각진 사각형. 모서리를 픽셀에 맞춘다.
    pub fn rect(&mut self, rect: Rect, color: Color32) {
        let px = rect.px(self.scale).round();
        self.px_rect(px, color);
    }

    fn px_rect(&mut self, px: Rect, color: Color32) {
        let [x0, y0, x1, y1] = self.bounds(px);
        let solid = color.over(0, 255);
        for y in y0..y1 {
            self.row(y, x0, x1).fill(solid);
        }
    }

    /// 각진 사각형의 안쪽 테두리. 반 픽셀에 걸친 변은 양쪽 모두 안으로 당긴다.
    pub fn rect_stroke(&mut self, rect: Rect, width: f32, color: Color32) {
        let mut r = rect.px(self.scale);
        r.min = r.min.round();
        r.max = vec2((r.max.x - 0.5).ceil(), (r.max.y - 0.5).ceil());
        let w = (width * self.scale).round().max(1.0);
        if r.width() <= 2.0 * w || r.height() <= 2.0 * w {
            return self.px_rect(r, color);
        }
        let side = |min: Vec2, max: Vec2| Rect { min, max };
        self.px_rect(side(r.min, vec2(r.max.x, r.min.y + w)), color);
        self.px_rect(side(vec2(r.min.x, r.max.y - w), r.max), color);
        self.px_rect(side(r.min, vec2(r.min.x + w, r.max.y)), color);
        self.px_rect(side(vec2(r.max.x - w, r.min.y), r.max), color);
    }

    /// 둥근 사각형. 가장자리까지의 거리로 덮는 정도를 정한다.
    pub fn round_rect(&mut self, rect: Rect, radius: f32, paint: Paint, color: Color32) {
        let s = self.scale;
        let r = rect.px(s).round();
        let (radius, soft) = match paint {
            Paint::Blur(b) => (radius * s + b * s / 2.0, (b * s).max(1.0)),
            _ => (radius * s, 1.0),
        };
        let half = vec2(r.width(), r.height()) / 2.0;
        let radius = radius.min(half.x).min(half.y);
        let c = r.center();
        let [x0, y0, x1, y1] = self.bounds(r.expand(soft / 2.0));
        for y in y0..y1 {
            let qy = (y as f32 + 0.5 - c.y).abs() - half.y + radius;
            for (i, dst) in self.row(y, x0, x1).iter_mut().enumerate() {
                let qx = ((x0 + i as i32) as f32 + 0.5 - c.x).abs() - half.x + radius;
                let outside = if qx > 0.0 && qy > 0.0 {
                    (qx * qx + qy * qy).sqrt()
                } else {
                    qx.max(qy)
                };
                let d = outside - radius;
                let mut cover = 0.5 - d / soft;
                if let Paint::Stroke(w) = paint {
                    cover = cover.min(d + (w * s).max(1.0) + 0.5);
                }
                if cover > 0.0 {
                    *dst = color.over(*dst, (cover.min(1.0) * 255.0 + 0.5) as u8);
                }
            }
        }
    }

    pub fn circle(&mut self, center: Vec2, radius: f32, color: Color32) {
        let (c, r) = (center * self.scale, radius * self.scale);
        let [x0, y0, x1, y1] = self.bounds(Rect { min: c, max: c }.expand(r + 1.0));
        for y in y0..y1 {
            for (i, dst) in self.row(y, x0, x1).iter_mut().enumerate() {
                let p = vec2((x0 + i as i32) as f32 + 0.5, y as f32 + 0.5);
                let cover = (r + 0.5 - (p - c).length()).clamp(0.0, 1.0);
                *dst = color.over(*dst, (cover * 255.0 + 0.5) as u8);
            }
        }
    }

    /// 다각형 안쪽을 짝홀 규칙으로 채운다(가장자리는 `closed_line` 이 덮는다).
    pub fn polygon(&mut self, points: &[Vec2], color: Color32) {
        let s = self.scale;
        let [cx0, cy0, cx1, cy1] = self.clip;
        let mut hits: Vec<(i32, f32)> = Vec::with_capacity(128);
        for (a, b) in edges(points) {
            let (a, b) = if a.y < b.y { (a, b) } else { (b, a) };
            let (a, b) = (a * s, b * s);
            let slope = (b.x - a.x) / (b.y - a.y);
            for y in ((a.y - 0.5).ceil() as i32).max(cy0)..((b.y - 0.5).ceil() as i32).min(cy1) {
                hits.push((y, a.x + (y as f32 + 0.5 - a.y) * slope));
            }
        }
        hits.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let solid = color.over(0, 255);
        for pair in hits.as_chunks::<2>().0 {
            let x0 = ((pair[0].1 - 0.5).ceil() as i32).clamp(cx0, cx1);
            let x1 = ((pair[1].1 - 0.5).ceil() as i32).clamp(cx0, cx1);
            self.row(pair[0].0, x0, x1).fill(solid);
        }
    }

    /// 닫힌 꺾은선. 이웃한 선분이 겹치는 픽셀은 한 번만 칠한다.
    pub fn closed_line(&mut self, points: &[Vec2], width: f32, color: Color32) {
        let s = self.scale;
        let w = width * s;
        let reach = (w + 1.0) / 2.0;
        // (행, 열, 덮은 정도)를 한 수로 묶어 정렬이 빠르다
        let mut hits: Vec<u64> = Vec::with_capacity(256);
        for (a, b) in edges(points) {
            let (a, b) = (a * s, b * s);
            let d = b - a;
            let len = d.length();
            if len == 0.0 {
                continue;
            }
            let per_len2 = 1.0 / (len * len);
            let area = Rect {
                min: vec2(a.x.min(b.x), a.y.min(b.y)),
                max: vec2(a.x.max(b.x), a.y.max(b.y)),
            };
            let [x0, y0, x1, y1] = self.bounds(area.expand(reach));
            for y in y0..y1 {
                let py = y as f32 + 0.5;
                // 이 줄에서 선에 닿을 만한 가로 범위만 본다
                let (mut from, mut to) = (x0, x1);
                if d.y.abs() > 0.01 * len {
                    let mid = a.x + (py - a.y) * d.x / d.y;
                    let half = (reach * len / d.y.abs()).min(1e6);
                    from = from.max((mid - half - 1.0) as i32);
                    to = to.min((mid + half + 1.0) as i32);
                }
                for x in from..to {
                    let p = vec2(x as f32 + 0.5, py) - a;
                    let t = ((p.x * d.x + p.y * d.y) * per_len2).clamp(0.0, 1.0);
                    let cover = (reach - (p - d * t).length()).min(1.0) * w.min(1.0);
                    if cover > 0.0 {
                        let cover = (cover * 255.0 + 0.5) as u64;
                        hits.push((y as u64) << 40 | (x as u64) << 8 | cover);
                    }
                }
            }
        }
        hits.sort_unstable();
        for (i, &hit) in hits.iter().enumerate() {
            // 같은 픽셀끼리 이웃하고 그중 가장 짙은 값이 마지막이다
            if hits.get(i + 1).is_none_or(|n| n >> 8 != hit >> 8) {
                let (y, x) = ((hit >> 40) as i32, (hit >> 8) as u32 as i32);
                let dst = &mut self.row(y, x, x + 1)[0];
                *dst = color.over(*dst, hit as u8);
            }
        }
    }

    /// 비트맵을 픽셀 좌표 (x, y) 에 그대로 찍는다.
    pub fn mask(&mut self, x: i32, y: i32, mask: &Mask, color: Color32) {
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x0, x1) = (x.max(cx0), (x + mask.w as i32).min(cx1));
        if x0 >= x1 {
            return;
        }
        for row in y.max(cy0)..(y + mask.h as i32).min(cy1) {
            let from = (row - y) as usize * mask.w + (x0 - x) as usize;
            for (dst, &cover) in self.row(row, x0, x1).iter_mut().zip(&mask.data[from..]) {
                if cover > 0 {
                    *dst = color.over(*dst, cover);
                }
            }
        }
    }

    /// 비트맵을 `origin`(픽셀 좌표)을 축으로 `angle` 만큼 돌려 찍는다. `at` 은 축에서 비트맵
    /// 왼쪽 위까지의 거리(돌리기 전).
    pub fn mask_rotated(
        &mut self,
        origin: Vec2,
        at: Vec2,
        angle: f32,
        mask: &Mask,
        color: Color32,
    ) {
        let (sin, cos) = angle.sin_cos();
        let (w, h) = (mask.w as f32, mask.h as f32);
        let turn = |p: Vec2| origin + vec2(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
        let corners = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(x, y)| turn(at + vec2(x, y)));
        let area = corners.iter().fold(
            Rect {
                min: corners[0],
                max: corners[0],
            },
            |r, p| Rect {
                min: vec2(r.min.x.min(p.x), r.min.y.min(p.y)),
                max: vec2(r.max.x.max(p.x), r.max.y.max(p.y)),
            },
        );
        let [x0, y0, x1, y1] = self.bounds(area);
        for y in y0..y1 {
            for (i, dst) in self.row(y, x0, x1).iter_mut().enumerate() {
                let p = vec2((x0 + i as i32) as f32 + 0.5, y as f32 + 0.5) - origin;
                let q = vec2(p.x * cos + p.y * sin, p.y * cos - p.x * sin) - at;
                let cover = mask.sample(q.x, q.y);
                if cover > 0 {
                    *dst = color.over(*dst, cover);
                }
            }
        }
    }
}

fn edges(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    let next = points.iter().cycle().skip(1);
    points.iter().copied().zip(next.copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color32 = Color32::from_rgb(255, 0, 0);

    fn draw(f: impl FnOnce(&mut Canvas)) -> Vec<u32> {
        let mut buf = vec![0u32; 100];
        f(&mut Canvas::new(&mut buf, 10, 10, 1.0));
        buf
    }

    #[test]
    fn shapes_outside_the_canvas_are_clipped() {
        let far = Rect::from_min_size(vec2(-50.0, -50.0), vec2(500.0, 500.0));
        let buf = draw(|c| {
            c.rect(far, RED);
            c.round_rect(far, 5.0, Paint::Blur(8.0), RED);
            c.circle(vec2(300.0, -20.0), 9.0, RED);
            c.polygon(&[far.min, vec2(450.0, -50.0), far.max], RED);
            c.closed_line(&[far.min, vec2(450.0, -50.0), far.max], 1.0, RED);
            let data = [255u8; 9];
            let mask = Mask {
                w: 3,
                h: 3,
                data: &data,
            };
            c.mask(-2, 9, &mask, RED);
            c.mask(40, 40, &mask, RED);
            c.mask_rotated(vec2(9.0, 9.0), vec2(0.0, 0.0), 0.7, &mask, RED);
        });
        assert!(buf.iter().all(|&p| p == 0xff0000));
    }

    #[test]
    fn polygon_with_hole_keeps_the_hole() {
        // 한 바퀴 도는 고리처럼 바깥 테두리와 안쪽 테두리를 이은 점 목록
        let ring = [
            (0.0, 0.0),
            (9.0, 0.0),
            (9.0, 9.0),
            (0.0, 9.0),
            (0.0, 0.0),
            (3.0, 3.0),
            (3.0, 6.0),
            (6.0, 6.0),
            (6.0, 3.0),
            (3.0, 3.0),
        ]
        .map(|(x, y)| vec2(x, y));
        let buf = draw(|c| c.polygon(&ring, RED));
        assert_eq!(buf.iter().filter(|&&p| p != 0).count(), 81 - 9);
        assert_eq!(buf[44], 0);
    }

    #[test]
    fn closed_line_blends_each_pixel_once() {
        // 같은 선분을 두 번 지나가도 한 번 칠한 색과 같다
        let once = draw(|c| c.closed_line(&[vec2(1.0, 1.0), vec2(8.0, 6.0)], 1.0, RED));
        let half =
            draw(|c| c.closed_line(&[vec2(1.0, 1.0), vec2(8.0, 6.0), vec2(1.0, 1.0)], 1.0, RED));
        assert_eq!(once, half);
    }

    #[test]
    fn half_cover_mixes_half() {
        assert_eq!(Color32::WHITE.over(0, 128), 0x808080);
        assert_eq!(Color32::WHITE.over(0x123456, 0), 0x123456);
        assert_eq!(Color32::from_black_alpha(255).over(0xffffff, 255), 0);
    }
}

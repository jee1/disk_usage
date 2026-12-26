//! 네이티브 GUI. treemap / rings 차트를 CPU 로 직접 그린다.
//!
//! 창과 입력은 winit, 픽셀 내보내기는 softbuffer, 글꼴 읽기는 skrifa 가 맡고 나머지(도형, 글자
//! 배치, 위젯)는 `gui/` 아래 모듈에 있다. 범용 GUI 라이브러리(egui)를 쓰던 때보다 실행 파일이
//! 작다. OpenGL 은 쓰지 않는다: Mesa 가 libLLVM 을 끌어와 빈 창이 87MB 였다.
//!
//! 스캔은 별도 스레드에서 돌고(`scan::scan`, rayon 풀 `SCAN_THREADS` 개), 창은 바로 뜬다.
//! 결과 트리는 `focus`(루트부터의 자식 인덱스 경로)로 드릴다운한다.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use crate::layout;
use crate::output::human_size;
use crate::scan::{self, Node, Options, ScanResult};

mod edit;
mod paint;
mod text;
mod ui;
mod window;

use edit::Edit;
use paint::{vec2, Color32, Rect, Vec2};
use text::{Family, Galley, Text};
use ui::{Id, Response, Ui, BODY, LINE, PANEL, ROW, TEXT};
use window::Waker;

const BG: Color32 = Color32::from_rgb(0x16, 0x16, 0x1a);
const MAX_RINGS: usize = 5;

const ID_TREEMAP: Id = 0;
const ID_RINGS: Id = 1;
const ID_UP: Id = 2;
const ID_SEARCH: Id = 3;
const ID_CHART: Id = 4;
const ID_PATH: Id = 5;
const ID_STAT: Id = 6;
const ID_UNREADABLE: Id = 7;
const ID_MESSAGE: Id = 8;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Treemap,
    Rings,
}

enum Load {
    Scanning(Receiver<std::io::Result<ScanResult>>),
    Ready(ScanResult),
    Failed(String),
}

struct App {
    root_path: PathBuf,
    load: Load,
    view: View,
    /// 루트에서 현재 보는 노드까지의 자식 인덱스 경로.
    focus: Vec<usize>,
    search: Edit,
}

pub fn run(path: PathBuf, opts: Options) -> Result<(), String> {
    let title = format!("{} — disk_usage", path.display());
    let text = Text::new(korean_font());
    window::run(title, (1000.0, 700.0), text, move |waker| {
        spawn_cancel_watcher(waker.clone());
        App {
            load: Load::Scanning(spawn_scan(path.clone(), opts, waker)),
            root_path: path,
            view: View::Treemap,
            focus: Vec::new(),
            search: Edit::default(),
        }
    })
}

/// 스캔을 별도 스레드에서 돌리고 끝나면 창을 깨운다.
fn spawn_scan(path: PathBuf, opts: Options, waker: Waker) -> Receiver<std::io::Result<ScanResult>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = rayon::ThreadPoolBuilder::new()
            .num_threads(crate::SCAN_THREADS)
            .stack_size(crate::SCAN_STACK_BYTES)
            .build()
            .map_err(std::io::Error::other)
            .and_then(|pool| pool.install(|| scan::scan(&path, &opts)));
        let _ = tx.send(result);
        waker.wake();
    });
    rx
}

/// 시그널(`CANCELLED`)이 오면 창을 깨워 닫게 한다.
fn spawn_cancel_watcher(waker: Waker) {
    std::thread::spawn(move || {
        while !crate::CANCELLED.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
        }
        waker.wake();
    });
}

/// 파일을 읽기 전용으로 mmap 한다. 쓰는 글리프 쪽 페이지만 상주하므로 글꼴 전체를 힙에
/// 읽어 들이는 것(한글 글꼴은 약 10MB)보다 메모리를 덜 쓴다. 매핑은 프로세스 끝까지 둔다.
fn map_file(path: &std::path::Path) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len())
        .ok()
        .filter(|&l| l > 0)?;
    // SAFETY: 길이는 방금 읽은 파일 크기이고 PROT_READ/MAP_PRIVATE 라 쓰기가 없다.
    // 글꼴 파일이 실행 중에 줄어들면 접근이 SIGBUS 가 될 수 있지만, 시스템 글꼴을 가정한다.
    unsafe {
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        );
        (ptr != libc::MAP_FAILED).then(|| std::slice::from_raw_parts(ptr as *const u8, len))
    }
}

/// 내장 글꼴에는 한글이 없다. fontconfig 가 고른 한글 글꼴을 뒤쪽 대체 글꼴로 쓴다.
fn korean_font() -> Option<&'static [u8]> {
    let bytes = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", ":lang=ko"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|p| map_file(std::path::Path::new(p.trim())));
    if bytes.is_none() {
        eprintln!("한글 글꼴을 찾지 못했습니다(fc-match). 한글 이름이 깨져 보일 수 있습니다");
    }
    bytes
}

fn node_at<'a>(root: &'a Node, path: &[usize]) -> &'a Node {
    path.iter().fold(root, |n, &i| &n.children[i])
}

/// `from` 아래에서 `target` 노드까지의 자식 인덱스 경로.
fn path_to(from: &Node, target: &Node, out: &mut Vec<usize>) -> bool {
    if std::ptr::eq(from, target) {
        return true;
    }
    for (i, c) in from.children.iter().enumerate() {
        out.push(i);
        if path_to(c, target, out) {
            return true;
        }
        out.pop();
    }
    false
}

/// `node` 아래에서 이름에 `q`(소문자)가 들어가는 가장 큰 노드의 경로.
fn find_largest(
    node: &Node,
    q: &str,
    stack: &mut Vec<usize>,
    best: &mut Option<(u64, Vec<usize>)>,
) {
    for (i, c) in node.children.iter().enumerate() {
        stack.push(i);
        if c.name.to_lowercase().contains(q) && best.as_ref().is_none_or(|(s, _)| c.size > *s) {
            *best = Some((c.size, stack.clone()));
        }
        find_largest(c, q, stack, best);
        stack.pop();
    }
}

/// 검색어에 맞는 가장 큰 노드를 보여 줄 focus. 항상 루트에서 찾는다.
/// 빈 검색어는 루트, 하위가 없는 노드가 걸리면 그 부모를 보여 준다.
fn search_focus(root: &Node, query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut best = None;
    find_largest(root, &q, &mut Vec::new(), &mut best);
    let mut path = best.map(|(_, p)| p).unwrap_or_default();
    if path
        .last()
        .is_some_and(|_| node_at(root, &path).children.is_empty())
    {
        path.pop();
    }
    path
}

fn hash_hue(s: &str) -> f32 {
    // 이름이 같으면 색이 같도록 UTF-16 코드 단위 기준 31 곱 해시 (이전 웹 화면과 같은 색)
    let h = s
        .encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32));
    (h % 360) as f32
}

fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to8 = |v: f32| ((v + m) * 255.0).round() as u8;
    Color32::from_rgb(to8(r), to8(g), to8(b))
}

fn truncate_label(name: &str, max: usize) -> String {
    if name.chars().count() > max {
        let head: String = name.chars().take(max - 1).collect();
        format!("{head}…")
    } else {
        name.to_string()
    }
}

fn stat_line(node: &Node) -> String {
    format!(
        "{}, 파일 {}개, 하위 디렉터리 {}개",
        human_size(node.size),
        node.file_count,
        node.dir_count
    )
}

impl App {
    fn poll_scan(&mut self) {
        let Load::Scanning(rx) = &self.load else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(result)) => self.load = Load::Ready(result),
            Ok(Err(e)) => self.load = Load::Failed(format!("{}: {e}", self.root_path.display())),
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.load = Load::Failed("스캔 스레드가 결과 없이 끝났습니다".into())
            }
        }
    }

    fn display_path(&self, root: &Node, idx_path: &[usize]) -> PathBuf {
        let mut p = self.root_path.clone();
        let mut n = root;
        for &i in idx_path {
            n = &n.children[i];
            p.push(&n.name);
        }
        p
    }

    fn go_up(&mut self) {
        self.focus.pop();
    }

    /// 위쪽 두 줄(버튼과 검색, 경로와 통계)을 그리고 아래에 남은 자리의 y 와 ↑ 버튼을 돌려준다.
    fn header(&mut self, ui: &mut Ui, root: &Node, unreadable: u64) -> (f32, Rect, Response) {
        const GAP: f32 = 8.0;
        const MARGIN: Vec2 = vec2(8.0, 2.0);
        let mut at = MARGIN;
        for (id, view, name) in [
            (ID_TREEMAP, View::Treemap, "treemap"),
            (ID_RINGS, View::Rings, "rings"),
        ] {
            let (rect, r) = ui.button(id, at, name, Some(self.view == view), true);
            if r.clicks > 0 {
                self.view = view;
            }
            at.x = rect.max.x + GAP;
        }
        let (up_rect, up) = ui.button(ID_UP, at, "↑", None, !self.focus.is_empty());
        if up.clicks > 0 {
            self.go_up();
        }
        at.x = up_rect.max.x + GAP;

        let height = (ui.text.row_height(Family::Proportional, BODY) + 4.0).max(ROW);
        let search = Rect::from_min_size(at, vec2(180.0, height));
        if ui.edit(ID_SEARCH, search, &mut self.search, "이름 검색") {
            self.focus = search_focus(root, &self.search.text);
        }

        let focus_node = node_at(root, &self.focus);
        let mut names = vec![root.name.as_str()];
        let mut n = root;
        for &i in &self.focus {
            n = &n.children[i];
            names.push(n.name.as_str());
        }
        let row = Rect::from_min_size(
            vec2(MARGIN.x, search.max.y + 3.0),
            vec2(ui.c.size().x - 2.0 * MARGIN.x, ROW),
        );
        let middle = |h: f32| row.center().y - h / 2.0;
        let mut right = row.max.x;
        let mut from_right = |ui: &mut Ui, id: Id, text: String, color: Color32| {
            let g = ui.layout(&text, BODY);
            ui.label(
                id,
                vec2(right - g.size.x, middle(g.size.y)),
                &text,
                &g,
                color,
            );
            right -= g.size.x + GAP;
        };
        from_right(ui, ID_STAT, stat_line(focus_node), TEXT);
        if unreadable > 0 {
            let text = format!("읽지 못한 항목 {unreadable}개");
            from_right(ui, ID_UNREADABLE, text, Color32::LIGHT_YELLOW);
        }
        let (path, g) = breadcrumb(ui.text, names, right - row.min.x);
        ui.label(ID_PATH, vec2(row.min.x, middle(g.size.y)), &path, &g, TEXT);

        let bottom = row.max.y + MARGIN.y;
        let line = Rect::from_min_size(vec2(0.0, bottom - 1.0), vec2(ui.c.size().x, 1.0));
        ui.c.rect(line, LINE);
        (bottom, up_rect, up)
    }

    /// 차트 영역을 그린다. 클릭과 우클릭도 여기서 처리한다.
    fn chart(&mut self, ui: &mut Ui, area: Rect, root: &Node) {
        let r = ui.interact(ID_CHART, area, true);
        ui.c.rect(area, BG);
        let focus_node = node_at(root, &self.focus);
        if focus_node.children.iter().all(|c| c.size == 0) {
            let text = format!(
                "하위 디렉터리가 없습니다 (직속 파일 {})",
                human_size(focus_node.self_size)
            );
            draw_centered(ui, area.center(), &text, 14.0, Color32::from_gray(0x99));
        }

        let hovered: Option<&Node> = match self.view {
            View::Treemap => draw_treemap(ui, area, focus_node, r.pointer),
            View::Rings => draw_rings(ui, area, focus_node, r.pointer),
        };

        if r.secondary {
            // 아래의 툴팁은 옮기기 전 위치를 기준으로 하므로 여기서 끝낸다
            self.go_up();
            return;
        }
        if r.clicks > 0 {
            if let Some(n) =
                hovered.filter(|n| !n.children.is_empty() && !std::ptr::eq(*n, focus_node))
            {
                let mut sub = Vec::new();
                if path_to(focus_node, n, &mut sub) {
                    self.focus.extend(sub);
                    return;
                }
            }
        }

        if let Some(n) = hovered {
            let mut sub = Vec::new();
            let full = if path_to(focus_node, n, &mut sub) {
                let mut all = self.focus.clone();
                all.extend(sub);
                self.display_path(root, &all)
            } else {
                self.root_path.clone()
            };
            ui.tooltip_at_pointer(ID_CHART, &r, &full.display().to_string(), &stat_line(n));
        }
    }
}

impl window::View for App {
    fn closing(&self) -> bool {
        crate::CANCELLED.load(Ordering::Relaxed)
    }

    fn frame(&mut self, ui: &mut Ui) -> bool {
        self.poll_scan();
        let before = (self.view, self.focus.clone());
        let screen = Rect::from_min_size(Vec2::default(), ui.c.size());
        ui.c.rect(screen, PANEL);

        // load 를 빌려 쓰는 동안 self 의 다른 필드를 바꾸므로 트리는 잠시 꺼낸다
        let load = std::mem::replace(&mut self.load, Load::Failed(String::new()));
        match &load {
            Load::Scanning(_) => {
                let text = format!("스캔 중… {}", self.root_path.display());
                message(ui, screen, &text, TEXT);
            }
            Load::Failed(msg) => message(ui, screen, msg, Color32::LIGHT_RED),
            Load::Ready(result) => {
                let (top, up_rect, up) = self.header(ui, &result.root, result.unreadable);
                let area = Rect {
                    min: vec2(0.0, top.min(screen.max.y)),
                    max: screen.max,
                };
                self.chart(ui, area, &result.root);
                // 차트 위로 걸치므로 차트보다 나중에 그린다
                ui.tooltip_below(ID_UP, &up, up_rect, "한 단계 위로 (우클릭도 동일)");
            }
        }
        self.load = load;
        before != (self.view, self.focus.clone())
    }
}

/// 경로를 한 줄로 잇는다. `room` 보다 길면 위쪽 이름부터 빼고, 이름 하나도 길면 뒤를 자른다.
fn breadcrumb(text: &mut Text, mut names: Vec<&str>, room: f32) -> (String, Galley) {
    let mut line = |s: &str| text.layout(s, Family::Monospace, BODY, f32::INFINITY);
    loop {
        let path = names.join(" / ").replace('\n', " ");
        let g = line(&path);
        if g.size.x <= room {
            return (path, g);
        }
        match names.len() {
            2 if names[0] != "…" => names[0] = "…",
            0..=2 => {
                let fits = g.stops.partition_point(|&x| x <= room - BODY);
                let path: String = path.chars().take(fits.saturating_sub(1)).collect();
                let path = path + "…";
                let g = line(&path);
                return (path, g);
            }
            _ => {
                names.remove(1);
                names[0] = "…";
            }
        }
    }
}

/// 화면 가운데에 줄을 나눠 놓는 글.
fn message(ui: &mut Ui, screen: Rect, text: &str, color: Color32) {
    let g = ui
        .text
        .layout(text, Family::Proportional, BODY, screen.width());
    ui.label(ID_MESSAGE, screen.center() - g.size / 2.0, text, &g, color);
}

fn draw_centered(ui: &mut Ui, at: Vec2, text: &str, size: f32, color: Color32) {
    let g = ui.layout(text, size);
    ui.draw(at - g.size / 2.0, &g, color);
}

fn draw_treemap<'a>(
    ui: &mut Ui,
    area: Rect,
    node: &'a Node,
    pointer: Option<Vec2>,
) -> Option<&'a Node> {
    let kids: Vec<&Node> = node.children.iter().filter(|c| c.size > 0).collect();
    let sizes: Vec<u64> = kids.iter().map(|c| c.size).collect();
    let rects = layout::squarify(
        &sizes,
        layout::Rect {
            x: area.min.x,
            y: area.min.y,
            w: area.width(),
            h: area.height(),
        },
    );
    let mut hovered = None;
    for (kid, r) in kids.iter().zip(&rects) {
        if r.w < 1.0 || r.h < 1.0 {
            continue;
        }
        let rect = Rect::from_min_size(vec2(r.x, r.y), vec2(r.w, r.h));
        ui.c.rect(rect, hsl(hash_hue(&kid.name), 0.55, 0.42));
        ui.c.rect_stroke(rect.expand(-0.5), 1.0, BG);
        if r.w > 46.0 && r.h > 18.0 {
            let name = ui.layout(&truncate_label(&kid.name, 18), 12.0);
            let size = (r.h > 34.0).then(|| ui.layout(&human_size(kid.size), 12.0));
            let text = &mut *ui.text;
            ui.c.clipped(rect, |c| {
                text.draw(c, rect.min + vec2(5.0, 3.0), &name, Color32::WHITE);
                if let Some(size) = size {
                    let faint = Color32::from_white_alpha(190);
                    text.draw(c, rect.min + vec2(5.0, 18.0), &size, faint);
                }
            });
        }
        if pointer.is_some_and(|p| rect.contains(p)) {
            hovered = Some(*kid);
        }
    }
    hovered
}

fn draw_rings<'a>(
    ui: &mut Ui,
    area: Rect,
    node: &'a Node,
    pointer: Option<Vec2>,
) -> Option<&'a Node> {
    let center = area.center();
    let max_r = area.width().min(area.height()) / 2.0 - 12.0;
    if max_r <= 0.0 {
        return None;
    }
    // 가운데 구멍(루트) 한 칸 + 고리 MAX_RINGS 칸
    let ring_w = max_r / (MAX_RINGS + 1) as f32;
    let mut hovered = None;

    for (arc, n) in layout::ring_layout(node, MAX_RINGS) {
        let r0 = (arc.ring + 1) as f32 * ring_w;
        let r1 = (r0 + ring_w - 2.0).min(max_r);
        // 호 길이가 1px 도 안 되는 조각은 보이지 않으니 그리지 않는다
        if (arc.a1 - arc.a0) * r1 < 1.0 {
            continue;
        }
        let color = hsl(hash_hue(&n.name), 0.55, 0.48 - (arc.ring + 1) as f32 * 0.05);
        let outline = segment_outline(center, r0, r1, arc.a0, arc.a1);
        ui.c.polygon(&outline, color);
        ui.c.closed_line(&outline, 1.0, BG);

        let mid_a = (arc.a0 + arc.a1) / 2.0;
        let mid_r = (r0 + r1) / 2.0;
        if (arc.a1 - arc.a0) * mid_r > 40.0 && r1 - r0 > 14.0 {
            let mut rot = mid_a;
            if rot > std::f32::consts::FRAC_PI_2 && rot < std::f32::consts::PI * 1.5 {
                rot += std::f32::consts::PI;
            }
            let galley = ui.layout(&truncate_label(&n.name, 14), 11.0);
            let mid = center + Vec2::angled(mid_a) * mid_r;
            let half = galley.size / 2.0;
            let (sin, cos) = rot.sin_cos();
            let offset = vec2(-half.x * cos + half.y * sin, -half.x * sin - half.y * cos);
            ui.text
                .draw_rotated(&mut ui.c, mid + offset, rot, &galley, Color32::WHITE);
        }

        if let Some(p) = pointer {
            let d = p - center;
            let mut a = d.y.atan2(d.x);
            if a < 0.0 {
                a += std::f32::consts::TAU;
            }
            if d.length() >= r0 && d.length() <= r1 && layout::arc_hit(&arc, a) {
                hovered = Some(n);
            }
        }
    }

    ui.c.circle(center, ring_w - 4.0, BG);
    let (size, name) = (human_size(node.size), truncate_label(&node.name, 16));
    let gray = Color32::from_gray;
    draw_centered(ui, center - vec2(0.0, 7.0), &size, 13.0, gray(0xee));
    draw_centered(ui, center + vec2(0.0, 9.0), &name, 10.0, gray(0x99));

    if hovered.is_none() {
        if let Some(p) = pointer {
            if (p - center).length() < ring_w - 4.0 {
                hovered = Some(node);
            }
        }
    }
    hovered
}

/// 부채꼴 띠 하나의 외곽선 점 목록: 바깥 호를 따라갔다가 안쪽 호로 돌아온다.
fn segment_outline(center: Vec2, r0: f32, r1: f32, a0: f32, a1: f32) -> Vec<Vec2> {
    let steps = (((a1 - a0) / 0.05).ceil() as usize).max(1);
    let dir = |i: usize| Vec2::angled(a0 + (a1 - a0) * i as f32 / steps as f32);
    let outer = (0..=steps).map(|i| center + dir(i) * r1);
    let inner = (0..=steps).rev().map(|i| center + dir(i) * r0);
    outer.chain(inner).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(name: &str, size: u64, children: Vec<Node>) -> Node {
        Node {
            name: name.into(),
            size,
            self_size: 0,
            file_count: 0,
            dir_count: 0,
            children,
        }
    }

    fn tree() -> Node {
        n(
            "r",
            10,
            vec![
                n("Big", 6, vec![n("big-leaf", 5, vec![])]),
                n("other", 4, vec![n("BIG-small", 1, vec![])]),
            ],
        )
    }

    #[test]
    fn search_picks_largest_case_insensitive_match() {
        let t = tree();
        let mut best = None;
        find_largest(&t, "big", &mut Vec::new(), &mut best);
        assert_eq!(best.map(|(_, p)| p), Some(vec![0]));
    }

    #[test]
    fn search_starts_from_root_and_stops_above_leaves() {
        let t = tree();
        assert_eq!(search_focus(&t, ""), Vec::<usize>::new());
        // "big-leaf" 는 하위가 없는 노드라 그 부모(Big)를 보여 준다
        assert_eq!(search_focus(&t, "big-leaf"), vec![0]);
        assert_eq!(search_focus(&t, "nothing"), Vec::<usize>::new());
    }

    #[test]
    fn path_to_roundtrips_with_node_at() {
        let t = tree();
        let target = &t.children[1].children[0];
        let mut p = Vec::new();
        assert!(path_to(&t, target, &mut p));
        assert_eq!(p, vec![1, 0]);
        assert!(std::ptr::eq(node_at(&t, &p), target));
    }

    #[test]
    fn hue_is_stable_and_in_range() {
        assert_eq!(hash_hue("lib"), hash_hue("lib"));
        assert!(hash_hue("한글 이름") < 360.0);
    }

    #[test]
    fn hsl_primary_colors() {
        assert_eq!(hsl(0.0, 1.0, 0.5), Color32::from_rgb(255, 0, 0));
        assert_eq!(hsl(120.0, 1.0, 0.5), Color32::from_rgb(0, 255, 0));
    }

    #[test]
    fn long_labels_are_truncated_by_chars() {
        assert_eq!(truncate_label("abcdef", 4), "abc…");
        assert_eq!(truncate_label("가나다", 4), "가나다");
    }

    /// 창 없이 한 프레임을 그린다.
    fn frame(app: &mut App, text: &mut Text, state: &mut ui::State) {
        let mut pixels = vec![0; 400 * 300];
        let canvas = paint::Canvas::new(&mut pixels, 400, 300, 1.0);
        window::View::frame(app, &mut Ui::new(canvas, text, state));
        state.end_frame();
    }

    #[test]
    fn right_click_goes_up_and_left_click_goes_down() {
        let root = n(
            "r",
            9,
            vec![
                n(
                    "a",
                    5,
                    vec![
                        n("a0", 1, vec![]),
                        n(
                            "a1",
                            4,
                            vec![n("y", 0, vec![]), n("z", 0, vec![]), n("x", 4, vec![])],
                        ),
                    ],
                ),
                n("b", 4, vec![]),
            ],
        );
        let mut app = App {
            root_path: "/r".into(),
            load: Load::Ready(ScanResult {
                root,
                cancelled: false,
                unreadable: 0,
            }),
            view: View::Treemap,
            focus: vec![0, 1],
            search: Edit::default(),
        };
        let (mut text, mut state) = (Text::new(None), ui::State::new());
        frame(&mut app, &mut text, &mut state);
        state.pointer_moved(Some(vec2(100.0, 200.0)));
        for (button, focus) in [
            (ui::Button::Secondary, vec![0]),
            (ui::Button::Secondary, vec![]),
            (ui::Button::Secondary, vec![]),
            (ui::Button::Primary, vec![0]),
        ] {
            state.button(button, true);
            state.button(button, false);
            frame(&mut app, &mut text, &mut state);
            assert_eq!(app.focus, focus);
        }
    }

    #[test]
    fn breadcrumb_fits_the_room() {
        let mut text = Text::new(None);
        let names = vec!["root-name", "middle-name", "last-name"];
        let mut path = |room| {
            let (path, g) = breadcrumb(&mut text, names.clone(), room);
            assert!(g.size.x <= room);
            path
        };
        assert_eq!(path(1000.0), "root-name / middle-name / last-name");
        assert_eq!(path(120.0), "… / last-name");
        let cut = path(80.0);
        assert!(cut.starts_with("… / last") && cut.ends_with('…'), "{cut}");
        assert_eq!(path(15.0), "…");
    }

    #[test]
    fn quick_drag_and_shortcut_in_one_frame() {
        let mut app = App {
            root_path: "/r".into(),
            load: Load::Ready(ScanResult {
                root: tree(),
                cancelled: false,
                unreadable: 0,
            }),
            view: View::Treemap,
            focus: Vec::new(),
            search: Edit::default(),
        };
        let (mut text, mut state) = (Text::new(None), ui::State::new());
        app.search.insert("abc");
        frame(&mut app, &mut text, &mut state);
        // 입력창 왼쪽 끝에서 눌러 오른쪽으로 끌고 ctrl+X 까지 한 프레임 안에 한다
        let y = 12.0;
        let start = (100..400).find(|&x| {
            state.pointer_moved(Some(vec2(x as f32, y)));
            frame(&mut app, &mut text, &mut state);
            state.text_cursor
        });
        let x = start.expect("입력창") as f32;
        state.pointer_moved(Some(vec2(x, y)));
        state.button(ui::Button::Primary, true);
        state.pointer_moved(Some(vec2(x + 100.0, y)));
        state.button(ui::Button::Primary, false);
        let ctrl = edit::Mods {
            ctrl: true,
            ..Default::default()
        };
        state.event(ui::Event::Edit(edit::Key::X, ctrl));
        frame(&mut app, &mut text, &mut state);
        assert_eq!(
            (app.search.text.as_str(), state.clipboard.as_str()),
            ("", "abc")
        );
    }
}

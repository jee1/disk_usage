//! 네이티브 GUI (egui + CPU 소프트웨어 렌더링). treemap / rings 차트를 그린다.
//!
//! OpenGL 경로(eframe/glow)는 Mesa 가 libLLVM 을 끌어와 빈 창이 87MB 였다.
//! `egui_software_backend` 는 GL 없이 CPU 로 그려 빈 창이 약 17MB 다.
//!
//! 스캔은 별도 스레드에서 돌고(`scan::scan`, rayon 풀 `SCAN_THREADS` 개), 창은 바로 뜬다.
//! 결과 트리는 `focus`(루트부터의 자식 인덱스 경로)로 드릴다운한다.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use egui::{
    self, epaint::TextShape, Align2, Color32, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Vec2,
};

use egui_software_backend::{SoftwareBackend, SoftwareBackendAppConfiguration};

use crate::layout;
use crate::output::human_size;
use crate::scan::{self, Node, Options, ScanResult};

const BG: Color32 = Color32::from_rgb(0x16, 0x16, 0x1a);
const MAX_RINGS: usize = 5;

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
    search: String,
}

pub fn run(path: PathBuf, opts: Options) -> Result<(), String> {
    let settings = SoftwareBackendAppConfiguration::new()
        .inner_size(Some(egui::vec2(1000.0, 700.0)))
        .title(Some(format!("{} — disk_usage", path.display())))
        // 래스터 캐시를 끄면 상주 메모리가 6~10MB 줄고, 1000x700 rings 한 프레임이 약 1.4ms 다
        .caching(false);
    // 팩토리가 FnMut 라 한 번만 쓰는 값은 Option 으로 꺼낸다
    let mut init = Some((path, opts));
    egui_software_backend::run_app_with_software_backend(settings, move |ctx| {
        let (root_path, opts) = init.take().expect("앱 팩토리는 한 번만 불린다");
        install_korean_font(&ctx);
        ctx.set_visuals(egui::Visuals::dark());
        spawn_cancel_watcher(ctx.clone());
        App {
            load: Load::Scanning(spawn_scan(root_path.clone(), opts, ctx)),
            root_path,
            view: View::Treemap,
            focus: Vec::new(),
            search: String::new(),
        }
    })
    .map_err(|e| e.to_string())
}

/// 스캔을 별도 스레드에서 돌리고 끝나면 창을 깨운다.
fn spawn_scan(
    path: PathBuf,
    opts: Options,
    ctx: egui::Context,
) -> Receiver<std::io::Result<ScanResult>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = rayon::ThreadPoolBuilder::new()
            .num_threads(crate::SCAN_THREADS)
            .stack_size(crate::SCAN_STACK_BYTES)
            .build()
            .map_err(std::io::Error::other)
            .and_then(|pool| pool.install(|| scan::scan(&path, &opts)));
        let _ = tx.send(result);
        ctx.request_repaint();
    });
    rx
}

/// 시그널(`CANCELLED`)이 오면 창을 깨워 닫게 한다.
/// `request_repaint_after` 는 이 백엔드에서 지연을 무시하고 바로 다시 그려 CPU 를 계속 쓴다.
fn spawn_cancel_watcher(ctx: egui::Context) {
    std::thread::spawn(move || {
        while !crate::CANCELLED.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
        }
        ctx.request_repaint();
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

/// egui 기본 글꼴에는 한글이 없다. fontconfig 가 고른 한글 글꼴을 뒤쪽 대체 글꼴로 붙인다.
fn install_korean_font(ctx: &egui::Context) {
    let bytes = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", ":lang=ko"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|p| map_file(std::path::Path::new(p.trim())));
    let Some(bytes) = bytes else {
        eprintln!("한글 글꼴을 찾지 못했습니다(fc-match). 한글 이름이 깨져 보일 수 있습니다");
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "ko".into(),
        std::sync::Arc::new(egui::FontData::from_static(bytes)),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.push("ko".into());
        }
    }
    ctx.set_fonts(fonts);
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

    fn header(&mut self, ui: &mut egui::Ui, root: &Node, unreadable: u64) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view, View::Treemap, "treemap");
            ui.selectable_value(&mut self.view, View::Rings, "rings");
            if ui
                .add_enabled(!self.focus.is_empty(), egui::Button::new("↑"))
                .on_hover_text("한 단계 위로 (우클릭도 동일)")
                .clicked()
            {
                self.go_up();
            }
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("이름 검색")
                    .desired_width(180.0),
            );
            if resp.changed() {
                self.focus = search_focus(root, &self.search);
            }
        });
        let focus_node = node_at(root, &self.focus);
        let mut names = vec![root.name.as_str()];
        let mut n = root;
        for &i in &self.focus {
            n = &n.children[i];
            names.push(n.name.as_str());
        }
        ui.horizontal(|ui| {
            ui.monospace(names.join(" / "));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(stat_line(focus_node));
                if unreadable > 0 {
                    ui.colored_label(
                        Color32::LIGHT_YELLOW,
                        format!("읽지 못한 항목 {unreadable}개"),
                    );
                }
            });
        });
    }

    /// 차트 영역을 그리고 마우스 아래 노드를 돌려준다. 클릭과 우클릭도 여기서 처리한다.
    fn chart(&mut self, ui: &mut egui::Ui, root: &Node) {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click());
        let rect = response.rect;
        painter.rect_filled(rect, 0.0, BG);
        let focus_node = node_at(root, &self.focus);
        let pointer = response.hover_pos();
        if focus_node.children.iter().all(|c| c.size == 0) {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                format!(
                    "하위 디렉터리가 없습니다 (직속 파일 {})",
                    human_size(focus_node.self_size)
                ),
                FontId::proportional(14.0),
                Color32::from_gray(0x99),
            );
        }

        let hovered: Option<&Node> = match self.view {
            View::Treemap => draw_treemap(&painter, rect, focus_node, pointer),
            View::Rings => draw_rings(&painter, rect, focus_node, pointer),
        };

        if response.secondary_clicked() {
            self.go_up();
        } else if response.clicked() {
            if let Some(n) =
                hovered.filter(|n| !n.children.is_empty() && !std::ptr::eq(*n, focus_node))
            {
                let mut sub = Vec::new();
                if path_to(focus_node, n, &mut sub) {
                    self.focus.extend(sub);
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
            response.on_hover_ui_at_pointer(|ui| {
                ui.strong(full.display().to_string());
                ui.label(stat_line(n));
            });
        }
    }
}

impl egui_software_backend::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut SoftwareBackend) {
        if crate::CANCELLED.load(Ordering::Relaxed) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.poll_scan();

        // load 를 빌려 쓰는 동안 self 의 다른 필드를 바꾸므로 트리는 잠시 꺼낸다
        let load = std::mem::replace(&mut self.load, Load::Failed(String::new()));
        match &load {
            Load::Scanning(_) => {
                ui.centered_and_justified(|ui| {
                    ui.label(format!("스캔 중… {}", self.root_path.display()));
                });
            }
            Load::Failed(msg) => {
                ui.centered_and_justified(|ui| {
                    ui.colored_label(Color32::LIGHT_RED, msg);
                });
            }
            Load::Ready(result) => {
                egui::Panel::top("header")
                    .show_inside(ui, |ui| self.header(ui, &result.root, result.unreadable));
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| self.chart(ui, &result.root));
            }
        }
        self.load = load;
    }
}

fn stroke_bg() -> Stroke {
    Stroke::new(1.0_f32, BG)
}

fn draw_treemap<'a>(
    painter: &egui::Painter,
    area: Rect,
    node: &'a Node,
    pointer: Option<Pos2>,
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
        let rect = Rect::from_min_size(Pos2::new(r.x, r.y), Vec2::new(r.w, r.h));
        painter.rect_filled(rect, 0.0, hsl(hash_hue(&kid.name), 0.55, 0.42));
        painter.rect_stroke(rect.shrink(0.5), 0.0, stroke_bg(), egui::StrokeKind::Inside);
        if r.w > 46.0 && r.h > 18.0 {
            let clip = painter.with_clip_rect(rect);
            clip.text(
                rect.min + Vec2::new(5.0, 3.0),
                Align2::LEFT_TOP,
                truncate_label(&kid.name, 18),
                FontId::proportional(12.0),
                Color32::WHITE,
            );
            if r.h > 34.0 {
                clip.text(
                    rect.min + Vec2::new(5.0, 18.0),
                    Align2::LEFT_TOP,
                    human_size(kid.size),
                    FontId::proportional(12.0),
                    Color32::from_white_alpha(190),
                );
            }
        }
        if pointer.is_some_and(|p| rect.contains(p)) {
            hovered = Some(*kid);
        }
    }
    hovered
}

fn draw_rings<'a>(
    painter: &egui::Painter,
    area: Rect,
    node: &'a Node,
    pointer: Option<Pos2>,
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
        // 호 길이가 1px 도 안 되는 조각은 보이지 않으니 메쉬를 만들지 않는다
        if (arc.a1 - arc.a0) * r1 < 1.0 {
            continue;
        }
        let color = hsl(hash_hue(&n.name), 0.55, 0.48 - (arc.ring + 1) as f32 * 0.05);
        let outline = paint_segment(painter, center, r0, r1, arc.a0, arc.a1, color);
        painter.add(Shape::closed_line(outline, stroke_bg()));

        let mid_a = (arc.a0 + arc.a1) / 2.0;
        let mid_r = (r0 + r1) / 2.0;
        if (arc.a1 - arc.a0) * mid_r > 40.0 && r1 - r0 > 14.0 {
            let mut rot = mid_a;
            if rot > std::f32::consts::FRAC_PI_2 && rot < std::f32::consts::PI * 1.5 {
                rot += std::f32::consts::PI;
            }
            let galley = painter.layout_no_wrap(
                truncate_label(&n.name, 14),
                FontId::proportional(11.0),
                Color32::WHITE,
            );
            let mid = center + Vec2::angled(mid_a) * mid_r;
            let half = galley.size() / 2.0;
            let (sin, cos) = rot.sin_cos();
            let offset = Vec2::new(-half.x * cos + half.y * sin, -half.x * sin - half.y * cos);
            painter.add(TextShape::new(mid + offset, galley, Color32::WHITE).with_angle(rot));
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

    painter.circle_filled(center, ring_w - 4.0, BG);
    painter.text(
        center - Vec2::new(0.0, 7.0),
        Align2::CENTER_CENTER,
        human_size(node.size),
        FontId::proportional(13.0),
        Color32::from_gray(0xee),
    );
    painter.text(
        center + Vec2::new(0.0, 9.0),
        Align2::CENTER_CENTER,
        truncate_label(&node.name, 16),
        FontId::proportional(10.0),
        Color32::from_gray(0x99),
    );

    if hovered.is_none() {
        if let Some(p) = pointer {
            if (p - center).length() < ring_w - 4.0 {
                hovered = Some(node);
            }
        }
    }
    hovered
}

/// 부채꼴 띠 하나를 삼각형 메쉬로 채우고 외곽선 점 목록을 돌려준다.
/// egui 의 convex 채우기는 호가 180도를 넘는 띠에서 깨지므로 직접 삼각형을 만든다.
fn paint_segment(
    painter: &egui::Painter,
    center: Pos2,
    r0: f32,
    r1: f32,
    a0: f32,
    a1: f32,
    color: Color32,
) -> Vec<Pos2> {
    let steps = (((a1 - a0) / 0.05).ceil() as usize).max(1);
    let mut mesh = Mesh::default();
    let mut outer = Vec::with_capacity(steps + 1);
    let mut inner = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = a0 + (a1 - a0) * i as f32 / steps as f32;
        let dir = Vec2::angled(a);
        outer.push(center + dir * r1);
        inner.push(center + dir * r0);
    }
    for i in 0..=steps {
        mesh.colored_vertex(outer[i], color);
        mesh.colored_vertex(inner[i], color);
    }
    for i in 0..steps as u32 {
        let o = i * 2;
        mesh.add_triangle(o, o + 1, o + 2);
        mesh.add_triangle(o + 1, o + 3, o + 2);
    }
    painter.add(Shape::mesh(mesh));
    outer.extend(inner.into_iter().rev());
    outer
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
}

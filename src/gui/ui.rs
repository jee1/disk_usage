//! 위젯과 입력 상태. 매 프레임 위젯을 그리면서 자리를 적어 두고, 다음 프레임의 마우스와
//! 키보드 입력을 그 자리로 나눠 준다.

use std::time::{Duration, Instant};

use super::edit::{Edit, Key, Mods};
use super::paint::{vec2, Canvas, Color32, Paint, Rect, Vec2};
use super::text::{Family, Galley, Text};

pub const BODY: f32 = 13.0;
pub const TEXT: Color32 = Color32::from_gray(140);
pub const PANEL: Color32 = Color32::from_gray(27);
pub const LINE: Color32 = Color32::from_gray(60);
const SELECTED: Color32 = Color32::from_rgb(0, 92, 128);
const SELECTED_TEXT: Color32 = Color32::from_rgb(192, 222, 255);
const HOVER_LINE: Color32 = Color32::from_gray(150);

/// 버튼과 입력 줄의 최소 높이.
pub const ROW: f32 = 18.0;
const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
/// 툴팁이 사라진 뒤 이 안에 다른 위젯에 닿으면 기다리지 않고 바로 보인다.
const TOOLTIP_GRACE: Duration = Duration::from_millis(200);
const BLINK: Duration = Duration::from_millis(500);
const CLICK_TIME: Duration = Duration::from_millis(800);
const MULTI_CLICK_TIME: Duration = Duration::from_millis(300);
const CLICK_DISTANCE: f32 = 6.0;
/// 위젯에서 이만큼 벗어난 곳까지 가장 가까운 위젯으로 친다.
const REACH: f32 = 5.0;

pub type Id = u8;

pub enum Event {
    /// 편집 글쇠와 그때 눌려 있던 보조 글쇠.
    Edit(Key, Mods),
    Text(String),
    /// 입력기가 조합 중인 글자.
    Preedit(String),
    Commit(String),
    Tab,
    Enter,
    Escape,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Button {
    Primary = 0,
    Secondary = 1,
}

/// 누른 버튼 하나. 뗄 때 같은 위젯 위이고 거의 움직이지 않았으면 클릭이다.
#[derive(Clone, Copy)]
struct Press {
    id: Option<Id>,
    at: Vec2,
    time: Instant,
    moved: bool,
}

#[derive(Clone, Copy)]
struct Click {
    id: Id,
    at: Vec2,
    button: Button,
    /// 이어서 누른 횟수(1~3).
    count: u8,
}

struct Hit {
    id: Id,
    rect: Rect,
    focusable: bool,
}

/// 프레임 사이에 남는 상태.
pub struct State {
    pub pointer: Option<Vec2>,
    pub mods: Mods,
    /// 창이 키보드 포커스를 가졌는지.
    pub window_focused: bool,
    pub zoom: f32,
    /// 앱 안에서만 쓰는 클립보드.
    pub clipboard: String,
    pub focus: Option<Id>,
    /// 다시 그려야 하는 시각(툴팁, 커서 깜박임).
    pub wake: Option<Instant>,
    /// 마우스 모양을 글자 선택용으로 바꿀지.
    pub text_cursor: bool,
    /// 입력창에 포커스가 있을 때 커서 자리. 입력기 창을 여기에 띄운다.
    pub ime: Option<Rect>,
    events: Vec<Event>,
    hits: Vec<Hit>,
    presses: [Option<Press>; 2],
    /// 이번 프레임에 새로 눌린 위젯과 누른 자리.
    pressed: Option<(Id, Vec2)>,
    /// 이번 프레임이 마우스 아래로 본 위젯.
    hover: Option<Id>,
    click: Option<Click>,
    last_click: Option<(Instant, Vec2, u8)>,
    last_move: Instant,
    tooltip: Option<Id>,
    tooltip_seen: Option<Instant>,
    /// 커서 깜박임의 기준 시각.
    blink: Instant,
    edit_scroll: f32,
    /// 글자를 선택한 라벨과 (시작, 끝).
    label: Option<(Id, usize, usize)>,
}

impl State {
    pub fn new() -> Self {
        let now = Instant::now();
        State {
            pointer: None,
            mods: Mods::default(),
            window_focused: true,
            zoom: 1.0,
            clipboard: String::new(),
            focus: None,
            wake: None,
            text_cursor: false,
            ime: None,
            events: Vec::new(),
            hits: Vec::new(),
            presses: [None; 2],
            pressed: None,
            hover: None,
            click: None,
            last_click: None,
            last_move: now,
            tooltip: None,
            tooltip_seen: None,
            blink: now,
            edit_scroll: 0.0,
            label: None,
        }
    }

    /// 그 자리의 위젯. 겹치지 않으므로 가장 가까운 하나를 고른다.
    fn pick(&self, p: Vec2) -> Option<Id> {
        self.hits
            .iter()
            .map(|h| (h.rect.distance(p), h.id))
            .filter(|h| h.0 <= REACH)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|h| h.1)
    }

    pub fn pointer_moved(&mut self, to: Option<Vec2>) {
        self.pointer = to;
        self.last_move = Instant::now();
        for press in self.presses.iter_mut().flatten() {
            press.moved |= to.is_none_or(|p| (p - press.at).length() > CLICK_DISTANCE);
        }
    }

    pub fn button(&mut self, button: Button, down: bool) {
        let Some(at) = self.pointer else {
            self.presses[button as usize] = None;
            return;
        };
        let id = self.pick(at);
        let time = Instant::now();
        if down {
            self.presses[button as usize] = Some(Press {
                id,
                at,
                time,
                moved: false,
            });
            if button == Button::Primary {
                self.pressed = id.map(|id| (id, at));
            }
            if self.focus != id {
                self.focus = None;
            }
            self.label = None;
            return;
        }
        let Some(press) = self.presses[button as usize].take() else {
            return;
        };
        if press.moved || time - press.time > CLICK_TIME {
            return;
        }
        let count = match self.last_click {
            Some((t, p, n))
                if time - t < MULTI_CLICK_TIME && (p - at).length() < CLICK_DISTANCE =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((time, at, count));
        if let Some(id) = id.filter(|_| id == press.id) {
            self.click = Some(Click {
                id,
                at,
                button,
                count,
            });
        }
    }

    pub fn event(&mut self, e: Event) {
        match e {
            Event::Tab => self.move_focus(),
            Event::Escape => self.focus = None,
            e => self.events.push(e),
        }
    }

    /// 아직 그리지 않은 입력이 있는지. 포커스를 옮기는 입력은 이것을 먼저 처리한 뒤 넣는다.
    pub fn pending(&self) -> bool {
        !self.events.is_empty() || self.pressed.is_some() || self.click.is_some()
    }

    fn move_focus(&mut self) {
        let order: Vec<Id> = self
            .hits
            .iter()
            .filter(|h| h.focusable)
            .map(|h| h.id)
            .collect();
        let n = order.len();
        let now = order.iter().position(|&id| Some(id) == self.focus);
        let next = match (now, self.mods.shift) {
            (None, false) => 0,
            (None, true) => n.saturating_sub(1),
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.focus = order.get(next).copied();
        self.blink = Instant::now();
    }

    /// 한 번 그린 뒤, 그 프레임이 처리한 입력을 비운다. 위젯이 옮겨져 마우스 아래 위젯이
    /// 달라졌으면 true(다시 그려야 한다).
    pub fn end_frame(&mut self) -> bool {
        self.events.clear();
        self.pressed = None;
        self.click = None;
        self.pointer.and_then(|p| self.pick(p)) != self.hover
    }

    /// 이번 프레임에 이 위젯을 새로 눌렀으면 누른 자리.
    fn pressed_at(&self, id: Id) -> Option<Vec2> {
        self.pressed.filter(|p| p.0 == id).map(|p| p.1)
    }

    fn wake_at(&mut self, t: Instant) {
        self.wake = Some(self.wake.map_or(t, |w| w.min(t)));
    }
}

#[derive(Clone, Copy, Default)]
pub struct Response {
    pub hovered: bool,
    pub held: bool,
    pub focused: bool,
    /// 왼쪽 클릭 횟수(1~3). 키보드로 누른 것은 1.
    pub clicks: u8,
    pub secondary: bool,
    /// 클릭한 자리, 없으면 위젯 위의 마우스 자리.
    pub pointer: Option<Vec2>,
}

pub struct Ui<'a> {
    pub c: Canvas<'a>,
    pub text: &'a mut Text,
    pub state: &'a mut State,
}

impl<'a> Ui<'a> {
    pub fn new(c: Canvas<'a>, text: &'a mut Text, state: &'a mut State) -> Self {
        state.hover = state.pointer.and_then(|p| state.pick(p));
        state.hits.clear();
        state.wake = None;
        state.text_cursor = false;
        state.ime = None;
        Ui { c, text, state }
    }

    pub fn interact(&mut self, id: Id, rect: Rect, focusable: bool) -> Response {
        let s = &mut *self.state;
        s.hits.push(Hit {
            id,
            rect,
            focusable,
        });
        let down = s.presses[0].or(s.presses[1]);
        let hovered = s.hover == Some(id) && down.is_none_or(|p| p.id == Some(id));
        let click = s.click.filter(|c| c.id == id);
        let primary = click.filter(|c| c.button == Button::Primary);
        let focused = focusable && s.focus == Some(id);
        let by_key = focused
            && s.events.iter().any(|e| match e {
                Event::Enter => true,
                Event::Text(t) => t == " ",
                _ => false,
            });
        Response {
            hovered,
            // 한 프레임 안에 눌렀다 뗀 것도 누른 것으로 친다
            held: s.pressed_at(id).is_some() || s.presses[0].is_some_and(|p| p.id == Some(id)),
            focused,
            clicks: primary.map_or(by_key as u8, |c| c.count),
            secondary: click.is_some_and(|c| c.button == Button::Secondary),
            pointer: click
                .map(|c| c.at)
                .or(s.pointer.filter(|&p| hovered && rect.contains(p))),
        }
    }

    pub fn layout(&mut self, text: &str, size: f32) -> Galley {
        self.text
            .layout(text, Family::Proportional, size, f32::INFINITY)
    }

    pub fn draw(&mut self, pos: Vec2, g: &Galley, color: Color32) {
        self.text.draw(&mut self.c, pos, g, color);
    }

    /// `min` 을 왼쪽 위로 하는 버튼. `selected` 가 None 이면 보통 버튼, 있으면 고르는 버튼이다.
    pub fn button(
        &mut self,
        id: Id,
        min: Vec2,
        label: &str,
        selected: Option<bool>,
        enabled: bool,
    ) -> (Rect, Response) {
        let g = self.layout(label, BODY);
        let size = vec2(g.size.x + 8.0, (g.size.y + 2.0).max(ROW));
        let rect = Rect::from_min_size(min, size);
        let mut r = self.interact(id, rect, enabled);
        if !enabled {
            r = Response {
                hovered: r.hovered,
                ..Response::default()
            };
        }
        let (mut fill, line, mut color, radius) = if !enabled || !(r.held || r.focused || r.hovered)
        {
            (LINE, None, Color32::from_gray(180), 2.0)
        } else if r.held || r.focused {
            (
                Color32::from_gray(55),
                Some(Color32::WHITE),
                Color32::WHITE,
                2.0,
            )
        } else {
            (
                Color32::from_gray(70),
                Some(HOVER_LINE),
                Color32::from_gray(240),
                3.0,
            )
        };
        if selected == Some(true) {
            (fill, color) = (SELECTED, SELECTED_TEXT);
        }
        let fade = if enabled { 1.0 } else { 0.5 };
        // 고르지 않은 버튼은 마우스가 올라와야 바탕이 보인다
        if selected != Some(false) || line.is_some() {
            self.c
                .round_rect(rect, radius, Paint::Fill, fill.gamma_multiply(fade));
        }
        if let Some(line) = line {
            self.c.round_rect(rect, radius, Paint::Stroke(1.0), line);
        }
        self.draw(rect.center() - g.size / 2.0, &g, color.gamma_multiply(fade));
        (rect, r)
    }

    /// 마우스로 끌어 고르고 ctrl+C 로 복사하는 글. 줄이 나뉜 글은 고르지 못한다.
    pub fn label(&mut self, id: Id, pos: Vec2, text: &str, g: &Galley, color: Color32) {
        if g.stops.len() != text.chars().count() + 1 {
            return self.draw(pos, g, color);
        }
        let r = self.interact(id, Rect::from_min_size(pos, g.size), false);
        self.state.text_cursor |= r.hovered || r.held;
        if let Some(p) = self.state.pressed_at(id) {
            let at = g.stop_at(p.x - pos.x);
            self.state.label = Some((id, at, at));
        }
        if let (true, Some(p)) = (r.held, self.state.pointer) {
            let at = g.stop_at(p.x - pos.x);
            let from = match self.state.label {
                Some((l, from, _)) if l == id => from,
                _ => at,
            };
            self.state.label = Some((id, from, at));
        }
        let (from, to) = match self.state.label {
            Some((l, a, b)) if l == id => (a.min(b), a.max(b).min(g.stops.len() - 1)),
            _ => (0, 0),
        };
        if from < to {
            self.selection(pos, g, from, to);
            let copy = |e: &Event| matches!(e, Event::Edit(Key::C, m) if m.ctrl);
            if self.state.events.iter().any(copy) {
                self.state.clipboard = text.chars().skip(from).take(to - from).collect();
            }
        }
        let paint = |i| {
            if (from..to).contains(&i) {
                SELECTED_TEXT
            } else {
                color
            }
        };
        self.text.draw_colored(&mut self.c, pos, g, paint);
    }

    fn selection(&mut self, pos: Vec2, g: &Galley, from: usize, to: usize) {
        let rect = Rect {
            min: pos + vec2(g.stops[from], 0.0),
            max: pos + vec2(g.stops[to], g.size.y),
        };
        self.c.rect(rect, SELECTED);
    }

    /// 한 줄 입력창. 글이 바뀌었으면 true.
    pub fn edit(&mut self, id: Id, rect: Rect, edit: &mut Edit, hint: &str) -> bool {
        let r = self.interact(id, rect, true);
        let inner = rect.expand2(vec2(-4.0, -2.0));
        let mut g = self.layout(&edit.text, BODY);
        let before = (edit.anchor, edit.caret);
        let mut changed = false;
        self.state.text_cursor |= r.hovered || r.held;

        // 마우스: 누르면 커서, 끌면 선택, 두 번은 단어, 세 번은 전체
        let left = inner.min.x - self.state.edit_scroll;
        if let Some(p) = self.state.pressed_at(id) {
            edit.point(g.stop_at(p.x - left), self.state.mods.shift);
            self.state.focus = Some(id);
        }
        if let (true, Some(p)) = (r.held, self.state.pointer) {
            edit.point(g.stop_at(p.x - left), true);
        }
        match r.clicks {
            2 => edit.select_word(edit.caret),
            3 => edit.select_all(),
            _ => {}
        }

        let focused = self.state.focus == Some(id);
        if focused {
            for e in std::mem::take(&mut self.state.events) {
                changed |= match e {
                    Event::Edit(k, mods) => edit.key(k, mods, &mut self.state.clipboard),
                    Event::Text(t) => edit.insert(&t),
                    Event::Preedit(t) => edit.preedit(&t),
                    Event::Commit(t) => edit.commit(&t),
                    Event::Enter => {
                        self.state.focus = None;
                        false
                    }
                    Event::Tab | Event::Escape => false,
                };
            }
            if changed {
                g = self.layout(&edit.text, BODY);
            }
            if changed || r.clicks > 0 || before != (edit.anchor, edit.caret) {
                self.state.blink = Instant::now();
            }
        } else {
            edit.leave();
        }

        self.c
            .round_rect(rect, 2.0, Paint::Fill, Color32::from_gray(10));
        let line = if focused {
            Some((2.0, SELECTED_TEXT))
        } else {
            r.hovered.then_some((3.0, HOVER_LINE))
        };
        if let Some((radius, color)) = line {
            self.c.round_rect(rect, radius, Paint::Stroke(1.0), color);
        }

        // 커서가 보이도록 옆으로 민다
        let caret = g.stops[edit.caret.min(g.stops.len() - 1)];
        let scroll = &mut self.state.edit_scroll;
        *scroll = scroll.clamp((caret - inner.width()).max(0.0), caret.max(0.0));
        *scroll = scroll.min((g.size.x - inner.width()).max(0.0));
        let pos = inner.min - vec2(*scroll, 0.0);

        let row = self.text.row_height(Family::Proportional, BODY);
        let shown = self.caret_shown(focused);
        let hint = edit.text.is_empty().then(|| self.layout(hint, BODY));
        let (from, to) = if focused { edit.range() } else { (0, 0) };
        let (text, scale) = (&mut *self.text, self.c.scale);
        self.c.clipped(inner.expand2(vec2(2.0, 2.0)), |c| {
            if let Some(hint) = hint {
                text.draw(c, pos, &hint, TEXT.gamma_multiply(0.6));
            }
            if from < to {
                let min = pos + vec2(g.stops[from], 0.0);
                c.rect(
                    Rect {
                        min,
                        max: pos + vec2(g.stops[to], row),
                    },
                    SELECTED,
                );
            }
            let paint = |i| {
                if (from..to).contains(&i) {
                    SELECTED_TEXT
                } else {
                    Color32::from_gray(180)
                }
            };
            text.draw_colored(c, pos, &g, paint);
            if shown {
                // 폭 2 짜리 세로줄을 픽셀에 맞춘다
                let w = (2.0 * scale).round() / scale;
                let x = ((pos.x + caret) * scale).round() / scale - w / 2.0;
                c.rect(
                    Rect::from_min_size(vec2(x, pos.y - 1.5), vec2(w, row + 3.0)),
                    SELECTED_TEXT,
                );
            }
        });
        if focused {
            let at = pos + vec2(caret, 0.0);
            self.state.ime = Some(Rect::from_min_size(at, vec2(1.0, row)));
        }
        changed
    }

    /// 깜박이는 커서가 지금 켜져 있는지. 다음에 바뀔 시각에 깨우도록 적어 둔다.
    fn caret_shown(&mut self, focused: bool) -> bool {
        if !focused || !self.state.window_focused {
            return false;
        }
        let phase = self.state.blink.elapsed().as_millis() / BLINK.as_millis();
        self.state
            .wake_at(self.state.blink + BLINK * (phase as u32 + 1));
        phase.is_multiple_of(2)
    }

    /// 툴팁을 보일 때인지. 마우스가 멈추고 잠시 뒤 열리고, 위젯을 벗어나거나 클릭하면 닫힌다.
    fn tooltip_open(&mut self, id: Id, r: &Response) -> bool {
        let s = &mut *self.state;
        let now = Instant::now();
        let click = s.last_click.map(|c| c.0);
        let just_clicked = click.is_some_and(|t| t + Duration::from_millis(100) > s.last_move);
        let dragging = s.presses.iter().flatten().any(|p| p.moved);
        let was_open = s.tooltip == Some(id);
        if !r.hovered || just_clicked || dragging {
            if was_open {
                s.tooltip = None;
            }
            return false;
        }
        let recent = s.tooltip_seen.is_some_and(|t| now - t < TOOLTIP_GRACE);
        let due = s.last_move + TOOLTIP_DELAY;
        if !was_open && !recent && now < due {
            s.wake_at(due);
            return false;
        }
        s.tooltip = Some(id);
        s.tooltip_seen = Some(now);
        true
    }

    /// 버튼 아래에 붙는 한 줄 툴팁.
    pub fn tooltip_below(&mut self, id: Id, r: &Response, rect: Rect, text: &str) {
        if self.tooltip_open(id, r) {
            self.popup(rect, 4.0, &[(text, TEXT)]);
        }
    }

    /// 마우스 아래에 붙는 툴팁. 첫 줄은 밝은 글자다.
    pub fn tooltip_at_pointer(&mut self, id: Id, r: &Response, title: &str, text: &str) {
        if let (true, Some(p)) = (self.tooltip_open(id, r), self.state.pointer) {
            self.popup(
                Rect { min: p, max: p },
                12.0,
                &[(title, Color32::WHITE), (text, TEXT)],
            );
        }
    }

    fn popup(&mut self, anchor: Rect, gap: f32, lines: &[(&str, Color32)]) {
        const MARGIN: f32 = 7.0;
        const LINE_GAP: f32 = 3.0;
        let mut rows = Vec::new();
        let mut size = vec2(0.0, -LINE_GAP);
        for &(text, color) in lines {
            let g = self.text.layout(text, Family::Proportional, BODY, 500.0);
            size = vec2(size.x.max(g.size.x), size.y + g.size.y + LINE_GAP);
            rows.push((g, color));
        }
        size = size + vec2(MARGIN, MARGIN) * 2.0;
        let screen = self.c.size();
        // 아래 왼쪽 맞춤, 아래 오른쪽 맞춤, 위 왼쪽 맞춤, 위 오른쪽 맞춤 차례로 들어가는 곳
        let (xs, ys) = (
            [anchor.min.x, anchor.max.x - size.x],
            [anchor.max.y + gap, anchor.min.y - gap - size.y],
        );
        let x = xs
            .into_iter()
            .find(|&x| x >= 0.0 && x + size.x <= screen.x)
            .unwrap_or(xs[0]);
        let y = ys
            .into_iter()
            .find(|&y| y >= 0.0 && y + size.y <= screen.y)
            .unwrap_or(ys[0]);
        let min = vec2(
            x.min(screen.x - size.x).max(0.0),
            y.min(screen.y - size.y).max(0.0),
        );
        let rect = Rect::from_min_size(min, size);
        let shadow = Color32::from_black_alpha(96);
        self.c.round_rect(
            rect.translate(vec2(6.0, 10.0)),
            6.0,
            Paint::Blur(8.0),
            shadow,
        );
        self.c.round_rect(rect, 6.0, Paint::Fill, PANEL);
        self.c.round_rect(rect, 6.0, Paint::Stroke(1.0), LINE);
        let mut at = rect.min + vec2(MARGIN, MARGIN);
        for (g, color) in &rows {
            self.draw(at, g, *color);
            at.y += g.size.y + LINE_GAP;
        }
    }
}

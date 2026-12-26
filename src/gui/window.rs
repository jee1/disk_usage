//! 창과 입력(winit), 화면 내보내기(softbuffer). 다시 그릴 일이 있을 때만 깨어난다.

use std::num::NonZeroU32;
use std::rc::Rc;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, StartCause, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Window, WindowId};

use super::edit::Key;
use super::paint::{vec2, Canvas};
use super::text::Text;
use super::ui::{Button, Event, State, Ui};

/// 창 안을 그리는 쪽.
pub trait View {
    /// 한 프레임을 그린다. 상태가 바뀌어 다시 그려야 하면 true.
    fn frame(&mut self, ui: &mut Ui) -> bool;
    /// 창을 닫아야 하는지.
    fn closing(&self) -> bool;
}

/// 다른 스레드에서 창을 깨운다.
#[derive(Clone)]
pub struct Waker(EventLoopProxy<()>);

impl Waker {
    pub fn wake(&self) {
        // 창이 이미 닫혔으면 깨울 것이 없다
        let _ = self.0.send_event(());
    }
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct Handler<V> {
    title: String,
    size: (f32, f32),
    view: V,
    text: Text,
    state: State,
    window: Option<(Rc<Window>, Surface)>,
    ime_on: bool,
    text_cursor: bool,
    touch: Option<u64>,
    error: Option<String>,
}

/// 창을 띄우고 닫힐 때까지 돈다. `make` 는 창을 깨우는 손잡이를 받아 화면을 만든다.
pub fn run<V: View>(
    title: String,
    size: (f32, f32),
    text: Text,
    make: impl FnOnce(Waker) -> V,
) -> Result<(), String> {
    let events = EventLoop::new().map_err(|e| e.to_string())?;
    let mut handler = Handler {
        title,
        size,
        view: make(Waker(events.create_proxy())),
        text,
        state: State::new(),
        window: None,
        ime_on: false,
        text_cursor: false,
        touch: None,
        error: None,
    };
    events.run_app(&mut handler).map_err(|e| e.to_string())?;
    handler.error.map_or(Ok(()), Err)
}

impl<V: View> Handler<V> {
    fn open(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let attributes = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(LogicalSize::new(self.size.0, self.size.1));
        let window = Rc::new(el.create_window(attributes).map_err(|e| e.to_string())?);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface =
            softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        window.request_redraw();
        self.window = Some((window, surface));
        Ok(())
    }

    fn scale(&self) -> f32 {
        let native = self
            .window
            .as_ref()
            .map_or(1.0, |w| w.0.scale_factor() as f32);
        native * self.state.zoom
    }

    fn redraw(&mut self, el: &ActiveEventLoop) -> Result<(), softbuffer::SoftBufferError> {
        let scale = self.scale();
        let Some((window, surface)) = &mut self.window else {
            return Ok(());
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        surface.resize(w, h)?;
        let mut buffer = surface.buffer_mut()?;
        self.text.scale = scale;
        // 상태나 마우스 아래 위젯이 바뀌면 바뀐 화면까지 그린 뒤 내보낸다
        for _ in 0..3 {
            let canvas = Canvas::new(&mut buffer, size.width, size.height, scale);
            let mut ui = Ui::new(canvas, &mut self.text, &mut self.state);
            let again = self.view.frame(&mut ui);
            if !(self.state.end_frame() || again) {
                break;
            }
        }
        window.pre_present_notify();
        buffer.present()?;

        let ime = self.state.ime;
        if self.ime_on != ime.is_some() {
            self.ime_on = ime.is_some();
            window.set_ime_allowed(self.ime_on);
        }
        if let Some(r) = ime {
            let zoom = self.state.zoom;
            window.set_ime_cursor_area(
                LogicalPosition::new(r.min.x * zoom, r.min.y * zoom),
                LogicalSize::new(r.width() * zoom, r.height() * zoom),
            );
        }
        if self.text_cursor != self.state.text_cursor {
            self.text_cursor = self.state.text_cursor;
            let icon = if self.text_cursor {
                CursorIcon::Text
            } else {
                CursorIcon::Default
            };
            window.set_cursor(icon);
        }
        el.set_control_flow(match self.state.wake {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
        Ok(())
    }

    fn draw(&mut self, el: &ActiveEventLoop) {
        if let Err(e) = self.redraw(el) {
            self.error = Some(e.to_string());
            el.exit();
        }
    }

    fn move_pointer(&mut self, p: PhysicalPosition<f64>) {
        let to = vec2(p.x as f32, p.y as f32) / self.scale();
        self.state.pointer_moved(Some(to));
    }

    fn key(&mut self, e: KeyEvent) {
        if e.state != ElementState::Pressed {
            return;
        }
        let mods = self.state.mods;
        let event = match &e.logical_key {
            WinitKey::Named(named) => match named {
                NamedKey::Tab => Some(Event::Tab),
                NamedKey::Enter => Some(Event::Enter),
                NamedKey::Escape => Some(Event::Escape),
                named => named_key(*named).map(|k| Event::Edit(k, mods)),
            },
            _ => None,
        };
        if let Some(event) = event {
            return self.state.event(event);
        }
        if mods.ctrl {
            let ch = match &e.logical_key {
                WinitKey::Character(s) => s.chars().next(),
                _ => None,
            };
            match ch {
                Some('+' | '=') => return self.zoom(0.1),
                Some('-') => return self.zoom(-0.1),
                Some('0') => return self.zoom(1.0 - self.state.zoom),
                _ => {}
            }
            // 한글 자판처럼 라틴 글자가 안 나오는 배열에서는 자판 자리로 찾는다
            let key = ch.and_then(letter_key).or_else(|| match e.physical_key {
                PhysicalKey::Code(code) if ch.is_none_or(|c| !c.is_ascii()) => position_key(code),
                _ => None,
            });
            if let Some(key) = key {
                self.state.event(Event::Edit(key, mods));
            }
            return;
        }
        if let Some(text) = e.text.filter(|t| !t.chars().any(char::is_control)) {
            self.state.event(Event::Text(text.to_string()));
        }
    }

    fn zoom(&mut self, by: f32) {
        let old = self.state.zoom;
        self.state.zoom = ((old + by) * 10.0).round().clamp(2.0, 50.0) / 10.0;
        // 마우스는 그대로이므로 논리 좌표만 새 배율로 바꾼다
        let at = self.state.pointer.map(|p| p * (old / self.state.zoom));
        self.state.pointer_moved(at);
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, at: PhysicalPosition<f64>) {
        // 손가락 하나만 마우스처럼 다룬다
        if self.touch.is_some_and(|t| t != id) {
            return;
        }
        self.move_pointer(at);
        match phase {
            TouchPhase::Started => {
                self.touch = Some(id);
                self.state.button(Button::Primary, true);
            }
            TouchPhase::Moved => {}
            TouchPhase::Ended => {
                self.touch = None;
                self.state.button(Button::Primary, false);
                self.state.pointer_moved(None);
            }
            TouchPhase::Cancelled => {
                self.touch = None;
                self.state.pointer_moved(None);
                self.state.button(Button::Primary, false);
            }
        }
    }
}

/// 포커스를 옮기는 입력인지. 앞서 친 글자가 옮긴 뒤의 위젯으로 가지 않게 하는 데 쓴다.
fn moves_focus(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::Touch(t) => t.phase == TouchPhase::Started,
        WindowEvent::KeyboardInput { event, .. } => {
            event.state == ElementState::Pressed
                && matches!(
                    event.logical_key,
                    WinitKey::Named(NamedKey::Tab | NamedKey::Escape)
                )
        }
        _ => false,
    }
}

fn named_key(key: NamedKey) -> Option<Key> {
    Some(match key {
        NamedKey::ArrowLeft => Key::Left,
        NamedKey::ArrowRight => Key::Right,
        NamedKey::ArrowUp => Key::Up,
        NamedKey::ArrowDown => Key::Down,
        NamedKey::Home => Key::Home,
        NamedKey::End => Key::End,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Delete => Key::Delete,
        _ => return None,
    })
}

fn letter_key(c: char) -> Option<Key> {
    Some(match c.to_ascii_lowercase() {
        'a' => Key::A,
        'c' => Key::C,
        'x' => Key::X,
        'v' => Key::V,
        'z' => Key::Z,
        'y' => Key::Y,
        'h' => Key::H,
        'k' => Key::K,
        'u' => Key::U,
        'w' => Key::W,
        _ => return None,
    })
}

fn position_key(code: KeyCode) -> Option<Key> {
    letter_key(match code {
        KeyCode::KeyA => 'a',
        KeyCode::KeyC => 'c',
        KeyCode::KeyX => 'x',
        KeyCode::KeyV => 'v',
        KeyCode::KeyZ => 'z',
        KeyCode::KeyY => 'y',
        KeyCode::KeyH => 'h',
        KeyCode::KeyK => 'k',
        KeyCode::KeyU => 'u',
        KeyCode::KeyW => 'w',
        _ => return None,
    })
}

impl<V: View> ApplicationHandler for Handler<V> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(e) = self.open(el) {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            // 다음 시각은 다시 그릴 때 정한다
            el.set_control_flow(ControlFlow::Wait);
            self.request_redraw();
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, (): ()) {
        if self.view.closing() {
            el.exit();
        }
        self.request_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        // 창이 포커스를 얻을 때 X11 은 눌린 채인 글쇠를 새로 누른 것처럼 알린다
        if matches!(
            event,
            WindowEvent::KeyboardInput {
                is_synthetic: true,
                ..
            }
        ) {
            return;
        }
        if self.state.pending() && moves_focus(&event) {
            self.draw(el);
        }
        match event {
            WindowEvent::CloseRequested => return el.exit(),
            WindowEvent::RedrawRequested => return self.draw(el),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {}
            WindowEvent::Focused(on) => {
                self.state.window_focused = on;
                if !on {
                    self.state.mods = Default::default();
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.move_pointer(position),
            WindowEvent::CursorLeft { .. } => self.state.pointer_moved(None),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Primary,
                    MouseButton::Right => Button::Secondary,
                    _ => return,
                };
                self.state.button(button, state == ElementState::Pressed);
            }
            WindowEvent::Touch(t) => self.touch(t.id, t.phase, t.location),
            WindowEvent::ModifiersChanged(m) => {
                let m: ModifiersState = m.state();
                self.state.mods.ctrl = m.control_key();
                self.state.mods.shift = m.shift_key();
                self.state.mods.alt = m.alt_key();
            }
            WindowEvent::KeyboardInput { event, .. } => self.key(event),
            WindowEvent::Ime(Ime::Preedit(text, _)) => self.state.event(Event::Preedit(text)),
            WindowEvent::Ime(Ime::Disabled) => self.state.event(Event::Preedit(String::new())),
            WindowEvent::Ime(Ime::Commit(text)) => self.state.event(Event::Commit(text)),
            _ => return,
        }
        self.request_redraw();
    }
}

impl<V> Handler<V> {
    fn request_redraw(&self) {
        if let Some((window, _)) = &self.window {
            window.request_redraw();
        }
    }
}

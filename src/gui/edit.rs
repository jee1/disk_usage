//! 한 줄 입력창의 편집 상태: 커서, 선택, 한글 조합, 되돌리기. 그리기와 창은 모른다.
//!
//! 자리(인덱스)는 모두 바이트가 아니라 글자 수다.

#[derive(Clone, Copy, PartialEq, Debug)]
#[rustfmt::skip]
pub enum Key { Left, Right, Up, Down, Home, End, Backspace, Delete, A, C, X, V, Z, Y, H, K, U, W }

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// 되돌릴 때 살릴 글과 선택.
type Snapshot = (String, usize, usize);

const MAX_UNDO: usize = 100;

#[derive(Default)]
pub struct Edit {
    pub text: String,
    /// 선택이 시작된 자리.
    pub anchor: usize,
    /// 커서 자리. `anchor` 와 같으면 선택이 없다.
    pub caret: usize,
    /// 조합 중인 글자의 범위.
    composing: Option<(usize, usize)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// 바로 앞 동작이 글자 입력인지. 이어 친 글자는 한 번에 되돌린다.
    typing: bool,
}

impl Edit {
    /// 선택 범위(작은 쪽, 큰 쪽). 글 길이를 넘지 않는다.
    pub fn range(&self) -> (usize, usize) {
        let len = self.len();
        let (a, b) = (self.anchor.min(len), self.caret.min(len));
        (a.min(b), a.max(b))
    }

    /// 친 글자를 넣는다. 글이 바뀌었으면 true.
    pub fn insert(&mut self, s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        if !self.typing {
            self.record();
        }
        self.replace(self.range(), s);
        self.typing = true;
        true
    }

    /// 조합 중인 글자를 보여 준다. 빈 글이면 조합을 지운다.
    pub fn preedit(&mut self, s: &str) -> bool {
        if s.is_empty() && self.composing.is_none() {
            return false;
        }
        let range = self.composing.take().unwrap_or_else(|| {
            if !self.typing {
                self.record();
            }
            self.typing = true;
            self.range()
        });
        self.replace(range, s);
        if !s.is_empty() {
            self.anchor = range.0;
            self.composing = Some((range.0, self.caret));
        }
        true
    }

    /// 조합이 끝난 글자를 넣는다.
    pub fn commit(&mut self, s: &str) -> bool {
        let cleared = self.preedit("");
        self.insert(s) || cleared
    }

    /// 입력창을 떠날 때 부른다. 조합 중이던 글자는 그대로 남는다.
    pub fn leave(&mut self) {
        if self.composing.take().is_some() {
            self.anchor = self.caret;
        }
        self.typing = false;
    }

    /// 마우스로 커서를 옮긴다. `select` 면 선택을 그 자리까지 늘린다.
    pub fn point(&mut self, at: usize, select: bool) {
        self.typing = false;
        self.go(at, select);
    }

    pub fn select_word(&mut self, at: usize) {
        self.typing = false;
        let chars: Vec<char> = self.text.chars().collect();
        let at = at.min(chars.len());
        let before = chars[..at].iter().rev().take_while(|c| is_word(**c));
        let after = chars[at..].iter().take_while(|c| is_word(**c));
        (self.anchor, self.caret) = (at - before.count(), at + after.count());
    }

    pub fn select_all(&mut self) {
        self.typing = false;
        (self.anchor, self.caret) = (0, self.len());
    }

    /// 글쇠를 처리한다. 글이 바뀌었으면 true.
    pub fn key(&mut self, key: Key, mods: Mods, clipboard: &mut String) -> bool {
        self.leave();
        let (from, to) = self.range();
        let len = self.len();
        let at = self.caret.min(len);
        let by_word = mods.ctrl || mods.alt;
        let selected = from < to;
        match key {
            Key::Left if selected && !by_word && !mods.shift => self.go(from, false),
            Key::Right if selected && !by_word && !mods.shift => self.go(to, false),
            Key::Left if by_word => self.go(self.prev_word(at), mods.shift),
            Key::Right if by_word => self.go(self.next_word(at), mods.shift),
            Key::Left => self.go(at.saturating_sub(1), mods.shift),
            Key::Right => self.go(at + 1, mods.shift),
            Key::Up | Key::Home => self.go(0, mods.shift),
            Key::Down | Key::End => self.go(len, mods.shift),
            Key::Backspace | Key::Delete if selected => self.remove(from, to),
            Key::Backspace if by_word => self.remove(self.prev_word(at), at),
            Key::Delete if by_word => self.remove(at, self.next_word(at)),
            Key::Backspace => self.remove(at.saturating_sub(1), at),
            Key::Delete => self.remove(at, (at + 1).min(len)),
            _ if !mods.ctrl => false,
            Key::A => {
                self.select_all();
                false
            }
            Key::C | Key::X if selected => {
                *clipboard = self.text[self.byte(from)..self.byte(to)].to_string();
                key == Key::X && self.remove(from, to)
            }
            Key::C | Key::X => false,
            Key::V => {
                let changed = self.insert(clipboard);
                self.typing = false;
                changed
            }
            Key::H | Key::W | Key::U | Key::K if selected => self.remove(from, to),
            Key::H => self.remove(at.saturating_sub(1), at),
            Key::W => self.remove(self.prev_word(at), at),
            Key::U => self.remove(0, at),
            Key::K => self.remove(at, len),
            Key::Z if !mods.shift => self.restore(true),
            Key::Z | Key::Y => self.restore(false),
        }
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    /// 글자 자리를 바이트 자리로 바꾼다.
    fn byte(&self, at: usize) -> usize {
        let mut starts = self.text.char_indices().map(|(i, _)| i);
        starts.nth(at).unwrap_or(self.text.len())
    }

    /// 커서를 옮긴다. 글은 바뀌지 않으니 늘 false.
    fn go(&mut self, to: usize, select: bool) -> bool {
        self.caret = to.min(self.len());
        if !select {
            self.anchor = self.caret;
        }
        false
    }

    /// 범위를 `s` 로 바꾸고 커서를 그 뒤에 둔다. 줄바꿈은 공백이 된다.
    fn replace(&mut self, (from, to): (usize, usize), s: &str) {
        let line = s.replace(['\r', '\n'], " ");
        let bytes = self.byte(from)..self.byte(to);
        self.text.replace_range(bytes, &line);
        self.go(from + line.chars().count(), false);
    }

    fn remove(&mut self, from: usize, to: usize) -> bool {
        if from >= to {
            return false;
        }
        self.record();
        self.replace((from, to), "");
        true
    }

    fn snapshot(&self) -> Snapshot {
        (self.text.clone(), self.anchor, self.caret)
    }

    /// 바꾸기 전 상태를 되돌리기 목록에 넣는다.
    fn record(&mut self) {
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(self.snapshot());
        self.redo.clear();
    }

    fn restore(&mut self, undo: bool) -> bool {
        let now = self.snapshot();
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        // 조합하다 지우면 글이 그대로인 단계가 남는다. 건너뛴다
        while from.last().is_some_and(|s| s.0 == now.0) {
            from.pop();
        }
        let Some(old) = from.pop() else { return false };
        to.push(now);
        (self.text, self.anchor, self.caret) = old;
        true
    }

    /// `at` 뒤로 처음 나오는 단어의 끝.
    fn next_word(&self, at: usize) -> usize {
        at + skip_word(self.text.chars().skip(at))
    }

    /// `at` 앞으로 처음 나오는 단어의 처음.
    fn prev_word(&self, at: usize) -> usize {
        at - skip_word(self.text[..self.byte(at)].chars().rev())
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 단어가 아닌 글자를 건너뛰고 단어 하나를 지날 때까지의 글자 수.
fn skip_word(chars: impl Iterator<Item = char>) -> usize {
    let mut inside = false;
    chars
        .take_while(|&c| {
            let go = is_word(c) || !inside;
            inside |= is_word(c);
            go
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
    };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const SHIFT: Mods = Mods {
        shift: true,
        ..NONE
    };

    fn edit(text: &str) -> Edit {
        let mut e = Edit::default();
        e.insert(text);
        e.leave();
        e
    }

    fn press(e: &mut Edit, key: Key, mods: Mods) -> bool {
        e.key(key, mods, &mut String::new())
    }

    #[test]
    fn typing_replaces_selection_and_leaves_none() {
        let mut e = edit("한글 이름");
        e.select_all();
        assert!(e.insert("가"));
        assert!(e.insert("나\n"));
        assert_eq!((e.text.as_str(), e.range()), ("가나 ", (3, 3)));
        assert!(!e.insert(""));
    }

    #[test]
    fn composing_hangul_replaces_itself_until_commit() {
        let mut e = edit("ab");
        press(&mut e, Key::Left, NONE);
        for s in ["ㅎ", "하", "한"] {
            assert!(e.preedit(s));
        }
        assert_eq!((e.text.as_str(), e.range()), ("a한b", (1, 2)));
        assert!(e.commit("한"));
        assert_eq!((e.text.as_str(), e.range()), ("a한b", (2, 2)));
        // 조합을 지우면 원래대로, 조합이 없을 때 빈 조합은 선택을 건드리지 않는다
        e.preedit("ㄱ");
        e.preedit("");
        e.select_all();
        assert!(!e.preedit(""));
        assert_eq!((e.text.as_str(), e.range()), ("a한b", (0, 3)));
    }

    #[test]
    fn leaving_keeps_the_composed_text() {
        let mut e = edit("");
        e.preedit("하");
        e.leave();
        assert_eq!(e.range(), (1, 1));
        e.preedit("ㄴ");
        assert_eq!(e.text, "하ㄴ");
    }

    #[test]
    fn composed_text_is_undone_in_one_step() {
        let mut e = edit("");
        e.preedit("하");
        e.leave();
        assert!(press(&mut e, Key::Z, CTRL));
        assert_eq!(e.text, "");
        // 선택을 덮어쓴 조합도 한 번에, 지운 조합은 단계로 남지 않는다
        let mut e = edit("ab");
        e.select_all();
        e.preedit("ㅎ");
        e.commit("한");
        e.leave();
        e.preedit("ㄱ");
        e.preedit("");
        assert!(press(&mut e, Key::Z, CTRL));
        assert_eq!(e.text, "ab");
    }

    #[test]
    fn arrows_move_select_and_jump_words() {
        let mut e = edit("x86_64 한글, ab");
        press(&mut e, Key::Left, CTRL);
        assert_eq!(e.range(), (11, 11));
        press(&mut e, Key::Left, CTRL);
        assert_eq!(e.range(), (7, 7));
        press(
            &mut e,
            Key::Right,
            Mods {
                shift: true,
                ..CTRL
            },
        );
        assert_eq!(e.range(), (7, 9));
        press(&mut e, Key::Left, NONE);
        assert_eq!(e.range(), (7, 7));
        press(&mut e, Key::End, SHIFT);
        press(&mut e, Key::Right, SHIFT);
        assert_eq!(e.range(), (7, 13));
        press(&mut e, Key::Home, NONE);
        press(&mut e, Key::Left, NONE);
        assert_eq!(e.range(), (0, 0));
        e.select_word(3);
        assert_eq!(e.range(), (0, 6));
    }

    #[test]
    fn deletes_by_letter_word_and_line() {
        let mut e = edit("하나 둘 셋");
        assert!(press(&mut e, Key::Backspace, NONE));
        assert_eq!(e.text, "하나 둘 ");
        assert!(press(&mut e, Key::W, CTRL));
        assert_eq!(e.text, "하나 ");
        assert!(!press(&mut e, Key::Delete, NONE));
        press(&mut e, Key::Home, NONE);
        assert!(!press(&mut e, Key::Backspace, NONE));
        assert!(press(&mut e, Key::Delete, NONE));
        assert!(press(&mut e, Key::K, CTRL));
        assert_eq!(e.text, "");
        // ctrl 없이 누른 글자 글쇠는 편집 명령이 아니다
        assert!(!press(&mut e, Key::V, NONE));
    }

    #[test]
    fn copy_cut_paste() {
        let (mut e, mut clip) = (edit("가나다"), String::from("이전"));
        assert!(!e.key(Key::C, CTRL, &mut clip));
        assert_eq!(clip, "이전");
        press(&mut e, Key::Left, SHIFT);
        assert!(e.key(Key::X, CTRL, &mut clip));
        press(&mut e, Key::Home, NONE);
        assert!(e.key(Key::V, CTRL, &mut clip));
        assert_eq!((e.text.as_str(), clip.as_str()), ("다가나", "다"));
    }

    #[test]
    fn undo_groups_typing_and_redo_ends_on_new_edit() {
        let mut e = edit("");
        for s in ["a", "b", "c"] {
            e.insert(s);
        }
        press(&mut e, Key::Backspace, NONE);
        assert!(press(&mut e, Key::Z, CTRL));
        assert_eq!(e.text, "abc");
        assert!(press(&mut e, Key::Z, CTRL));
        assert_eq!(e.text, "");
        assert!(!press(&mut e, Key::Z, CTRL));
        assert!(press(
            &mut e,
            Key::Z,
            Mods {
                shift: true,
                ..CTRL
            }
        ));
        assert_eq!(e.text, "abc");
        e.insert("d");
        assert!(!press(&mut e, Key::Y, CTRL));
        assert_eq!(e.text, "abcd");
    }

    #[test]
    fn pointing_starts_a_new_undo_step() {
        let mut e = edit("");
        e.insert("ab");
        e.point(0, false);
        e.insert("c");
        e.point(3, true);
        assert_eq!((e.text.as_str(), e.range()), ("cab", (1, 3)));
        assert!(press(&mut e, Key::Z, CTRL));
        assert_eq!(e.text, "ab");
    }

    #[test]
    fn positions_past_the_end_are_safe() {
        let mut e = edit("긴 글");
        e.text = "짧".into();
        assert_eq!(e.range(), (1, 1));
        press(&mut e, Key::Right, SHIFT);
        e.select_word(9);
        assert!(e.insert("다"));
        assert_eq!(e.text, "다");
    }
}

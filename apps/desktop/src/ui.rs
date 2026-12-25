//! Colors and small controls shared by the panels: zinc grays with a sky
//! accent, as in the web app.

use std::rc::Rc;

use rune::tok::TextStyle;
use rune::{Color, El, Icon, InputPress, Key, PopupMenu, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::app::{Commit, Field, State};
use crate::icons;

pub const BODY: TextStyle = TextStyle::new(12.0, 400.0);
pub const SMALL: TextStyle = TextStyle::new(11.0, 400.0);
pub const HEADING: TextStyle = TextStyle::new(11.0, 600.0);

macro_rules! palette {
    ($($name:ident $hex:literal)*) => {
        $(pub fn $name() -> Color { rune::hex($hex).unwrap_or(Color::BLACK) })*
    };
}

palette! {
    white "#ffffff"
    zinc_50 "#fafafa"
    zinc_100 "#f4f4f5"
    zinc_200 "#e4e4e7"
    zinc_300 "#d4d4d8"
    zinc_400 "#a1a1aa"
    zinc_500 "#71717a"
    zinc_700 "#3f3f46"
    zinc_800 "#27272a"
    red_600 "#dc2626"
    sky_50 "#f0f9ff"
    sky_400 "#38bdf8"
    sky_500 "#0ea5e9"
    sky_600 "#0284c7"
    sky_800 "#075985"
}

/// A titled block of a panel, with an optional + button.
pub fn section(key: &str, title: &str, add: Option<Rc<dyn Fn(&mut State)>>) -> El {
    let mut head = row()
        .key("head")
        .h(20.0)
        .center_y()
        .justify_between()
        .child(text(title.to_string()).font(HEADING).color(zinc_500()).truncate().shrink().min_w(0.0));
    if let Some(add) = add {
        head = head.child(icon_button(&format!("add-{key}"), &icons::PLUS, &format!("Add {}", title.to_lowercase()), false, move |s, _| add(s)));
    }
    col().key(key.to_string()).w_full().px(16.0).py(12.0).gap(8.0).border_sides([0.0, 0.0, 1.0, 0.0], zinc_100()).child(head)
}

pub fn icon_button(
    key: &str,
    i: &'static Icon,
    help: &str,
    on: bool,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let ink = if on { sky_600() } else { zinc_500() };
    let e = el()
        .key(key.to_string())
        .size(24.0, 24.0)
        .center()
        .radius(5.0)
        .label(help.to_string())
        .help(help.to_string())
        .keyboard_focus_only()
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.commit_field();
            f(s, tx);
        })
        .child(icon(i, 14.0).color(ink));
    if on { e.fill(sky_50()) } else { e.hover_fill(zinc_100()) }
}

/// A button of a dialog. The main one also answers Return.
pub fn button(key: &str, title: &str, main: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key.to_string())
        .h(30.0)
        .px(14.0)
        .center()
        .radius(6.0)
        .on_press(f)
        .child(text(title.to_string()).font(BODY).color(if main { white() } else { zinc_800() }));
    if main { b.fill(sky_600()).default_button() } else { b.border(1.0, zinc_300()).hover_fill(zinc_50()) }
}

/// The rounded gray box inputs sit in.
pub fn well(key: &str) -> El {
    row()
        .key(key.to_string())
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .fill(zinc_100())
        .focus_within_ring(1.0, 0.0, sky_400())
}

/// A one-line input showing `value` until it is edited. `commit` gets what
/// was typed when the field is left or Return is pressed; Escape drops it.
pub fn field_input(
    s: &State,
    key: &str,
    label: &str,
    value: String,
    commit: impl Fn(&mut State, &str) + 'static,
) -> El {
    let commit: Commit = Rc::new(commit);
    let edit = match &s.field {
        Some(f) if f.key == key => f.edit.clone(),
        _ => TextEdit::new(value.clone()),
    };
    let begin = {
        let key = key.to_string();
        move |s: &mut State| {
            if s.field.as_ref().is_none_or(|f| f.key != key) {
                s.commit_field();
                let mut edit = TextEdit::new(value.clone());
                edit.set_selection(0, value.len());
                s.field = Some(Field { key: key.clone(), edit, was: value.clone(), commit: commit.clone() });
            }
        }
    };
    let (open, press, mine) = (begin.clone(), begin.clone(), key.to_string());
    text_input(&edit, BODY)
        .key(key.to_string())
        .label(label.to_string())
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(zinc_800())
        .select_all_on_focus(true)
        .on_edit(move |s: &mut State| {
            open(s);
            &mut s.field.as_mut().expect("just opened").edit
        })
        .on_input_press({
            let key = key.to_string();
            move |s: &mut State, _: &InputPress, tx: &mut Tx| {
                // The first press selects the whole value, ready to be typed
                // over. Presses after that place the caret.
                let first = !tx.focused().is_some_and(|f| f == key);
                if first {
                    press(s);
                    tx.focus(key.clone(), false);
                }
                first
            }
        })
        .on_focus_change(move |s: &mut State, on, _: &mut Tx| {
            if on {
                begin(s);
            } else if s.field.as_ref().is_some_and(|f| f.key == mine) {
                s.commit_field();
                s.engine.set_editing_node(0);
            }
        })
        .on_input_key(|s: &mut State, ev, tx: &mut Tx| match ev.key {
            Key::Enter => {
                s.commit_field();
                s.engine.set_editing_node(0);
                tx.blur();
                true
            }
            Key::Escape => {
                s.field = None;
                s.renaming = None;
                s.engine.set_editing_node(0);
                tx.blur();
                true
            }
            _ => false,
        })
}

/// A drop-down that opens the system's menu.
pub fn select(
    key: &str,
    help: &str,
    options: Vec<(String, String)>,
    current: &str,
    pick: impl Fn(&mut State, &str, &mut Tx) + 'static,
) -> El {
    let shown = options.iter().find(|(id, _)| id == current).map_or(current, |(_, t)| t).to_string();
    let (anchor, current, pick) = (key.to_string(), current.to_string(), Rc::new(pick));
    well(key)
        .label(help.to_string())
        .help(help.to_string())
        .grow(1.0)
        .min_w(0.0)
        .justify_between()
        .hover(Color::BLACK.alpha(0.04))
        .keyboard_focus_only()
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.commit_field();
            let pick = pick.clone();
            tx.popup_menu(PopupMenu::picker(options.clone(), &current), anchor.clone(), move |s: &mut State, id, tx| {
                if let Some(id) = id {
                    pick(s, id, tx);
                }
            });
        })
        .child(text(shown).font(BODY).color(zinc_800()).truncate().shrink().min_w(0.0))
        .child(icon(&icons::CHEVRON_DOWN, 10.0).color(zinc_400()))
}

/// A number as short as it can be shown without hiding a real difference.
pub fn number(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { "0".into() } else { r.to_string() }
}

/// Reads a number, or simple arithmetic such as `24*3` or `100/3+8`.
pub fn parse_number(text: &str) -> Option<f64> {
    struct P<'a>(&'a [u8]);
    impl P<'_> {
        fn sum(&mut self) -> Option<f64> {
            let mut v = self.product()?;
            while let Some(&op) = self.0.first().filter(|c| matches!(c, b'+' | b'-')) {
                self.0 = &self.0[1..];
                let r = self.product()?;
                v = if op == b'+' { v + r } else { v - r };
            }
            Some(v)
        }
        fn product(&mut self) -> Option<f64> {
            let mut v = self.value()?;
            while let Some(&op) = self.0.first().filter(|c| matches!(c, b'*' | b'/')) {
                self.0 = &self.0[1..];
                let r = self.value()?;
                v = if op == b'*' { v * r } else { v / r };
            }
            Some(v)
        }
        fn value(&mut self) -> Option<f64> {
            match self.0.first()? {
                b'-' => {
                    self.0 = &self.0[1..];
                    self.value().map(|v| -v)
                }
                b'(' => {
                    self.0 = &self.0[1..];
                    let v = self.sum()?;
                    self.0 = self.0.strip_prefix(b")")?;
                    Some(v)
                }
                _ => {
                    let end = self.0.iter().position(|c| !c.is_ascii_digit() && *c != b'.').unwrap_or(self.0.len());
                    let (n, rest) = self.0.split_at(end);
                    self.0 = rest;
                    std::str::from_utf8(n).ok()?.parse().ok()
                }
            }
        }
    }
    let clean: String =
        text.chars().filter(|c| !c.is_whitespace() && !"%°".contains(*c)).map(|c| if c == ',' { '.' } else { c }).collect();
    let mut p = P(clean.as_bytes());
    let v = p.sum()?;
    (p.0.is_empty() && v.is_finite()).then_some(v)
}

/// A color as `#rrggbb`, from three or six digits with or without the #.
pub fn parse_hex(text: &str) -> Option<String> {
    let t = text.trim().trim_start_matches('#').to_ascii_lowercase();
    if !t.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match t.len() {
        3 => Some(t.chars().fold("#".to_string(), |out, c| out + &c.to_string().repeat(2))),
        6 => Some(format!("#{t}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_take_arithmetic_units_and_decimal_commas() {
        for (text, want) in [("12", 12.0), ("1,5", 1.5), ("50 %", 50.0), ("2+3*4", 14.0), ("(2+3)*4", 20.0), ("-8--3", -5.0)] {
            assert_eq!(parse_number(text), Some(want), "{text}");
        }
        for text in ["", "abc", "1/0", "3+", "1 px", "(1"] {
            assert_eq!(parse_number(text), None, "{text}");
        }
    }

    #[test]
    fn colors_take_short_and_long_forms() {
        assert_eq!(parse_hex("#0EA5E9").as_deref(), Some("#0ea5e9"));
        assert_eq!(parse_hex("f80").as_deref(), Some("#ff8800"));
        assert_eq!(parse_hex("12345"), None);
        assert_eq!(parse_hex("zzz"), None);
    }

    #[test]
    fn numbers_show_no_needless_digits() {
        assert_eq!([number(12.0), number(0.1 + 0.2), number(-0.001), number(33.3333)], ["12", "0.3", "0", "33.33"]);
    }
}

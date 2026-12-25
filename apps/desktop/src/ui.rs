//! Colors and small controls shared by the panels, the same as in the web app.

use std::cell::Cell;
use std::rc::Rc;

use ligma_editor::theme::theme;
use rune::tok::TextStyle;
use rune::{Color, El, Icon, InputPress, Key, PopupMenu, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::app::{Commit, Field, State};
use crate::icons;

pub const BODY: TextStyle = TextStyle::new(12.0, 400.0);
pub const SMALL: TextStyle = TextStyle::new(11.0, 400.0);
pub const HEADING: TextStyle = TextStyle::new(12.0, 600.0);
pub const NAME: TextStyle = TextStyle::new(13.0, 600.0);

/// How high a well is, and how round.
pub const WELL: f32 = 26.0;
const RADIUS: f32 = 5.0;

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(false) };
}

/// Picks the light or the dark colors for all that is built from now on.
pub fn set_dark(dark: bool) {
    DARK.set(dark);
}

macro_rules! palette {
    ($($name:ident $from:ident)*) => {
        $(pub fn $name() -> Color { rune::hex(theme(DARK.get()).$from).unwrap_or(Color::BLACK) })*
    };
}

// What each is for is in `design/look.css`.
palette! {
    panel panel
    ground well
    raised raised
    line line
    ink ink
    mid mid
    accent accent
    on_accent on_accent
    tint tint
    on_tint on_tint
    danger danger
    select_color select
}

/// How wide one of the three places in a line of a panel is: what it is in
/// words, and two controls.
pub const CELL: f32 = 72.0;
pub const GAP: f32 = 8.0;

/// A titled block of a panel, with an optional + button. Without lines it is
/// only as high as its title.
pub fn section(key: &str, title: &str, add: Option<Rc<dyn Fn(&mut State)>>, lines: Vec<El>) -> El {
    let mut head =
        row().key("head").h(28.0).center_y().justify_between().child(text(title.to_string()).font(HEADING).color(ink()));
    if let Some(add) = add {
        let help = format!("Add {}", title.to_lowercase());
        head = head.child(icon_button(&format!("add-{key}"), &icons::PLUS, &help, false, move |s, _| add(s)).mr(-5.0));
    }
    col()
        .key(key.to_string())
        .w_full()
        .px(14.0)
        .pt(6.0)
        .pb(if lines.is_empty() { 6.0 } else { 12.0 })
        .gap(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(head)
        .children(lines)
}

/// What it is in words, then its controls.
pub fn labeled(key: &str, label: &str, controls: impl IntoIterator<Item = El>) -> El {
    let label = text(label.to_string()).font(BODY).color(mid()).w(CELL).truncate();
    row().key(key.to_string()).h(WELL).gap(GAP).center_y().child(label).children(controls)
}

pub fn icon_button(
    key: &str,
    i: &'static Icon,
    help: &str,
    on: bool,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let e = pressable(key, help, f).size(24.0, 24.0).radius(5.0);
    let e = e.child(icon(i, 14.0).color(if on { on_tint() } else { mid() }));
    if on { e.fill(tint()) } else { e.hover_fill(ground()) }
}

fn pressable(key: &str, help: &str, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key.to_string()).center().label(help.to_string()).help(help.to_string()).keyboard_focus_only().on_press(
        move |s: &mut State, tx: &mut Tx| {
            s.commit_field();
            f(s, tx);
        },
    )
}

/// A few buttons in one well.
pub fn buttons(key: &str, list: impl IntoIterator<Item = El>) -> El {
    row().key(key.to_string()).w(CELL).h(WELL).padding(2.0).center_y().radius(RADIUS).fill(ground()).children(list)
}

/// One of `buttons`.
pub fn part(key: &str, i: &'static Icon, help: &str, on: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let e = pressable(key, help, f).grow(1.0).min_w(0.0).h(WELL - 4.0).radius(4.0);
    let e = e.child(icon(i, 14.0).color(if on { ink() } else { mid() }));
    if on { e.fill(raised()).border(1.0, Color::BLACK.alpha(0.08)) } else { e.hover_fill(raised().alpha(0.6)) }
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
        .child(text(title.to_string()).font(BODY).color(if main { on_accent() } else { ink() }));
    if main { b.fill(accent()).default_button() } else { b.border(1.0, line()).hover_fill(ground()) }
}

/// The rounded box that a value sits in.
pub fn well(key: &str) -> El {
    row()
        .key(key.to_string())
        .h(WELL)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(RADIUS)
        .fill(ground())
        .focus_within_ring(1.0, 0.0, accent())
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
        .color(ink())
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
        .hover(ink().alpha(0.05))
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
        .child(text(shown).font(BODY).color(ink()).truncate().shrink().min_w(0.0))
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(mid()))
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

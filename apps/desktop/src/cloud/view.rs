//! The cloud's part of the window: the list of files, signing in, naming a
//! file, the state of the open one, and what a merge couldn't settle.

use std::time::{SystemTime, UNIX_EPOCH};

use rune::tok::TextStyle;
use rune::{Color, El, Key, ScrollSpec, TextEdit, Tx, col, el, icon, row, text, text_input};
use serde::Deserialize;

use super::api::{Meta, Role, User};
use super::store::Here;
use super::{
    Dialog, Listed, Open, Stuck, Waiting, ask_name, cancel_sign_in, choose, named, plural, sign_in, sign_out, stop_waiting,
};
use crate::app::{Next, State, leave};
use crate::icons;
use crate::ui::{self, BODY, HEADING, SMALL};

const TITLE: TextStyle = TextStyle::new(14.0, 600.0);
const WIDTH: f32 = 460.0;

fn button(key: &str, title: &str, main: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key.to_string())
        .h(30.0)
        .px(14.0)
        .center()
        .radius(6.0)
        .on_press(f)
        .child(text(title.to_string()).font(BODY).color(if main { ui::white() } else { ui::zinc_800() }));
    if main { b.fill(ui::sky_600()).default_button() } else { b.border(1.0, ui::zinc_300()).hover_fill(ui::zinc_50()) }
}

fn link(key: &str, title: &str, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    text(title.to_string()).key(key.to_string()).font(BODY).color(ui::sky_600()).keyboard_focus_only().on_press(f)
}

fn note(message: impl Into<String>) -> El {
    text(message.into()).font(BODY).color(ui::zinc_500()).wrap()
}

fn scrim(dismiss: fn(&mut State), card: El) -> El {
    el().key("cloud-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.25))
        .modal(false, dismiss)
        .hit()
        .child(card)
}

fn card(title: &str) -> El {
    col()
        .key("cloud-card")
        .w(WIDTH)
        .padding(20.0)
        .gap(12.0)
        .radius(12.0)
        .fill(ui::white())
        .shadow(12.0, 40.0, Color::BLACK.alpha(0.25))
        .hit()
        .child(text(title.to_string()).font(TITLE).color(ui::zinc_800()))
}

fn dismiss(s: &mut State) {
    if s.cloud.waiting.is_some() {
        stop_waiting(s);
    } else if s.cloud.signing.is_some() {
        cancel_sign_in(s);
    } else {
        s.cloud.dialog = None;
    }
}

fn buttons() -> El {
    row().key("cloud-buttons").gap(8.0).center_y().mt(4.0)
}

/// The dialog on top of the window, if there is one.
pub fn dialog(s: &State) -> Option<El> {
    if s.cloud.finishing.is_some() {
        let card = card("Saving to the cloud…").child(note("This closes by itself in a moment."));
        return Some(scrim(|_| {}, card));
    }
    if let Some(waiting) = s.cloud.waiting {
        let card = card(match waiting {
            Waiting::Opening => "Opening…",
            Waiting::Creating => "Making a cloud file…",
        });
        let stop = button("cloud-stop", "Cancel", false, |s, _| stop_waiting(s));
        return Some(scrim(dismiss, card.child(buttons().justify_end().child(stop))));
    }
    let card = match s.cloud.dialog.as_ref()? {
        Dialog::Name { edit, rename } => name(edit, *rename),
        Dialog::Files => match &s.cloud.user {
            _ if s.cloud.signing.is_some() => signing(),
            Some(user) => files(s, user),
            None => welcome(),
        },
    };
    Some(scrim(dismiss, card))
}

fn close_button() -> El {
    button("cloud-close", "Close", false, |s, _| s.cloud.dialog = None)
}

fn welcome() -> El {
    card("Work on cloud files")
        .child(note(
            "Sign in to open the files in your Ligma account, and the ones people share with you. \
             They stay on this computer too, so you can go on without a connection. \
             Files on your disk work without an account.",
        ))
        .child(
            buttons()
                .justify_end()
                .child(close_button())
                .child(button("cloud-sign-in", "Sign in with Google", true, sign_in).autofocus()),
        )
}

fn signing() -> El {
    card("Continue in your browser")
        .child(note("Choose your Google account on the page that just opened. Ligma goes on when you are done."))
        .child(buttons().justify_end().child(button("cloud-cancel", "Cancel", false, |s, _| cancel_sign_in(s))))
}

fn name(edit: &TextEdit, rename: bool) -> El {
    let input = text_input(edit, BODY)
        .key("cloud-name")
        .label("Name")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(ui::zinc_800())
        .on_edit_opt(|s: &mut State| match &mut s.cloud.dialog {
            Some(Dialog::Name { edit, .. }) => Some(edit),
            _ => None,
        })
        .on_input_key(|s: &mut State, ev, _: &mut Tx| {
            let enter = ev.key == Key::Enter;
            if enter {
                named(s);
            }
            enter
        });
    let (title, verb) = if rename { ("Rename this cloud file", "Rename") } else { ("Save to the cloud", "Save") };
    let mut c = card(title);
    if !rename {
        c = c.child(note("Only you can open it, until you share it."));
    }
    c.child(ui::well("cloud-name-well").w_full().child(input)).child(
        buttons()
            .justify_end()
            .child(button("cloud-close", "Cancel", false, |s, _| s.cloud.dialog = None))
            .child(button("cloud-named", verb, true, |s, _| named(s))),
    )
}

fn files(s: &State, user: &User) -> El {
    let account = row()
        .key("cloud-account")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(text(user.email.clone()).font(BODY).color(ui::zinc_500()).truncate().grow(1.0).min_w(0.0))
        .child(link("cloud-sign-out", "Sign out", |s, _| sign_out(s)));
    let mut c = card("Cloud files").child(account);
    if s.cloud.client.is_none() {
        let again = row()
            .key("cloud-again")
            .w_full()
            .gap(12.0)
            .center_y()
            .child(note("Your session has ended. Files you opened before still work.").grow(1.0).min_w(0.0))
            .child(link("cloud-sign-in", "Sign in again", sign_in));
        c = c.child(again);
    } else if !s.cloud.listed && !s.cloud.files.is_empty() {
        c = c.child(note("This is the list from the last time you were connected."));
    }
    let list = if s.cloud.files.is_empty() {
        let empty = if s.cloud.listed { "You have no cloud files yet." } else { "Looking for your files…" };
        col().key("cloud-empty").h(260.0).center().child(note(empty))
    } else {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let connected = s.cloud.client.is_some() && s.cloud.listed;
        let rows = s.cloud.files.iter().map(|f| file(f, connected, now));
        col()
            .key("cloud-files")
            .w_full()
            .h(260.0)
            .scroll(ScrollSpec::default())
            .child(col().key("cloud-rows").w_full().children(rows))
    };
    let mut row = buttons();
    if s.cloud.client.is_some() {
        row = row.child(button("cloud-new", "New Cloud File", false, |s, tx| leave(s, Next::NewCloud, tx)));
        if s.cloud.open.is_none() && !s.engine.nodes().is_empty() {
            row = row.child(button("cloud-save-this", "Save This Document…", false, ask_name));
        }
    }
    c.child(list).child(row.child(el().grow(1.0)).child(close_button()))
}

fn file(f: &Listed, connected: bool, now: i64) -> El {
    let Listed { meta, here } = f;
    let can_open = connected || here.kept;
    let mut about = match (&meta.owner_name, meta.role) {
        (_, Role::Owner) => String::new(),
        (Some(owner), Role::View) => format!("From {owner}, view only"),
        (Some(owner), _) => format!("From {owner}"),
        (None, Role::View) => "View only".to_string(),
        (None, _) => String::new(),
    };
    let when = if here.waiting {
        "Changes not sent yet".to_string()
    } else if !can_open {
        "Needs a connection".to_string()
    } else {
        ago(&meta.updated_at, now)
    };
    if !about.is_empty() && !when.is_empty() {
        about.push_str("  ·  ");
    }
    about.push_str(&when);
    let r = row()
        .key(format!("cloud-file-{}", meta.id))
        .w_full()
        .h(44.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(6.0)
        .label(meta.name.clone())
        .child(icon(&icons::CLOUD, 16.0).color(if here.waiting { ui::sky_500() } else { ui::zinc_400() }))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(meta.name.clone()).font(BODY).color(if can_open { ui::zinc_800() } else { ui::zinc_400() }).truncate())
                .child(text(about).font(SMALL).color(ui::zinc_500()).truncate()),
        );
    if !can_open {
        return r;
    }
    let id = meta.id.clone();
    r.hover_fill(ui::zinc_100()).on_press(move |s: &mut State, tx: &mut Tx| choose(s, id.clone(), tx))
}

/// How long ago the server's `2026-12-24 22:30:00` was.
fn ago(at: &str, now: i64) -> String {
    let Some(then) = seconds(at) else { return String::new() };
    let minutes = (now - then).max(0) / 60;
    let (n, one, more) = match minutes {
        0 => return "Changed just now".into(),
        1..60 => (minutes, "minute", "minutes"),
        60..1440 => (minutes / 60, "hour", "hours"),
        _ => (minutes / 1440, "day", "days"),
    };
    format!("Changed {} ago", plural(n as usize, one, more))
}

/// Seconds since 1970 of a UTC date and time.
fn seconds(at: &str) -> Option<i64> {
    let mut parts = at.split(|c: char| !c.is_ascii_digit()).map(|p| p.parse::<i64>().ok());
    let mut next = || parts.next().flatten();
    let (y, m, d, h, min, s) = (next()?, next()?, next()?, next()?, next()?, next()?);
    // Years that start in March have the leap day last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719_468;
    Some(((days * 24 + h) * 60 + min) * 60 + s)
}

// ----- the open file -----

/// A word on the open cloud file, next to its name, and what it means.
fn status(o: &Open, dirty: bool, connected: bool) -> (&'static str, String) {
    const KEPT: &str = "Your changes are kept on this computer";
    if o.role == Role::View {
        return ("View only", "The owner lets you look at this file, but not change it.".into());
    }
    match &o.trouble {
        Some(Stuck::Offline) => ("Offline", format!("{KEPT}, and sent when the connection is back.")),
        Some(Stuck::Outdated) => ("Update Ligma", format!("A newer version of Ligma saved this file. {KEPT}.")),
        Some(Stuck::Disk(e)) => ("Not saved", format!("This computer can't store the file: {e}.")),
        Some(Stuck::Refused(status)) => {
            let why = match status {
                403 => "You can't change this file anymore.",
                404 => "This file was deleted from the cloud.",
                413 => "This file, or a picture in it, is too large for the cloud.",
                _ => "The cloud doesn't accept this file.",
            };
            ("Not saved", format!("{why} {KEPT}. Use Save As to make a copy."))
        }
        Some(Stuck::SignIn) => ("Sign in to save", format!("{KEPT}, and sent when you sign in again.")),
        None if !connected => ("Sign in to save", format!("{KEPT}, and sent when you sign in again.")),
        None if dirty => ("Saving…", "Changes go to the cloud by themselves.".into()),
        None => ("Saved", "Everything is in the cloud, and on this computer.".into()),
    }
}

pub fn status_label(s: &State) -> Option<El> {
    let o = s.cloud.open.as_ref()?;
    let (word, meaning) = status(o, s.dirty(), s.cloud.client.is_some());
    let color = if o.trouble.is_some() { ui::sky_600() } else { ui::zinc_500() };
    Some(
        row()
            .key("cloud-status")
            .gap(4.0)
            .center_y()
            .label(word)
            .help(meaning)
            .child(icon(&icons::CLOUD, 12.0).color(color))
            .child(text(word).font(SMALL).color(color)),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Conflict {
    id: u32,
    name: String,
    what: String,
    mine: String,
    theirs: String,
    kept_mine: bool,
}

/// What was changed on two sides at once, with a choice for each. The file
/// already has one of the two, so nobody has to choose before going on.
pub fn conflicts(s: &State, window: f32) -> Option<El> {
    let count = s.engine.conflict_count();
    if count == 0 {
        return None;
    }
    let list: Vec<Conflict> = serde_json::from_str(&s.engine.conflicts()).ok()?;
    let head = row()
        .key("conflicts-head")
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], ui::zinc_100())
        .child(
            text(format!("Merged, {}", plural(count, "conflict", "conflicts"))).font(HEADING).color(ui::zinc_800()),
        )
        .child(link("conflicts-keep", "Keep all as they are", |s, _| s.engine.dismiss_conflicts()));
    // As high as the list, up to a point.
    let height = (list.len() as f32 * 74.0 + 8.0).min(264.0);
    let rows = list.iter().enumerate().map(|(i, c)| conflict(i, c));
    Some(
        col()
            .key("conflicts")
            .absolute((window - 384.0) / 2.0, 56.0)
            .w(384.0)
            .radius(8.0)
            .fill(ui::white())
            .border(1.0, ui::zinc_200())
            .shadow(6.0, 18.0, Color::BLACK.alpha(0.15))
            .hit()
            .label("Conflicts")
            .child(head)
            .child(
                col()
                    .key("conflicts-list")
                    .w_full()
                    .h(height)
                    .py(4.0)
                    .scroll(ScrollSpec::default())
                    .child(col().key("conflicts-rows").w_full().children(rows)),
            ),
    )
}

fn conflict(i: usize, c: &Conflict) -> El {
    let id = c.id;
    let mut name = row()
        .key("layer")
        .gap(4.0)
        .center_y()
        .min_w(0.0)
        .child(text(c.name.clone()).font(HEADING).color(ui::zinc_800()).truncate().shrink().min_w(0.0))
        .child(text(c.what.clone()).font(BODY).color(ui::zinc_500()));
    if id != 0 {
        name = name.help("Select this layer").keyboard_focus_only().on_press(move |s: &mut State| {
            s.settle();
            s.engine.select(id, false);
            s.reveal_selection();
        });
    }
    let side = |key: &str, label: &str, value: &str, current: bool, mine: bool| {
        let side = col()
            .key(format!("{key}-{i}"))
            .grow(1.0)
            .flex_basis(0.0)
            .min_w(0.0)
            .h(38.0)
            .px(8.0)
            .justify_center()
            .radius(6.0)
            .help(if value.is_empty() { label } else { value }.to_string())
            .label(label.to_string())
            .on_press(move |s: &mut State| {
                s.settle();
                s.engine.settle_conflict(i, mine);
                s.reveal_selection();
            })
            .child(text(label.to_string()).font(HEADING).color(ui::zinc_700()));
        // Some changes can't be put in a word or two.
        let side = if value.is_empty() {
            side
        } else {
            side.child(text(value.to_string()).font(SMALL).color(ui::zinc_500()).truncate())
        };
        if current {
            side.border(1.0, ui::sky_400()).fill(ui::sky_50())
        } else {
            side.border(1.0, ui::zinc_200()).hover_fill(ui::zinc_50())
        }
    };
    col()
        .key(format!("conflict-{i}"))
        .w_full()
        .h(74.0)
        .px(12.0)
        .py(6.0)
        .gap(4.0)
        .child(name)
        .child(
            row()
                .key("sides")
                .w_full()
                .gap(6.0)
                .child(side("mine", "Keep mine", &c.mine, c.kept_mine, true))
                .child(side("theirs", "Keep theirs", &c.theirs, !c.kept_mine, false)),
        )
}

// ----- for pictures of the window -----

pub fn demo(s: &mut State, scene: &str) {
    match scene {
        "conflicts" => {
            let base = s.engine.to_json();
            let mut other = ligma_editor::Engine::new();
            assert!(other.load_json(&base));
            for (e, name, x) in [(&mut other, "Hero (theirs)", 40.0), (&mut s.engine, "Hero (mine)", 80.0)] {
                e.set_name(3, name);
                e.select(3, false);
                e.nudge(x, 0.0);
            }
            s.engine.update(&base, &other.to_json());
        }
        "files" => {
            let user = User { id: "u".into(), email: "alice@example.com".into(), name: "Alice".into() };
            s.cloud.user = Some(user);
            s.cloud.client = Some(super::Client::new("http://127.0.0.1:9", ""));
            s.cloud.listed = true;
            let list = [
                ("Poster", Role::Owner, None, "2026-12-24 22:30:00", true),
                ("Icons for the new site", Role::Edit, Some("Bob"), "2026-12-24 20:00:00", false),
                ("Brand book", Role::View, Some("Carol"), "2026-12-01 09:00:00", false),
            ];
            s.cloud.files = list
                .iter()
                .enumerate()
                .map(|(i, &(name, role, owner, at, waiting))| Listed {
                    meta: Meta {
                        id: i.to_string(),
                        name: name.into(),
                        updated_at: at.into(),
                        current_version: 1,
                        role,
                        owner_name: owner.map(String::from),
                    },
                    here: Here { kept: true, waiting },
                })
                .collect();
            s.cloud.dialog = Some(Dialog::Files);
        }
        _ => s.cloud.dialog = Some(Dialog::Files),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_as_time_gone_by() {
        assert_eq!(seconds("1970-01-01 00:00:00"), Some(0));
        assert_eq!(seconds("2026-12-24 22:30:00"), Some(1_798_151_400));
        assert_eq!(seconds("2024-02-29 12:00:01"), Some(1_709_208_001));
        let now = 1_798_151_400;
        for (at, want) in [
            ("2026-12-24 22:30:30", "Changed just now"),
            ("2026-12-24 22:29:00", "Changed 1 minute ago"),
            ("2026-12-24 19:10:00", "Changed 3 hours ago"),
            ("2026-12-01 09:00:00", "Changed 23 days ago"),
            ("", ""),
        ] {
            assert_eq!(ago(at, now), want);
        }
    }
}

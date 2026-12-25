//! The whole app against the real server code, run by `e2e.sh`: real
//! sign-in, real saves, and a connection that goes away.

use rune::{QuitReason, QuitResponse};
use serde_json::{Value, json};
use ureq::http::Response;
use ureq::{Agent, Body};

use super::*;
use crate::app::{Cmd, PLACED_SIZE, available};
use crate::tests::{Rig, temp};

fn server() -> String {
    std::env::var("LIGMA_SERVER").expect("run this through e2e.sh")
}

/// Nothing listens here.
const NOWHERE: &str = "http://127.0.0.1:9";

struct Person {
    r: Rig,
    data: PathBuf,
    online: Option<Client>,
}

impl Person {
    /// Opens the app, as someone who used it before if `data` has an account.
    fn start(data: &std::path::Path) -> Person {
        let mut r = Rig::new();
        let handle = r.s().cloud.handle.clone().unwrap();
        start(r.s(), handle, Some(data.to_path_buf()));
        r.settle();
        Person { r, data: data.to_path_buf(), online: None }
    }

    fn signed_in(name: &str, data: &str) -> Person {
        let mut p = Person::start(&temp(data));
        p.sign_in(name);
        p
    }

    fn sign_in(&mut self, name: &str) {
        // Everyone in these tests has a computer of their own, where nobody
        // else's windows are.
        windows::leave_all();
        show_files(self.s());
        self.r.settle();
        self.r.click("cloud-sign-in");
        let url = self.r.0.take_url_requests().pop().expect("the browser opens");
        browse(&url, name);
        self.until("signed in", |s| s.cloud.signing.is_none() && s.cloud.client.is_some());
        self.until("the list", |s| s.cloud.listed);
        self.s().cloud.dialog = None;
        self.r.settle();
    }

    fn s(&mut self) -> &mut State {
        self.r.s()
    }

    fn pass(&mut self) {
        let handle = self.s().cloud.handle.clone().unwrap();
        handle.update_if(tick);
        self.r.settle();
        std::thread::sleep(Duration::from_millis(20));
    }

    fn until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !done(self.s()) {
            let s = self.s();
            let (notice, trouble) = (s.notice.clone(), s.cloud.open.as_ref().map(|o| o.trouble.clone()));
            assert!(start.elapsed() < Duration::from_secs(20), "waited for {what}: {notice:?} {trouble:?}");
            self.pass();
        }
    }

    fn saved(&mut self) {
        self.until("the save", |s| !s.dirty() && s.cloud.open.as_ref().is_some_and(|o| !o.busy && o.theirs.is_none()));
    }

    /// Makes a cloud file of a document with one rectangle.
    fn new_file(&mut self, name: &str) -> String {
        self.r.rect((100.0, 100.0), (200.0, 200.0));
        assert!(self.s().dirty());
        let handle = self.s().cloud.handle.clone().unwrap();
        handle.update(|s, tx| crate::app::run(s, Cmd::SaveCloud, tx));
        self.r.settle();
        let Some(Dialog::Name { edit, .. }) = &mut self.s().cloud.dialog else { panic!("asks for a name") };
        *edit = TextEdit::new(name);
        self.r.settle();
        self.r.click("cloud-named");
        self.until("the new file", |s| s.cloud.open.is_some());
        self.saved();
        assert_eq!(self.s().title(), name);
        self.s().cloud.open.as_ref().unwrap().doc.id.clone()
    }

    fn open(&mut self, id: &str) {
        windows::leave_all();
        show_files(self.s());
        let wanted = id.to_string();
        self.until("the file in the list", |s| s.cloud.files.iter().any(|f| f.meta.id == wanted));
        self.r.settle();
        self.r.click(&format!("cloud-file-{id}"));
        self.until("the file", |s| s.cloud.open.as_ref().is_some_and(|o| o.doc.id == wanted));
        assert!(self.s().cloud.dialog.is_none());
    }

    fn go_offline(&mut self) {
        self.online = self.s().cloud.client.replace(Client::new(NOWHERE, ""));
    }

    fn go_online(&mut self) {
        self.s().cloud.client = self.online.take();
        focused(self.s());
    }

    fn offline(&mut self) {
        self.until("offline", |s| s.cloud.open.as_ref().is_some_and(|o| o.trouble == Some(Stuck::Offline) && !o.busy));
        self.until("the draft", |s| s.cloud.open.as_ref().is_some_and(|o| o.drafted == s.engine.doc_generation()));
        // The thread that keeps the draft may still be at it.
        std::thread::sleep(Duration::from_millis(200));
    }

    fn client(&mut self) -> Client {
        self.s().cloud.client.clone().unwrap()
    }

    fn call(&mut self, method: &str, path: &str, body: Value) -> Value {
        let token = self.client().token().to_string();
        let agent: Agent = Agent::config_builder().http_status_as_error(false).build().into();
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}/api/{path}", server()))
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .body(if method == "GET" { String::new() } else { body.to_string() })
            .unwrap();
        let mut answer = agent.run(request).unwrap();
        assert!(answer.status().is_success(), "{method} {path}: {}", answer.status());
        // Some answers are empty.
        serde_json::from_str(&answer.body_mut().read_to_string().unwrap_or_default()).unwrap_or(Value::Null)
    }

    fn share(&mut self, id: &str, email: &str, role: &str) {
        self.call("PUT", &format!("documents/{id}/members/{email}"), json!({ "role": role }));
    }

    /// The one layer's place and name.
    fn layer(&mut self) -> (f64, f64, String) {
        let n = &self.s().engine.nodes()[0];
        (n.x, n.y, n.name.clone())
    }

    fn edit(&mut self, f: impl Fn(&mut ligma_editor::Engine, u32)) {
        let id = self.s().engine.nodes()[0].id;
        f(&mut self.s().engine, id);
        self.r.settle();
    }

    /// Ends the app at once, as a crash does.
    fn crash(self) -> PathBuf {
        self.data
    }
}

/// Follows the links a browser would, and picks an account at the fake
/// Google.
fn browse(url: &str, account: &str) {
    let agent: Agent = Agent::config_builder().max_redirects(0).max_redirects_will_error(false).build().into();
    let next = |r: &Response<Body>| r.headers()["Location"].to_str().unwrap().to_string();
    let first = agent.get(url).call().unwrap();
    let cookie = first.headers()["Set-Cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let google = agent.get(format!("{}&account={account}", next(&first))).call().unwrap();
    let back = agent.get(next(&google)).header("Cookie", cookie).call().unwrap();
    agent.get(next(&back)).call().unwrap();
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn a_file_goes_to_the_cloud_and_to_someone_else() {
    let mut alice = Person::signed_in("alice", "alice-1");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let id = alice.new_file("Poster");
    alice.s().place_image(png.into_inner(), None, PLACED_SIZE).unwrap();
    alice.saved();
    alice.share(&id, "bob@example.com", "edit");

    let mut bob = Person::signed_in("bob", "bob-1");
    bob.open(&id);
    assert_eq!(bob.s().title(), "Poster");
    assert!(available(bob.s(), Cmd::Paste) && !available(bob.s(), Cmd::SaveCloud));
    bob.until("the picture", |s| {
        let keys = s.engine.image_keys();
        keys.len() == 1 && s.cache.borrow().images.used(&keys).len() == 1
    });

    bob.edit(|e, id| e.set_name(id, "Bob was here"));
    bob.saved();
    focused(alice.s());
    alice.until("Bob's change", |s| s.engine.nodes()[0].name == "Bob was here");
    assert!(!alice.s().dirty(), "nothing to send back");

    // Renaming shows up on the other side too.
    let handle = alice.s().cloud.handle.clone().unwrap();
    handle.update(ask_name);
    alice.r.settle();
    let Some(Dialog::Name { edit, rename: true }) = &mut alice.s().cloud.dialog else { panic!() };
    *edit = TextEdit::new("Flyer");
    named(alice.s());
    alice.until("the new name", |s| s.title() == "Flyer");
    focused(bob.s());
    bob.until("the new name", |s| s.title() == "Flyer");
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn offline_work_survives_the_app_and_blends_in() {
    let mut alice = Person::signed_in("alice", "alice-2");
    let id = alice.new_file("Trip");
    alice.share(&id, "bob@example.com", "edit");
    let mut bob = Person::signed_in("bob", "bob-2");
    bob.open(&id);

    alice.go_offline();
    alice.edit(|e, id| e.set_name(id, "Made on a plane"));
    alice.offline();
    bob.edit(|e, id| {
        e.select(id, false);
        e.nudge(50.0, 0.0);
    });
    bob.saved();
    let data = alice.crash();

    // The next session starts without a connection too.
    let mut alice = Person::start(&data);
    alice.s().cloud.sweeping = true; // or it sends the change right away
    alice.until("the session", |s| s.cloud.client.is_some());
    alice.go_offline();
    alice.open(&id);
    assert_eq!(alice.layer(), (100.0, 100.0, "Made on a plane".into()));
    assert!(alice.s().dirty());
    alice.go_online();
    alice.saved();
    assert_eq!(alice.layer(), (150.0, 100.0, "Made on a plane".into()));
    assert_eq!(alice.s().engine.conflict_count(), 0);
    focused(bob.s());
    bob.until("Alice's change", |s| s.engine.nodes()[0].name == "Made on a plane");
    assert_eq!(bob.layer().0, 150.0);

    let history = alice.call("GET", &format!("documents/{id}/versions"), Value::Null);
    let copies = history.as_array().unwrap().iter().filter(|e| e["copy"] == true).count();
    assert_eq!(copies, 1, "what Alice had is in the history: {history}");
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn a_real_clash_is_listed_and_settled() {
    let mut alice = Person::signed_in("alice", "alice-3");
    let id = alice.new_file("Clash");
    alice.share(&id, "bob@example.com", "edit");
    let mut bob = Person::signed_in("bob", "bob-3");
    bob.open(&id);
    alice.go_offline();
    alice.edit(|e, id| e.set_name(id, "Mine"));
    alice.offline();
    bob.edit(|e, id| e.set_name(id, "Theirs"));
    bob.saved();
    alice.go_online();
    alice.until("the conflict", |s| s.engine.conflict_count() == 1);
    alice.saved();
    assert_eq!(alice.layer().2, "Theirs", "the server's side stays");
    alice.r.click("mine-0");
    assert_eq!((alice.layer().2.as_str(), alice.s().engine.conflict_count()), ("Mine", 0));
    alice.saved();
    focused(bob.s());
    bob.until("Alice's choice", |s| s.engine.nodes()[0].name == "Mine");
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn a_closed_file_sends_its_changes_by_itself() {
    let mut alice = Person::signed_in("alice", "alice-4");
    let id = alice.new_file("Closed");
    alice.share(&id, "bob@example.com", "edit");
    alice.go_offline();
    alice.edit(|e, id| e.set_name(id, "Later"));
    alice.offline();
    assert_eq!(alice.r.0.request_quit(QuitReason::User), QuitResponse::Quit, "nobody waits for a dead connection");
    let data = alice.crash();
    let mut bob = Person::signed_in("bob", "bob-4");
    bob.open(&id);
    bob.edit(|e, id| {
        e.select(id, false);
        e.nudge(0.0, 30.0);
    });
    bob.saved();

    let mut alice = Person::start(&data);
    let shelf = alice.s().cloud.shelf().unwrap();
    assert!(shelf.here(&id).waiting);
    let file = id.clone();
    alice.until("the sweep", move |_| !shelf.here(&file).waiting);
    focused(bob.s());
    bob.until("Alice's change", |s| s.engine.nodes()[0].name == "Later");
    assert_eq!(bob.layer().1, 130.0);
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn quitting_sends_the_last_change_first() {
    let mut alice = Person::signed_in("alice", "alice-5");
    let id = alice.new_file("Last");
    alice.edit(|e, id| e.set_name(id, "At the last moment"));
    assert_eq!(alice.r.0.request_quit(QuitReason::User), QuitResponse::Defer);
    let start = Instant::now();
    let mut quit = false;
    while !quit {
        assert!(start.elapsed() < Duration::from_secs(10));
        alice.pass();
        quit = alice.s().settled();
    }
    assert!(start.elapsed() < GOODBYE, "it doesn't wait longer than it has to");
    let now = alice.client().load(&id).unwrap();
    assert!(now.json.contains("At the last moment"));
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn an_answer_that_got_lost_is_not_a_conflict() {
    let mut alice = Person::signed_in("alice", "alice-6");
    let id = alice.new_file("Lost");
    alice.edit(|e, id| e.set_name(id, "First"));
    // The save arrives, but the connection drops before the answer does.
    let (doc, seq, json, pictures) = snapshot(alice.s()).unwrap();
    draft(&doc, seq, &json, &pictures).unwrap();
    doc.entry().sending(&json).unwrap();
    let base = doc.entry().version();
    assert_eq!(alice.client().save(&id, &json, base), Ok(api::Put::Saved(base + 1)));
    alice.edit(|e, id| e.set_name(id, "Second"));
    alice.saved();
    assert_eq!((alice.layer().2.as_str(), alice.s().engine.conflict_count()), ("Second", 0));
    assert_eq!(doc.entry().version(), base + 2);
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn a_shared_file_can_be_for_looking_only() {
    let mut alice = Person::signed_in("alice", "alice-7");
    let id = alice.new_file("Look");
    alice.share(&id, "bob@example.com", "view");
    let mut bob = Person::signed_in("bob", "bob-7");
    bob.open(&id);
    assert!(bob.s().cloud.read_only());
    bob.r.drag((300.0, 300.0), (350.0, 350.0));
    bob.r.cmd('d');
    bob.r.text("r");
    assert!(!bob.s().dirty() && bob.s().engine.tool() == "hand" && !available(bob.s(), Cmd::Paste));

    alice.share(&id, "bob@example.com", "edit");
    focused(bob.s());
    bob.until("the new role", |s| !s.cloud.read_only());
    assert_eq!(bob.s().engine.tool(), "select");

    // Losing access never takes work away.
    alice.call("DELETE", &format!("documents/{id}/members/bob@example.com"), Value::Null);
    bob.edit(|e, id| e.set_name(id, "Too late"));
    bob.until("the refusal", |s| s.cloud.open.as_ref().is_some_and(|o| o.trouble == Some(Stuck::Refused(403))));
    assert!(bob.s().dirty());
    assert_eq!(bob.s().cloud.open.as_ref().unwrap().doc.entry().ours().unwrap().map(|j| j.contains("Too late")), Some(true));
    let copy = bob.data.join("copy.ligma");
    bob.s().save_to(copy.clone()).unwrap();
    assert!(copy.exists() && bob.s().cloud.open.is_some());
}

#[test]
#[ignore = "needs the server: run e2e.sh"]
fn a_session_that_ends_keeps_the_work() {
    let mut alice = Person::signed_in("alice", "alice-8");
    let id = alice.new_file("Session");
    alice.client().sign_out().unwrap();
    alice.edit(|e, id| e.set_name(id, "Signed out"));
    alice.until("the end of the session", |s| s.cloud.client.is_none());
    alice.until("the draft", |s| s.cloud.open.as_ref().is_some_and(|o| o.doc.entry().waiting()));
    alice.sign_in("alice");
    alice.saved();
    assert!(alice.client().load(&id).unwrap().json.contains("Signed out"));

    // Signing out on purpose leaves nothing behind, except unsent work.
    let shelf = alice.s().cloud.shelf().unwrap();
    sign_out(alice.s());
    let file = id.clone();
    let seen = shelf.clone();
    alice.until("the files to go", move |_| !seen.here(&file).kept);
    assert!(alice.s().cloud.open.is_none() && alice.s().engine.nodes().is_empty());
    assert_eq!(store::account(alice.s().cloud.root.as_ref().unwrap()), None);

    alice.sign_in("alice");
    alice.open(&id);
    alice.go_offline();
    alice.edit(|e, id| e.set_name(id, "Unsent"));
    alice.offline();
    sign_out(alice.s());
    alice.until("the notice", |s| s.notice.as_ref().is_some_and(|n| n.contains("1 file has changes")));
    assert!(shelf.here(&id).waiting);
}

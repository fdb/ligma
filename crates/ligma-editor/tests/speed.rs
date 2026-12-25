//! How long edits take in a document of 5,000 layers. Run it with
//! `cargo test -p ligma-editor --release --test speed -- --ignored --nocapture`.

use ligma_editor::Engine;
use std::time::Instant;

fn time<T>(name: &str, mut f: impl FnMut() -> T) {
    let mut ms: Vec<f64> = (0..7)
        .map(|_| {
            let t = Instant::now();
            let _ = f();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    println!("{name:28} {:8.2} ms", ms[3]);
}

#[test]
#[ignore = "only prints times"]
fn time_edits() {
    let mut e = Engine::new();
    let nodes: Vec<_> = (0..5000)
        .map(|i| {
            serde_json::json!({
                "id": i + 1, "name": format!("Layer {i}"), "kind": "rect",
                "x": f64::from(i % 100) * 110.0, "y": f64::from(i / 100) * 110.0, "w": 100.0, "h": 100.0,
                "fills": [{"color": "#0ea5e9", "opacity": 1.0}], "opacity": 1.0, "cornerRadius": 0.0,
                "text": "", "fontSize": 16.0,
            })
        })
        .collect();
    let doc = serde_json::json!({"version": 2, "nodes": nodes, "next_id": 5001}).to_string();
    time("open", || assert!(e.load_json(&doc)));
    e.zoom_to_fit(1000.0, 800.0);
    let (z, (px, py)) = (e.zoom(), e.pan());
    let at = |x: f64, y: f64| (x * z + px, y * z + py);

    let (x, y) = at(4990.0, 2690.0);
    e.pointer_down(x, y, false, false, false);
    let mut i = 0.0;
    time("drag one", || {
        i += 3.0;
        e.pointer_move(x + i, y, false, false);
    });
    e.pointer_up();
    time("nudge one", || e.nudge(1.0, 0.0));
    time("undo", || e.undo());
    let (x, y) = at(3010.0, 1590.0);
    time("select all", || e.select_all());
    time("nudge all", || e.nudge(1.0, 0.0));
    e.pointer_down(x, y, false, false, false);
    time("drag all", || {
        i += 3.0;
        e.pointer_move(x + i, y, false, false);
    });
    time("drop all", || e.pointer_up());
    assert_eq!(e.selection().len(), 5000);
    time("copy all", || e.copy_selection());
    time("group and ungroup all", || {
        e.group_selection();
        e.ungroup_selection();
    });
    time("bring all forward", || e.bring_forward());
    time("delete all, undo", || {
        e.delete_selection();
        e.undo();
    });
    time("save", || e.to_json());
}

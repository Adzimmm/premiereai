//! What is typed after a click in the Agent panel is a message: it runs none of the editor's shortcuts.

use crate::support::{Drive, Launch, driver};
use serde_json::json;

driver!(Driver);

#[test]
fn typing_after_a_click_in_the_agent_panel_runs_no_shortcut() {
    let mut d = Driver::demo();
    let seq = d.exec("sequence.inspect", json!({}));
    let clip = seq["video"][0]["items"][0]["clip"].as_u64().unwrap();
    d.ok("ui.panel.show", json!({"panel": "AdzimAi"}));
    d.frames(4);
    d.exec("timeline.select", json!({"clips": [clip]}));
    let tool = d.app().ui.tool;
    // the conversation, above the chat box
    let [x, y, w, h] = d.expect_rect("panel.AdzimAi");
    d.ok("ui.click", json!({"x": x + w * 0.5, "y": y + h * 0.4}));
    d.frames(4);
    // C is the Razor; Esc leaves the chat box
    d.ok("ui.type", json!({"text": "c"}));
    d.ok("ui.key", json!({"key": "C"}));
    d.frames(3);
    assert_eq!(d.app().ui.tool, tool, "the letter went to the chat box");
    d.ok("ui.key", json!({"key": "Escape"}));
    d.frames(3);
    assert!(!d.app().session.state.selection.is_empty(), "Esc left the chat box, not the selection");
    // and the box has let go: the next letter is the editor's
    d.ok("ui.key", json!({"key": "C"}));
    d.frames(3);
    assert_ne!(d.app().ui.tool, tool);
}

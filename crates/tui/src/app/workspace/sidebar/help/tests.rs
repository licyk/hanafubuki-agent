// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

#[test]
fn the_sidebar_help_keeps_its_footer_at_the_bottom() {
    let mut overlay = overlay();
    let area = Rect::new(0, 0, 80, 12);
    let mut buf = Buffer::empty(area);
    overlay.render(area, &mut buf);
    let bottom = (0..area.width)
        .map(|x| buf[(x, area.y + area.height - 1)].symbol())
        .collect::<String>();
    assert!(bottom.contains("esc close help"), "{bottom}");
    assert!(bottom.contains("↑/↓ scroll"), "{bottom}");
}

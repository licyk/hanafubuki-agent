use super::*;

fn entry(kind: RowKind, label: &str) -> TrajectoryRow {
    TrajectoryRow::new(
        TrajectoryKey {
            source: AgentSessionId::new(9),
            ordinal: 42,
            position: 0,
        },
        None,
        kind,
        label,
    )
}

#[test]
fn wrapped_detail_keeps_its_passage_and_copies_the_entire_loaded_source() {
    let text = (0..800).map(|i| format!("item{i:03} ")).collect::<String>();
    for (row, section) in [
        (entry(RowKind::Tool, "apply_patch"), DetailSection::Input),
        (entry(RowKind::Assistant, "reply"), DetailSection::Output),
        (entry(RowKind::Request, "request"), DetailSection::Changes),
    ] {
        let mut view = Inspector {
            text: text.clone(),
            next: Some(text.len()),
            section,
            ..Default::default()
        };
        let paint = |view: &mut Inspector, width, height| {
            let area = Rect::new(4, 1, width, height);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf, &row);
            buf.content[width as usize..2 * width as usize]
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        paint(&mut view, 58, 9);
        assert_eq!(view.viewport, 8);
        view.scroll_by(24);
        let before = paint(&mut view, 58, 9);
        let marker = before.split_whitespace().next().unwrap();
        assert!(marker.starts_with("item"), "{before}");
        for width in [23, 81, 66, 60, 41, 58] {
            let top = paint(&mut view, width, 9);
            assert!(
                top.contains(marker),
                "{section:?} at {width}: {top:?} lost {marker}"
            );
        }
        paint(&mut view, 140, 80);
        assert_eq!(paint(&mut view, 58, 9), before);
        view.scroll_by(-1);
        assert_ne!(paint(&mut view, 58, 9), before);
        assert_eq!(view.copy_text(&row), text);
    }
}

#[tokio::test]
async fn attachment_decodes_once_and_fits_the_inspector_after_resizing() {
    let row = entry(RowKind::User, "attachment");
    let samples = image::RgbaImage::from_pixel(20, 16, image::Rgba([220, 130, 42, 255]));
    let png = crate::clipboard::image_file::encode_png(&samples).unwrap();
    let reply = Reply::prepare(TrajectoryDetail {
        key: row.key,
        display: None,
        image: Some(format!("data:image/png;base64,{}", STANDARD.encode(png))),
        next_offset: None,
        text: String::new(),
        truncated: false,
    })
    .await
    .unwrap();
    let mut view = Inspector {
        image: reply.image,
        section: DetailSection::Image(0),
        ..Default::default()
    };
    for rect in [Rect::new(13, 3, 54, 8), Rect::new(3, 1, 9, 4)] {
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 16));
        let placement = view.render(rect, &mut buf, &row);
        assert!(placement.is_some() || rect.positions().any(|p| buf[p].symbol() == "▀"));
        assert!(buf
            .area
            .positions()
            .filter(|p| !rect.contains(*p))
            .all(|p| buf[p].symbol() == " "));
    }
}

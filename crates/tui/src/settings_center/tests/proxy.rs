use super::*;

#[test]
fn first_manual_selection_only_saves_after_confirming_the_address() {
    let mut center = center_with(catalog(), Some("network"));
    press(&mut center, KeyCode::Enter);
    press(&mut center, KeyCode::Char('2'));
    type_text(&mut center, "discarded");
    press(&mut center, KeyCode::Esc);
    assert!(calls(&mut center).is_empty());

    press(&mut center, KeyCode::Up);
    press(&mut center, KeyCode::Enter);
    press(&mut center, KeyCode::Char('2'));
    press(&mut center, KeyCode::Enter);
    assert!(calls(&mut center).is_empty());
    type_text(&mut center, "http://proxy.test:81");
    press(&mut center, KeyCode::Enter);
    let calls = calls(&mut center);
    let [(_, CatalogCall::Write(write))] = calls.as_slice() else {
        panic!("expected one settings write")
    };
    assert_eq!(write.changes.len(), 2);
    assert_eq!(write.changes[0].key, "network.proxyUrl");
    assert_eq!(write.changes[1].key, "network.proxyMode");
}

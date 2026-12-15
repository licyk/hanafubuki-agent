// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Secrets are only returned on request and never included in a review.
use super::{calls, catalog, center_with, press, reply, screen, select, type_text};
use crate::agent_bridge::{CatalogCall, CatalogOutcome};
use crate::settings_center::{CenterRequest, SettingsCenter};
use hanafubuki_agent::{SettingValue, SettingsActionOutcome};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use serde_json::json;

#[test]
fn a_saved_secret_can_be_revealed_and_edited_without_saving_on_reveal() {
    let mut catalog = catalog();
    catalog.collections[0].records[0].values.insert(
        "apiToken".into(),
        SettingValue::Text("sk-saved-secret".into()),
    );
    let mut center = center_with(catalog.clone().for_client(), Some("providers"));
    press(&mut center, KeyCode::Enter);
    select(&mut center, "API token");
    assert!(!screen(&mut center, 140, 40).contains("sk-saved-secret"));
    press(&mut center, KeyCode::Enter);
    assert!(screen(&mut center, 140, 40).contains("ctrl+r show secret"));
    let reveal =
        ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    let button = |center: &SettingsCenter| {
        center
            .layout
            .footer
            .iter()
            .find(|(_, key)| key.event() == reveal)
            .unwrap()
            .0
    };
    let rect = button(&center);
    super::click(&mut center, rect.right() - 1, rect.y);
    let [CenterRequest::Reveal(field)] = &center.take_requests()[..] else {
        panic!("expected a single-field read")
    };
    assert_eq!(field.key, "apiToken");
    center.revealed(catalog.secret_field(&field.group, field.record.as_deref(), &field.key));
    assert!(screen(&mut center, 140, 40).contains("sk-saved-secret"));
    assert!(screen(&mut center, 140, 40).contains("ctrl+r hide secret"));
    assert!(calls(&mut center).is_empty(), "reveal does not write");
    let rect = button(&center);
    super::click(&mut center, rect.x, rect.y);
    assert!(!screen(&mut center, 140, 40).contains("sk-saved-secret"));
    press(&mut center, KeyCode::Esc);
    assert!(calls(&mut center).is_empty(), "cancel does not write");
    press(&mut center, KeyCode::Enter);
    assert!(screen(&mut center, 140, 40).contains("ctrl+r show secret"));
    center.handle_key(reveal);
    let [CenterRequest::Reveal(field)] = &center.take_requests()[..] else {
        panic!("reopening requests the field again")
    };
    center.revealed(catalog.secret_field(&field.group, field.record.as_deref(), &field.key));
    press(&mut center, KeyCode::Backspace);
    type_text(&mut center, "X");
    assert!(calls(&mut center).is_empty(), "editing waits for Enter");
    press(&mut center, KeyCode::Enter);
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(request.values["apiToken"], json!("sk-saved-secreX"));
}

#[test]
fn a_confirmed_save_reviews_the_draft_and_shows_an_issued_key_only_on_demand() {
    let mut data = catalog();
    data.collections[0]
        .actions
        .iter_mut()
        .find(|a| a.id == "save")
        .unwrap()
        .confirm = true;
    let mut center = center_with(data.clone(), Some("providers"));
    press(&mut center, KeyCode::Enter);
    select(&mut center, "Enabled");
    press(&mut center, KeyCode::Enter);
    select(&mut center, "API token");
    press(&mut center, KeyCode::Enter);
    type_text(&mut center, "new-outgoing-secret");
    press(&mut center, KeyCode::Enter);
    select(&mut center, "Save");
    press(&mut center, KeyCode::Enter);
    let review = screen(&mut center, 90, 24);
    assert!(
        review.contains("Enabled: [ ] Off") && !review.contains("new-outgoing-secret"),
        "{review}"
    );
    press(&mut center, KeyCode::Enter);
    assert!(calls(&mut center).is_empty());
    for result in [
        Err("conflict".into()),
        Ok(CatalogOutcome::Acted(SettingsActionOutcome {
            issued_credential: Some("one-time-inbound-secret".to_string()),
            ..Default::default()
        })),
    ] {
        press(&mut center, KeyCode::Enter);
        press(&mut center, KeyCode::Char('2'));
        let sent = calls(&mut center);
        let [(id, CatalogCall::Action(req))] = sent.as_slice() else {
            panic!("expected one reviewed action")
        };
        assert_eq!(req.values["enabled"], false);
        assert_eq!(req.values["apiToken"], "new-outgoing-secret");
        reply(&mut center, *id, result, data.clone());
    }
    let key = "one-time-inbound-secret";
    assert_eq!(center.inspected(), Some(key));
    assert!(!screen(&mut center, 70, 24).contains(key));
    assert!(center.take_requests().is_empty());
    press(&mut center, KeyCode::Enter);
    assert!(screen(&mut center, 70, 24).contains(key));
    center.handle_key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('r'),
        KeyModifiers::CONTROL,
    ));
    assert!(!screen(&mut center, 70, 24).contains(key));
    press(&mut center, KeyCode::Char('2'));
    assert!(matches!(
        center.take_requests().as_slice(),
        [CenterRequest::CopyValue]
    ));
    press(&mut center, KeyCode::Esc);
    assert_eq!(center.inspected(), None);
    assert!(!screen(&mut center, 90, 30).contains("unsaved"));
}

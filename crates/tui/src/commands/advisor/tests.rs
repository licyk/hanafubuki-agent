// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! `/advisor`: the one command, its menu (the session's status and the
//! actions), the ask prompt, and where its replies are shown.

use std::sync::mpsc::Receiver;

use hanafubuki_agent_client_types::AdvisorSessionStatus;
use ratatui::crossterm::event::KeyCode;

use super::*;
use crate::agent_bridge::TurnUpdate;
use crate::app_event::{AgentCommand, Op};
use crate::chatwidget::ChatWidget;
use crate::commands::tests::session::{chat, key, run, screen, Sent};

fn session_call(call: SessionCall) -> Sent {
    Sent::Op(Op::Command(AgentCommand::Session(call)))
}

/// What the chat sent, the menu's later steps run as they come.
fn sent_after_steps(chat: &mut ChatWidget, events: &Receiver<AppEvent>) -> Vec<Sent> {
    let mut sent = Vec::new();
    while let Ok(event) = events.try_recv() {
        let event = match event {
            AppEvent::SelectionAction(inner) => *inner,
            event => event,
        };
        match event {
            AppEvent::CommandStep(step) => chat.run_command_step(step),
            event => sent.extend(crate::commands::tests::session::to_sent(event)),
        }
    }
    sent
}

fn menu(chat: &mut ChatWidget, status: Option<AdvisorSessionStatus>) {
    chat.handle_turn_update(TurnUpdate::Session(SessionReply::AdvisorMenu(status)));
}

fn type_text(chat: &mut ChatWidget, text: &str) {
    for character in text.chars() {
        key(chat, KeyCode::Char(character));
    }
}

#[test]
fn advisor_opens_the_menu() {
    let (mut chat, events) = chat(false);
    assert_eq!(
        run(&mut chat, &events, "advisor"),
        [session_call(SessionCall::AdvisorMenu)]
    );
}

#[test]
fn the_menu_shows_the_status_and_enables_or_disables() {
    let (mut chat, events) = chat(false);
    menu(
        &mut chat,
        Some(AdvisorSessionStatus {
            active: false,
            consultations: 2,
            limit: Some(5),
        }),
    );
    let shown = screen(&chat, 80);
    assert!(shown.contains("inactive · 2 consultations of 5"), "{shown}");
    assert!(shown.contains("Enable Advisor"), "{shown}");
    assert!(shown.contains("Disable Advisor"), "{shown}");
    assert!(shown.contains("Ask the Advisor a question…"), "{shown}");
    assert!(shown.contains("Configure Advisor…"), "{shown}");
    assert!(shown.contains("Outcome statistics"), "{shown}");
    // The first action is selected.
    sent_after_steps(&mut chat, &events);
    key(&mut chat, KeyCode::Enter);
    assert_eq!(
        sent_after_steps(&mut chat, &events),
        [session_call(SessionCall::AdvisorActive(true))]
    );

    menu(
        &mut chat,
        Some(AdvisorSessionStatus {
            active: true,
            consultations: 1,
            limit: None,
        }),
    );
    let shown = screen(&chat, 80);
    assert!(shown.contains("active · 1 consultations"), "{shown}");
    key(&mut chat, KeyCode::Down);
    key(&mut chat, KeyCode::Enter);
    assert_eq!(
        sent_after_steps(&mut chat, &events),
        [session_call(SessionCall::AdvisorActive(false))]
    );
}

#[test]
fn the_menu_without_a_session_is_inactive() {
    let (mut chat, events) = chat(false);
    menu(&mut chat, None);
    let shown = screen(&chat, 80);
    assert!(shown.contains("inactive · no consultations yet"), "{shown}");
    sent_after_steps(&mut chat, &events);
}

#[test]
fn asking_a_question_opens_the_prompt_and_consults_once() {
    let (mut chat, events) = chat(false);
    menu(&mut chat, None);
    for _ in 0..2 {
        key(&mut chat, KeyCode::Down);
    }
    key(&mut chat, KeyCode::Enter);
    sent_after_steps(&mut chat, &events);
    let prompt = screen(&chat, 80);
    assert!(prompt.contains("Ask the Advisor"), "{prompt}");
    type_text(&mut chat, "Is this enough?");
    key(&mut chat, KeyCode::Enter);
    assert_eq!(
        sent_after_steps(&mut chat, &events),
        [session_call(SessionCall::AdvisorManual(
            "Is this enough?".to_string()
        ))]
    );
}

#[test]
fn statistics_are_asked_for_and_shown() {
    let (mut chat, events) = chat(false);
    menu(&mut chat, None);
    for _ in 0..4 {
        key(&mut chat, KeyCode::Down);
    }
    key(&mut chat, KeyCode::Enter);
    assert_eq!(
        sent_after_steps(&mut chat, &events),
        [session_call(SessionCall::AdvisorStats)]
    );
    chat.handle_turn_update(TurnUpdate::Session(SessionReply::AdvisorStats(
        hanafubuki_agent_client_types::AdvisorStats::default(),
    )));
    let report = sent_after_steps(&mut chat, &events);
    assert!(
        matches!(&report[..], [Sent::Report(text)] if text.contains("0 retained outcomes")),
        "{report:?}"
    );
}

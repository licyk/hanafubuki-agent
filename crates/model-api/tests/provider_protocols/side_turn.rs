use super::*;

#[tokio::test]
async fn side_turn_preserves_serialized_cache_prefix_and_disables_tools() {
    for responses in [false, true] {
        let payload = if responses {
            concat!("data: {\"type\":\"response.created\",\"response\":{\"id\":\"response-side\"}}\n\n", "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"response-side\",\"end_turn\":true}}\n\n", "data: [DONE]\n\n")
        } else {
            concat!("data: {\"id\":\"chat-side\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n", "data: [DONE]\n\n")
        };
        let server = FakeHttpServer::start(
            (0..2)
                .map(|_| {
                    PlannedResponse::sse(vec![ResponseFragment::immediate(payload.as_bytes())])
                })
                .collect(),
        )
        .await;
        let transport: Box<dyn ModelPort> = if responses {
            Box::new(ResponsesModelTransport::new(provider(&server)).unwrap())
        } else {
            Box::new(ChatCompletionsModelTransport::new(provider(&server)).unwrap())
        };
        assert!(transport.supports_cached_side_turn());
        let original = fixture_request();
        collect_request(transport.as_ref(), original.clone()).await;
        let mut side = original;
        side.tool_choice = ModelToolChoice::None;
        side.input.push(ModelInputItem::AssistantMessage {
            phase: Some(ModelMessagePhase::FinalAnswer),
            text: "Complete".into(),
        });
        side.input
            .push(ModelInputItem::user_text("Predict the next message"));
        collect_request(transport.as_ref(), side).await;
        let captured = server.requests();
        assert_eq!(captured.len(), 2);
        let first: Value = serde_json::from_slice(&captured[0].body).unwrap();
        let second: Value = serde_json::from_slice(&captured[1].body).unwrap();
        assert_eq!(first["tool_choice"], "auto");
        assert_eq!(second["tool_choice"], "none");
        for field in [
            "model",
            "instructions",
            "tools",
            "reasoning",
            "parallel_tool_calls",
        ] {
            assert_eq!(first[field], second[field], "{field}");
        }
        let key = if responses { "input" } else { "messages" };
        let before = first[key].as_array().unwrap();
        let after = second[key].as_array().unwrap();
        assert_eq!(&after[..before.len()], before);
        assert_eq!(after.len(), before.len() + 2);
    }
}

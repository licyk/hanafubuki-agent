use super::*;
use hanafubuki_agent_model_api::{GeminiModelTransport, ModelApiProtocol};

#[tokio::test]
async fn native_token_counts_include_the_sampling_prompt_and_tools() {
    let request = fixture_request();
    for protocol in [
        ModelApiProtocol::Responses,
        ModelApiProtocol::AnthropicMessages,
        ModelApiProtocol::GeminiGenerateContent,
    ] {
        let response = if protocol == ModelApiProtocol::GeminiGenerateContent {
            r#"{"totalTokens":1234}"#
        } else {
            r#"{"input_tokens":1234}"#
        };
        let server = FakeHttpServer::start(vec![PlannedResponse::status(200, response)]).await;
        let provider = provider(&server);
        let model: Box<dyn ModelPort> = match protocol {
            ModelApiProtocol::Responses => {
                Box::new(ResponsesModelTransport::new(provider).unwrap())
            }
            ModelApiProtocol::AnthropicMessages => {
                Box::new(AnthropicMessagesModelTransport::new(provider).unwrap())
            }
            _ => Box::new(GeminiModelTransport::new(provider, protocol).unwrap()),
        };
        assert_eq!(
            model
                .count_input_tokens(&request, CancellationToken::default())
                .await,
            Some(1234)
        );
        let sent = &server.requests()[0];
        let body: Value = serde_json::from_slice(&sent.body).unwrap();
        let (path, body) = match protocol {
            ModelApiProtocol::Responses => ("/v1/responses/input_tokens", &body),
            ModelApiProtocol::AnthropicMessages => ("/v1/messages/count_tokens", &body),
            _ => (
                "/v1/models/fixture-model:countTokens",
                &body["generateContentRequest"],
            ),
        };
        assert_eq!(sent.path, path);
        assert!(body["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty()));
        assert!(body.to_string().contains("Use typed tools."));
        assert!(body.to_string().contains("hello"));
        assert!(body.get("stream").is_none());
    }
}

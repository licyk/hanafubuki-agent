use super::*;
use crate::{AgentKernelRegistries, EphemeralAgentHistoryStore};
use std::sync::Arc;

fn service() -> AgentService {
    AgentService::without_default_model_with_history_store(
        AgentKernelRegistries::default(),
        Arc::new(EphemeralAgentHistoryStore::default()),
    )
}

#[test]
fn only_the_current_service_and_binding_can_use_a_temporary_address() {
    let core = service();
    let protocol = ModelApiProtocol::Responses;
    let managed = ModelAddress {
        base_url: "http://127.0.0.1:8900/v1",
        binding: Some("source"),
    };
    assert!(core.model_endpoint(protocol, managed).is_err());
    let lease = core
        .bind_model_endpoint("source".into(), protocol, managed.base_url)
        .unwrap();
    let old = core.model_endpoint(protocol, managed).unwrap();
    assert!(old.is_active());
    assert!(service().model_endpoint(protocol, managed).is_err());
    assert!(core
        .model_endpoint(ModelApiProtocol::ChatCompletions, managed)
        .is_err());
    assert!(core
        .model_endpoint(
            protocol,
            ModelAddress {
                base_url: "http://127.0.0.1:8901/v1",
                ..managed
            }
        )
        .is_err());
    assert!(core
        .bind_model_endpoint("source".into(), protocol, managed.base_url)
        .is_err());
    drop(lease);
    assert!(core.model_endpoint(protocol, managed).is_err());
    let _new = core
        .bind_model_endpoint("source".into(), protocol, managed.base_url)
        .unwrap();
    assert!(core.model_endpoint(protocol, managed).unwrap().is_active());
    assert!(!old.is_active());
    assert!(core
        .model_endpoint(protocol, managed.base_url.into())
        .unwrap()
        .is_active());
}

use super::*;
use hanafubuki_agent_session_types::{AgentGeneration, AgentTurnId};
use std::sync::atomic::{AtomicUsize, Ordering};

struct FakePort {
    calls: AtomicUsize,
    pending: bool,
}
impl ComposerPredictionPort for FakePort {
    fn sample(
        &self,
        _request: AgentComposerPredictionRequest,
        _prompt: String,
        cancellation: CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, AgentError>> + Send + '_>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if self.pending {
                while !cancellation.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
            Ok(Some("Try the next step".into()))
        })
    }
}
fn service(port: Arc<FakePort>, enabled: bool) -> ComposerPredictionService {
    ComposerPredictionService {
        port,
        enabled,
        alternatives: false,
        timeout: Duration::from_secs(10),
        stopping: Default::default(),
        state: Mutex::new(State::default()),
    }
}
fn request() -> AgentComposerPredictionRequest {
    AgentComposerPredictionRequest {
        session_id: AgentSessionId::new(1),
        turn_id: AgentTurnId::new(1),
        generation: AgentGeneration::new(1),
        composer_epoch: 4,
    }
}

#[tokio::test]
async fn cancelled_before_start_and_disabled_make_no_request() {
    let port = Arc::new(FakePort {
        calls: AtomicUsize::new(0),
        pending: false,
    });
    let enabled = service(port.clone(), true);
    let req = request();
    enabled.cancel(req.session_id, req.composer_epoch);
    assert!(enabled.predict(req).await.unwrap().is_none());
    assert!(service(port.clone(), false)
        .predict(req)
        .await
        .unwrap()
        .is_none());
    assert_eq!(port.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cancellation_during_prediction_rejects_late_reply() {
    let port = Arc::new(FakePort {
        calls: AtomicUsize::new(0),
        pending: true,
    });
    let service = service(port.clone(), true);
    let req = request();
    let respond = service.predict(req);
    let cancel = async {
        while port.calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        service.cancel(req.session_id, req.composer_epoch);
    };
    let (result, ()) = tokio::join!(respond, cancel);
    assert!(result.unwrap().is_none());
    assert_eq!(port.calls.load(Ordering::SeqCst), 1);
}

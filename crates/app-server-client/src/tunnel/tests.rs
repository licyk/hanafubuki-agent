use super::*;
use crate::RemoteConfig;

#[test]
fn repeated_calls_can_share_an_active_forward_and_release_it_independently() {
    let config = RemoteConfig {
        tunnel_host: "build-box".into(),
        ..Default::default()
    };
    let tunnel = Arc::new(Tunnel::new(config.tunnel().unwrap()));
    {
        let mut inner = tunnel.inner.lock();
        inner.phase = TunnelPhase::Active;
        inner.local_port = Some(3737);
    }
    // A synchronous lock stall cannot be interrupted by a Tokio timeout.
    let (tx, rx) = std::sync::mpsc::channel();
    let client = Arc::clone(&tunnel);
    let worker = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let first = runtime.block_on(client.ensure()).unwrap();
        let second = runtime.block_on(client.ensure()).unwrap();
        tx.send((first, second)).unwrap();
    });
    let (first, second) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    worker.join().unwrap();
    assert_eq!(first.local_port(), 3737);
    assert_eq!(second.local_port(), first.local_port());
    assert_eq!(tunnel.inner.lock().leases, 2);
    drop(first);
    assert_eq!(tunnel.inner.lock().leases, 1);
    drop(second);
    assert_eq!(tunnel.inner.lock().leases, 0);
}

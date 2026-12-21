use super::*;
use crate::RemoteConfig;

#[test]
fn a_socket_url_forwards_to_the_socket_path_and_dials_a_loopback_websocket() {
    let config = RemoteConfig {
        mode: crate::RemoteMode::Tunnel,
        url: "/run/user/1000/hanafubuki-agent/daemon.sock".into(),
        tunnel_host: "build-box".into(),
        tunnel_local_port: 0,
        ..Default::default()
    };
    let tunnel = config.tunnel().unwrap();
    let args = arguments(&tunnel, 3737);
    let forward = args
        .iter()
        .skip_while(|arg| arg.as_str() != "-L")
        .nth(1)
        .unwrap();
    assert_eq!(
        forward,
        "127.0.0.1:3737:127.0.0.1:/run/user/1000/hanafubuki-agent/daemon.sock"
    );
    assert_eq!(local_url(&config.url, 3737), "ws://127.0.0.1:3737/");
}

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

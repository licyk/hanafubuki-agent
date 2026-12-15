use hanafubuki_agent_app_server_protocol::threads::ThreadReference;

#[test]
fn a_reference_binds_only_a_local_number_or_a_stable_node() {
    for path in [
        "thread://42",
        "thread://0123456789abcdef0123456789abcdef/42",
    ] {
        let thread = path.parse::<ThreadReference>().unwrap();
        assert_eq!(thread.thread_id, 42);
        assert_eq!(thread.to_string(), path);
    }
    for bad in [
        "thread://alias/42",
        "thread://0",
        "thread://42/3",
        "https://42",
        "thread://peer:42",
        "thread://0123456789abcdef0123456789abcdef/42/3",
    ] {
        assert!(bad.parse::<ThreadReference>().is_err(), "{bad}");
    }
}

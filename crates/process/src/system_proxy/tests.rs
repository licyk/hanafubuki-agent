use super::*;

#[test]
fn desktop_formats_preserve_protocols_and_exclusions() {
    let win = windows::parse(
        "http=one:80;https=two:81;socks=three:82;",
        "<local>;*.example.test",
    );
    assert_eq!(win.https.as_deref(), Some("http://two:81"));
    assert_eq!(win.all.as_deref(), Some("socks5h://three:82"));
    assert!(win.exclude_simple);
    assert_eq!(win.bypass, "example.test");
    assert_eq!(
        windows::parse("proxy:80;", "").all.as_deref(),
        Some("http://proxy:80")
    );

    let mac = macos::parse(
        "HTTPEnable : 0\nHTTPSEnable : 1\nHTTPSProxy : ::1\nHTTPSPort : 1080\n\
         ExceptionsList : <array> {\n0 : *.example.test\n}\n\
         __SCOPED__ : <dictionary> {\nen0 : <dictionary> {\nHTTPSPort : 99\n}\n}",
    );
    assert_eq!(mac.https.as_deref(), Some("http://[::1]:1080"));
    assert!(mac.http.is_none());
    assert_eq!(mac.bypass, "example.test");

    let kde =
        linux::kde("[Proxy Settings]\nProxyType=1\nhttpsProxy=http://example.test 1234").unwrap();
    assert_eq!(kde.https.as_deref(), Some("http://example.test:1234"));
    let gnome = linux::gnome(
        "org.gnome.system.proxy mode 'manual'\n\
         org.gnome.system.proxy.https host 'example.test'\n\
         org.gnome.system.proxy.https port 8888",
    )
    .unwrap();
    assert_eq!(gnome.https.as_deref(), Some("http://example.test:8888"));
    assert!(linux::gnome("org.gnome.system.proxy mode 'auto'").is_none());
}

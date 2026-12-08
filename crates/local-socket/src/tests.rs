// Modified from OpenAI Codex (Apache-2.0).

#[cfg(windows)]
use std::ffi::c_void;
use std::io::ErrorKind;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::io::FromRawHandle;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle;
#[cfg(windows)]
use std::path::Path;
#[cfg(windows)]
use std::ptr;

use pretty_assertions::assert_eq;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;

use super::*;

#[cfg(windows)]
use windows_sys::Win32::Foundation::LocalFree;
#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
#[cfg(windows)]
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
#[cfg(windows)]
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
#[cfg(windows)]
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
#[cfg(windows)]
use windows_sys::Win32::Security::Authorization::GetSecurityInfo;
#[cfg(windows)]
use windows_sys::Win32::Security::Authorization::SetNamedSecurityInfoW;
#[cfg(windows)]
use windows_sys::Win32::Security::Authorization::SE_FILE_OBJECT;
#[cfg(windows)]
use windows_sys::Win32::Security::CheckTokenMembership;
#[cfg(windows)]
use windows_sys::Win32::Security::CreateWellKnownSid;
#[cfg(windows)]
use windows_sys::Win32::Security::GetAce;
#[cfg(windows)]
use windows_sys::Win32::Security::GetSecurityDescriptorControl;
#[cfg(windows)]
use windows_sys::Win32::Security::GetSecurityDescriptorDacl;
#[cfg(windows)]
use windows_sys::Win32::Security::WinBuiltinAdministratorsSid;
#[cfg(windows)]
use windows_sys::Win32::Security::ACCESS_ALLOWED_ACE;
#[cfg(windows)]
use windows_sys::Win32::Security::ACE_HEADER;
#[cfg(windows)]
use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;
#[cfg(windows)]
use windows_sys::Win32::Security::INHERITED_ACE;
#[cfg(windows)]
use windows_sys::Win32::Security::PROTECTED_DACL_SECURITY_INFORMATION;
#[cfg(windows)]
use windows_sys::Win32::Security::SECURITY_MAX_SID_SIZE;
#[cfg(windows)]
use windows_sys::Win32::Security::SE_DACL_PROTECTED;
#[cfg(windows)]
use windows_sys::Win32::Security::TOKEN_USER;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::CreateFileW;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_WRITE;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::OPEN_EXISTING;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;
#[cfg(windows)]
use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;

/// One entry of a path's DACL, as the kernel reports it: whether it allows or
/// denies, its inheritance flags, its mask, and the account it names.
#[cfg(windows)]
struct Ace {
    allow: bool,
    flags: u8,
    mask: u32,
    sid: String,
}

/// The DACL a path carries and whether it is protected from its parent, read
/// through Win32: the assertion asks the kernel rather than a PowerShell module
/// that has to load first.
#[cfg(windows)]
fn read_dacl(path: &Path) -> (bool, Vec<Ace>) {
    // A socket is a reparse point, so it is opened as itself rather than as
    // what it points at, the way the validated directory is.
    let path_wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let handle = unsafe {
        CreateFileW(
            path_wide.as_ptr(),
            READ_CONTROL | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    assert_ne!(
        handle,
        INVALID_HANDLE_VALUE,
        "{} could not be opened: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let (mut descriptor, mut dacl) = (ptr::null_mut(), ptr::null_mut());
    let status = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    assert_eq!(
        status,
        ERROR_SUCCESS,
        "the DACL of {} could not be read: {}",
        path.display(),
        std::io::Error::from_raw_os_error(status as i32)
    );
    let (mut control, mut revision) = (0u16, 0u32);
    assert_ne!(
        unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) },
        0
    );
    let mut entries = Vec::new();
    if !dacl.is_null() {
        for index in 0..u32::from(unsafe { (*dacl).AceCount }) {
            let mut ace = ptr::null_mut();
            assert_ne!(unsafe { GetAce(dacl, index, &mut ace) }, 0);
            let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
            entries.push(Ace {
                allow: unsafe { (*ace.cast::<ACE_HEADER>()).AceType }
                    == ACCESS_ALLOWED_ACE_TYPE as u8,
                flags: unsafe { (*ace.cast::<ACE_HEADER>()).AceFlags },
                mask: unsafe { (*allowed).Mask },
                // The SID is inside the descriptor's own allocation: read it,
                // never free it.
                sid: sid_text(unsafe { ptr::addr_of_mut!((*allowed).SidStart).cast() }),
            });
        }
    }
    unsafe { LocalFree(descriptor as _) };
    (control & SE_DACL_PROTECTED != 0, entries)
}

/// The current user's SID, as the strings the DACL carries are written.
#[cfg(windows)]
fn current_user_sid() -> String {
    let user = crate::windows_security::current_user().expect("the current user's token");
    sid_text(unsafe { (*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid })
}

/// A DACL as one comparable line, so an ACL left untouched can be told from
/// one `prepare` rewrote.
#[cfg(windows)]
fn dacl_text(path: &Path) -> String {
    let (protected, entries) = read_dacl(path);
    let mut text = if protected {
        "D:P".to_owned()
    } else {
        "D:".to_owned()
    };
    for entry in entries {
        let kind = if entry.allow { 'A' } else { 'D' };
        let (flags, mask, sid) = (entry.flags, entry.mask, entry.sid);
        text.push_str(&format!("({kind}{flags:02X};{mask:08X};{sid})"));
    }
    text
}

/// Widens a path's DACL to Everyone, as an ACL this user did not write would
/// be: a DACL `prepare` must reject rather than repair.
#[cfg(windows)]
fn grant_everyone_full_control(path: &Path) {
    let sid = current_user_sid();
    let sddl: Vec<u16> = format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;WD)")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = ptr::null_mut();
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                /*stringsdrevision*/ 1,
                &mut descriptor,
                ptr::null_mut(),
            )
        },
        0,
        "the test DACL could not be built"
    );
    let mut present = 0;
    let mut dacl = ptr::null_mut();
    let mut defaulted = 0;
    assert_ne!(
        unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) },
        0
    );
    let path_wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // The protection is asked for as it is set: it is a property of the call,
    // not of the ACL it writes.
    let applied = unsafe {
        SetNamedSecurityInfoW(
            path_wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            dacl,
            ptr::null(),
        )
    };
    let error = std::io::Error::last_os_error();
    unsafe { LocalFree(descriptor as _) };
    assert_eq!(
        applied,
        ERROR_SUCCESS,
        "{} could not be given a broad DACL: {error}",
        path.display()
    );
}

/// A binary SID as the `S-1-5-21-…` text a DACL names accounts by.
#[cfg(windows)]
fn sid_text(sid: *mut c_void) -> String {
    let mut string = ptr::null_mut();
    assert_ne!(
        unsafe { ConvertSidToStringSidW(sid, &mut string) },
        0,
        "a SID in the DACL could not be written"
    );
    let mut length = 0;
    while unsafe { *string.add(length) } != 0 {
        length += 1;
    }
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(string, length) });
    unsafe { LocalFree(string as _) };
    text
}

/// Whether this process's own token belongs to Administrators, which is the
/// elevation `ensure_non_elevated_peer` refuses.
#[cfg(windows)]
fn is_administrator() -> bool {
    // A SID is a fixed-size binary structure, so the buffer is aligned to a
    // pointer the way the token's own SID buffer is.
    let mut sid = [0usize; (SECURITY_MAX_SID_SIZE as usize).div_ceil(std::mem::size_of::<usize>())];
    let mut size = SECURITY_MAX_SID_SIZE;
    assert_ne!(
        unsafe {
            CreateWellKnownSid(
                WinBuiltinAdministratorsSid,
                ptr::null_mut(),
                sid.as_mut_ptr().cast(),
                &mut size,
            )
        },
        0,
        "the Administrators SID could not be built"
    );
    let mut member = 0;
    assert_ne!(
        unsafe {
            CheckTokenMembership(
                /*tokenhandle*/ ptr::null_mut(),
                sid.as_mut_ptr().cast(),
                &mut member,
            )
        },
        0,
        "the token could not be asked about Administrators"
    );
    member != 0
}

#[cfg(windows)]
#[tokio::test]
async fn private_directory_rejects_volume_roots() {
    // A nonexistent volume keeps this regression safe even if root validation breaks.
    let root = Path::new(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\");
    assert_eq!(
        prepare_private_socket_directory(root)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput,
    );
}

#[cfg(windows)]
#[tokio::test]
async fn private_directory_rejects_junctions() {
    let temp = tempfile::TempDir::new().expect("temp directory");
    let target = temp.path().join("target");
    let junction = temp.path().join("junction");
    std::fs::create_dir(&target).expect("target");
    // `mklink` is a command built into `cmd.exe`, so making the link needs
    // neither a PowerShell module nor one of its cmdlets.
    let output = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&target)
        .output()
        .expect("create junction");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        prepare_private_socket_directory(&junction)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied,
    );
    assert_eq!(
        validate_private_socket_path(&junction.join("socket"))
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied,
    );
}

#[cfg(windows)]
#[tokio::test]
async fn socket_validation_pins_private_directory_without_creating_missing_paths() {
    let temp = tempfile::TempDir::new().expect("temp directory");
    let directory = temp.path().join("private");
    let socket_path = directory.join("socket");
    assert!(validate_private_socket_path(&socket_path).is_err());
    assert!(!directory.exists());
    prepare_private_socket_directory(&directory).await.unwrap();
    let (_validated_path, _guard) = validate_private_socket_path(&socket_path).unwrap();
    assert!(std::fs::rename(&directory, temp.path().join("moved")).is_err());
}

#[cfg(windows)]
#[tokio::test]
async fn socket_validation_rejects_broad_acl_without_repairing_it() {
    let temp = tempfile::TempDir::new().expect("temp directory");
    let directory = temp.path().join("private");
    prepare_private_socket_directory(&directory).await.unwrap();
    grant_everyone_full_control(&directory);
    let before = dacl_text(&directory);
    assert_eq!(
        validate_private_socket_path(&directory.join("socket"))
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied,
    );
    assert_eq!(
        prepare_private_socket_directory(&directory)
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::PermissionDenied,
    );
    assert_eq!(before, dacl_text(&directory));
}

#[cfg(windows)]
#[tokio::test]
async fn private_directory_supports_extended_length_paths() {
    let temp = tempfile::TempDir::new().expect("temp directory");
    let directory = temp.path().join("a".repeat(150)).join("b".repeat(150));
    prepare_private_socket_directory(&directory)
        .await
        .expect("create long private directory");
    prepare_private_socket_directory(&directory)
        .await
        .expect("validate long private directory");
    assert!(directory.is_dir());
}

#[cfg(windows)]
#[tokio::test]
async fn private_directory_acl_is_user_only_and_inherited_by_files() {
    let temp = tempfile::TempDir::new().expect("temp directory");
    let directory = temp.path().join("private");
    // Cover reusing an existing private directory as well as inheriting its DACL.
    prepare_private_socket_directory(&directory)
        .await
        .expect("create user-owned directory");
    prepare_private_socket_directory(&directory)
        .await
        .expect("private directory");
    std::fs::write(directory.join("child"), b"").expect("child file");
    let _listener = UnixListener::bind(directory.join("socket"))
        .await
        .expect("private socket");
    let user = current_user_sid();
    let (protected, entries) = read_dacl(&directory);
    assert!(protected, "the directory inherits broad access");
    assert_eq!(
        entries.len(),
        1,
        "the directory grants more than one account"
    );
    assert!(entries[0].allow, "the user is denied access");
    assert_eq!(entries[0].sid, user, "the directory grants another account");
    assert_eq!(entries[0].mask, FILE_ALL_ACCESS);
    // The child file and the socket are not given a DACL of their own: they
    // inherit this one, so the directory is the whole of their boundary.
    for path in [directory.join("child"), directory.join("socket")] {
        let (_, entries) = read_dacl(&path);
        assert_eq!(
            entries.len(),
            1,
            "{} grants more than one account",
            path.display()
        );
        assert!(entries[0].allow, "{} denies its user", path.display());
        assert_eq!(
            entries[0].sid,
            user,
            "{} grants another account",
            path.display()
        );
        assert_eq!(entries[0].mask, FILE_ALL_ACCESS, "{}", path.display());
        assert_eq!(
            entries[0].flags & INHERITED_ACE as u8,
            INHERITED_ACE as u8,
            "{} carries a DACL of its own",
            path.display()
        );
    }
}

#[tokio::test]
async fn prepare_private_socket_directory_creates_directory() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let socket_dir = temp_dir.path().join("app-server-control");

    prepare_private_socket_directory(&socket_dir)
        .await
        .expect("socket dir should be created");

    assert!(socket_dir.is_dir());
}

#[cfg(unix)]
#[tokio::test]
async fn prepare_private_socket_directory_sets_existing_permissions_to_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    for mode in [0o755, 0o600] {
        let socket_dir = temp_dir.path().join(format!("app-server-control-{mode:o}"));
        std::fs::create_dir(&socket_dir).expect("socket dir should be created");
        std::fs::set_permissions(&socket_dir, std::fs::Permissions::from_mode(mode))
            .expect("socket dir permissions should be changed");

        prepare_private_socket_directory(&socket_dir)
            .await
            .expect("socket dir permissions should be set exactly");

        let mode = std::fs::metadata(&socket_dir)
            .expect("socket dir metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn regular_file_path_is_not_stale_socket_path() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let regular_file = temp_dir.path().join("not-a-socket");
    std::fs::write(&regular_file, b"not a socket").expect("regular file should be created");

    assert!(!is_stale_socket_path(&regular_file)
        .await
        .expect("stale socket check should succeed"));
}

#[tokio::test]
async fn bound_listener_path_is_stale_socket_path() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let socket_path = temp_dir.path().join("socket");
    let _listener = match UnixListener::bind(&socket_path).await {
        Ok(listener) => listener,
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            eprintln!("skipping test: failed to bind unix socket: {err}");
            return;
        }
        Err(err) => panic!("failed to bind test socket: {err}"),
    };

    assert!(is_stale_socket_path(&socket_path)
        .await
        .expect("stale socket check should succeed"));
}

#[tokio::test]
async fn stream_round_trips_data_between_listener_and_client() {
    let temp_dir = tempfile::TempDir::new().expect("temp dir");
    let socket_path = temp_dir.path().join("socket");
    let mut listener = match UnixListener::bind(&socket_path).await {
        Ok(listener) => listener,
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            eprintln!("skipping test: failed to bind unix socket: {err}");
            return;
        }
        Err(err) => panic!("failed to bind test socket: {err}"),
    };

    let server_task = tokio::spawn(async move {
        let mut server_stream = listener.accept().await.expect("connection should accept");
        let mut request = [0; 7];
        server_stream
            .read_exact(&mut request)
            .await
            .expect("server should read request");
        assert_eq!(&request, b"request");
        server_stream
            .write_all(b"response")
            .await
            .expect("server should write response");
    });

    let mut client_stream = UnixStream::connect(&socket_path)
        .await
        .expect("client should connect");
    client_stream
        .write_all(b"request")
        .await
        .expect("client should write request");
    let mut response = [0; 8];
    client_stream
        .read_exact(&mut response)
        .await
        .expect("client should read response");
    assert_eq!(&response, b"response");

    server_task.await.expect("server task should join");
}

#[cfg(windows)]
#[tokio::test]
async fn implicit_peer_validation_rejects_elevated_listener() {
    let temp = tempfile::TempDir::new().unwrap();
    let path = temp.path().join("socket");
    let mut listener = UnixListener::bind(&path).await.unwrap();
    let client = UnixStream::connect(&path).await.unwrap();
    let _server = listener.accept().await.unwrap();
    // An administrator token is the elevation this test can hold: CI's runner
    // runs elevated, an ordinary shell does not.
    let expected = if is_administrator() {
        Err(ErrorKind::PermissionDenied)
    } else {
        Ok(())
    };
    assert_eq!(
        client.ensure_non_elevated_peer().map_err(|err| err.kind()),
        expected
    );
}

//! OS sandbox for the renderer process (ADR 0010, D6).
//!
//! The renderer owns the engine and hostile input, so it is the process that
//! gets restricted: no network, no filesystem writes. Everything it needs
//! arrives over the IPC pipe from the browser, which keeps the sockets.
//!
//! The profile is a seatbelt (Sandbox) profile applied with `sandbox_init`
//! before the renderer reads its first message. A platform without a sandbox
//! implementation cannot confine the renderer, so it does not serve: running
//! unconfined on hostile documents is the failure mode this whole phase exists
//! to prevent. `--no-sandbox` is the explicit, test-only override.

/// Everything the renderer is allowed to do.
///
/// Network and filesystem writes are denied outright. Reads are denied too,
/// except the paths the runtime itself needs to keep working: the C library and
/// system frameworks it was linked against (dyld may still resolve a symbol
/// lazily), `/dev/urandom` for hashing, and `/dev/null`. Page content never
/// comes from the disk — it arrives over the IPC pipe — so there is nothing
/// else to allow.
pub const PROFILE: &str = r#"
(version 1)
(deny default)
;; Mach IPC: nothing but the notification service the C library uses.
(allow mach-lookup (global-name "com.apple.system.notification_center"))
(allow mach-lookup (global-name "com.apple.system.logger"))
;; POSIX shared memory carries the frames.
(allow ipc-posix-shm)
(allow ipc-posix-shm-read-data)
(allow ipc-posix-shm-write-data)
(allow ipc-posix-shm-write-create)
(allow ipc-posix-shm-write-unlink)
;; Runtime reads: the C library and frameworks it was linked against.
(allow file-read*
    (subpath "/usr/lib")
    (subpath "/usr/local/lib")
    (subpath "/System/Library")
    (subpath "/Library/Apple/System")
    (literal "/dev/urandom")
    (literal "/dev/random")
    (literal "/dev/null"))
(allow file-write-data (literal "/dev/null"))
(allow sysctl-read)
(allow signal (target self))
"#;

/// A Mach service that exists on a stock macOS but is not on our allowlist, so
/// a lookup of it proves the Mach surface is actually narrowed.
pub const MACH_PROBE_SERVICE: &str = "com.apple.system.DirectoryService.libinfo_v1";

/// Whether a Mach service can be looked up in the bootstrap namespace.
pub fn mach_lookup(service: &str) -> bool {
    imp::mach_lookup(service)
}

/// One sandbox probe: what was attempted and whether it was permitted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    pub name: &'static str,
    pub allowed: bool,
}

/// Confine this process to [`PROFILE`].
pub fn apply() -> Result<(), String> {
    imp::apply(PROFILE)
}

/// Whether this build can confine a process at all.
pub fn is_enforced() -> bool {
    cfg!(target_os = "macos")
}

/// Confine the renderer before it serves anything, or refuse to serve.
///
/// On a platform that can confine (`is_enforced`), a failure to apply the
/// profile is fatal. On one that cannot, the process fails closed too: it exits
/// with an explanation instead of quietly running unsandboxed. `--no-sandbox`
/// is the only way past this, and it is for tests and local debugging.
pub fn confine(args: &[String]) -> Result<(), String> {
    let override_requested = args.iter().any(|a| a == "--no-sandbox");
    decision(override_requested, is_enforced(), apply())
}

/// The policy, separated from applying it so it can be tested without confining
/// the test process.
fn decision(
    override_requested: bool,
    enforced: bool,
    applied: Result<(), String>,
) -> Result<(), String> {
    if override_requested {
        return Ok(());
    }
    if !enforced {
        return Err("no OS sandbox on this platform yet".into());
    }
    applied
}

/// Attempt the operations the profile is supposed to forbid (and one it must
/// still allow), so a test can assert the confinement is real rather than
/// declared.
pub fn probe() -> Vec<Probe> {
    let mut out = Vec::new();

    // Network: connecting must fail.
    out.push(Probe {
        name: "tcp-connect",
        allowed: std::net::TcpStream::connect("127.0.0.1:9").is_ok(),
    });

    // Filesystem reads: reading an arbitrary host file must fail.
    out.push(Probe {
        name: "file-read",
        allowed: std::fs::read("/etc/hosts").is_ok(),
    });

    // The runtime must still be able to read the libraries it links against,
    // otherwise the allowlist is too tight to serve anything.
    // `/System/Library/CoreServices/SystemVersion.plist` is an ordinary file
    // inside an allowed system path, so this asserts the allowlist rather than
    // the dyld shared cache.
    out.push(Probe {
        name: "runtime-read",
        allowed: std::fs::read("/System/Library/CoreServices/SystemVersion.plist").is_ok(),
    });

    // Filesystem writes: creating a file must fail.
    let path = std::env::temp_dir().join("swiftforge-sandbox-probe");
    let write_allowed = std::fs::write(&path, b"probe").is_ok();
    if write_allowed {
        let _ = std::fs::remove_file(&path);
    }
    out.push(Probe {
        name: "file-write",
        allowed: write_allowed,
    });

    // Mach IPC: only the allowlisted services may be looked up.
    out.push(Probe {
        name: "mach-lookup",
        allowed: mach_lookup(MACH_PROBE_SERVICE),
    });

    // Shared memory: frames travel through it, so it must still work.
    #[cfg(unix)]
    {
        let name = swiftforge_ipc::shm::unique_name("probe");
        let allowed = match swiftforge_ipc::shm::SharedRegion::create(&name, 4096) {
            Ok(region) => {
                drop(region);
                true
            }
            Err(_) => false,
        };
        out.push(Probe {
            name: "shared-memory",
            allowed,
        });
    }

    out
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_int};

    #[link(name = "System")]
    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(errorbuf: *mut c_char);
        static mut bootstrap_port: u32;
        fn bootstrap_look_up2(
            bootstrap: u32,
            service: *const c_char,
            port: *mut u32,
            target_pid: i32,
            flags: u64,
        ) -> c_int;
    }

    /// Ask the bootstrap namespace for `service`; `KERN_SUCCESS` is 0.
    pub fn mach_lookup(service: &str) -> bool {
        let Ok(name) = CString::new(service) else {
            return false;
        };
        let mut port: u32 = 0;
        // SAFETY: `bootstrap_port` is a libSystem global, the name is a valid
        // NUL-terminated string, and `port` outlives the call.
        let status = unsafe { bootstrap_look_up2(bootstrap_port, name.as_ptr(), &mut port, 0, 0) };
        status == 0
    }

    pub fn apply(profile: &str) -> Result<(), String> {
        let profile = CString::new(profile).map_err(|err| err.to_string())?;
        let mut error: *mut c_char = std::ptr::null_mut();
        // SAFETY: both pointers are valid for the call; `error` is only read
        // when `sandbox_init` reports failure and is then released with
        // `sandbox_free_error`.
        let status = unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) };
        if status == 0 {
            return Ok(());
        }
        if error.is_null() {
            return Err("sandbox_init failed".into());
        }
        let message = unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned();
        unsafe { sandbox_free_error(error) };
        Err(message)
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn apply(_profile: &str) -> Result<(), String> {
        Err("no OS sandbox on this platform yet".into())
    }

    pub fn mach_lookup(_service: &str) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::decision;

    #[test]
    fn confinement_fails_closed_and_the_override_is_explicit() {
        // Confined by the OS: serve.
        assert!(decision(false, true, Ok(())).is_ok());
        // The OS can confine but refused: do not serve unconfined.
        assert!(decision(false, true, Err("profile rejected".into())).is_err());
        // No sandbox implementation on this platform: do not serve unconfined,
        // even though `apply` might otherwise have returned an error we could
        // have printed and ignored.
        let refused = decision(false, false, Err("no OS sandbox".into()));
        assert!(refused.is_err(), "a platform without a sandbox must fail closed");
        assert_eq!(refused.unwrap_err(), "no OS sandbox on this platform yet");
        // The test-only escape hatch, and nothing else, may skip confinement.
        assert!(decision(true, false, Err("no OS sandbox".into())).is_ok());
    }
}

//! The renderer must be confined by the OS, not merely by the protocol.
//!
//! Runs the real binary with `--sandbox-check`: the process applies the seatbelt
//! profile and then reports whether network, filesystem writes and shared
//! memory are permitted.

#[test]
fn the_renderer_cannot_reach_the_network_or_write_files() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_swiftforge-renderer"))
        .arg("--sandbox-check")
        .output()
        .expect("run the renderer sandbox probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "probe exited {:?}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !stdout.contains("sandbox-apply=error"),
        "the sandbox could not be applied: {stdout}"
    );
    assert!(
        stdout.contains("mach-lookup-before=found"),
        "the probed Mach service is not present, so denial would be meaningless: {stdout}"
    );
    assert!(
        stdout.contains("mach-lookup=denied"),
        "the renderer can still look up arbitrary Mach services: {stdout}"
    );
    assert!(
        stdout.contains("tcp-connect=denied"),
        "the renderer can still open sockets: {stdout}"
    );
    assert!(
        stdout.contains("file-read=denied"),
        "the renderer can still read host files: {stdout}"
    );
    assert!(
        stdout.contains("runtime-read=allowed"),
        "the profile is too tight to run: {stdout}"
    );
    assert!(
        stdout.contains("file-write=denied"),
        "the renderer can still write files: {stdout}"
    );
    assert!(
        stdout.contains("shared-memory=allowed"),
        "frames need shared memory, which the profile blocks: {stdout}"
    );
}

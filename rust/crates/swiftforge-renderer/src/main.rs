//! The renderer executable: speaks the IPC protocol on stdin/stdout.

fn main() {
    if let Err(err) = swiftforge_renderer::serve_stdio() {
        // Diagnostics go to stderr; stdout is the message pipe.
        eprintln!("swiftforge-renderer: {err}");
        std::process::exit(1);
    }
}

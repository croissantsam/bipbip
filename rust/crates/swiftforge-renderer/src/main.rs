//! The renderer executable: speaks the IPC protocol on stdin/stdout.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = swiftforge_renderer::serve_stdio_with(&args) {
        // Diagnostics go to stderr; stdout is the message pipe.
        eprintln!("swiftforge-renderer: {err}");
        std::process::exit(1);
    }
}

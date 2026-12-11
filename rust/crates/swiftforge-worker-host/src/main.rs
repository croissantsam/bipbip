//! One worker's host process (ADR 0058, D2).
//!
//! The browser starts it, sends the script it already fetched, and offers it
//! controlled requests. The realm lives here, so closing every tab leaves it
//! running: that is what a registration means.

use std::io;

use swiftforge_worker_host::{
    read_frame, write_frame, HostCommand, HostEvent, Outcome as WireOutcome,
};
use swiftforge_webapi::worker_host::{Outcome, WorkerHost};

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();

    let first: Option<HostCommand> = read_frame(&mut input)?;
    let Some(HostCommand::Init {
        script_url,
        scope,
        origin,
        page_url,
        source,
    }) = first
    else {
        write_frame(
            &mut output,
            &HostEvent::Failed("the host needs an Init command first".to_string()),
        )?;
        return Ok(());
    };

    let host = WorkerHost::start(&script_url, source, &scope, &origin, &page_url);
    write_frame(&mut output, &HostEvent::Ready)?;
    for line in host.take_logs() {
        write_frame(&mut output, &HostEvent::Console(line))?;
    }

    while let Some(command) = read_frame(&mut input)? {
        match command {
            HostCommand::Fetch { id, url, method } => {
                let outcome = match host.fetch(&url, &method) {
                    Outcome::Response {
                        status,
                        content_type,
                        body,
                    } => WireOutcome::Response {
                        status,
                        content_type,
                        body,
                    },
                    Outcome::Fallback => WireOutcome::Fallback,
                    Outcome::Failed(why) => WireOutcome::Failed(why),
                };
                write_frame(&mut output, &HostEvent::Answer { id, outcome })?;
                for line in host.take_logs() {
                    write_frame(&mut output, &HostEvent::Console(line))?;
                }
            }
            HostCommand::Shutdown => break,
            HostCommand::Init { .. } => {
                write_frame(
                    &mut output,
                    &HostEvent::Failed("this host already started".to_string()),
                )?;
            }
        }
    }
    Ok(())
}

//! A worker host process answers a fetch with no page anywhere: the realm, and
//! nothing else (ADR 0058, D2).

use std::io::Write;
use std::process::{Command, Stdio};

use swiftforge_worker_host::{read_frame, write_frame, HostCommand, HostEvent, Outcome};

const SCRIPT: &str = "self.addEventListener('fetch', function (event) {\n\
                        event.respondWith(new Response('from the host',\n\
                          { status: 200, headers: { 'content-type': 'text/plain' } }));\n\
                      });";

#[test]
fn the_host_process_answers_a_fetch_with_no_page() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_swiftforge-worker-host"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn the worker host");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = std::io::BufReader::new(child.stdout.take().expect("stdout"));

    write_frame(
        &mut stdin,
        &HostCommand::Init {
            script_url: "https://app.test/sw.js".into(),
            scope: "https://app.test/".into(),
            origin: "https://app.test".into(),
            page_url: "https://app.test/app/page.html".into(),
            source: SCRIPT.into(),
        },
    )
    .expect("init");
    assert_eq!(
        read_frame::<_, HostEvent>(&mut stdout).expect("ready"),
        Some(HostEvent::Ready)
    );

    write_frame(
        &mut stdin,
        &HostCommand::Fetch {
            id: 1,
            url: "https://app.test/app/data.txt".into(),
            method: "GET".into(),
        },
    )
    .expect("fetch");

    let mut answer = None;
    for _ in 0..4 {
        match read_frame::<_, HostEvent>(&mut stdout).expect("read") {
            Some(HostEvent::Answer { id: 1, outcome }) => {
                answer = Some(outcome);
                break;
            }
            Some(_) => {}
            None => break,
        }
    }
    assert_eq!(
        answer,
        Some(Outcome::Response {
            status: 200,
            content_type: "text/plain".into(),
            body: b"from the host".to_vec(),
        }),
        "the host's realm must answer, with no page and no network"
    );

    write_frame(&mut stdin, &HostCommand::Shutdown).expect("shutdown");
    let _ = stdin.flush();
    let _ = child.wait();
}

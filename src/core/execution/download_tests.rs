use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::config::builtin;
use crate::core::comfy::{Client, RemoteFile, RemoteKind};
use crate::core::test_support;

use super::download::download_files;

fn remote(filename: &str) -> RemoteFile {
    RemoteFile {
        filename: filename.to_string(),
        subfolder: String::new(),
        kind: RemoteKind::Output,
    }
}

#[tokio::test]
async fn downloads_stream_to_slots_concurrently() {
    let (addr, server) = test_support::spawn_server(2, |request| {
        if request.contains("filename=a.png") {
            test_support::response("200 OK", b"first")
        } else {
            test_support::response("200 OK", b"second")
        }
    });
    let dir = TempDir::new().unwrap();
    let client = Client::new(&format!("http://{addr}")).unwrap();
    let remote = vec![remote("a.png"), remote("b.png")];

    download_files(
        &client,
        &remote,
        dir.path(),
        Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
        builtin(),
    )
    .await
    .unwrap();

    assert_eq!(std::fs::read(dir.path().join("0.png")).unwrap(), b"first");
    assert_eq!(std::fs::read(dir.path().join("1.png")).unwrap(), b"second");
    server.join().unwrap();
}

#[tokio::test]
async fn a_failed_download_is_removed_and_named_in_the_error() {
    let requests = AtomicUsize::new(0);
    let (addr, server) = test_support::spawn_server(2, move |_request| {
        let index = requests.fetch_add(1, Ordering::SeqCst);
        if index == 0 {
            let mut response =
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
            response.extend_from_slice(b"part");
            response
        } else {
            test_support::response("404 Not Found", b"")
        }
    });
    let dir = TempDir::new().unwrap();
    let client = Client::new(&format!("http://{addr}")).unwrap();
    let mut messages = builtin().clone();
    messages.run.download_failed = "CUSTOM {name} | {path} | {detail}".to_string();

    let error = download_files(
        &client,
        &[remote("bad.png")],
        dir.path(),
        Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
        &messages,
    )
    .await
    .unwrap_err();

    let errors = error.render_errors(&messages);
    assert_eq!(errors.len(), 1);
    let text = error.render(&messages);
    let expected = dir.path().join("0.png");
    assert!(text.starts_with("CUSTOM 0.png | "), "{text}");
    assert!(text.contains(&expected.display().to_string()), "{text}");
    assert!(text.contains("no such output file"), "{text}");
    assert!(!expected.exists(), "partial output must be removed");
    assert!(errors[0].contains("no such output file"), "{}", errors[0]);
    server.join().unwrap();
}

#[tokio::test]
async fn partial_failure_keeps_successful_outputs() {
    let (addr, server) = test_support::spawn_server(2, |request| {
        if request.contains("filename=good.png") {
            test_support::response("200 OK", b"good")
        } else {
            test_support::response("404 Not Found", b"")
        }
    });
    let dir = TempDir::new().unwrap();
    let client = Client::new(&format!("http://{addr}")).unwrap();
    let remote = vec![remote("bad.png"), remote("good.png")];

    let error = download_files(
        &client,
        &remote,
        dir.path(),
        Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
        builtin(),
    )
    .await
    .unwrap_err();

    let errors = error.render_errors(builtin());
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("0.png"), "{}", errors[0]);
    let text = error.render(builtin());
    assert!(text.contains("0.png"), "{text}");
    assert!(!dir.path().join("0.png").exists());
    assert_eq!(std::fs::read(dir.path().join("1.png")).unwrap(), b"good");
    server.join().unwrap();
}

#[tokio::test]
async fn failure_keeps_unstarted_outputs_as_failed() {
    let (addr, server) = test_support::spawn_server(4, |request| {
        if request.contains("filename=bad.png") {
            test_support::response("404 Not Found", b"")
        } else {
            test_support::response("200 OK", b"ok")
        }
    });
    let dir = TempDir::new().unwrap();
    let client = Client::new(&format!("http://{addr}")).unwrap();
    let remote = vec![
        remote("bad.png"),
        remote("a.png"),
        remote("b.png"),
        remote("c.png"),
        remote("d.png"),
    ];

    let error = download_files(
        &client,
        &remote,
        dir.path(),
        Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
        builtin(),
    )
    .await
    .unwrap_err();

    let errors = error.render_errors(builtin());
    assert_eq!(errors.len(), 2);
    assert!(errors[0].contains("0.png"), "{}", errors[0]);
    assert!(errors[1].contains("4.png"), "{}", errors[1]);
    assert!(
        errors[1].contains(&builtin().run.download_skipped),
        "{}",
        errors[1]
    );
    assert!(!dir.path().join("4.png").exists());
    let text = error.render(builtin());
    assert!(text.contains("4.png"), "{text}");
    assert!(text.contains(&builtin().run.download_skipped), "{text}");
    server.join().unwrap();
}

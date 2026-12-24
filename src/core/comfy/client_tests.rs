use std::time::Instant;

use crate::core::error::{ComfyError, Stage};

use super::Client;

#[test]
fn base_url_with_or_without_trailing_slash_uses_the_same_endpoint() {
    let with = Client::new("http://example.com:8188/").unwrap();
    let without = Client::new("http://example.com:8188").unwrap();

    assert_eq!(with.base, without.base);
    assert_eq!(
        with.endpoint("system_stats").unwrap().as_str(),
        "http://example.com:8188/system_stats"
    );
    assert_eq!(
        without.endpoint("system_stats").unwrap().as_str(),
        "http://example.com:8188/system_stats"
    );
}

#[test]
fn base_url_path_prefix_is_kept() {
    let client = Client::new("http://example.com:8188/api").unwrap();

    assert_eq!(
        client.endpoint("system_stats").unwrap().as_str(),
        "http://example.com:8188/api/system_stats"
    );
}

#[test]
fn invalid_base_url_is_rejected() {
    let err = Client::new("ftp://example.com").err().unwrap();

    assert!(matches!(err, ComfyError::Raw { .. }));
    assert!(
        err.render(crate::config::builtin())
            .contains("scheme must be http or https")
    );
}

#[test]
fn only_transient_failures_are_retryable() {
    assert!(
        ComfyError::Transport {
            url: "http://127.0.0.1".to_string(),
            detail: "reset".to_string(),
        }
        .retryable()
    );
    for status in [408, 429, 500, 503] {
        assert!(
            ComfyError::HttpStatus {
                stage: Stage::Execution,
                status,
                body: String::new(),
            }
            .retryable()
        );
    }
    for status in [200, 400, 404] {
        assert!(
            !ComfyError::HttpStatus {
                stage: Stage::Execution,
                status,
                body: String::new(),
            }
            .retryable()
        );
    }
    assert!(
        !ComfyError::MissingFile {
            filename: "a.png".to_string(),
        }
        .retryable()
    );
    assert!(
        !ComfyError::Raw {
            stage: Stage::Submit,
            detail: "bad".to_string(),
        }
        .retryable()
    );
    assert!(
        !ComfyError::Timeout {
            prompt_id: "p".to_string(),
            seconds: 1,
        }
        .retryable()
    );
}

#[tokio::test]
async fn client_retries_a_5xx_response() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use crate::core::test_support;

    let requests = AtomicUsize::new(0);
    let (addr, server) = test_support::spawn_server(2, move |_request| {
        let index = requests.fetch_add(1, Ordering::SeqCst);
        if index == 0 {
            test_support::response("500 Internal Server Error", b"fail")
        } else {
            test_support::response("200 OK", b"")
        }
    });
    let client = Client::new(&format!("http://{addr}")).unwrap();
    let ok = client
        .has_input("a.png", Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    assert!(ok);
    server.join().unwrap();
}

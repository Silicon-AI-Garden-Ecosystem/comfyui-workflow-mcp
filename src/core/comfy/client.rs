use std::time::Instant;

use bytes::Bytes;
use serde_json::Value as Json;
use url::Url;

use crate::config::parse_base_url;
use crate::core::error::{ComfyError, Stage, preview_body};
use crate::core::retry::with_retry;

use super::{
    DownloadResponse, HistoryEntry, RemoteFile, Status, SubmitOk, error_chain, json_error,
    parse_body, pretty,
};

#[derive(Clone)]
pub(crate) struct Client {
    http: reqwest::Client,
    base: Url,
}

impl Client {
    /// Rebuilt for every call rather than cached:
    /// the TLS behaviour rides on the URL scheme,
    /// so a client must not outlive a configuration change.
    pub(crate) fn new(base_url: &str) -> Result<Self, ComfyError> {
        let base = parse_base_url(base_url).map_err(check_error)?;

        // reqwest 0.13 panics in `build()` unless its crypto provider is installed,
        // installing it twice returns Err, which is harmless here.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        let mut builder = reqwest::Client::builder().tls_backend_rustls();

        // reqwest loads the platform root certificates while building the client,
        // even for plain http: without /etc/ssl/certs (nix sandbox) that build fails outright.
        if base.scheme() != "https" {
            builder = builder.tls_danger_accept_invalid_certs(true);
        }

        let http = builder.build().map_err(|err| ComfyError::Transport {
            url: base.to_string(),
            detail: error_chain(&err),
        })?;

        Ok(Self { http, base })
    }

    pub(crate) async fn system_stats(&self) -> Result<String, ComfyError> {
        let request = self.http.get(self.endpoint("system_stats")?);
        let response = self.send(request).await?;
        let status = response.status().as_u16();
        let body = self.text(response).await?;

        if status != 200 {
            return Err(json_error(Stage::Submit, status, &body));
        }
        let value = parse_body(Stage::Submit, status, &body)?;
        let version = value
            .get("comfyui_version")
            .and_then(Json::as_str)
            .ok_or_else(|| ComfyError::Raw {
                stage: Stage::Submit,
                detail: pretty(&value),
            })?;
        Ok(format!("ComfyUI {version}"))
    }

    /// `HEAD` answers 200/404 with no body (measured),
    /// so a file that ComfyUI already holds costs one round trip and zero bytes,
    /// anything else means a proxy is in the way.
    pub(in crate::core) async fn has_input(
        &self,
        name: &str,
        deadline: Instant,
    ) -> Result<bool, ComfyError> {
        with_retry(deadline, ComfyError::retryable, || {
            self.has_input_once(name)
        })
        .await
    }

    async fn has_input_once(&self, name: &str) -> Result<bool, ComfyError> {
        let request = self
            .http
            .head(self.endpoint("view")?)
            .query(&[("filename", name), ("type", "input")]);
        let response = self.send(request).await?;

        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => {
                let body = response.text().await.unwrap_or_default();
                Err(ComfyError::HttpStatus {
                    stage: Stage::Check,
                    status,
                    body: preview_body(&body),
                })
            }
        }
    }

    /// The multipart part's filename is the only thing that decides the stored name,
    /// the `filename` form field is ignored (measured).
    /// `overwrite` keeps uploads idempotent,
    /// and the returned name is still authoritative: ComfyUI suffixes on a collision.
    pub(in crate::core) async fn upload_input(
        &self,
        name: &str,
        bytes: Bytes,
        deadline: Instant,
    ) -> Result<String, ComfyError> {
        with_retry(deadline, ComfyError::retryable, || {
            self.upload_input_once(name, bytes.clone())
        })
        .await
    }

    async fn upload_input_once(&self, name: &str, bytes: Bytes) -> Result<String, ComfyError> {
        let form = reqwest::multipart::Form::new()
            .text("type", "input")
            .text("overwrite", "true")
            .part(
                "image",
                reqwest::multipart::Part::stream(reqwest::Body::from(bytes))
                    .file_name(name.to_string()),
            );

        let request = self
            .http
            .post(self.endpoint("upload/image")?)
            .multipart(form);
        let response = self.send(request).await?;
        let status = response.status().as_u16();
        let body = self.text(response).await?;

        if status != 200 {
            return Err(json_error(Stage::Upload, status, &body));
        }

        let value = parse_body(Stage::Upload, status, &body)?;
        let stored = value.get("name").and_then(Json::as_str);
        let subfolder = value
            .get("subfolder")
            .and_then(Json::as_str)
            .filter(|folder| !folder.is_empty());

        match (subfolder, stored) {
            (Some(folder), Some(stored)) => Ok(format!("{folder}/{stored}")),
            (None, Some(stored)) => Ok(stored.to_string()),
            _ => Err(ComfyError::Raw {
                stage: Stage::Upload,
                detail: pretty(&value),
            }),
        }
    }

    /// A 200 alone is not success:
    /// the measured rule is HTTP 200 *and* empty `node_errors`,
    /// a validation failure is a 400 whose body is forwarded unchanged.
    pub(in crate::core) async fn submit(
        &self,
        prompt: &Json,
        client_id: &str,
    ) -> Result<SubmitOk, ComfyError> {
        let payload = serde_json::json!({ "prompt": prompt, "client_id": client_id });
        let request = self.http.post(self.endpoint("prompt")?).json(&payload);
        let response = self.send(request).await?;
        let status = response.status().as_u16();
        let body = self.text(response).await?;

        match status {
            200 => {
                let value = parse_body(Stage::Submit, status, &body)?;
                let node_errors_empty = value
                    .get("node_errors")
                    .and_then(Json::as_object)
                    .is_some_and(|errors| errors.is_empty());
                let prompt_id = value.get("prompt_id").and_then(Json::as_str);
                match prompt_id {
                    Some(prompt_id) if node_errors_empty => Ok(SubmitOk {
                        prompt_id: prompt_id.to_string(),
                    }),
                    _ => Err(ComfyError::Raw {
                        stage: Stage::Submit,
                        detail: pretty(&value),
                    }),
                }
            }
            400 => Err(match serde_json::from_str::<Json>(&body) {
                Ok(value) => ComfyError::Raw {
                    stage: Stage::Submit,
                    detail: pretty(&value),
                },
                Err(_) => ComfyError::Raw {
                    stage: Stage::Submit,
                    detail: body,
                },
            }),
            _ => Err(json_error(Stage::Submit, status, &body)),
        }
    }

    /// An empty object means "still running", not an error.
    pub(in crate::core) async fn history(
        &self,
        prompt_id: &str,
        deadline: Instant,
    ) -> Result<Option<HistoryEntry>, ComfyError> {
        with_retry(deadline, ComfyError::retryable, || {
            self.history_once(prompt_id)
        })
        .await
    }

    async fn history_once(&self, prompt_id: &str) -> Result<Option<HistoryEntry>, ComfyError> {
        // The id must be in the path: without it ComfyUI returns the whole history.
        let path = format!("history/{prompt_id}");
        let request = self.http.get(self.endpoint(&path)?);
        let response = self.send(request).await?;
        let status = response.status().as_u16();
        let body = self.text(response).await?;

        if status != 200 {
            return Err(json_error(Stage::Execution, status, &body));
        }
        let value = parse_body(Stage::Execution, status, &body)?;

        let Some(entry) = value.get(prompt_id) else {
            return Ok(None);
        };

        let outputs = entry
            .get("outputs")
            .cloned()
            .unwrap_or_else(|| Json::Object(serde_json::Map::new()));
        let status_value = entry.get("status");
        let entry_status = Status {
            status_str: status_value
                .and_then(|s| s.get("status_str"))
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
            completed: status_value
                .and_then(|s| s.get("completed"))
                .and_then(Json::as_bool)
                .unwrap_or(false),
            messages: status_value
                .and_then(|s| s.get("messages"))
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default(),
        };

        Ok(Some(HistoryEntry {
            outputs,
            status: entry_status,
        }))
    }

    pub(in crate::core) async fn download_response(
        &self,
        file: &RemoteFile,
    ) -> Result<DownloadResponse, ComfyError> {
        // Real ComfyUI file names contain non-ASCII characters,
        // and a raw query would 400 the request line, `.query()` percent-encodes them.
        let request = self.http.get(self.endpoint("view")?).query(&[
            ("filename", file.filename.as_str()),
            ("subfolder", file.subfolder.as_str()),
            ("type", file.kind.as_str()),
        ]);
        let response = self.send(request).await?;
        let status = response.status().as_u16();

        // A 404 body is empty rather than JSON, so there is nothing to parse.
        if status == 404 {
            return Err(ComfyError::MissingFile {
                filename: file.filename.clone(),
            });
        }
        if status == 200 {
            return Ok(DownloadResponse {
                response,
                url: self.base.to_string(),
            });
        }

        let body = self.text(response).await?;
        Err(ComfyError::HttpStatus {
            stage: Stage::Download,
            status,
            body: preview_body(&body),
        })
    }

    fn endpoint(&self, path: &str) -> Result<Url, ComfyError> {
        self.base
            .join(path)
            .map_err(|err| check_error(format!("invalid endpoint {path:?}: {err}")))
    }

    async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ComfyError> {
        request.send().await.map_err(|err| self.transport(err))
    }

    async fn text(&self, response: reqwest::Response) -> Result<String, ComfyError> {
        response.text().await.map_err(|err| self.transport(err))
    }

    fn transport(&self, err: reqwest::Error) -> ComfyError {
        ComfyError::Transport {
            url: self.base.to_string(),
            detail: err.to_string(),
        }
    }
}

fn check_error(detail: impl Into<String>) -> ComfyError {
    ComfyError::Raw {
        stage: Stage::Check,
        detail: detail.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

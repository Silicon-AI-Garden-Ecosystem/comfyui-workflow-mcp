//! One error text per audience:
//! our own pre-flight errors are worded so the model can fix them,
//! ComfyUI's errors are forwarded unchanged.
//! Nothing re-wraps the text.

use std::fmt;
use std::path::PathBuf;

use crate::config::{Messages, builtin, fill};

#[derive(Debug)]
pub(super) enum RunError {
    Params(ParamError),
    Comfy(ComfyError),
    /// Independent failures stay separate for structured errors, one rendered error per entry.
    Multiple(Vec<String>),
    /// The whole run is bounded by one deadline:
    /// a stalled connection must not outlive the configured limit,
    /// just because it is not the polling loop.
    Timeout {
        stage: String,
        seconds: u64,
    },
    /// The workflow JSON lost a field the manifest pointed at,
    /// which can only happen if the file changed after it was loaded.
    MissingField(String),
    Io {
        path: PathBuf,
        detail: String,
    },
}

impl RunError {
    pub(super) fn io(path: impl Into<PathBuf>, err: impl ToString) -> Self {
        Self::Io {
            path: path.into(),
            detail: err.to_string(),
        }
    }

    /// Every branch defers to `[messages]`;
    /// `Display` uses the builtin copy so logs and tests can render without a config handle.
    pub(super) fn render_errors(&self, messages: &Messages) -> Vec<String> {
        let run = &messages.run;
        match self {
            Self::Params(err) => err.render_errors(messages),
            Self::Comfy(err) => vec![err.render(messages)],
            Self::Multiple(items) => items.clone(),
            Self::Timeout { stage, seconds } => vec![fill(
                &run.timeout,
                &[("seconds", &seconds.to_string()), ("stage", stage)],
            )],
            Self::MissingField(pointer) => vec![fill(&run.missing_field, &[("pointer", pointer)])],
            Self::Io { path, detail } => vec![fill(
                &run.io,
                &[("path", &path.display().to_string()), ("detail", detail)],
            )],
        }
    }

    pub(super) fn render(&self, messages: &Messages) -> String {
        self.render_errors(messages)
            .join(&messages.run.multiple_separator)
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(builtin()))
    }
}

impl From<ParamError> for RunError {
    fn from(value: ParamError) -> Self {
        Self::Params(value)
    }
}

impl From<ComfyError> for RunError {
    fn from(value: ComfyError) -> Self {
        Self::Comfy(value)
    }
}

/// Parameter validation failure: exactly the errors the model is able to fix.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ParamError {
    Missing {
        items: Vec<(String, Option<String>)>,
    },
    Unknown {
        unknown: Vec<String>,
        allowed: Vec<String>,
    },
    TypeMismatch {
        param: String,
        expected: &'static str,
        got: &'static str,
    },
    OutOfRange {
        param: String,
        min: f64,
        max: f64,
        got: f64,
    },
    NotInEnum {
        param: String,
        allowed: Vec<String>,
        got: String,
    },
    /// A defect in the workflow JSON, not in the model's arguments: only the author can fix it.
    BadTarget { param: String, pointer: String },
    /// Independent argument failures are reported together so one retry can fix all of them.
    Multiple(Vec<ParamError>),
}

impl ParamError {
    /// The wording lives in `[messages]`,
    /// this only decides which template and which arguments.
    /// Lists share one separator, so a translation stays consistent.
    pub(super) fn render_errors(&self, messages: &Messages) -> Vec<String> {
        match self {
            Self::Multiple(items) => items
                .iter()
                .flat_map(|err| err.render_errors(messages))
                .collect(),
            _ => vec![self.render_one(messages)],
        }
    }

    pub(super) fn render(&self, messages: &Messages) -> String {
        self.render_errors(messages)
            .join(&messages.run.multiple_separator)
    }

    fn render_one(&self, messages: &Messages) -> String {
        let params = &messages.params;
        let separator = messages.list_separator.as_str();
        match self {
            Self::Missing { items } => {
                let list = items
                    .iter()
                    .map(|(name, description)| match description {
                        Some(description) => fill(
                            &params.missing_with_description,
                            &[("name", name), ("description", description)],
                        ),
                        None => fill(&params.missing_bare, &[("name", name)]),
                    })
                    .collect::<Vec<_>>()
                    .join(separator);
                fill(&params.missing, &[("list", &list)])
            }
            Self::Unknown { unknown, allowed } => {
                let names = unknown
                    .iter()
                    .map(|name| fill(&params.quoted, &[("value", name)]))
                    .collect::<Vec<_>>()
                    .join(separator);
                fill(
                    &params.unknown,
                    &[("names", &names), ("allowed", &allowed.join(separator))],
                )
            }
            Self::TypeMismatch {
                param,
                expected,
                got,
            } => fill(
                &params.type_mismatch,
                &[("param", param), ("expected", expected), ("got", got)],
            ),
            Self::OutOfRange {
                param,
                min,
                max,
                got,
            } => fill(
                &params.out_of_range,
                &[
                    ("param", param),
                    ("min", &min.to_string()),
                    ("max", &max.to_string()),
                    ("got", &got.to_string()),
                ],
            ),
            Self::NotInEnum {
                param,
                allowed,
                got,
            } => fill(
                &params.not_in_enum,
                &[
                    ("param", param),
                    ("allowed", &allowed.join(separator)),
                    ("got", got),
                ],
            ),
            Self::BadTarget { param, pointer } => fill(
                &params.bad_target,
                &[("param", param), ("pointer", pointer)],
            ),
            Self::Multiple(items) => items
                .iter()
                .map(|err| err.render(messages))
                .collect::<Vec<_>>()
                .join(&messages.run.multiple_separator),
        }
    }
}

impl fmt::Display for ParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(builtin()))
    }
}

impl std::error::Error for ParamError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Submit,
    Execution,
    Download,
    Upload,
    Check,
}

impl Stage {
    fn label(self, messages: &Messages) -> &str {
        let comfy = &messages.comfy;
        match self {
            Self::Submit => &comfy.stage_submit,
            Self::Execution => &comfy.stage_execution,
            Self::Download => &comfy.stage_download,
            Self::Upload => &comfy.stage_upload,
            Self::Check => &comfy.stage_check,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ComfyError {
    /// Network level, and the only error that names the address; the others are ComfyUI's own.
    Transport { url: String, detail: String },
    /// The deadline passed; ComfyUI usually finished anyway, its output directory holds the results.
    Timeout { prompt_id: String, seconds: u64 },
    /// ComfyUI's own error, forwarded verbatim: rewording it would hide the detail.
    Raw { stage: Stage, detail: String },
    /// Something in front of ComfyUI answered (a proxy's HTML page), not ComfyUI itself.
    HttpStatus {
        stage: Stage,
        status: u16,
        body: String,
    },
    /// ComfyUI has no such artifact: `/view` answered 404, and the body was empty.
    MissingFile { filename: String },
}

impl ComfyError {
    pub(super) fn retryable(&self) -> bool {
        match self {
            Self::Transport { .. } => true,
            Self::HttpStatus { status, .. } => *status == 408 || *status == 429 || *status >= 500,
            Self::Timeout { .. } | Self::Raw { .. } | Self::MissingFile { .. } => false,
        }
    }

    pub(crate) fn render(&self, messages: &Messages) -> String {
        let comfy = &messages.comfy;
        match self {
            Self::Transport { url, detail } => {
                fill(&comfy.transport, &[("url", url), ("detail", detail)])
            }
            Self::Timeout { prompt_id, seconds } => fill(
                &comfy.timeout,
                &[("seconds", &seconds.to_string()), ("prompt_id", prompt_id)],
            ),
            Self::Raw { stage, detail } => fill(
                &comfy.raw,
                &[("stage", stage.label(messages)), ("detail", detail)],
            ),
            Self::HttpStatus {
                stage,
                status,
                body,
            } => fill(
                &comfy.http_status,
                &[
                    ("stage", stage.label(messages)),
                    ("status", &status.to_string()),
                    ("body", body),
                ],
            ),
            Self::MissingFile { filename } => fill(
                &comfy.missing_file,
                &[
                    ("stage", Stage::Download.label(messages)),
                    ("filename", filename),
                ],
            ),
        }
    }
}

impl fmt::Display for ComfyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(builtin()))
    }
}

impl std::error::Error for ComfyError {}

/// A model-supplied path that cannot become an uploaded file:
/// every variant names the file the caller can fix, and nothing here talks about HTTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FileError {
    NotAbsolute { raw: String },
    NoExtension { path: String },
    NotFound { path: String },
    NotAFile { path: String },
    Read { path: String, detail: String },
}

impl FileError {
    pub(super) fn render(&self, messages: &Messages) -> String {
        let files = &messages.files;
        match self {
            Self::NotAbsolute { raw } => fill(&files.not_absolute, &[("raw", raw)]),
            Self::NoExtension { path } => fill(&files.no_extension, &[("path", path)]),
            Self::NotFound { path } => fill(&files.not_found, &[("path", path)]),
            Self::NotAFile { path } => fill(&files.not_a_file, &[("path", path)]),
            Self::Read { path, detail } => fill(&files.read, &[("path", path), ("detail", detail)]),
        }
    }
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(builtin()))
    }
}

impl std::error::Error for FileError {}

/// Cut to 500 bytes: a proxy's HTML page must not become the model's context.
pub(super) fn preview_body(body: &str) -> String {
    const LIMIT: usize = 500;
    if body.len() <= LIMIT {
        return body.to_string();
    }
    let end = body.floor_char_boundary(LIMIT);
    format!("{}…", &body[..end])
}

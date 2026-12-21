use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tokio::task::JoinSet;

use crate::core::comfy::Client;
use crate::core::file;
use crate::core::messages::{Messages, fill};
use crate::core::overrides::FileSlot;

use super::RunError;

// comfyui serializes its own queue,
// four uploads in flight is enough to hide latency,
// without flooding a server that may be running on the same machine.
const UPLOAD_CONCURRENCY: usize = 4;

struct LocatedFile {
    pointer: String,
    path: PathBuf,
    name: String,
}

// Uploading is content-addressed:
// identical bytes always get the same name,
// so one file named by two parameters is hashed once and uploaded once.
// Hashing finishes before any upload starts,
// so a local problem is reported without touching the network.
pub(super) async fn upload_files(
    client: &Client,
    files: &[FileSlot],
    messages: &Messages,
) -> Result<Vec<(String, String)>, RunError> {
    let mut located = Vec::with_capacity(files.len());
    let mut failures = Vec::new();
    for slot in files {
        match file::locate(&slot.path) {
            Ok((path, name)) => located.push(LocatedFile {
                pointer: slot.pointer.clone(),
                path,
                name,
            }),
            Err(err) => failures.push(err.render(messages)),
        }
    }
    if !failures.is_empty() {
        return Err(RunError::Multiple(failures));
    }

    let mut uploaded = Vec::new();
    for window in unique_files(&located).chunks(UPLOAD_CONCURRENCY) {
        let mut tasks = JoinSet::new();
        for (name, path) in window {
            let client = client.clone();
            let name = name.clone();
            let path = path.clone();
            let messages = messages.clone();
            tasks.spawn(async move { upload_one(&client, &path, &name, &messages).await });
        }
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok(Ok(pair)) => uploaded.push(pair),
                Ok(Err(message)) => failures.push(message),
                Err(err) => failures.push(err.to_string()),
            }
        }
    }
    if !failures.is_empty() {
        return Err(RunError::Multiple(failures));
    }

    let stored_by_name: HashMap<String, String> = uploaded.into_iter().collect();
    let (named, missing) = attach_names(&located, &stored_by_name, messages);
    failures.extend(missing);
    if failures.is_empty() {
        Ok(named)
    } else {
        Err(RunError::Multiple(failures))
    }
}

// One content can be named by several parameters,
// so the lookup must not consume the entry the next pointer needs.
fn attach_names(
    located: &[LocatedFile],
    stored_by_name: &HashMap<String, String>,
    messages: &Messages,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut named = Vec::with_capacity(located.len());
    let mut failures = Vec::new();
    for file in located {
        match stored_by_name.get(&file.name) {
            Some(stored) => named.push((file.pointer.clone(), stored.clone())),
            None => failures.push(fill(
                &messages.run.missing_upload_name,
                &[("name", &file.name)],
            )),
        }
    }
    (named, failures)
}

fn unique_files(located: &[LocatedFile]) -> Vec<(String, PathBuf)> {
    let mut unique: Vec<(String, PathBuf)> = Vec::with_capacity(located.len());
    for file in located {
        if !unique.iter().any(|(known, _)| known == &file.name) {
            unique.push((file.name.clone(), file.path.clone()));
        }
    }
    unique
}

async fn upload_one(
    client: &Client,
    path: &Path,
    name: &str,
    messages: &Messages,
) -> Result<(String, String), String> {
    if client
        .has_input(name)
        .await
        .map_err(|err| err.render(messages))?
    {
        return Ok((name.to_string(), name.to_string()));
    }

    let bytes = std::fs::read(path).map_err(|err| {
        fill(
            &messages.files.read,
            &[
                ("path", &path.display().to_string()),
                ("detail", &err.to_string()),
            ],
        )
    })?;
    let stored = client
        .upload_input(name, bytes)
        .await
        .map_err(|err| err.render(messages))?;
    Ok((name.to_string(), stored))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::messages::builtin;

    #[test]
    fn the_same_content_is_uploaded_once() {
        let located = vec![
            LocatedFile {
                pointer: "/6/inputs/image".to_string(),
                path: PathBuf::from("/a.png"),
                name: "abc.png".to_string(),
            },
            LocatedFile {
                pointer: "/9/inputs/image".to_string(),
                path: PathBuf::from("/b.png"),
                name: "abc.png".to_string(),
            },
            LocatedFile {
                pointer: "/7/inputs/image".to_string(),
                path: PathBuf::from("/c.png"),
                name: "def.png".to_string(),
            },
        ];

        assert_eq!(
            unique_files(&located),
            vec![
                ("abc.png".to_string(), PathBuf::from("/a.png")),
                ("def.png".to_string(), PathBuf::from("/c.png")),
            ]
        );
    }

    #[test]
    fn one_upload_names_every_parameter_that_shares_it() {
        let messages = builtin();
        let located = vec![
            LocatedFile {
                pointer: "/8/inputs/audio".to_string(),
                path: PathBuf::from("/a.flac"),
                name: "abc.flac".to_string(),
            },
            LocatedFile {
                pointer: "/11/inputs/audio".to_string(),
                path: PathBuf::from("/a.flac"),
                name: "abc.flac".to_string(),
            },
        ];
        let stored = HashMap::from([("abc.flac".to_string(), "abc.flac".to_string())]);

        let (named, failures) = attach_names(&located, &stored, messages);

        assert!(failures.is_empty());
        assert_eq!(
            named,
            vec![
                ("/8/inputs/audio".to_string(), "abc.flac".to_string()),
                ("/11/inputs/audio".to_string(), "abc.flac".to_string()),
            ]
        );
    }
}

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde::Deserialize;
use url::Url;

use super::builtin::ENV_TOML;
use super::validate_name;

// Endpoints are a list, not a set of keys:
// the file is a contract with a shape,
// and an array keeps the order the user wrote them in.

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Host {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) base_url: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Env {
    pub(super) hosts: Vec<Host>,
}

pub(super) fn load(env_file: &Path) -> Result<Env, String> {
    match fs::read_to_string(env_file) {
        Ok(text) => parse(&text, &env_file.display().to_string()),
        // A missing file is the normal first run: the built-in list points at localhost.
        Err(err) if err.kind() == ErrorKind::NotFound => parse(ENV_TOML, "sim/env.toml (built in)"),
        Err(err) => Err(format!("{}: {err}", env_file.display())),
    }
}

// The user file replaces the built-in host list instead of merging into it:
// a list has an order and a length,
// and half of it coming from elsewhere makes "delete a host" mean nothing.
// Missing entries are a parse error, so the shape stays one file.
fn parse(text: &str, at: &str) -> Result<Env, String> {
    let mut env: Env = toml::from_str(text).map_err(|err| format!("{at}: {err}"))?;
    let mut seen = BTreeSet::new();
    for host in &mut env.hosts {
        validate_name("host", &host.name).map_err(|message| format!("{at}: {message}"))?;
        if !seen.insert(host.name.clone()) {
            return Err(format!("{at}: duplicate host {:?}", host.name));
        }
        let url = parse_base_url(&host.base_url)
            .map_err(|message| format!("{at}: host {:?}: {message}", host.name))?;
        host.base_url = url.to_string();
    }
    Ok(env)
}

// Canonical URL with a trailing slash on the path, so `Url::join` resolves API paths
// the same way whether the user wrote `http://host:8188` or `http://host:8188/`.
pub(crate) fn parse_base_url(raw: &str) -> Result<Url, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("empty base_url".to_string());
    }
    let mut url = Url::parse(raw).map_err(|err| format!("invalid base_url: {err}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "base_url scheme must be http or https, got {:?}",
            url.scheme()
        ));
    }
    if url.host_str().is_none() {
        return Err("base_url must include a host".to_string());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("base_url must not include a query or fragment".to_string());
    }
    let path = url.path().trim_end_matches('/');
    url.set_path(&format!("{path}/"));
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn write_env(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join("env.toml");
        fs::write(&path, text).unwrap();
        path
    }

    fn builtin_env() -> Env {
        parse(ENV_TOML, "sim/env.toml").unwrap()
    }

    #[test]
    fn the_builtin_lists_at_least_one_host_with_a_name_and_description() {
        let env = builtin_env();

        assert!(!env.hosts.is_empty());
        for host in &env.hosts {
            assert!(!host.name.is_empty());
            assert!(!host.description.is_empty());
            assert!(host.base_url.starts_with("http"));
        }
    }

    #[test]
    fn a_missing_file_gives_the_builtin() {
        let dir = TempDir::new().unwrap();

        let loaded = load(&dir.path().join("missing.toml")).unwrap();

        assert_eq!(loaded, builtin_env());
    }

    #[test]
    fn the_user_file_replaces_the_builtin_list() {
        let dir = TempDir::new().unwrap();
        let file = write_env(
            dir.path(),
            "[[hosts]]\nname = \"gpu\"\ndescription = \"remote\"\nbase_url = \"http://gpu:8188\"\n",
        );

        let loaded = load(&file).unwrap();

        assert_eq!(
            loaded.hosts,
            vec![Host {
                name: "gpu".to_string(),
                description: "remote".to_string(),
                base_url: "http://gpu:8188/".to_string(),
            }]
        );
        assert_ne!(loaded.hosts, builtin_env().hosts);
    }

    #[test]
    fn duplicate_host_names_are_rejected() {
        let dir = TempDir::new().unwrap();
        let file = write_env(
            dir.path(),
            "[[hosts]]\nname = \"a\"\ndescription = \"x\"\nbase_url = \"http://a\"\n\
             [[hosts]]\nname = \"a\"\ndescription = \"y\"\nbase_url = \"http://b\"\n",
        );

        let error = load(&file).unwrap_err();

        assert!(error.contains("duplicate host"), "{error}");
    }

    #[test]
    fn a_host_name_must_be_one_path_component() {
        let dir = TempDir::new().unwrap();
        let file = write_env(
            dir.path(),
            "[[hosts]]\nname = \"a/b\"\ndescription = \"x\"\nbase_url = \"http://a\"\n",
        );

        let error = load(&file).unwrap_err();

        assert!(error.contains("host name must not contain"), "{error}");
    }

    #[test]
    fn base_url_is_normalized_with_or_without_a_trailing_slash() {
        let without = parse(
            "[[hosts]]\nname = \"a\"\ndescription = \"x\"\nbase_url = \"http://a:8188\"\n",
            "test",
        )
        .unwrap();
        let with = parse(
            "[[hosts]]\nname = \"a\"\ndescription = \"x\"\nbase_url = \"http://a:8188//\"\n",
            "test",
        )
        .unwrap();

        assert_eq!(without, with);
        assert_eq!(without.hosts[0].base_url, "http://a:8188/");
    }

    #[test]
    fn an_invalid_base_url_is_rejected() {
        for (base_url, expected) in [
            ("not a url", "invalid base_url"),
            ("ftp://example.com", "scheme must be http or https"),
            ("http://example.com/?x=1", "query or fragment"),
        ] {
            let env = format!(
                "[[hosts]]\nname = \"a\"\ndescription = \"x\"\nbase_url = \"{base_url}\"\n"
            );
            let error = parse(&env, "test").unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(error.contains("host \"a\""), "{error}");
        }
    }

    #[test]
    fn an_empty_base_url_is_rejected() {
        let dir = TempDir::new().unwrap();
        let file = write_env(
            dir.path(),
            "[[hosts]]\nname = \"a\"\ndescription = \"x\"\nbase_url = \"  \"\n",
        );

        let error = load(&file).unwrap_err();

        assert!(error.contains("empty base_url"), "{error}");
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let dir = TempDir::new().unwrap();
        let file = write_env(
            dir.path(),
            "[[hosts]]\nname = \"a\"\ndescription = \"x\"\nbase_url = \"http://a\"\ntoken = \"t\"\n",
        );

        let error = load(&file).unwrap_err();

        assert!(error.contains("token"), "{error}");
    }
}

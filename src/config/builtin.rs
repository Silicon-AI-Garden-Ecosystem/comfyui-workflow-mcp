//! `sim/config.toml` is compiled in and parsed once,
//! so the settings loader, error wording and tool descriptions share one source.

use std::sync::OnceLock;

use super::setting::{Descriptions, Setting};
use crate::core::messages::Messages;

pub(super) const CONFIG_TOML: &str = include_str!("../../sim/config.toml");
pub(super) const ENV_TOML: &str = include_str!("../../sim/env.toml");

fn setting() -> &'static Setting {
    static BUILTIN: OnceLock<Setting> = OnceLock::new();
    BUILTIN.get_or_init(|| toml::from_str(CONFIG_TOML).expect("sim/config.toml must parse"))
}

pub(crate) fn messages() -> &'static Messages {
    &setting().messages
}

pub(crate) fn descriptions() -> &'static Descriptions {
    &setting().descriptions
}

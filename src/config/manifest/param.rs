use serde_json::Value as Json;
use toml::Spanned;

use super::hooks::parse_hooks;
use super::parse::{RawParam, Source, path_segments};
use super::{MAX_SAFE_INT, Param, ParamType, RANDOM, is_integer, json_kind};
use crate::config::error::LoadError;

pub(super) fn parse_param(
    src: &Source<'_>,
    name: &str,
    raw: &Spanned<RawParam>,
) -> Result<Param, LoadError> {
    let raw = raw.get_ref();
    let ty = ParamType::parse(raw.ty.get_ref()).ok_or_else(|| {
        src.at(
            raw.ty.span(),
            format!(
                "params.{name}.type = \"{}\" is invalid; expected string / integer / float / boolean / file",
                raw.ty.get_ref()
            ),
        )
    })?;

    let target = path_segments(src, name, "target", &raw.target)?;

    let random = raw
        .default
        .as_ref()
        .is_some_and(|sp| sp.get_ref().as_str() == Some(RANDOM));

    if raw.range.is_some() && raw.values.is_some() {
        let span = raw.values.as_ref().map(|sp| sp.span()).unwrap_or(0..0);
        return Err(src.at(
            span,
            format!("params.{name} cannot declare both range and enum"),
        ));
    }

    let range = parse_range(src, name, ty, &raw.range)?;
    let values = parse_values(src, name, ty, &raw.values)?;
    let default = parse_default(
        src,
        name,
        ty,
        &raw.default,
        random,
        range,
        values.as_deref(),
    )?;

    if !raw.hook.is_empty() && raw.default.is_none() {
        let span = raw.hook.first().map(|h| h.span()).unwrap_or(0..0);
        return Err(src.at(
            span,
            format!(
                "params.{name}.hook needs default: the hook fires when the parameter is left at its default, so without one it could never run"
            ),
        ));
    }

    let hooks = parse_hooks(src, name, &raw.hook)?;

    Ok(Param {
        target,
        ty,
        default,
        random,
        range,
        values,
        description: raw.description.as_ref().map(|d| d.get_ref().clone()),
        hooks,
    })
}

fn parse_range(
    src: &Source<'_>,
    name: &str,
    ty: ParamType,
    raw: &Option<Spanned<Vec<Spanned<Json>>>>,
) -> Result<Option<(f64, f64)>, LoadError> {
    let Some(sp) = raw else {
        return Ok(None);
    };
    if !matches!(ty, ParamType::Integer | ParamType::Float) {
        return Err(src.at(
            sp.span(),
            format!(
                "params.{name}.range is only valid for numeric parameters, not {}",
                ty.as_str()
            ),
        ));
    }
    if sp.get_ref().len() != 2 {
        return Err(src.at(sp.span(), format!("params.{name}.range must be [min, max]")));
    }
    let min = number_at(src, name, "range", &sp.get_ref()[0])?;
    let max = number_at(src, name, "range", &sp.get_ref()[1])?;
    if ty == ParamType::Integer {
        for bound in [&sp.get_ref()[0], &sp.get_ref()[1]] {
            let Some(n) = bound.get_ref().as_i64() else {
                return Err(src.at(
                    bound.span(),
                    format!(
                        "params.{name}.range on an integer parameter needs integer bounds (got {})",
                        json_kind(bound.get_ref())
                    ),
                ));
            };
            if n.abs() > MAX_SAFE_INT {
                return Err(src.at(
                    bound.span(),
                    format!(
                        "params.{name}.range bound {n} exceeds the safe-integer limit {MAX_SAFE_INT}: MCP clients parse JSON numbers as f64, so larger values come back changed"
                    ),
                ));
            }
        }
    }
    if !matches!(
        min.partial_cmp(&max),
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
    ) {
        return Err(src.at(
            sp.span(),
            format!("params.{name}.range min ({min}) is greater than max ({max})"),
        ));
    }
    Ok(Some((min, max)))
}

fn parse_values(
    src: &Source<'_>,
    name: &str,
    ty: ParamType,
    raw: &Option<Spanned<Vec<Spanned<Json>>>>,
) -> Result<Option<Vec<String>>, LoadError> {
    let Some(sp) = raw else {
        return Ok(None);
    };
    if ty != ParamType::String {
        return Err(src.at(
            sp.span(),
            format!(
                "params.{name}.enum is only valid for string parameters, not {}",
                ty.as_str()
            ),
        ));
    }
    let mut out = Vec::with_capacity(sp.get_ref().len());
    for value in sp.get_ref() {
        match value.get_ref().as_str() {
            Some(s) => out.push(s.to_string()),
            None => {
                return Err(src.at(
                    value.span(),
                    format!(
                        "params.{name}.enum values must be strings (got {})",
                        json_kind(value.get_ref())
                    ),
                ));
            }
        }
    }
    Ok(Some(out))
}

fn parse_default(
    src: &Source<'_>,
    name: &str,
    ty: ParamType,
    raw: &Option<Spanned<Json>>,
    random: bool,
    range: Option<(f64, f64)>,
    values: Option<&[String]>,
) -> Result<Option<Json>, LoadError> {
    // `random` needs an explicit source, because the range is part of the contract:
    // an implicit default range would be semantics the author never wrote.
    if random && ty == ParamType::File {
        let span = raw.as_ref().map(|sp| sp.span()).unwrap_or(0..0);
        return Err(src.at(
            span,
            format!("params.{name}.default = \"random\" is not valid for file parameters"),
        ));
    }
    if random && range.is_none() && values.is_none() {
        let span = raw.as_ref().map(|sp| sp.span()).unwrap_or(0..0);
        return Err(src.at(
            span,
            format!(
                "params.{name}.default = \"random\" needs range (numeric) or enum (string) to draw from"
            ),
        ));
    }

    let Some(sp) = raw else {
        return Ok(None);
    };
    if random {
        return Ok(None);
    }
    if !ty.accepts(sp.get_ref()) {
        return Err(src.at(
            sp.span(),
            format!(
                "params.{name}.default does not match type = {} (got {})",
                ty.as_str(),
                json_kind(sp.get_ref())
            ),
        ));
    }
    let mut value = sp.get_ref().clone();
    if ty == ParamType::Float && is_integer(&value) {
        value = Json::from(value.as_f64().unwrap_or(0.0));
    }
    if let Some((min, max)) = range {
        let got = value.as_f64().unwrap_or(f64::NAN);
        if !(got >= min && got <= max) {
            return Err(src.at(
                sp.span(),
                format!("params.{name}.default = {got} is outside range [{min}, {max}]"),
            ));
        }
    }
    if let Some(values) = values {
        let got = value.as_str().unwrap_or_default();
        if !values.iter().any(|v| v == got) {
            return Err(src.at(
                sp.span(),
                format!(
                    "params.{name}.default = \"{got}\" is not in enum (allowed: {})",
                    values.join(", ")
                ),
            ));
        }
    }
    Ok(Some(value))
}

fn number_at(
    src: &Source<'_>,
    name: &str,
    field: &str,
    value: &Spanned<Json>,
) -> Result<f64, LoadError> {
    match value.get_ref().as_f64() {
        Some(n) => Ok(n),
        None => Err(src.at(
            value.span(),
            format!(
                "params.{name}.{field} contains {}, which is not a number",
                json_kind(value.get_ref())
            ),
        )),
    }
}

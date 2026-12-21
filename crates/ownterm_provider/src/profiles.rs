//! Named connection templates. Saving one never selects it or transfers keychain records.
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::form::{provider_form_from_text, provider_form_to_text};
use crate::{
    ProviderForm, catalog_models, default_provider_file_path, endpoint_url_for_protocol,
    find_preset, private_file,
};

const INVALID: &str = "Invalid provider configuration. Use provider, model, base_url and api_key_env only. Never import an API key.";
const IO_ERROR: &str = "Cannot access the private profile directory.";
const BAD_NAME: &str = "Use 1–64 ASCII letters, digits, hyphens or underscores for the profile name. Start with a letter or digit and avoid reserved device names.";

fn valid(name: &str) -> bool {
    if name.len() > 64
        || !name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !matches!(lower.as_str(), "aux" | "con" | "nul" | "prn")
        && !matches!(
            lower.as_bytes(),
            [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9']
        )
}

fn root() -> Result<PathBuf, String> {
    private_file::managed_dir("profiles").map_err(|_| IO_ERROR.into())
}

fn entry(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid(name) {
        return Err(BAD_NAME.into());
    }
    Ok(dir.join(format!("{name}.env")))
}

pub fn path(name: &str) -> Result<PathBuf, String> {
    entry(&root()?, name)
}

pub fn list() -> Result<Vec<String>, String> {
    list_in(&root()?)
}

fn list_in(dir: &Path) -> Result<Vec<String>, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(IO_ERROR.into()),
    };
    let mut names = Vec::new();
    for file in entries {
        let file = file.map_err(|_| IO_ERROR)?;
        if file.file_type().is_ok_and(|kind| kind.is_file())
            && let Some(name) = file
                .file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".env"))
            && valid(name)
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn read_form(source: &Path) -> Result<ProviderForm, String> {
    let data = private_file::read_config(source)
        .map_err(|_| INVALID)?
        .ok_or("Cannot read this profile.")?;
    provider_form_from_text(&data).map_err(|_| INVALID.into())
}

pub fn load(name: &str) -> Result<ProviderForm, String> {
    read_form(&path(name)?)
}

pub fn create(name: &str, form: &ProviderForm) -> Result<(), String> {
    save_in(&root()?, name, form)
}

fn save_in(dir: &Path, name: &str, form: &ProviderForm) -> Result<(), String> {
    let destination = entry(dir, name)?;
    let contents = provider_form_to_text(form).map_err(|_| INVALID)?;
    if contents.len() > private_file::MAX_CONFIG_BYTES {
        return Err(INVALID.into());
    }
    let _guard = private_file::lock_directory(dir).map_err(|_| IO_ERROR)?;
    let active = default_provider_file_path().map_err(|_| IO_ERROR)?;
    if active
        .file_name()
        .is_some_and(|file| file.eq_ignore_ascii_case(destination.file_name().unwrap()))
        && let Some(parent) = active.parent()
        && parent
            .canonicalize()
            .is_ok_and(|path| dir.canonicalize().as_ref().ok() == Some(&path))
    {
        return Err("Cannot create a template at the active provider path.".into());
    }
    if list_in(dir)?
        .iter()
        .any(|other| other.eq_ignore_ascii_case(name))
    {
        return Err("Profile already exists. Choose a different name.".into());
    }
    let mut tmp = private_file::private_tempfile(dir).map_err(|_| IO_ERROR)?;
    tmp.write_all(contents.as_bytes()).map_err(|_| IO_ERROR)?;
    tmp.as_file().sync_all().map_err(|_| IO_ERROR)?;
    tmp.persist_noclobber(destination)
        .map_err(|_| "Cannot create profile without replacing an existing file.")?;
    #[cfg(unix)]
    sync_directory(dir)?;
    Ok(())
}

#[cfg(unix)]
fn sync_directory(dir: &Path) -> Result<(), String> {
    fs::File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| IO_ERROR)?;
    Ok(())
}

pub fn import(name: &str, source: &Path) -> Result<(), String> {
    create(name, &read_form(source)?)
}

pub fn duplicate(source: &str, destination: &str) -> Result<(), String> {
    create(destination, &load(source)?)
}

pub fn delete(name: &str) -> Result<(), String> {
    remove_in(
        &root()?,
        name,
        &default_provider_file_path().map_err(|_| IO_ERROR)?,
    )
}

fn remove_in(dir: &Path, name: &str, active: &Path) -> Result<(), String> {
    let file = entry(dir, name)?;
    let _guard = private_file::lock_directory(dir).map_err(|_| IO_ERROR)?;
    if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("Profile missing or not a regular file.".into());
    }
    let canonical = file.canonicalize().map_err(|_| IO_ERROR)?;
    match active.canonicalize() {
        Ok(current) if current == canonical => {
            return Err("Cannot delete the active provider file.".into());
        }
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(IO_ERROR.into()),
        _ => {}
    }
    private_file::remove_locked(&file).map_err(|_| IO_ERROR.into())
}

/// Describe a saved template or draft without consulting credentials, DNS or the server.
pub fn describe(form: &ProviderForm) -> Result<String, String> {
    let normalized = provider_form_from_text(&provider_form_to_text(form).map_err(|_| INVALID)?)
        .map_err(|_| INVALID)?;
    let preset = find_preset(&normalized.provider).ok_or(INVALID)?;
    let (base, origin) = if normalized.base_url.is_empty() {
        (preset.default_base_url.ok_or(INVALID)?, "preset")
    } else {
        (normalized.base_url.as_str(), "profile")
    };
    let endpoint = endpoint_url_for_protocol(base, preset.protocol).map_err(|_| INVALID)?;
    let host = endpoint.origin().ascii_serialization();
    let model = normalized.model.escape_debug();
    let capabilities = catalog_models()
        .iter()
        .find(|m| m.provider == preset.id && m.id == normalized.model)
        .map(|m| {
            format!(
                "catalog estimate: {} tokens, tools {}, vision {}",
                m.context_tokens, m.tools, m.vision
            )
        })
        .unwrap_or_else(|| "capabilities unknown".into());
    let credential = if normalized.api_key_env == crate::ENV_API_KEY {
        "default variable"
    } else {
        "profile variable"
    };
    Ok(format!(
        "Offline · {} (profile) · {} (preset) · {host} ({origin}) · {model} (profile) · {} ({credential}) · {capabilities}",
        preset.id,
        preset.protocol.display_name(),
        normalized.api_key_env
    ))
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;

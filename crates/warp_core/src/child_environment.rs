use std::ffi::{OsStr, OsString};

/// OwnTerm credentials are private to the client. Ordinary shell variables, including third-party
/// API keys exported by the user, remain under the user's control.
pub fn is_client_credential(name: &OsStr) -> bool {
    let name = name.as_encoded_bytes();
    if [
        b"WARP_CLOUD_AGENT_OTLP_TOKEN".as_slice(),
        b"WARP_USER_SECRET",
        b"WARP_API_KEY",
    ]
    .iter()
    .any(|key| name.eq_ignore_ascii_case(key))
    {
        return true;
    }
    let prefix = b"OWNTERM_";
    let suffix = b"_API_KEY";
    name.len() >= b"OWNTERM_API_KEY".len()
        && name[..prefix.len()].eq_ignore_ascii_case(prefix)
        && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Names to remove from an inheriting command before applying explicit server configuration.
pub fn inherited_client_credentials() -> impl Iterator<Item = OsString> {
    std::env::vars_os().filter_map(|(name, _)| is_client_credential(&name).then_some(name))
}

#[cfg(test)]
#[path = "child_environment_tests.rs"]
mod tests;

//! Stub types for FirebaseError and FetchAccessTokenResponse when the
//! `firebase` crate feature is disabled (OSS channel).
//!
//! These types exist solely so that `UserAuthenticationError` and
//! `TokenRefreshError` compile on all channel builds.  In OSS builds
//! Firebase tokens are never created, so these variants are never
//! constructed or matched on in production paths.

use serde::{Deserialize, Serialize};

/// Format for error response payloads for Google/Firebase APIs.
///
/// Mirrors the shape of the real FirebaseError so that the
/// `UserAuthenticationError::DeniedAccessToken` variant compiles
/// regardless of whether the `firebase` crate is present.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirebaseError {
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for FirebaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Firebase error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for FirebaseError {}

/// Response from the Firebase /oauth/token endpoint.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum FetchAccessTokenResponse {
    /// The token request succeeded.
    Success {
        id_token: String,
        refresh_token: String,
        #[allow(dead_code)]
        expires_in: String,
    },
    /// The token request failed.
    Error { error: FirebaseError },
}

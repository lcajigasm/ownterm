//! Stub types for `cloud_objects::drive` when the `cloud_objects` feature is disabled.

/// Stub: sharing access level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharingAccessLevel {
    Read,
    Write,
}

/// Stub: sharing state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SharingState {
    Shared {
        sharing_access_level: SharingAccessLevel,
    },
    Unshared,
}

/// Stub: sharing entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharingEntry {
    pub guest_user_id: Option<String>,
    pub team_uid: Option<String>,
    pub guest_email: Option<String>,
    pub sharing_state: SharingState,
}

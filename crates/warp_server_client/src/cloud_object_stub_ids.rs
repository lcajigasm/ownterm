//! Stub types for `cloud_objects::ids` when the `cloud_objects` feature is disabled.
//!
//! These types allow code that references cloud object identifiers to compile in the OSS build,
//! where the full cloud object system is not available.

use serde::{Deserialize, Serialize};

/// Opaque server-side identifier (a string-based UUID or similar).
#[derive(
    Clone, Default, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ServerId(String);

impl ServerId {
    pub fn from_string_lossy(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn uid(&self) -> String {
        self.0.clone()
    }
}

impl From<&str> for ServerId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<String> for ServerId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl std::fmt::Display for ServerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Object unique ID (client-side generated).
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectUid(pub String);

/// Sync ID that can be either a local client ID or a server ID.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SyncId {
    ClientId(ObjectUid),
    ServerId(ServerId),
}

impl From<ServerId> for SyncId {
    fn from(id: ServerId) -> Self {
        Self::ServerId(id)
    }
}

impl From<ObjectUid> for SyncId {
    fn from(id: ObjectUid) -> Self {
        Self::ClientId(id)
    }
}

/// A hashable SQLite ID used for persistence layer keys.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HashedSqliteId(pub u64);

/// Folder identifier.
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FolderId(pub ServerId);

/// Generic string object identifier.
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GenericStringObjectId(pub ServerId);

/// API key UID type alias.
pub type ApiKeyUid = String;

/// Trait for types that can be hashed for use in hash maps / sets.
pub trait HashableId {
    fn to_hash(&self) -> String;
    fn from_hash(hash: &str) -> Option<Self>
    where
        Self: Sized;
}

impl HashableId for ServerId {
    fn to_hash(&self) -> String {
        self.0.clone()
    }

    fn from_hash(hash: &str) -> Option<Self> {
        Some(Self(hash.to_owned()))
    }
}

/// Trait for types that can produce a ServerId.
pub trait ToServerId {
    fn to_server_id(&self) -> ServerId;
}

impl ToServerId for ServerId {
    fn to_server_id(&self) -> ServerId {
        self.clone()
    }
}

/// Stub macro — no-op when cloud_objects feature is disabled.
#[macro_export]
macro_rules! server_id_traits {
    ($t:ty, $prefix:literal) => {};
}

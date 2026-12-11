//! Stub types for `cloud_objects::ids` when the `cloud_objects` feature is disabled.
//!
//! These types mirror the cloud object ID types from the `cloud_objects` crate,
//! allowing code that references these types to compile in the OSS build.

use serde::{Deserialize, Serialize};

/// Opaque server-side identifier (a string-based UUID or similar).
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ServerId(String);

impl ServerId {
    pub fn from_string_lossy(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    pub fn uid(&self) -> &str {
        &self.0
    }

    pub fn to_string_lossy(&self) -> &str {
        &self.0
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

impl From<ServerId> for String {
    fn from(id: ServerId) -> String {
        id.0
    }
}

impl std::fmt::Display for ServerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Generic string object identifier.
#[derive(
    Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
pub struct GenericStringObjectId(ServerId);

/// Client-generated unique ID for local objects.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClientId(pub u64);

impl std::fmt::Display for ClientId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Object unique ID (client-side generated, string-based).
#[derive(Clone, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectUid(pub String);

/// Sync ID that can be either a local client ID or a server ID.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SyncId {
    ClientId(ClientId),
    ServerId(ServerId),
}

impl From<ServerId> for SyncId {
    fn from(id: ServerId) -> Self {
        Self::ServerId(id)
    }
}

impl From<ClientId> for SyncId {
    fn from(id: ClientId) -> Self {
        Self::ClientId(id)
    }
}

/// A hashable SQLite ID used for persistence layer keys.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HashedSqliteId(pub u64);

/// Trait for types that can be hashed for use in hash maps / sets.
pub trait HashableId {
    fn to_hash(&self) -> String;
    fn from_hash(hash: &str) -> Option<Self>
    where
        Self: Sized;
}

/// Trait for types that can produce a ServerId.
pub trait ToServerId {
    fn to_server_id(&self) -> ServerId;
}

/// API key UID type alias.
pub type ApiKeyUid = String;

/// Type that pairs an ID with its object type string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServerIdAndType {
    pub id: ServerId,
    pub object_type: String,
}

/// Parse a SQLite ID to a Uid. Stub implementation.
pub fn parse_sqlite_id_to_uid(_id: HashedSqliteId) -> ObjectUid {
    ObjectUid(String::new())
}

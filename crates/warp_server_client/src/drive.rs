#[cfg(feature = "cloud_objects")]
pub use cloud_objects::drive::*;

#[cfg(not(feature = "cloud_objects"))]
mod cloud_object_stub_drive;

#[cfg(not(feature = "cloud_objects"))]
pub use cloud_object_stub_drive::*;

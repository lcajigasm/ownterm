use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use uuid::Uuid;

use super::image_map::StoredImageMetadata;

const MAX_TERMINAL_IMAGES: usize = 4096;
const MAX_IMAGE_NAME_BYTES: usize = 1024;

/// Protocol IDs are assigned by the PTY, while raw assets share one process-wide cache.
#[derive(Clone)]
pub struct TerminalImageNamespace(Arc<str>);

impl Default for TerminalImageNamespace {
    fn default() -> Self {
        Self(format!("terminal:{}:", Uuid::new_v4()).into())
    }
}

impl TerminalImageNamespace {
    pub fn asset_id(&self, image_id: u32) -> String {
        format!("{}{image_id}", self.0)
    }

    pub fn attachment_id(&self, index: usize) -> String {
        format!("{}attachment:{index}", self.0)
    }

    pub fn local_ids(&self, asset_ids: &[String]) -> Vec<u32> {
        asset_ids
            .iter()
            .filter_map(|asset| {
                let suffix = asset.strip_prefix(self.0.as_ref())?;
                if !suffix.bytes().all(|byte| byte.is_ascii_digit())
                    || (suffix.len() > 1 && suffix.starts_with('0'))
                {
                    return None;
                }
                suffix.parse().ok()
            })
            .collect()
    }
}

#[derive(Default)]
pub struct TerminalImageStore {
    pub namespace: TerminalImageNamespace,
    pub(super) metadata: HashMap<u32, StoredImageMetadata>,
    // Replacing an ID refreshes its age. Retain at most one queue entry per ID.
    order: BTreeSet<(u64, u32)>,
    generations: HashMap<u32, u64>,
    generation: u64,
}

impl TerminalImageStore {
    pub fn get(&self, image_id: &u32) -> Option<&StoredImageMetadata> {
        self.metadata.get(image_id)
    }

    pub(super) fn insert(&mut self, image_id: u32, mut metadata: StoredImageMetadata) {
        if let StoredImageMetadata::ITerm(image) = &mut metadata
            && image.name.len() > MAX_IMAGE_NAME_BYTES
        {
            image.name =
                image.name[..image.name.floor_char_boundary(MAX_IMAGE_NAME_BYTES)].to_owned();
        }
        self.remove(&image_id);
        if self.metadata.len() >= MAX_TERMINAL_IMAGES
            && let Some(&(_, oldest)) = self.order.first()
        {
            self.remove(&oldest);
        }
        self.generation = self.generation.wrapping_add(1);
        self.order.insert((self.generation, image_id));
        self.generations.insert(image_id, self.generation);
        self.metadata.insert(image_id, metadata);
    }

    pub(super) fn remove(&mut self, image_id: &u32) {
        self.metadata.remove(image_id);
        if let Some(generation) = self.generations.remove(image_id) {
            self.order.remove(&(generation, *image_id));
        }
    }

    pub(super) fn clear(&mut self) {
        self.metadata.clear();
        self.generations.clear();
        self.order.clear();
    }
}

#[cfg(test)]
#[path = "image_store_tests.rs"]
mod tests;

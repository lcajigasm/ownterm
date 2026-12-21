use warpui::assets::asset_cache::{AssetCache, AssetSource, AssetState};
use warpui::image_cache::ImageType;
use warpui::{App, SingletonEntity};

use super::*;
use crate::terminal::model::TerminalModel;
use crate::terminal::model::iterm_image::ITermImageMetadata;

#[test]
fn same_protocol_id_in_two_terminals_has_independent_pixels_and_eviction() {
    App::test((), |mut app| async move {
        let mut first = TerminalModel::mock(None, None);
        let mut second = TerminalModel::mock(None, None);
        let mut ids = Vec::new();
        for terminal in [&mut first, &mut second] {
            terminal
                .image_id_to_metadata
                .insert(7, StoredImageMetadata::ITerm(Default::default()));
            ids.push(terminal.image_id_to_metadata.namespace.asset_id(7));
        }
        assert_ne!(ids[0], ids[1]);
        assert!(
            ids.iter()
                .all(|id| id.starts_with("terminal:") && id.ends_with(":7"))
        );
        app.update(|ctx| {
            AssetCache::handle(ctx).update(ctx, |cache, ctx| {
                for (id, pixel) in ids.iter().zip([11, 42]) {
                    let mut raw = b"warp-img:rgba:1:1:".to_vec();
                    raw.extend_from_slice(&[pixel, 0, 0, 255]);
                    cache.insert_raw_asset_bytes::<ImageType>(id.clone(), &raw, ctx);
                }
            });
            for (id, pixel) in ids.iter().zip([11, 42]) {
                let source = AssetSource::Raw { id: id.clone() };
                let AssetState::Loaded { data } =
                    AssetCache::as_ref(ctx).load_asset::<ImageType>(source)
                else {
                    panic!("Missing terminal bitmap");
                };
                let ImageType::StaticBitmap { image } = data.as_ref() else {
                    panic!("Expected static bitmap");
                };
                assert_eq!(image.rgba_bytes(), &[pixel, 0, 0, 255]);
            }
        });
        let evicted = [
            ids[0].clone(),
            "7".to_owned(),
            "pending-attachment-lightbox-7".to_owned(),
        ];
        for terminal in [&mut first, &mut second] {
            for id in terminal.image_id_to_metadata.namespace.local_ids(&evicted) {
                terminal.remove_image_id_to_metadata_entry(id);
            }
        }
        assert!(first.image_id_to_metadata.get(&7).is_none());
        assert!(second.image_id_to_metadata.get(&7).is_some());
    });
}

#[test]
fn eviction_only_accepts_canonical_protocol_ids() {
    let namespace = TerminalImageNamespace::default();
    let prefix = namespace.0.as_ref();
    let keys = [
        format!("{prefix}0"),
        format!("{prefix}+7"),
        format!("{prefix}07"),
        format!("{prefix}4294967296"),
        namespace.attachment_id(7),
        namespace.asset_id(u32::MAX),
    ];
    assert_eq!(namespace.local_ids(&keys), vec![0, u32::MAX]);
}

#[test]
fn metadata_quota_counts_distinct_ids_and_releases_old_entries() {
    let mut store = TerminalImageStore::default();
    let metadata = StoredImageMetadata::Kitty(Default::default());
    for id in 0..MAX_TERMINAL_IMAGES as u32 {
        store.insert(id, metadata.clone());
    }
    for _ in 0..MAX_TERMINAL_IMAGES {
        store.insert(0, metadata.clone());
    }
    store.insert(u32::MAX, metadata);
    assert!(store.get(&0).is_some());
    assert!(store.get(&1).is_none());
    assert!(store.get(&u32::MAX).is_some());
    assert_eq!(store.order.len(), MAX_TERMINAL_IMAGES);
    assert_eq!(store.metadata.len(), MAX_TERMINAL_IMAGES);
    assert_eq!(store.generations.len(), MAX_TERMINAL_IMAGES);
    store.clear();
    assert!(store.order.is_empty());
    assert!(store.metadata.is_empty());
    assert!(store.generations.is_empty());
}

#[test]
fn long_iterm_names_have_bounded_utf8_metadata() {
    let mut store = TerminalImageStore::default();
    let image = ITermImageMetadata {
        name: "猫".repeat(MAX_IMAGE_NAME_BYTES),
        ..Default::default()
    };
    store.insert(9, StoredImageMetadata::ITerm(image));
    let Some(StoredImageMetadata::ITerm(stored)) = store.get(&9) else {
        panic!("Missing metadata");
    };
    assert_eq!(stored.name, "猫".repeat(MAX_IMAGE_NAME_BYTES / 3));
}

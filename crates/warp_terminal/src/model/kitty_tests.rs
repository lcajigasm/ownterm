use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use super::*;

#[test]
fn compressed_images_stop_at_the_decoded_limit() {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&[0; 1024]).unwrap();
    let compressed = encoder.finish().unwrap();
    assert_eq!(decode_bounded(&compressed, 1024).unwrap().len(), 1024);
    assert!(matches!(
        decode_bounded(&compressed, 1023),
        Err(KittyDecodeError::TooLarge)
    ));
}

#[test]
fn checks_image_dimensions_and_chunk_count_before_decoding() {
    assert!(fits_dimensions(4096, 4096));
    assert!(!fits_dimensions(4097, 4096));
    assert!(!fits_dimensions(u32::MAX, u32::MAX));
    assert!(!bitmap_fits_limits(b"invalid image"));
    let pending = PendingKittyMessage {
        control_data: parse_kitty_chunk(b"G".to_vec()).control_data,
        payload: vec![Vec::new(); MAX_IMAGE_CHUNKS + 1],
    };
    assert!(matches!(
        KittyMessage::try_from(pending),
        Err(InvalidKittyPayload::TooLarge)
    ));
}

#[test]
fn placement_cannot_exceed_viewport_budget() {
    let placement = KittyPlacementData {
        cols: Some(u32::MAX),
        rows: Some(u32::MAX),
        ..Default::default()
    };
    assert_eq!(
        placement.get_desired_dimensions(Vector2F::new(1.0, 1.0), 16, 8, 640, 480),
        Vector2F::new(640.0, 480.0)
    );
}

#[cfg(feature = "local_fs")]
#[test]
fn temporary_images_require_a_matching_file_inside_a_temp_directory() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("tty-graphics-protocol-1234");
    assert!(is_path_in_temp_dir(marker.to_str().unwrap()));
    assert!(!is_path_in_temp_dir("/tmp/../tty-graphics-protocol-test"));
    assert!(!is_path_in_temp_dir(
        "/tmp/tty-graphics-protocol-folder/other-file"
    ));
}

use super::*;

fn place(map: &mut ImageMap, image: u32, placement: u32, row: u64) {
    map.place(
        image,
        placement,
        AbsolutePoint { row, col: 0 },
        ImageType::Kitty,
        0,
        ImagePlacementData {
            z_index: 0,
            height_cells: 1,
            image_size: Vector2F::new(1.0, 1.0),
        },
    );
}

#[test]
fn moving_a_placement_replaces_its_old_position_before_scroll() {
    let mut map = ImageMap::default();
    for row in 0..100 {
        place(&mut map, 1, 1, row);
    }
    assert_eq!(map.image_ids_by_point.len(), 1);
    assert!(!map.has_image_in_row(0));
    map.evict_truncated_absolute_points(99);
    assert!(map.has_image_in_row(99));
    map.evict_truncated_absolute_points(100);
    assert!(map.is_empty());
    assert!(map.image_type_by_image_id.is_empty());
}

#[test]
fn placement_budget_applies_even_without_scrolling() {
    let mut map = ImageMap::default();
    for image in 0..MAX_IMAGE_PLACEMENTS as u32 * 2 {
        place(&mut map, image, 1, 0);
    }
    assert_eq!(map.image_ids_by_point.len(), 1);
    assert_eq!(
        map.image_ids_by_point.values().next().unwrap().len(),
        MAX_IMAGE_PLACEMENTS
    );
    assert_eq!(map.point_by_image_id.len(), MAX_IMAGE_PLACEMENTS);
    assert_eq!(map.image_placement_data.len(), MAX_IMAGE_PLACEMENTS);
    assert_eq!(map.image_type_by_image_id.len(), MAX_IMAGE_PLACEMENTS);
    map.evict_all_images();
    assert!(map.image_type_by_image_id.is_empty());
    assert!(map.image_ids_by_point.is_empty());
    assert!(map.point_by_image_id.is_empty());
    assert!(map.is_empty());
}

#[test]
fn placement_budget_keeps_other_placements_of_same_image() {
    let mut map = ImageMap::default();
    for placement in 0..MAX_IMAGE_PLACEMENTS as u32 {
        place(&mut map, 7, placement, u64::from(placement));
    }
    place(&mut map, 7, 1, 20);
    assert!(map.get_image_placement_data(7, 0).is_some());
    place(&mut map, 8, 1, 200);
    assert!(map.get_image_placement_data(7, 0).is_none());
    assert!(map.get_image_placement_data(7, 1).is_some());
    assert_eq!(map.image_type_by_image_id.get(&7), Some(&ImageType::Kitty));
    map.evict_image(7);
    assert!(!map.image_type_by_image_id.contains_key(&7));
    assert!(map.get_image_placement_data(8, 1).is_some());
}

#[test]
fn single_row_placement_does_not_cover_the_next_row() {
    let mut map = ImageMap::default();
    place(&mut map, 1, 1, 100);
    assert!(map.has_image_in_row(100));
    assert!(!map.has_image_in_row(101));
    assert!(
        map.get_image_ids_by_rectangle(AbsoluteRectangle {
            start_row: 101,
            end_row: 101,
        })
        .is_empty()
    );
}

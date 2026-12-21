use super::Error;
use security_framework::base::Error as SecurityError;

#[test]
fn ownterm_keychain_only_missing_items_are_not_found() {
    assert!(matches!(
        Error::from(SecurityError::from_code(-25300)),
        Error::NotFound
    ));
    for status in [-25308, -25293, -128] {
        assert!(matches!(
            Error::from(SecurityError::from_code(status)),
            Error::Unknown(_)
        ));
    }
}

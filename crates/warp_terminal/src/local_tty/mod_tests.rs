use command::blocking::Command;
use warp_core::child_environment::inherited_client_credentials;

#[test]
fn child_can_report_presence_without_reading_secret_values() {
    let stage = std::env::var("OWNTERM_CREDENTIAL_TEST_STAGE").ok();
    if stage.as_deref() == Some("child") {
        assert!(std::env::var_os("OWNTERM_API_KEY").is_none());
        assert!(std::env::var_os("OWNTERM_CUSTOM_API_KEY").is_none());
        assert!(std::env::var_os("USER_EXPORTED_API_KEY").is_some());
        return;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.arg("child_can_report_presence_without_reading_secret_values");
    if stage.as_deref() == Some("parent") {
        for name in inherited_client_credentials() {
            command.env_remove(name);
        }
        command.env("OWNTERM_CREDENTIAL_TEST_STAGE", "child");
    } else {
        command
            .env("OWNTERM_CREDENTIAL_TEST_STAGE", "parent")
            .env("OWNTERM_API_KEY", "synthetic")
            .env("OWNTERM_CUSTOM_API_KEY", "synthetic")
            .env("USER_EXPORTED_API_KEY", "synthetic");
    }
    assert!(command.status().unwrap().success());
}

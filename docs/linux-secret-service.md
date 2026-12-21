# Linux Secret Service verification

Install `dbus`, `gnome-keyring` and GNU `timeout` on an isolated Linux test worker with the workspace toolchain and native build dependencies. Run the wrapper tests from the workspace root.

```sh
OWNTERM_TEST_SECRET_SERVICE=1 cargo test --locked -p warpui_extras \
  --features secure_storage --lib secure_storage::imp::tests::oss_secret_service
```

The [tests](../crates/warpui_extras/src/secure_storage/linux_tests.rs) cover two paths.

* The unavailable-service test injects a failed collection initialization into the OSS constructor. Both write variants, read and removal must preserve the service error. The fallback encryption key must remain uninitialized.
* With the environment flag set, the wrapper clears the child environment, uses a disposable home and runtime directory and starts a private session bus and synthetic GNOME keyring. It runs the ignored helper **inside that session**. Do not run that helper directly. The wrapper checks both process status and a completion marker, so a filter that runs zero helper tests fails. The helper uses two service namespaces, rotates one entry, opens a new storage instance, removes the entry and checks that the other namespace remains intact.

The real Secret Service check requires the opt-in flag. Without it, the wrapper returns immediately. To confirm execution, run Cargo with `-- --nocapture` and look for the child test result.

## Local evidence and limits

A disposable Ubuntu 22.04 ARM64 container with Rust 1.91.1, GNOME Keyring 40 and Secret Service crate 5.0.0 passed seven module tests and the separately launched private-keyring helper. Clippy passed with warnings denied. The container had no host profile mount. Its network was disconnected before the implementation and vendored dependencies were copied in.

The local harness compiled the repository's [Linux implementation](../crates/warpui_extras/src/secure_storage/linux.rs) and tests, the storage trait and error type from the parent module, and a no-op replacement for the error reporting macro. This validates storage operations in isolation. Workspace compilation, application registration, desktop lock and unlock prompts, GUI provider configuration, and migration from earlier fallback files require separate checks.

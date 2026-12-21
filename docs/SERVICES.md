# Reviewing service references

The [inventory](service-inventory.tsv) records a literal, file, occurrence count and responsible component. Owners are the maintainers of that crate, application or distribution script. Use the category to identify the review and test required for **every** row. Classification is a first pass. A string in the tree does not establish that the client sends traffic.

| Category | Intended use | Review and test |
| --- | --- | --- |
| runtime-review | Possible connection, endpoint, hostname or unclassified URL | Trace the caller and target. Require explicit provider or tool configuration. Run the denied-network startup check and test requests with a loopback mock. |
| link | Browser navigation, help or legacy help reference | Verify the destination and anchor. Check no request occurs until the user follows it, including on hover. |
| commercial | Hosted UI, account gates, exporter calls or matching text | Check [OSS entry points](OSS-SURFACES.md), including keyboard, saved settings and command dispatch. Run the privacy audit. |
| protocol | Shell variables, URI schemes and server problem type identifiers | Test shell bootstrap, URI rejection and wire decoding. An error identifier is opaque and must never be fetched. |
| distribution | Dependencies, build, install or release scripts | Inspect source and checksum handling. Exercise installation with a local fixture. |
| fixture | Examples, test-only servers and fake responses | Confirm test isolation and run the owning suite without external credentials. |
| attribution | Copyright, license and source notices | Compare with upstream and keep the notices intact. |
| comment | Documentation or example embedded in source | Confirm the line is inert, including in generated templates. |

## Upstream review

Run from the checkout root with Git and Python 3.

```sh
python3 -B scripts/test-service-inventory.py
python3 scripts/audit-services.py
bash scripts/audit-ownterm-privacy.sh
python3 scripts/provider-docs.py
```

The check compares sorted rows, so moves, additions, removals and changed counts require review. Inspect the reported file and callers before regenerating with `python3 scripts/audit-services.py --write`. Review `git diff -- docs/service-inventory.tsv` and include the owner component, actual use and test evidence in the change. Never copy secrets from local settings into the inventory. Regenerate the provider table separately with `python3 scripts/provider-docs.py --write`.

The scanner reads source and configuration under app, crates, script, scripts and packaging. It samples literal HTTP(S), WS(S), Warp and OwnTerm URLs, common service hosts, compatibility variables and commercial entry points. Inline tests and examples can appear as runtime candidates. Dynamic names, redirects, binaries, translation fragments and activation of existing code can escape literal comparison. Review changed initialization paths, run `bash scripts/audit-warp-services.sh` for broader search and repeat [runtime checks](OSS-SURFACES.md) on each platform.

## Coexistence

`TERM_PROGRAM=WarpTerminal` and `WARP_*` shell variables preserve upstream integration behavior. For example, `WARP_SESSION_ID` identifies the shell for model pins. These identifiers do not authorize reuse of Warp credentials. Internal Rust package names also remain for compatibility.

Use disposable OS accounts or VMs with both applications installed. Do not copy a production database or real secrets. Repeat on macOS, Windows and Linux.

1. Launch Warp and OwnTerm in both orders. Inspect process executable paths, icons, app IDs, shortcuts and handlers. Opening OwnTerm again must target its own process and IPC endpoint.
2. Create distinct preferences and history markers. Record the resolved preference, database, log and socket paths. Restart both applications and verify each sees only its own markers.
3. Save different synthetic credentials under each app identity. Use the OS credential manager to inspect service names without displaying secret values. Remove one entry and check the other survives.
4. Test updating and uninstalling OwnTerm in the disposable profile. Check Warp files, launchers, preferences, database and credential entries are unchanged. Record the platform and versions. Any shared mutable resource blocks a coexistence claim.

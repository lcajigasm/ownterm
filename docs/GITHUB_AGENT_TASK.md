# GitHub coding-agent task: OwnTerm phase 1

Work only in `lcajigasm/ownterm`. Read the repository `AGENTS.md` and all
applicable nested instructions before editing.

## Objective

Turn the current Warp fork into the first runnable OwnTerm milestone: ordinary
terminal usage must start without a Warp login and remain usable when Warp
services are unavailable. Preserve terminal behavior and licensing. Do not
claim that direct BYOK inference is complete in this phase.

## Required behavior

1. The OSS GUI binary must open a local terminal session without requiring
   authentication, onboarding to a Warp account, a team, a workspace, an
   entitlement, or a network response.
2. Disable initialization of business-only surfaces for the OwnTerm/OSS build:
   billing, credits, plans, referrals, teams/workspaces, Warp Drive sync, cloud
   agents/Oz, hosted inference, and administrative UI.
3. Do not remove or regress the local terminal core: PTY/shell launch, tabs,
   panes, blocks, command editing, history, search, themes, keybindings, command
   palette, local completions, and local preferences.
4. Do not perform broad blind deletion. Prefer an explicit compile-time
   `ownterm`/OSS capability boundary or local service implementations so types
   remain coherent.
5. Network failures must not block startup or produce endless retries. No new
   telemetry or remote dependencies.
6. Preserve AGPL/MIT notices and upstream copyright. Do not replace source-code
   identifiers mechanically unless required for application identity.

## Evidence required in the pull request

- An inventory of startup-time Warp service dependencies that were changed.
- Exact build/test commands and results.
- A test demonstrating that auth state is not required for local terminal
  startup in the OwnTerm/OSS configuration.
- A test demonstrating that failed/unreachable Warp services do not prevent a
  shell session from becoming usable.
- `git diff --check` and the repository-prescribed formatter/lints for touched
  crates.
- A list of remaining Warp network paths, clearly separating terminal-critical
  code from later BYOK/debranding work.

## Scope guard

This is the offline-terminal milestone only. Do not implement a fake provider,
proxy AI calls through a new service, add placeholder success paths, or weaken
tests to make the build pass. If the full milestone cannot fit safely in one
change, implement the smallest architectural slice that makes offline terminal
startup genuinely functional and leave explicit follow-up items with evidence.

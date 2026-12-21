# OwnTerm security policy

## Report privately

[Report a vulnerability to the OwnTerm maintainers](https://github.com/lcajigasm/ownterm/security/advisories/new)
using GitHub private vulnerability reporting. For a suspected security issue, keep the description,
reproduction steps and patches out of public issues, discussions and pull requests.

Include the OwnTerm version or commit, operating system, GUI or TUI, impact, and the smallest
reproduction using synthetic data. For model-related issues, include the protocol and whether
the server is local or remote. Replace credentials, prompts, addresses and project data with
placeholders. Do not attach full logs, shell history, databases or crash dumps.

## Supported versions

Security fixes target the latest [stable release](https://github.com/lcajigasm/ownterm/releases/latest)
and the development branch (`master`). Older versions and prereleases have no separate patch
stream. Reports about older versions are welcome, especially if upgrading is impractical.

## Coordinated disclosure

Maintainers should acknowledge the report privately, reproduce with a clean profile, identify
affected versions and agree on a disclosure timeline with the reporter. Keep work in a private
advisory until a fix or mitigation is available.

If inherited code is involved, verify which upstream versions are affected and coordinate
privately through the [upstream security policy](https://github.com/warpdotdev/Warp/security/policy)
or the relevant dependency's security contact. Share only the minimum technical details and
obtain consent before forwarding reporter information. OwnTerm remains responsible for its
release and advisory. Coordinate publication dates and include affected versions, mitigations
and upgrade instructions in the advisory.

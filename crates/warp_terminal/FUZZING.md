# ANSI parser mutation testing

From the repository root, run the focused target with a separate Cargo output directory.

```sh
export CARGO_TARGET_DIR="$PWD/target/ansi-fuzz"
cargo test --locked -p warp_terminal --features local_fs --lib ansi_mutation_fuzz
```

The normal unit suite runs the same test. It checks every seed in
[`CORPUS`](src/model/ansi/fuzz_tests.rs) and 512 mutations with seed 20261218. Run longer campaigns
by specifying a nonzero decimal seed and an iteration count.

```sh
OWNTERM_FUZZ_SEED=9237 OWNTERM_FUZZ_RUNS=100000 \
  cargo test --locked -p warp_terminal --features local_fs --lib ansi_mutation_fuzz
```

Each case runs with one write, one-byte writes, and seven-byte writes. The test compares printed
text and handler events, flushes synchronized output and checks that cancellation followed by a
string terminator allows typing again. The mock records effects in memory. It never writes to the
system clipboard, connects to a server, or starts a shell. The corpus covers ANSI, CSI, OSC, DCS,
APC, split UTF-8, malformed input, and unterminated sequences.

On a panic the test prints a hex reproducer. Set `OWNTERM_FUZZ_HEX` to those bytes to bypass
generation, for example to replay an interrupted synchronized frame with a partial UTF-8 character.

```sh
OWNTERM_FUZZ_HEX=1b5b3f3230323668f09f \
  cargo test --locked -p warp_terminal --features local_fs --lib ansi_mutation_fuzz
```

Add minimized failures as byte literals in `CORPUS` and add a focused regression assertion for the
specific defect. Keep credentials and real session data out of fixtures. This is deterministic
mutation testing without coverage feedback. Large payload limits are exercised separately by
`oversized_controls_are_discarded_until_termination`. Rendering and actual side effects require
their own integration tests.

## Remote output in a real GUI session

On macOS with a display, run the same keyboard fixture twice. The second pass uses the system
OpenSSH client, a disposable RSA host key pinned in a private known-hosts file and a Paramiko
server over a Unix socket. The server implements a fixed input probe and cannot execute commands.
The GUI sandbox blocks outbound IP connections. No SSH account or existing SSH configuration is
required.

```sh
cargo build --locked -p integration --bin integration
python3 -B script/ci/gui_oss_keyboard.py target/debug/integration
venv=$(mktemp -d)
python3 -m venv "$venv"
"$venv/bin/python" -m pip install --only-binary=:all: paramiko==4.0.0
"$venv/bin/python" -B script/ci/gui_oss_ssh.py target/debug/integration
```

The SSH server sends a title, an OSC 52 write and a file hyperlink before entering the alternate
screen. The runner checks the model's origin policy, unchanged test clipboard, exact bytes in two
paste modes and recovery of the local policy and editor after disconnect. Rendering a specific
title and clicking a hyperlink are separate view tests. The probe covers a direct SSH command.
It does not establish that arbitrary wrapper scripts can be classified from command text.

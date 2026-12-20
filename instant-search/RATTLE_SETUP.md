# Rattle setup on this machine

Context for an AI coding assistant (or a person) building Rattle projects here.
Written 2026-12-20. Everything below was checked on the machine that day.

## What Rattle is

Rattle (https://github.com/anthropics/rattle) is Anthropic's research-preview
language: Rust-like, dependently typed, and formally verified. Contracts and
proofs are written in AnTT, its proof language.

- It builds programs for **x86-64 Linux only**: static binaries, no glibc.
- The README says it is **not maintained** and **not for production**.
- On Windows it runs inside WSL2, so every command below runs in Ubuntu.

## The machine

| Item | Value |
|---|---|
| Host | Windows 11 Home, WSL 2.6.3 |
| Linux | Ubuntu 24.04.5 LTS in WSL2, kernel 6.6.87.2-microsoft-standard-WSL2 |
| Distro name | `Ubuntu-24.04`, stored at `D:\WSL\Ubuntu-24.04` |
| Linux user | `ashis`, home `/home/ashis` |
| WSL limits | `C:\Users\ashis\.wslconfig`: `memory=18GB`, `swap=16GB`, `swapFile=D:\\WSL\\swap.vhdx` |

**Important:** `docker-desktop` is the *default* WSL distro. Always name the
distro, or commands land in the wrong Linux:

```powershell
wsl -d Ubuntu-24.04
```

- **Admin commands:** don't use `sudo` (it asks for the password, and that
  must never go in chat or scripts). Run them from Windows as root instead:
  `wsl -d Ubuntu-24.04 -u root -- apt install ...`
- **From PowerShell or Git Bash,** put multi-line commands in a `.sh` file and
  run `wsl -d Ubuntu-24.04 --exec bash /mnt/c/path/to/script.sh`. Inline `$VARS`
  get mangled by Windows quoting. From Git Bash, also set `MSYS_NO_PATHCONV=1`.
- **Work on the Linux filesystem** (`~/...`), not under `/mnt/c`. It is far
  faster, and Bazel needs it.
- **Best VS Code setup:** install the "WSL" extension, run
  "WSL: Connect to WSL using Distro..." and choose `Ubuntu-24.04`, then open
  `/home/ashis/provenjson`. Claude in VS Code then runs inside Linux directly,
  with no `wsl` prefixes needed.

## What is installed in Ubuntu

| What | How it was installed | Where |
|---|---|---|
| build-essential, git, curl, pkg-config | `apt` as root | system |
| rustup 1.29.4, minimal profile | rustup.rs installer | `~/.rustup` (1.5 GB), `~/.cargo` |
| Rust stable 1.100.1 (default toolchain) | rustup | |
| Rust nightly-2026-08-15 + target `x86_64-unknown-linux-musl` | installed automatically from AnTT's `rust-toolchain` file | |
| Rattle source, commit `3237c14` (2026-12-17) | `git clone --depth 1 https://github.com/anthropics/rattle.git ~/rattle` | `~/rattle` (8.4 GB after building) |
| Rattle compiler, **built** | `cd ~/rattle/rattle && ./bootstrap.sh` | `~/rattle/rattle/build/rattle` (112 MB) |
| AnTT proof checker, **built** by the same bootstrap | | `~/rattle/rattle/build/cargo/release/antt` |

Non-login shells need `source ~/.cargo/env` before running cargo.

### The bootstrap build (done, don't rerun)

`./bootstrap.sh` took **6 h 20 min** (finished 2026-12-19 23:26 UTC) and ran
stages 0–5. It ended with "Stages 4 and 5 are equal": the compiler rebuilt
itself twice and both copies came out identical. Memory never ran short with
18 GB plus 16 GB swap.

- **Stub warning:** stage 1 reported "11 functions aren't compiled, and
  overflow if they are called". The list is in
  `build/stage1/bootstrap.work/stubs`. This is expected, and the build finished
  normally.
- **The compiler itself is not proved:** Rattle's own message says "no theorem
  covers it", even though it proves the code it compiles.
- **Known limitation:** the `x86-run` processor-model demo needs Linux 6.7+,
  and WSL's kernel is 6.6. Nothing else is affected.

### Not installed yet

- **Bazel.** This is how Rattle projects are built. Plan: install bazelisk,
  which reads `.bazelversion` (here `9.3.1`) and downloads that Bazel.
  The commands below need it:

  ```bash
  bazel build //pj
  bazel test //json:json_test
  ```

## Rattle documentation (local)

- `~/rattle/rattle/README.md`: start here
- `~/rattle/rattle/docs/GUIDE.md`: how to write Rattle
- `~/rattle/rattle/docs/REFERENCE.md`: the language reference
- `~/rattle/rattle/docs/BY_HAND.md`: proofs by hand
- `~/rattle/rattle/docs/MACROS.md`: macros
- `~/rattle/rattle/examples/`: `chunks`, `exprc`, `ray_tracer`, `rounding`, `zlib`
- `~/rattle/rattle/library/`: std and core, with the contracts of library functions

## How a Rattle project is laid out

- **`MODULE.bazel`** points Bazel at the local Rattle checkout:

  ```python
  bazel_dep(name = "rattle")
  local_path_override(module_name = "rattle", path = "/home/ashis/rattle/rattle")
  bazel_dep(name = "rules_rust", version = "0.74.0")
  ```

- **`.bazelrc`** copies Rattle's settings, which use nightly Rust:

  ```
  build --@rules_rust//rust/toolchain/channel=nightly
  build --incompatible_strict_action_env
  build --sandbox_default_allow_network=false
  test --test_output=errors
  ```

- **`BUILD.bazel`** uses the rules from `@rattle//bazel:rules.bzl`:
  `rattle_library`, `rattle_binary` and `rattle_test`, with
  `deps = ["@rattle//library/std"]`.
- **Two kinds of source:**
  - `.rs` files are the **Rust dialect**. Building them proves them
    memory-safe, with no hand-written proofs. Start here.
  - `.rt` files are **plain Rattle**. Functions carry contracts (`requires`,
    `ensures`, `#[total]`, `#[never_panics]`) that the compiler must prove.
- **Proof files:** AnTT specs go in `specs/*.antt`. Loop invariants and size
  measures go in `proofs/Invariants.antt`.

### Checking AnTT files on their own (no Bazel needed)

```bash
cd ~/provenjson/spec
export ANTT_CACHE_DIR=~/.cache/pjspec-antt
~/rattle/rattle/build/cargo/release/antt check --allow-holes src   # while drafting
~/rattle/rattle/build/cargo/release/antt check src                 # final: no holes allowed
```

## Current project: provenjson (`/home/ashis/provenjson`)

`provenjson` is a strict JSON parser library plus `pj`, a command-line tool
with commands `check`, `fmt`, `min`, `get PATH`, `stats` and `help`. Exit codes:
0 ok, 1 invalid JSON, 2 usage error. `README.md` and `PROOF_PLAN.md` explain
the design.

| Part | Where | Status |
|---|---|---|
| Library + CLI in the Rust dialect | `json/src/*.rs`, `pj/src/main.rs` | Done. `cargo test`: 19/19 pass |
| Differential test vs Python's strict `json` | `tests/differential.py` | 20,009 inputs, 0 differences |
| Bazel files | `MODULE.bazel`, `.bazelrc`, `.bazelversion`, `*/BUILD.bazel` | Written, never run (no Bazel yet) |
| AnTT spec and proofs | `spec/src/*.antt` (14 modules) | 235 declarations checked, no holes, no axioms. Proves a print-then-parse round trip, that anything parsed prints back to the same value, the UTF-8 check, progress and fuel stability. See `spec/README.md` |
| Plain-Rattle version with contracts | `phase2/` (`parser.rt`, `value.rt`, `specs/Bridge.antt`, `proofs/Invariants.antt`) | Draft, never compiled. Names marked `(TBC)` are guesses at what Rattle generates |

Commands:

```bash
cd ~/provenjson
source ~/.cargo/env
cargo test                                                # unit tests
cargo build && python3 tests/differential.py target/debug/pj 3000 1   # count, seed
```

### Next steps

1. Install bazelisk, then run `bazel build //pj` and
   `bazel test //json:json_test`. Fix whatever the Rust dialect rejects.
2. Phase 2, following `phase2/CONTRACTS.md`:
   1. Compile `parser.rt`.
   2. Confirm the `(TBC)` generated names.
   3. Prove each function's contract, in the order that file gives.

## AnTT lessons learned (save time)

- **Visibility:** definitions are shut by default. Mark them `unfoldable pub`
  so other modules can unfold them.
- **Mutual blocks:** a mutual block needs `unfoldable mutual` (or
  `abbrev mutual`), with one shared `unfolding` line at the top.
- **The unit type:** `⊤` may not be in scope. Use `Unit {0}`, whose element is
  `tt`. Implicit arguments are written `Short {A = A}`, not `Short {A}`.
- **Rewriting inside a `let`:** `rw … at` isn't valid syntax there. Use
  `ap … ∙` instead.
- **"unsolved `_`" or `CannotInfer`:** usually an abbrev computing away its
  arguments. Make the definition shut, and add intro and elim lemmas.
- **Products are flat:** `A × B × C` is one triple.
- **Recursion must be structural.** Parsers in specs take a fuel argument.
- **Useful tactics:** `grind`, `omega`, `cc`, `rw`, `simp`.

# 37. The Python SDK as a wheel that carries `wyrd`

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

Weft's part among the verification tools (ROADMAP, "Weft in the toolkit") starts with a
Python program being able to use it at all. The design puts that first: §5.3's first step
is Weft before Wyrd, journaled and brokered execution, through SDKs, for the agent code
teams already run. The Python SDK (ADR-0008) works by running `wyrd session` beside the
process, so it needs a built `wyrd`. Until now a program named one with `WYRD` or put one
on `PATH`, which meant a checkout of this repository and a Rust toolchain. The tools Weft
would sit under are all installed with pip.

This record decides M31.5: how the SDK and its binary are packed, how a session finds the
binary, and what a wheel promises about the systems it runs on.

## Decision

1. **One package, `wyrd-weft`, with `wyrd` inside its wheel.** A wheel built for a platform
   carries the `wyrd` built for it as a script (`wyrd_weft-<version>.data/scripts/`), which
   pip installs among the environment's scripts. The SDK stays standard library only: the
   wheel adds a file, not a Python dependency.
2. **Which `wyrd` a session runs.** `wyrd=`, else `WYRD`, else the one the SDK's own wheel
   installed, else `wyrd` on `PATH`. The wheel's binary is found from the installed
   distribution's record (`importlib.metadata`), and only when the module doing the
   finding is the one that wheel installed, so a checkout on `sys.path` never runs a
   binary some other install left. `session.wyrd` says which binary ran. Every setup that
   worked before keeps working, and a session that finds none says how to get one.
3. **`scripts/package.py wheel <target>` writes the wheel** with the standard library alone,
   as it already writes the `.vsix`. Its metadata comes from `sdk/python/pyproject.toml`,
   one source for both ways the SDK is built, as metadata version 2.1, which every pip
   reads. The package's version has to equal the workspace's. Entries are sorted, dated
   alike, and written with LF line ends, so the same build packs to the same bytes.
4. **A wheel's tag is what its binary earns.** For Linux the script reads the ELF's needed
   libraries and symbol versions, and tags the wheel `manylinux_<x>_<y>_x86_64` for the
   newest glibc it asks for (PEP 600). It refuses a library other than glibc's own and
   `libgcc_s`, a `GCC_` version past 4.8.0, and any other symbol version. For Windows it
   reads the PE import table and refuses the Visual C++ redistributable's DLLs.
5. **On Windows the C runtime is linked statically, in every build**
   (`.cargo/config.toml`), so `wyrd.exe` runs on a Windows with no redistributable
   installed. The tests run the kind of binary that ships, and the release archive's
   `wyrd.exe` and `reeve.exe` gain the same.
6. **Three wheels:** x86_64 Windows, x86_64 Linux (built on the oldest Ubuntu runner, so
   its tag asks for the oldest glibc it can), and `any`, with no binary, for every other
   platform, where `WYRD` or `PATH` names a `wyrd` as before. No source distribution:
   building one would give the `any` wheel's package without saying so.
7. **Publishing is a step I take myself.** The release job builds the wheels and attaches
   them to the draft release. A run by hand from a version tag, with `pypi` checked,
   publishes them as the `pypi` environment's trusted publisher. Nothing publishes on a
   push.

## Alternatives

- **maturin**, with `bindings = "bin"`, writes this kind of wheel. It would be a build
  tool to keep pinned for what is about a hundred lines of the standard library, and its
  manylinux checks need auditwheel or a zig toolchain. Rejected.
- **A console-script entry point** that runs the binary from inside the package: a Python
  start-up before every `wyrd` command, and two ways to run one. Rejected.
- **A static musl binary for Linux**: one wheel for every distribution, but musl's
  allocator is slow on an interpreter's workload, and ring and blake3 need a musl C
  toolchain to build. A glibc binary from the oldest runner covers the current
  distributions. Rejected for now.
- **Downloading the binary the first time a session starts**: a network request the
  program did not ask for, and one that fails offline. Rejected.

## Consequences

- On x86_64 Windows and Linux, installing the wheel is all a Python program needs.
- A Linux wheel runs where its tag says, and only there: a system with an older glibc
  than the build machine's binary asks for needs a build of its own.
- No macOS or ARM wheel, until a host needs one.
- Every Windows build compiles once more after the change, and its binaries are a little
  larger.
- Until it is published, the wheel comes from a release's files or from `package.py`.

# Repository working guidance

## Portable paths in every change

Do not commit machine-specific host paths anywhere, including source, tests,
scripts, examples, documentation, HTML, JSON and historical reports. Use relative
paths, configuration, environment variables or paths resolved at runtime. Keep
path-handling fixtures synthetic and independent of any user's home or checkout.
DOS guest paths and standard operating-system interfaces are separate from host
checkout locations. Before every commit/PR, review host-path examples and run
`python tools/check_portable_paths.py --self-test`. Repeat this check after edits;
documentation and historical records are not exempt.

## PIL and Dine are program-independent libraries

PIL and Dine are always program-independent libraries, used the same way
everywhere. No tool, build step or CI job may generate an engine, backend,
Dine library or translator for one guest program; precompilation is not a
JIT, but it is not exempt. `Dine_<program>` launchers are fine: a loader
plus guest bytes on the shared dine library, no copy of Dine or PIL. See docs/development/BLOCK_COMPILER.md.

System execution code includes flag formulas, lazy-flag descriptors and
materialization, native instruction forms, block dispatch, CPU state and
DOS/BIOS/device services. Keep these in the shared PIL/Dine implementation;
guest code, launchers and `PILAPP02` metadata-only outputs must not copy or
specialize them. Lazy-flag optimization in the shared engine must follow this
same boundary.

Ahead-of-time native application builds (`--emit-native-pil`, distinct from
`pil` and `dine` themselves) *may* emit PIL-lowered Rust blocks for the guest's
instructions into the generated application crate so `rustc`/LLVM can optimize
across instructions (dead-flag elimination, host register allocation, branch
folding), while keeping all DOS/BIOS/device services, memory/MMIO/paging,
interrupts and modified/unreached-code fallback as calls into the shared `dine`
library. The `pil` compiler and `dine` library remain 100% program-independent.

Do not put code for one guest program into PIL's general files (src/, isa/,
Cargo.toml and every script in tools/ except tests, benchmarks and fixture
builders): no program or file names, hashes, PSP or command-line checks, and
no addresses or values taken from one program's run. Model the documented
DOS/BIOS/CPU behaviour instead and test it with an original fixture. The
program's history goes in docs/ or a test. Only #[cfg(test)] items, tests,
fixtures, docs and launchers are exempt. `python
tools/check_program_specific.py --self-test` enforces this in CI; an
interface name may be listed with a reason in tools/program_specific_allow.txt.

## Establish the actual starting state

- Check the branch, working tree and relevant source before editing; preserve
  unrelated local work. For a GitHub task, inspect the current dev head and
  relevant open issues/PRs; do not treat a dated log as the current checkout.
- Use [TODO.md](TODO.md) for active milestones, [RECENT.md](RECENT.md) and
  GitHub merge history for landed changes, and [the documentation index](docs/README.md)
  to locate implementation references. The version comes from Cargo.toml
  or the built executable, not a copied version string in these instructions.
- Work on dev-based branches and propose reviewable PRs. Main is a separate
  runtime-only export; never directly merge dev into main. Follow
  [GitHub workflow](docs/GITHUB.md). The maintainer reviews and merges PRs.
- Keep guest media, private logs, credentials, generated builds and host
  configuration outside Git. Keep provenance and references when adding
  third-party material. Keep test cases original and program-independent.
- Run the applicable checks in [CI guidance](docs/development/CI.md) and
  [native application checks](docs/development/NATIVE_APPLICATION_CHECKS.md).
  Report exactly which tests ran, where and on which revision; never infer
  guest compatibility or a successful user run solely from source inspection
  or unit tests.

## Documentation maintenance

Keep instructions and usage guides version-independent when possible. Link
to the source of truth (manifest, help output, configuration, TODO, PR/CI
history) instead of copying a volatile version, branch head or status into
multiple files. Date and identify verification results with their build
and guest configuration; place superseded handoffs and plans under
`docs/history/`. Do not rewrite an old benchmark or test result into a
fresh pass claim.

Historical continuation notes are preserved in
[the AGENTS handoff archive](docs/history/archive/AGENTS_HANDOFF.md).
They may describe obsolete paths, versions, plans and permissions; they
are evidence of past work, not instructions for the current checkout.

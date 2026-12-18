//! Program-independent pieces of the former block precompilers, kept for
//! integration into the general engine.
//!
//! PIL and Dine are program-independent libraries, used the same way
//! everywhere. Nothing in this repository builds an executable for one guest
//! program any more: the linked shadow engine (`--emit-dos-backend`,
//! `PIL_SHADOW_SOURCE`), the standalone translator (`--emit-dos-standalone`)
//! and the `Dine_<program>` launchers were removed. What they had in common,
//! and what does not depend on any program, is here:
//!
//! - `sites`: `Site` (one decoded PIL instruction with its bindings, flow and
//!   segment context), `InstructionProfile` (register-only / memory /
//!   machine-context tags derived from the PIL tokens) and `BlockPlan`
//!   (partition into blocks of at most 16 instructions, with one-instruction
//!   alternate entries for interior targets).
//! - `codegen`: Rust rendering of a PIL program's body (`emit_rust_functions`)
//!   and of a planned block through a `BlockAdapter`.
//! - `guards`: the entry checks a compiled block needs (segment state
//!   compatible, code bytes unchanged and inside an executable window) and
//!   the 256-instruction chaining bound.
//! - `recorder`: collects executed sites from any DOS session through the
//!   `dos::InstructionBackend` hook, grouped by code segment base.
//!
//! - `engine`: run-time blocks over the precompiled instruction forms
//!   (src/precompiled), used by the shared DOS loop for every program.
//!
//! The hook (`dos::InstructionBackend`, `dos::run_with_backend`,
//! `Session::with_backend`) stays in Dine; with no backend the DOS loop runs
//! `engine` blocks, native forms, then the interpreter. See
//! docs/development/BLOCK_COMPILER.md.
#![allow(dead_code)]
pub(crate) use pil_cpu::block_compiler::{sites,engine,pil_rust};
pub(crate) mod recorder;

# Archived plans

These documents preserve the original proposals, measurements and open questions.
The replacement column points to the current implementation or remaining work.

| Historical document | Replaced by |
|---|---|
| [Original language proposal](processor_instruction_language_v01.md) | [implemented x86 grammar](../../LANGUAGE.md) and [shared IR architecture](../../development/DINE_ARCHITECTURE.md) |
| [Tiny386 adapter proposal](tiny386-adapter.md) | [Rust machine and firmware architecture](../../development/DINE_ARCHITECTURE.md) |
| [OS requirements and proposed targets](OS_COMPATIBILITY_TARGETS.md) | [PC validation plan](../../development/PC_VALIDATION.md) for boot tests and the [cross-OS plan](../../development/CROSS_OS_NATIVE_TARGETS_PLAN.md) for user-mode applications |
| [Linux boot and protected-mode blocks](LINUX_BOOT_PLAN.md) | [PC validation plan](../../development/PC_VALIDATION.md) and [shared block compiler](../../development/BLOCK_COMPILER.md) |
| [486DX, SVGA and Windows milestones](486DX_SVGA_WINDOWS_PLAN.md) | [PC validation plan](../../development/PC_VALIDATION.md) and [graphics checks](../../development/GRAPHICS_COMPATIBILITY.md) |
| [Windows boot investigation, 14 December](PC_BOOT_HANDOFF.md) | [later desktop and command prompt evidence](486DX_SVGA_WINDOWS_PLAN.md) and [PC validation plan](../../development/PC_VALIDATION.md) |
| [Earlier roadmap and deferred ideas](ROADMAP_0_40.md) | [Active roadmap](../../../TODO.md) |
| [Block integration proposal](BLOCK_INTEGRATION.md) | [Shared block execution](../../development/BLOCK_COMPILER.md) |
| [Deferred native targets](DEFERRED_NATIVE_TARGETS.md) | [Current loader and packaging work](../../development/CROSS_OS_NATIVE_TARGETS_PLAN.md) |

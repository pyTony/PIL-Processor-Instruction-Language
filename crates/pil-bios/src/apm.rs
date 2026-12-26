//! Advanced Power Management (APM) BIOS Interface Specification Rev 1.2,
//! real-mode subset (`INT 15h AH=53h`) for booted PC machines.
//!
//! Only the real-mode interface is advertised (`CX = 0000h` from `5300h`);
//! 16-bit and 32-bit protected-mode connection requests return error codes.
//! Setting the system power state (`5307h`, `BX = 0001h` or `FFFFh`) to Off
//! (`CX = 0003h`) reports a clean machine exit (`Some(0)`).
use pil_pc::Machine;

#[inline]
fn set_word(reg: &mut u32, value: u16) {
    *reg = (*reg & 0xffff_0000) | u32::from(value);
}

#[inline]
fn ok<F>(p: &mut Machine<F>) -> Option<u8> {
    p.cpu.eflags &= !1;
    p.cpu.undefined_flags &= !1;
    None
}

#[inline]
fn err<F>(p: &mut Machine<F>, code: u8) -> Option<u8> {
    p.cpu.regs[0] = (p.cpu.regs[0] & 0xffff_00ff) | (u32::from(code) << 8);
    p.cpu.eflags |= 1;
    p.cpu.undefined_flags &= !1;
    None
}

/// Handle `INT 15h AH=53h` (APM 1.2 real-mode interface).
/// Returns `Some(0)` when the guest requests system power-off (`AX=5307h, CX=0003h`).
pub fn service<F>(p: &mut Machine<F>) -> Option<u8> {
    let al = (p.cpu.regs[0] & 0xff) as u8;
    let bx = p.cpu.regs[3] as u16;
    let cx = p.cpu.regs[1] as u16;
    match al {
        // APM Installation Check: version 1.2, "PM" signature, real-mode only.
        0x00 => {
            if bx != 0 {
                return err(p, 0x09);
            }
            set_word(&mut p.cpu.regs[0], 0x0102);
            set_word(&mut p.cpu.regs[3], 0x504d);
            set_word(&mut p.cpu.regs[1], 0x0000);
            ok(p)
        }
        // Real-Mode Interface Connect.
        0x01 => {
            if bx != 0 {
                return err(p, 0x09);
            }
            ok(p)
        }
        // 16-bit Protected-Mode Interface Connect (not advertised in CX).
        0x02 => err(p, 0x86),
        // 32-bit Protected-Mode Interface Connect (not advertised in CX).
        0x03 => err(p, 0x06),
        // Interface Disconnect.
        0x04 => {
            if bx != 0 {
                return err(p, 0x09);
            }
            ok(p)
        }
        // CPU Idle / CPU Busy.
        0x05 | 0x06 => ok(p),
        // Set Power State.
        0x07 => {
            if !matches!(bx, 0x0001 | 0xffff) {
                return err(p, 0x09);
            }
            match cx {
                0x0000..=0x0002 => ok(p),
                0x0003 => {
                    p.cpu.eflags &= !1;
                    p.cpu.undefined_flags &= !1;
                    Some(0)
                }
                _ => err(p, 0x0a),
            }
        }
        // Enable/Disable Power Management (08h) and Engage/Disengage Power Management (0Fh).
        0x08 | 0x0f => {
            if !matches!(bx, 0x0001 | 0xffff) {
                return err(p, 0x09);
            }
            if cx > 1 {
                return err(p, 0x0a);
            }
            ok(p)
        }
        // Restore APM BIOS Power-On Defaults.
        0x09 => {
            if !matches!(bx, 0x0001 | 0xffff) {
                return err(p, 0x09);
            }
            ok(p)
        }
        // Get Power Status: AC on-line, no system battery, unknown percentage/time.
        0x0a => {
            if bx != 0x0001 {
                return err(p, 0x09);
            }
            set_word(&mut p.cpu.regs[3], 0x01ff);
            set_word(&mut p.cpu.regs[1], 0x80ff);
            set_word(&mut p.cpu.regs[2], 0xffff);
            ok(p)
        }
        // Get PM Event: no power management events pending.
        0x0b => err(p, 0x80),
        // Get Power State: APM Enabled (0000h).
        0x0c => {
            if bx != 0x0001 {
                return err(p, 0x09);
            }
            set_word(&mut p.cpu.regs[1], 0x0000);
            ok(p)
        }
        // APM Driver Version negotiation (clamped to 1.0..=1.2).
        0x0e => {
            if bx != 0 {
                return err(p, 0x09);
            }
            set_word(&mut p.cpu.regs[0], cx.clamp(0x0100, 0x0102));
            ok(p)
        }
        // Get Capabilities: no optional wake/resume flags advertised.
        0x10 => {
            if bx != 0 {
                return err(p, 0x09);
            }
            p.cpu.regs[3] &= !0xff;
            set_word(&mut p.cpu.regs[1], 0x0000);
            ok(p)
        }
        _ => err(p, 0x86),
    }
}

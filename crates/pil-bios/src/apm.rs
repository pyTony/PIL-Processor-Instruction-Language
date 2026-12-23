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

#[cfg(test)]
mod tests {
    use crate::{boot, dispatch, Bios};
    use pil_pc::Machine;

    fn booted() -> Machine<Bios> {
        let mut disk = vec![0u8; 1_474_560];
        disk[510] = 0x55;
        disk[511] = 0xaa;
        boot::boot_bios(&disk, 0).unwrap()
    }

    fn call(p: &mut Machine<Bios>, ax: u16, bx: u16, cx: u16) -> Option<u8> {
        p.cpu.regs[0] = (p.cpu.regs[0] & 0xffff_0000) | u32::from(ax);
        p.cpu.regs[3] = (p.cpu.regs[3] & 0xffff_0000) | u32::from(bx);
        p.cpu.regs[1] = (p.cpu.regs[1] & 0xffff_0000) | u32::from(cx);
        dispatch(p, 0x15).unwrap().unwrap()
    }

    #[test]
    fn installation_check_reports_apm_1_2_real_mode_only_and_preserves_high_bits() {
        let mut p = booted();
        p.cpu.regs = [0x1111_0000, 0x2222_ffff, 0x3333_4444, 0x4444_0000, 0, 0, 0, 0];
        p.cpu.eflags = 0x203;
        p.cpu.undefined_flags = 1;
        assert_eq!(call(&mut p, 0x5300, 0x0000, 0xffff), None);
        assert_eq!(p.cpu.regs[0], 0x1111_0102);
        assert_eq!(p.cpu.regs[3], 0x4444_504d);
        assert_eq!(p.cpu.regs[1], 0x2222_0000);
        assert_eq!(p.cpu.regs[2], 0x3333_4444);
        assert_eq!(p.cpu.eflags & 1, 0);
        assert_eq!(p.cpu.undefined_flags & 1, 0);

        // Non-zero device ID is rejected with error 09h.
        assert_eq!(call(&mut p, 0x5300, 0x0001, 0), None);
        assert_eq!(p.cpu.regs[0], 0x1111_0900);
        assert_eq!(p.cpu.eflags & 1, 1);
    }

    #[test]
    fn real_mode_lifecycle_and_version_negotiation() {
        let mut p = booted();
        assert_eq!(call(&mut p, 0x5301, 0, 0), None);
        assert_eq!(p.cpu.eflags & 1, 0);

        for (req, expected) in [(0x0050, 0x0100), (0x0100, 0x0100), (0x0101, 0x0101), (0x0102, 0x0102), (0x0200, 0x0102)] {
            assert_eq!(call(&mut p, 0x530e, 0, req), None);
            assert_eq!(p.cpu.regs[0] & 0xffff, expected);
            assert_eq!(p.cpu.eflags & 1, 0);
        }

        for (ax, bx, cx) in [
            (0x530f, 0x0001, 0x0001),
            (0x530f, 0xffff, 0x0000),
            (0x5308, 0x0001, 0x0001),
            (0x5308, 0xffff, 0x0000),
            (0x5309, 0x0001, 0x0000),
            (0x5309, 0xffff, 0x0000),
            (0x5305, 0x0000, 0x0000),
            (0x5306, 0x0000, 0x0000),
            (0x5304, 0x0000, 0x0000),
        ] {
            p.cpu.eflags |= 1;
            assert_eq!(call(&mut p, ax, bx, cx), None, "AX={ax:04x}");
            assert_eq!(p.cpu.eflags & 1, 0, "AX={ax:04x}");
        }

        p.cpu.regs[3] = 0xaaaa_0001;
        assert_eq!(call(&mut p, 0x530a, 0x0001, 0), None);
        assert_eq!((p.cpu.regs[3], p.cpu.regs[1] & 0xffff, p.cpu.regs[2] & 0xffff, p.cpu.eflags & 1),
                   (0xaaaa_01ff, 0x80ff, 0xffff, 0));

        assert_eq!(call(&mut p, 0x530b, 0, 0), None);
        assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x80, 1));

        assert_eq!(call(&mut p, 0x530c, 0x0001, 0xffff), None);
        assert_eq!((p.cpu.regs[1] & 0xffff, p.cpu.eflags & 1), (0x0000, 0));

        p.cpu.regs[3] = 0xbbbb_cc00;
        p.cpu.regs[1] = 0xdddd_ffff;
        assert_eq!(call(&mut p, 0x5310, 0x0000, 0xffff), None);
        assert_eq!((p.cpu.regs[3], p.cpu.regs[1], p.cpu.eflags & 1), (0xbbbb_0000, 0xdddd_0000, 0));
    }

    #[test]
    fn errors_and_power_state_transitions() {
        let mut p = booted();
        // Protected-mode interfaces are not advertised or supported.
        assert_eq!(call(&mut p, 0x5302, 0, 0), None);
        assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x86, 1));
        assert_eq!(call(&mut p, 0x5303, 0, 0), None);
        assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x06, 1));
        // Unknown subfunction.
        assert_eq!(call(&mut p, 0x537f, 0, 0), None);
        assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x86, 1));
        // Invalid device IDs.
        for ax in [0x5301, 0x5304, 0x5307, 0x5308, 0x5309, 0x530a, 0x530c, 0x530e, 0x530f, 0x5310] {
            assert_eq!(call(&mut p, ax, 0x0002, 0), None, "AX={ax:04x}");
            assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x09, 1), "AX={ax:04x}");
        }
        // Invalid parameter values.
        for (ax, cx) in [(0x5307, 0x0004), (0x5308, 0x0002), (0x530f, 0x0002)] {
            assert_eq!(call(&mut p, ax, 0x0001, cx), None, "AX={ax:04x}");
            assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x0a, 1), "AX={ax:04x}");
        }
        // Ready / Standby / Suspend succeed without exiting.
        for cx in 0..=2 {
            assert_eq!(call(&mut p, 0x5307, 0x0001, cx), None);
            assert_eq!(p.cpu.eflags & 1, 0);
        }
        // Off exits cleanly with code 0 for both 0001h and FFFFh.
        for bx in [0x0001, 0xffff] {
            p.cpu.eflags |= 1;
            assert_eq!(call(&mut p, 0x5307, bx, 0x0003), Some(0));
            assert_eq!(p.cpu.eflags & 1, 0);
        }
    }

    #[test]
    fn non_booted_sessions_report_apm_absent() {
        let mut p = booted();
        p.booted = false;
        p.cpu.eflags = 0x202;
        assert_eq!(call(&mut p, 0x5300, 0, 0), None);
        assert_eq!(((p.cpu.regs[0] >> 8) & 0xff, p.cpu.eflags & 1), (0x86, 1));
    }
}

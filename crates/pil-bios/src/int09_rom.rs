//! Executable 16-bit ROM keyboard IRQ1 (`INT 09h`) handler.
//!
//! Real-mode Dine programs handle `INT 09h` at `F000:F01B` with host-supplied
//! BIOS words, while a booted virtual-8086 monitor that reflects IRQ1 to the
//! saved BIOS vector executes real instructions here (`IN AL, 60h`, `INT 15h`
//! `AH=4Fh`, BDA `0040h` ring and shift flags, `INT 1Bh` on Ctrl+Break, and
//! `OUT 20h, 20h` PIC EOI) so the monitor's I/O traps and virtualized keyboard
//! state work normally without bypassing privilege checks.

/// Exact byte length of the assembled handler and its translation tables.
pub const LEN: usize = 1449;

const UNSHIFTED: [u8; 58] = [
    0x00, 0x1b, b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'0', b'-', b'=',
    0x08, 0x09, b'q', b'w', b'e', b'r', b't', b'y', b'u', b'i', b'o', b'p', b'[', b']',
    0x0d, 0x00, b'a', b's', b'd', b'f', b'g', b'h', b'j', b'k', b'l', b';', b'\'', b'`',
    0x00, b'\\', b'z', b'x', b'c', b'v', b'b', b'n', b'm', b',', b'.', b'/', 0x00, b'*',
    0x00, b' ',
];

const SHIFTED: [u8; 58] = [
    0x00, 0x1b, b'!', b'@', b'#', b'$', b'%', b'^', b'&', b'*', b'(', b')', b'_', b'+',
    0x08, 0x00, b'Q', b'W', b'E', b'R', b'T', b'Y', b'U', b'I', b'O', b'P', b'{', b'}',
    0x0d, 0x00, b'A', b'S', b'D', b'F', b'G', b'H', b'J', b'K', b'L', b':', b'"', b'~',
    0x00, b'|', b'Z', b'X', b'C', b'V', b'B', b'N', b'M', b'<', b'>', b'?', 0x00, b'*',
    0x00, b' ',
];

const KEYPAD_ASCII: [u8; 13] = *b"789-456+1230.";

const CTRL_NAV_SCAN: [u8; 13] = [
    0x77, 0x8d, 0x84, 0x00, 0x73, 0x00, 0x74, 0x00, 0x75, 0x91, 0x76, 0x92, 0x93,
];

#[derive(Clone, Copy)]
enum FixupKind {
    Rel16,
    CsAddr,
}

struct Asm {
    base: u16,
    code: Vec<u8>,
    labels: Vec<Option<usize>>,
    fixups: Vec<(usize, usize, FixupKind)>,
}

impl Asm {
    fn new(base: u16) -> Self {
        Self {
            base,
            code: Vec::with_capacity(LEN),
            labels: Vec::new(),
            fixups: Vec::new(),
        }
    }
    fn label(&mut self) -> usize {
        let id = self.labels.len();
        self.labels.push(None);
        id
    }
    fn mark(&mut self, label: usize) {
        assert!(self.labels[label].is_none(), "duplicate label {label}");
        self.labels[label] = Some(self.code.len());
    }
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    fn emit_rel16(&mut self, opcode: u8, label: usize) {
        self.code.push(opcode);
        self.fixups.push((self.code.len(), label, FixupKind::Rel16));
        self.code.extend_from_slice(&[0, 0]);
    }
    fn jmp(&mut self, label: usize) {
        self.emit_rel16(0xe9, label);
    }
    fn call(&mut self, label: usize) {
        self.emit_rel16(0xe8, label);
    }
    /// Branch on condition using inverted 8-bit `J!cc +3` + `JMP rel16` so any
    /// target distance is valid in pure 8086 code.
    fn jcc(&mut self, opcode: u8, label: usize) {
        self.code.push(opcode ^ 0x01);
        self.code.push(3);
        self.jmp(label);
    }
    fn jz(&mut self, label: usize) { self.jcc(0x74, label); }
    fn jnz(&mut self, label: usize) { self.jcc(0x75, label); }
    fn jb(&mut self, label: usize) { self.jcc(0x72, label); }
    fn jnc(&mut self, label: usize) { self.jcc(0x73, label); }
    fn ja(&mut self, label: usize) { self.jcc(0x77, label); }
    fn mov_al_cs_bx(&mut self, table_label: usize) {
        self.emit(&[0x2e, 0x8a, 0x87]);
        self.fixups.push((self.code.len(), table_label, FixupKind::CsAddr));
        self.emit(&[0, 0]);
    }
    fn finish(mut self) -> Vec<u8> {
        for (at, label, kind) in self.fixups {
            let target = self.labels[label].expect("undefined label");
            let val = match kind {
                FixupKind::Rel16 => (target as i32 - (at as i32 + 2)) as u16,
                FixupKind::CsAddr => self.base.wrapping_add(target as u16),
            };
            let bytes = val.to_le_bytes();
            self.code[at] = bytes[0];
            self.code[at + 1] = bytes[1];
        }
        assert_eq!(self.code.len(), LEN, "update int09_rom::LEN to {}", self.code.len());
        self.code
    }
}

/// Assemble the `INT 09h` ROM handler relocated to `F000:base`.
pub fn build(base: u16) -> Vec<u8> {
    let mut a = Asm::new(base);

    let eoi = a.label();
    let restore_iret = a.label();
    let store_key = a.label();
    let enqueue_ax = a.label();
    let translate = a.label();
    let kp_ctrl_lookup = a.label();
    let tbl_unshifted = a.label();
    let tbl_shifted = a.label();
    let tbl_keypad = a.label();
    let tbl_ctrl_nav = a.label();

    // Save 16-bit registers modified by the handler.
    a.emit(&[0x50, 0x53, 0x51, 0x56, 0x1e]); // PUSH AX, BX, CX, SI, DS

    // Read scan code and invoke PC/AT keyboard intercept (INT 15h AH=4Fh).
    a.emit(&[0xe4, 0x60]); // IN AL, 60h
    a.emit(&[0xb4, 0x4f, 0xf9, 0xcd, 0x15]); // MOV AH,4Fh; STC; INT 15h
    a.jnc(eoi);

    // DS = 0040h (BDA).
    a.emit(&[0xbb, 0x40, 0x00, 0x8e, 0xdb]); // MOV BX,0040h; MOV DS,BX

    // Prefix bytes E0h / E1h set bit 1 / bit 0 of 0040:0096h.
    let not_e0 = a.label();
    a.emit(&[0x3c, 0xe0]); // CMP AL, 0E0h
    a.jnz(not_e0);
    a.emit(&[0x80, 0x0e, 0x96, 0x00, 0x02]); // OR BYTE [0096h], 02h
    a.jmp(eoi);
    a.mark(not_e0);

    let not_e1 = a.label();
    a.emit(&[0x3c, 0xe1]); // CMP AL, 0E1h
    a.jnz(not_e1);
    a.emit(&[0x80, 0x0e, 0x96, 0x00, 0x01]); // OR BYTE [0096h], 01h
    a.jmp(eoi);
    a.mark(not_e1);

    // BH = previous prefix bits (0096h), then clear prefix bits 0..1.
    a.emit(&[0x8a, 0x3e, 0x96, 0x00]); // MOV BH, [0096h]
    a.emit(&[0x80, 0x26, 0x96, 0x00, 0xfc]); // AND BYTE [0096h], 0FCh

    // BL = make scan code (AL & 7Fh); AL retains bit 7 release flag.
    a.emit(&[0x88, 0xc3, 0x80, 0xe3, 0x7f]); // MOV BL, AL; AND BL, 7Fh

    // Right Shift (36h / B6h). Ignore E0-prefixed fake shifts.
    let not_rshift = a.label();
    let rshift_rel = a.label();
    a.emit(&[0x80, 0xfb, 0x36]); // CMP BL, 36h
    a.jnz(not_rshift);
    a.emit(&[0xf6, 0xc7, 0x02]); // TEST BH, 02h
    a.jnz(eoi);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(rshift_rel);
    a.emit(&[0x80, 0x0e, 0x17, 0x00, 0x01]); // OR BYTE [0017h], 01h
    a.jmp(eoi);
    a.mark(rshift_rel);
    a.emit(&[0x80, 0x26, 0x17, 0x00, 0xfe]); // AND BYTE [0017h], 0FEh
    a.jmp(eoi);
    a.mark(not_rshift);

    // Left Shift (2Ah / AAh). Ignore E0-prefixed fake shifts.
    let not_lshift = a.label();
    let lshift_rel = a.label();
    a.emit(&[0x80, 0xfb, 0x2a]); // CMP BL, 2Ah
    a.jnz(not_lshift);
    a.emit(&[0xf6, 0xc7, 0x02]); // TEST BH, 02h
    a.jnz(eoi);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(lshift_rel);
    a.emit(&[0x80, 0x0e, 0x17, 0x00, 0x02]); // OR BYTE [0017h], 02h
    a.jmp(eoi);
    a.mark(lshift_rel);
    a.emit(&[0x80, 0x26, 0x17, 0x00, 0xfd]); // AND BYTE [0017h], 0FDh
    a.jmp(eoi);
    a.mark(not_lshift);

    // Ctrl (1Dh / 9Dh). Ignore E1h Pause prefix; update left (0018h:0) or right (0096h:2).
    let not_ctrl = a.label();
    let ctrl_rel = a.label();
    let ctrl_ext = a.label();
    let ctrl_ext_rel = a.label();
    let ctrl_recalc = a.label();
    let ctrl_set_agg = a.label();
    a.emit(&[0x80, 0xfb, 0x1d]); // CMP BL, 1Dh
    a.jnz(not_ctrl);
    a.emit(&[0xf6, 0xc7, 0x01]); // TEST BH, 01h
    a.jnz(eoi);
    a.emit(&[0xf6, 0xc7, 0x02]); // TEST BH, 02h
    a.jnz(ctrl_ext);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(ctrl_rel);
    a.emit(&[0x80, 0x0e, 0x18, 0x00, 0x01]); // OR BYTE [0018h], 01h
    a.jmp(ctrl_recalc);
    a.mark(ctrl_rel);
    a.emit(&[0x80, 0x26, 0x18, 0x00, 0xfe]); // AND BYTE [0018h], 0FEh
    a.jmp(ctrl_recalc);
    a.mark(ctrl_ext);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(ctrl_ext_rel);
    a.emit(&[0x80, 0x0e, 0x96, 0x00, 0x04]); // OR BYTE [0096h], 04h
    a.jmp(ctrl_recalc);
    a.mark(ctrl_ext_rel);
    a.emit(&[0x80, 0x26, 0x96, 0x00, 0xfb]); // AND BYTE [0096h], 0FBh
    a.mark(ctrl_recalc);
    a.emit(&[0x80, 0x26, 0x17, 0x00, 0xfb]); // AND BYTE [0017h], 0FBh
    a.emit(&[0xf6, 0x06, 0x18, 0x00, 0x01]); // TEST BYTE [0018h], 01h
    a.jnz(ctrl_set_agg);
    a.emit(&[0xf6, 0x06, 0x96, 0x00, 0x04]); // TEST BYTE [0096h], 04h
    a.jz(eoi);
    a.mark(ctrl_set_agg);
    a.emit(&[0x80, 0x0e, 0x17, 0x00, 0x04]); // OR BYTE [0017h], 04h
    a.jmp(eoi);
    a.mark(not_ctrl);

    // Alt (38h / B8h). Update left (0018h:1) or right (0096h:3).
    let not_alt = a.label();
    let alt_rel = a.label();
    let alt_ext = a.label();
    let alt_ext_rel = a.label();
    let alt_recalc = a.label();
    let alt_set_agg = a.label();
    a.emit(&[0x80, 0xfb, 0x38]); // CMP BL, 38h
    a.jnz(not_alt);
    a.emit(&[0xf6, 0xc7, 0x02]); // TEST BH, 02h
    a.jnz(alt_ext);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(alt_rel);
    a.emit(&[0x80, 0x0e, 0x18, 0x00, 0x02]); // OR BYTE [0018h], 02h
    a.jmp(alt_recalc);
    a.mark(alt_rel);
    a.emit(&[0x80, 0x26, 0x18, 0x00, 0xfd]); // AND BYTE [0018h], 0FDh
    a.jmp(alt_recalc);
    a.mark(alt_ext);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(alt_ext_rel);
    a.emit(&[0x80, 0x0e, 0x96, 0x00, 0x08]); // OR BYTE [0096h], 08h
    a.jmp(alt_recalc);
    a.mark(alt_ext_rel);
    a.emit(&[0x80, 0x26, 0x96, 0x00, 0xf7]); // AND BYTE [0096h], 0F7h
    a.mark(alt_recalc);
    a.emit(&[0x80, 0x26, 0x17, 0x00, 0xf7]); // AND BYTE [0017h], 0F7h
    a.emit(&[0xf6, 0x06, 0x18, 0x00, 0x02]); // TEST BYTE [0018h], 02h
    a.jnz(alt_set_agg);
    a.emit(&[0xf6, 0x06, 0x96, 0x00, 0x08]); // TEST BYTE [0096h], 08h
    a.jz(eoi);
    a.mark(alt_set_agg);
    a.emit(&[0x80, 0x0e, 0x17, 0x00, 0x08]); // OR BYTE [0017h], 08h
    a.jmp(eoi);
    a.mark(not_alt);

    // Caps Lock (3Ah / BAh).
    let not_caps = a.label();
    let caps_rel = a.label();
    a.emit(&[0x80, 0xfb, 0x3a]); // CMP BL, 3Ah
    a.jnz(not_caps);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(caps_rel);
    a.emit(&[0xf6, 0x06, 0x18, 0x00, 0x40]); // TEST BYTE [0018h], 40h
    a.jnz(eoi);
    a.emit(&[0x80, 0x0e, 0x18, 0x00, 0x40]); // OR BYTE [0018h], 40h
    a.emit(&[0x80, 0x36, 0x17, 0x00, 0x40]); // XOR BYTE [0017h], 40h
    a.jmp(eoi);
    a.mark(caps_rel);
    a.emit(&[0x80, 0x26, 0x18, 0x00, 0xbf]); // AND BYTE [0018h], 0BFh
    a.jmp(eoi);
    a.mark(not_caps);

    // Num Lock (45h / C5h).
    let not_num = a.label();
    let num_rel = a.label();
    a.emit(&[0x80, 0xfb, 0x45]); // CMP BL, 45h
    a.jnz(not_num);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(num_rel);
    a.emit(&[0xf6, 0x06, 0x18, 0x00, 0x20]); // TEST BYTE [0018h], 20h
    a.jnz(eoi);
    a.emit(&[0x80, 0x0e, 0x18, 0x00, 0x20]); // OR BYTE [0018h], 20h
    a.emit(&[0x80, 0x36, 0x17, 0x00, 0x20]); // XOR BYTE [0017h], 20h
    a.jmp(eoi);
    a.mark(num_rel);
    a.emit(&[0x80, 0x26, 0x18, 0x00, 0xdf]); // AND BYTE [0018h], 0DFh
    a.jmp(eoi);
    a.mark(not_num);

    // Scroll Lock / Ctrl+Break (46h / C6h).
    let not_scroll = a.label();
    let scroll_rel = a.label();
    let scroll_norm = a.label();
    a.emit(&[0x80, 0xfb, 0x46]); // CMP BL, 46h
    a.jnz(not_scroll);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(scroll_rel);
    a.emit(&[0xf6, 0x06, 0x17, 0x00, 0x04]); // TEST BYTE [0017h], 04h
    a.jz(scroll_norm);
    // Ctrl+Break: set 0040:0071h bit 7, flush ring, enqueue 0000h, EOI, INT 1Bh.
    a.emit(&[0x80, 0x0e, 0x71, 0x00, 0x80]); // OR BYTE [0071h], 80h
    a.emit(&[0xa1, 0x1a, 0x00, 0xa3, 0x1c, 0x00]); // MOV AX,[001Ah]; MOV [001Ch],AX
    a.emit(&[0x31, 0xc0]); // XOR AX, AX
    a.call(enqueue_ax);
    a.emit(&[0xb0, 0x20, 0xe6, 0x20]); // MOV AL, 20h; OUT 20h, AL
    a.emit(&[0xcd, 0x1b]); // INT 1Bh
    a.jmp(restore_iret);
    a.mark(scroll_norm);
    a.emit(&[0xf6, 0x06, 0x18, 0x00, 0x10]); // TEST BYTE [0018h], 10h
    a.jnz(eoi);
    a.emit(&[0x80, 0x0e, 0x18, 0x00, 0x10]); // OR BYTE [0018h], 10h
    a.emit(&[0x80, 0x36, 0x17, 0x00, 0x10]); // XOR BYTE [0017h], 10h
    a.jmp(eoi);
    a.mark(scroll_rel);
    a.emit(&[0x80, 0x26, 0x18, 0x00, 0xef]); // AND BYTE [0018h], 0EFh
    a.jmp(eoi);
    a.mark(not_scroll);

    // Insert (52h / D2h). Updates toggle bit on first make, then translates as key.
    let not_ins = a.label();
    let ins_rel = a.label();
    a.emit(&[0x80, 0xfb, 0x52]); // CMP BL, 52h
    a.jnz(not_ins);
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(ins_rel);
    a.emit(&[0xf6, 0x06, 0x18, 0x00, 0x80]); // TEST BYTE [0018h], 80h
    a.jnz(translate);
    a.emit(&[0x80, 0x0e, 0x18, 0x00, 0x80]); // OR BYTE [0018h], 80h
    a.emit(&[0x80, 0x36, 0x17, 0x00, 0x80]); // XOR BYTE [0017h], 80h
    a.jmp(translate);
    a.mark(ins_rel);
    a.emit(&[0x80, 0x26, 0x18, 0x00, 0x7f]); // AND BYTE [0018h], 7Fh
    a.jmp(eoi);
    a.mark(not_ins);

    // Ignore any other break code (AL & 80h != 0) or invalid 00h / >58h.
    a.emit(&[0xa8, 0x80]); // TEST AL, 80h
    a.jnz(eoi);
    a.mark(translate);
    a.emit(&[0x84, 0xc0]); // TEST AL, AL
    a.jz(eoi);
    a.emit(&[0x3c, 0x58]); // CMP AL, 58h
    a.ja(eoi);

    // CL = [0017h], BH = prefix flags, BL = AL = scan code.
    a.emit(&[0x8a, 0x0e, 0x17, 0x00]); // MOV CL, [0017h]

    // Case A: E0h-prefixed keys.
    let not_e0_handler = a.label();
    a.emit(&[0xf6, 0xc7, 0x02]); // TEST BH, 02h
    a.jz(not_e0_handler);
    let e0_not_1c = a.label();
    a.emit(&[0x3c, 0x1c]); // CMP AL, 1Ch (Keypad Enter)
    a.jnz(e0_not_1c);
    a.emit(&[0xb8, 0x0d, 0xe0]); // MOV AX, E00Dh
    a.emit(&[0xf6, 0xc1, 0x04]); // TEST CL, 04h (Ctrl)
    a.jz(store_key);
    a.emit(&[0xb0, 0x0a]); // MOV AL, 0Ah
    a.jmp(store_key);
    a.mark(e0_not_1c);

    let e0_not_35 = a.label();
    a.emit(&[0x3c, 0x35]); // CMP AL, 35h (Keypad '/')
    a.jnz(e0_not_35);
    a.emit(&[0xb8, 0x2f, 0xe0]); // MOV AX, E02Fh
    a.jmp(store_key);
    a.mark(e0_not_35);

    a.emit(&[0x3c, 0x47]); // CMP AL, 47h
    a.jb(eoi);
    a.emit(&[0x3c, 0x53]); // CMP AL, 53h
    a.ja(eoi);
    a.emit(&[0x30, 0xff]); // XOR BH, BH (BX = scan)
    a.emit(&[0xf6, 0xc1, 0x04]); // TEST CL, 04h (Ctrl)
    a.jnz(kp_ctrl_lookup);
    a.emit(&[0x88, 0xc4, 0x30, 0xc0]); // MOV AH, AL; XOR AL, AL
    a.jmp(store_key);

    // Case B: Non-E0h keys. Zero BH so BX = scan code (0001h..0058h).
    a.mark(not_e0_handler);
    a.emit(&[0x30, 0xff]); // XOR BH, BH

    // Function keys F1..F10 (3Bh..44h).
    let not_fn_low = a.label();
    let fn_done = a.label();
    let fn_low_ctrl = a.label();
    let fn_low_shift = a.label();
    a.emit(&[0x3c, 0x3b]); // CMP AL, 3Bh
    a.jb(not_fn_low);
    a.emit(&[0x3c, 0x44]); // CMP AL, 44h
    a.ja(not_fn_low);
    a.emit(&[0xf6, 0xc1, 0x08]); // TEST CL, 08h (Alt)
    a.jz(fn_low_ctrl);
    a.emit(&[0x04, 0x2d]); // ADD AL, 2Dh -> 68h..71h
    a.jmp(fn_done);
    a.mark(fn_low_ctrl);
    a.emit(&[0xf6, 0xc1, 0x04]); // TEST CL, 04h (Ctrl)
    a.jz(fn_low_shift);
    a.emit(&[0x04, 0x23]); // ADD AL, 23h -> 5Eh..67h
    a.jmp(fn_done);
    a.mark(fn_low_shift);
    a.emit(&[0xf6, 0xc1, 0x03]); // TEST CL, 03h (Shift)
    a.jz(fn_done);
    a.emit(&[0x04, 0x19]); // ADD AL, 19h -> 54h..5Dh
    a.mark(fn_done);
    a.emit(&[0x88, 0xc4, 0x30, 0xc0]); // MOV AH, AL; XOR AL, AL
    a.jmp(store_key);
    a.mark(not_fn_low);

    // Function keys F11..F12 (57h..58h).
    let not_fn_high = a.label();
    let fn_hi_ctrl = a.label();
    let fn_hi_shift = a.label();
    a.emit(&[0x3c, 0x57]); // CMP AL, 57h
    a.jb(not_fn_high);
    a.emit(&[0x04, 0x2e]); // ADD AL, 2Eh -> 85h..86h
    a.emit(&[0xf6, 0xc1, 0x08]); // TEST CL, 08h (Alt)
    a.jz(fn_hi_ctrl);
    a.emit(&[0x04, 0x06]); // ADD AL, 06h -> 8Bh..8Ch
    a.jmp(fn_done);
    a.mark(fn_hi_ctrl);
    a.emit(&[0xf6, 0xc1, 0x04]); // TEST CL, 04h (Ctrl)
    a.jz(fn_hi_shift);
    a.emit(&[0x04, 0x04]); // ADD AL, 04h -> 89h..8Ah
    a.jmp(fn_done);
    a.mark(fn_hi_shift);
    a.emit(&[0xf6, 0xc1, 0x03]); // TEST CL, 03h (Shift)
    a.jz(fn_done);
    a.emit(&[0x04, 0x02]); // ADD AL, 02h -> 87h..88h
    a.jmp(fn_done);
    a.mark(not_fn_high);

    // Non-E0h keypad (47h..53h).
    let not_keypad = a.label();
    a.emit(&[0x3c, 0x47]); // CMP AL, 47h
    a.jb(not_keypad);
    a.emit(&[0x3c, 0x53]); // CMP AL, 53h
    a.ja(not_keypad);
    let kp_not_4a = a.label();
    a.emit(&[0x3c, 0x4a]); // CMP AL, 4Ah ('-')
    a.jnz(kp_not_4a);
    a.emit(&[0xb8, 0x2d, 0x4a]); // MOV AX, 4A2Dh
    a.jmp(store_key);
    a.mark(kp_not_4a);
    let kp_not_4e = a.label();
    a.emit(&[0x3c, 0x4e]); // CMP AL, 4Eh ('+')
    a.jnz(kp_not_4e);
    a.emit(&[0xb8, 0x2b, 0x4e]); // MOV AX, 4E2Bh
    a.jmp(store_key);
    a.mark(kp_not_4e);

    let kp_not_ctrl = a.label();
    a.emit(&[0xf6, 0xc1, 0x04]); // TEST CL, 04h (Ctrl)
    a.jz(kp_not_ctrl);
    a.mark(kp_ctrl_lookup);
    a.emit(&[0x83, 0xeb, 0x47]); // SUB BX, 0047h
    a.mov_al_cs_bx(tbl_ctrl_nav);
    a.emit(&[0x84, 0xc0]); // TEST AL, AL
    a.jz(eoi);
    a.emit(&[0x88, 0xc4, 0x30, 0xc0]); // MOV AH, AL; XOR AL, AL
    a.jmp(store_key);

    a.mark(kp_not_ctrl);
    a.emit(&[0xf6, 0xc1, 0x08]); // TEST CL, 08h (Alt)
    a.jnz(eoi);
    let kp_no_shift = a.label();
    let kp_cursor = a.label();
    a.emit(&[0x88, 0xcc, 0x80, 0xe4, 0x20]); // MOV AH, CL; AND AH, 20h (NumLock)
    a.emit(&[0xf6, 0xc1, 0x03]); // TEST CL, 03h (Shift)
    a.jz(kp_no_shift);
    a.emit(&[0x80, 0xf4, 0x20]); // XOR AH, 20h
    a.mark(kp_no_shift);
    a.emit(&[0xf6, 0xc4, 0x20]); // TEST AH, 20h
    a.jz(kp_cursor);
    a.emit(&[0x88, 0xc5, 0x83, 0xeb, 0x47]); // MOV CH, AL; SUB BX, 0047h
    a.mov_al_cs_bx(tbl_keypad);
    a.emit(&[0x88, 0xec]); // MOV AH, CH
    a.jmp(store_key);
    a.mark(kp_cursor);
    a.emit(&[0x88, 0xc4, 0x30, 0xc0]); // MOV AH, AL; XOR AL, AL
    a.jmp(store_key);
    a.mark(not_keypad);

    // 102-key '\' / '|' key (56h).
    let not_56 = a.label();
    a.emit(&[0x3c, 0x56]); // CMP AL, 56h
    a.jnz(not_56);
    a.emit(&[0xf6, 0xc1, 0x0c]); // TEST CL, 0Ch (Ctrl|Alt)
    a.jnz(eoi);
    a.emit(&[0xb8, 0x5c, 0x56]); // MOV AX, 565Ch
    a.emit(&[0xf6, 0xc1, 0x03]); // TEST CL, 03h (Shift)
    a.jz(store_key);
    a.emit(&[0xb0, 0x7c]); // MOV AL, '|'
    a.jmp(store_key);
    a.mark(not_56);

    // Main keys (01h..39h).
    a.emit(&[0x3c, 0x39]); // CMP AL, 39h
    a.ja(eoi);

    // Alt + main key.
    let main_not_alt = a.label();
    let alt_letter = a.label();
    a.emit(&[0xf6, 0xc1, 0x08]); // TEST CL, 08h
    a.jz(main_not_alt);
    a.emit(&[0x3c, 0x02]); // CMP AL, 02h
    a.jb(eoi);
    a.emit(&[0x3c, 0x0d]); // CMP AL, 0Dh
    a.ja(alt_letter);
    a.emit(&[0x04, 0x76, 0x88, 0xc4, 0x30, 0xc0]); // ADD AL,76h; MOV AH,AL; XOR AL,AL
    a.jmp(store_key);
    a.mark(alt_letter);
    a.mov_al_cs_bx(tbl_unshifted);
    a.emit(&[0x3c, b'a']);
    a.jb(eoi);
    a.emit(&[0x3c, b'z']);
    a.ja(eoi);
    a.emit(&[0x88, 0xdc, 0x30, 0xc0]); // MOV AH, BL; XOR AL, AL
    a.jmp(store_key);
    a.mark(main_not_alt);

    // Ctrl + main key.
    let main_not_ctrl = a.label();
    let ctrl_special = a.label();
    a.emit(&[0xf6, 0xc1, 0x04]); // TEST CL, 04h
    a.jz(main_not_ctrl);
    a.mov_al_cs_bx(tbl_unshifted);
    a.emit(&[0x3c, b'a']);
    a.jb(ctrl_special);
    a.emit(&[0x3c, b'z']);
    a.ja(ctrl_special);
    a.emit(&[0x2c, 0x60, 0x88, 0xdc]); // SUB AL, 60h; MOV AH, BL
    a.jmp(store_key);
    a.mark(ctrl_special);
    for &(scan, ascii) in &[
        (0x1cu8, 0x0au8),
        (0x0e, 0x7f),
        (0x1a, 0x1b),
        (0x2b, 0x1c),
        (0x1b, 0x1d),
        (0x07, 0x1e),
        (0x0c, 0x1f),
        (0x03, 0x00),
        (0x39, 0x20),
    ] {
        let next = a.label();
        a.emit(&[0x80, 0xfb, scan]); // CMP BL, scan
        a.jnz(next);
        a.emit(&[0xb8, ascii, scan]); // MOV AX, (scan<<8)|ascii
        a.jmp(store_key);
        a.mark(next);
    }
    a.jmp(eoi);
    a.mark(main_not_ctrl);

    // Normal / Shift / CapsLock.
    let main_unshifted = a.label();
    let main_got_ascii = a.label();
    a.emit(&[0xf6, 0xc1, 0x03]); // TEST CL, 03h (Shift)
    a.jz(main_unshifted);
    let not_shift_tab = a.label();
    a.emit(&[0x3c, 0x0f]); // CMP AL, 0Fh (Shift+Tab)
    a.jnz(not_shift_tab);
    a.emit(&[0xb8, 0x00, 0x0f]); // MOV AX, 0F00h
    a.jmp(store_key);
    a.mark(not_shift_tab);
    a.mov_al_cs_bx(tbl_shifted);
    a.jmp(main_got_ascii);
    a.mark(main_unshifted);
    a.mov_al_cs_bx(tbl_unshifted);
    a.mark(main_got_ascii);
    a.emit(&[0x84, 0xc0]); // TEST AL, AL
    a.jz(eoi);

    // Apply Caps Lock (bit 6 of CL) to ASCII letters.
    let caps_done = a.label();
    let caps_upper = a.label();
    a.emit(&[0xf6, 0xc1, 0x40]); // TEST CL, 40h
    a.jz(caps_done);
    a.emit(&[0x3c, b'a']);
    a.jb(caps_upper);
    a.emit(&[0x3c, b'z']);
    a.ja(caps_done);
    a.emit(&[0x2c, 0x20]); // SUB AL, 20h
    a.jmp(caps_done);
    a.mark(caps_upper);
    a.emit(&[0x3c, b'A']);
    a.jb(caps_done);
    a.emit(&[0x3c, b'Z']);
    a.ja(caps_done);
    a.emit(&[0x04, 0x20]); // ADD AL, 20h
    a.mark(caps_done);
    a.emit(&[0x88, 0xdc]); // MOV AH, BL

    a.mark(store_key);
    a.call(enqueue_ax);

    a.mark(eoi);
    a.emit(&[0xb0, 0x20, 0xe6, 0x20]); // MOV AL, 20h; OUT 20h, AL
    a.mark(restore_iret);
    a.emit(&[0x1f, 0x5e, 0x59, 0x5b, 0x58, 0xcf]); // POP DS, SI, CX, BX, AX; IRET

    // Subroutine: enqueue AX into 0040h ring (0080h..0082h, default 001Eh..003Eh).
    let enq_default = a.label();
    let enq_bounds_ok = a.label();
    let enq_wrap_ok = a.label();
    let enq_full = a.label();
    a.mark(enqueue_ax);
    a.emit(&[0x8b, 0x0e, 0x80, 0x00]); // MOV CX, [0080h]
    a.emit(&[0x8b, 0x36, 0x82, 0x00]); // MOV SI, [0082h]
    a.emit(&[0x85, 0xc9]); // TEST CX, CX
    a.jz(enq_default);
    a.emit(&[0x39, 0xce]); // CMP SI, CX
    a.ja(enq_bounds_ok);
    a.mark(enq_default);
    a.emit(&[0xb9, 0x1e, 0x00, 0xbe, 0x3e, 0x00]); // MOV CX, 001Eh; MOV SI, 003Eh
    a.mark(enq_bounds_ok);
    a.emit(&[0x8b, 0x1e, 0x1c, 0x00]); // MOV BX, [001Ch]
    a.emit(&[0x83, 0xc3, 0x02]); // ADD BX, 2
    a.emit(&[0x39, 0xf3]); // CMP BX, SI
    a.jb(enq_wrap_ok);
    a.emit(&[0x89, 0xcb]); // MOV BX, CX
    a.mark(enq_wrap_ok);
    a.emit(&[0x3b, 0x1e, 0x1a, 0x00]); // CMP BX, [001Ah]
    a.jz(enq_full);
    a.emit(&[0x8b, 0x36, 0x1c, 0x00]); // MOV SI, [001Ch]
    a.emit(&[0x89, 0x04]); // MOV [SI], AX
    a.emit(&[0x89, 0x1e, 0x1c, 0x00]); // MOV [001Ch], BX
    a.mark(enq_full);
    a.emit(&[0xc3]); // RET

    a.mark(tbl_unshifted);
    a.emit(&UNSHIFTED);
    a.mark(tbl_shifted);
    a.emit(&SHIFTED);
    a.mark(tbl_keypad);
    a.emit(&KEYPAD_ASCII);
    a.mark(tbl_ctrl_nav);
    a.emit(&CTRL_NAV_SCAN);

    a.finish()
}

//! Executable 16-bit ROM video (`INT 10h`) handler.
//!
//! Real-mode Dine programs handle `INT 10h` through firmware dispatch at
//! `C000:6000` or the legacy `F000:F030`. A booted protected/virtual-8086 monitor that chains to the
//! saved BIOS `INT 10h` vector executes real 16-bit instructions here for
//! standard mode sets (`AH=00h`), cursor shape (`AH=01h`), cursor position
//! (`AH=02h`), active text page selection (`AH=05h`) and text-mode teletype
//! output (`AH=0Eh`) using byte `OUT` instructions and BDA/VRAM accesses, so a
//! monitor's VGA I/O port traps and page mappings work without altering the
//! physical display hardware. Other `INT 10h` functions (`AH=03h`, `06h..=1Ah`,
//! `4Fh` VBE, graphics/BEL/TAB teletype, etc.) jump to the firmware callback
//! stub in `vectors.rs`.

use pil_pc::vga;

/// Offset in segment `F000h` of the executable `INT 10h` ROM entry (`F000:D000`,
/// linear `0xFD000..0xFDFFF`, strictly below the `0xFE000` BIOS banner).
pub const GUEST_OFFSET: u16 = 0xd000;
const MAX_LEN: usize = 0x1000;

#[derive(Clone, Copy)]
enum FixupKind {
    Rel16,
    CsAddr,
    AbsRel16(u16),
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
            code: Vec::with_capacity(2048),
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
    fn jmp_abs(&mut self, target_offset: u16) {
        self.code.push(0xe9);
        self.fixups.push((self.code.len(), 0, FixupKind::AbsRel16(target_offset)));
        self.code.extend_from_slice(&[0, 0]);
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
    fn jbe(&mut self, label: usize) { self.jcc(0x76, label); }
    fn ja(&mut self, label: usize) { self.jcc(0x77, label); }
    fn jnb(&mut self, label: usize) { self.jcc(0x73, label); }
    fn mov_si_cs_label(&mut self, table_label: usize) {
        self.code.push(0xbe); // MOV SI, imm16
        self.fixups.push((self.code.len(), table_label, FixupKind::CsAddr));
        self.emit(&[0, 0]);
    }
    fn finish(mut self) -> Vec<u8> {
        for (at, label, kind) in self.fixups {
            let val = match kind {
                FixupKind::Rel16 => {
                    let target = self.labels[label].expect("undefined label");
                    (target as isize - (at as isize + 2)) as u16
                }
                FixupKind::CsAddr => {
                    let target = self.labels[label].expect("undefined label");
                    self.base.wrapping_add(target as u16)
                }
                FixupKind::AbsRel16(target_offset) => {
                    target_offset.wrapping_sub(self.base.wrapping_add(at as u16 + 2))
                }
            };
            self.code[at..at + 2].copy_from_slice(&val.to_le_bytes());
        }
        assert!(self.code.len() <= MAX_LEN, "int10_rom exceeds 4 KiB window: {}", self.code.len());
        self.code
    }
}

/// Assemble the 16-bit `INT 10h` ROM handler placed at `CS:base`, forwarding
/// unhandled functions to `CS:callback_offset`.
pub fn build(base: u16, callback_offset: u16) -> Vec<u8> {
    let mut a = Asm::new(base);
    let fn_set_mode = a.label();
    let fn_cursor_shape = a.label();
    let fn_cursor_pos = a.label();
    let fn_select_page = a.label();
    let fn_teletype = a.label();
    let forward = a.label();

    // Entry dispatch by AH, preserving caller flags when forwarding.
    a.emit(&[0x9c]);             // PUSHF
    a.emit(&[0x80, 0xfc, 0x00]); // CMP AH, 00h
    a.jz(fn_set_mode);
    a.emit(&[0x80, 0xfc, 0x01]); // CMP AH, 01h
    a.jz(fn_cursor_shape);
    a.emit(&[0x80, 0xfc, 0x02]); // CMP AH, 02h
    a.jz(fn_cursor_pos);
    a.emit(&[0x80, 0xfc, 0x05]); // CMP AH, 05h
    a.jz(fn_select_page);
    a.emit(&[0x80, 0xfc, 0x0e]); // CMP AH, 0Eh
    a.jz(fn_teletype);
    a.mark(forward);
    a.emit(&[0x9d]); // POPF
    a.jmp_abs(callback_offset);

    // ---------------------------------------------------------------------
    // AH = 01h: Set text-mode cursor shape (CX = start/end)
    // ---------------------------------------------------------------------
    a.mark(fn_cursor_shape);
    let cs_out = a.label();
    let cs_scale = a.label();
    let cs_start_scale = a.label();
    let cs_end_check = a.label();
    let cs_end_not7 = a.label();
    let cs_end_scale = a.label();
    a.emit(&[
        0x9d,                         // POPF
        0x50, 0x53, 0x51, 0x52, 0x1e, // PUSH AX, BX, CX, DX, DS
        0xb8, 0x40, 0x00, 0x8e, 0xd8, // MOV AX, 0040h; MOV DS, AX
        0x89, 0x0e, 0x60, 0x00,       // MOV [0060h], CX
        0xf6, 0x06, 0x87, 0x00, 0x01, // TEST BYTE [0087h], 01h (cursor emulation disabled?)
    ]);
    a.jnz(cs_out);
    a.emit(&[0x83, 0x3e, 0x85, 0x00, 0x08]); // CMP WORD [0085h], 8
    a.jbe(cs_out);
    a.emit(&[0x83, 0x3e, 0x85, 0x00, 0x20]); // CMP WORD [0085h], 32
    a.ja(cs_out);
    a.emit(&[
        0x8a, 0x1e, 0x85, 0x00, // MOV BL, [0085h] (cell height)
        0xf6, 0xc5, 0x60,       // TEST CH, 60h (hidden/blink)
    ]);
    a.jnz(cs_out);
    a.emit(&[
        0x89, 0xc8,       // MOV AX, CX
        0x25, 0x1f, 0x1f, // AND AX, 1F1Fh
        0x80, 0xfc, 0x07, // CMP AH, 7
    ]);
    a.ja(cs_out);
    a.emit(&[0x3c, 0x07]); // CMP AL, 7
    a.ja(cs_out);
    a.emit(&[0x38, 0xc4]); // CMP AH, AL (start > end)
    a.ja(cs_out);
    a.emit(&[0x3d, 0x07, 0x06]); // CMP AX, 0607h
    a.jnz(cs_scale);
    a.emit(&[
        0x88, 0xdd, 0x80, 0xed, 0x03, // MOV CH, BL; SUB CH, 3
        0x88, 0xd9, 0x80, 0xe9, 0x02, // MOV CL, BL; SUB CL, 2
    ]);
    a.jmp(cs_out);

    a.mark(cs_scale);
    a.emit(&[
        0x88, 0xc7, // MOV BH, AL (orig_end)
        0x84, 0xe4, // TEST AH, AH
    ]);
    a.jnz(cs_start_scale);
    a.emit(&[0x30, 0xed]); // XOR CH, CH
    a.jmp(cs_end_check);
    a.mark(cs_start_scale);
    a.emit(&[
        0x88, 0xe0, // MOV AL, AH
        0xf6, 0xe3, // MUL BL
        0xd1, 0xe8, // SHR AX, 1
        0xd1, 0xe8, // SHR AX, 1
        0xd1, 0xe8, // SHR AX, 1
        0x88, 0xc5, // MOV CH, AL
    ]);
    a.mark(cs_end_check);
    a.emit(&[0x80, 0xff, 0x07]); // CMP BH, 7
    a.jnz(cs_end_not7);
    a.emit(&[0x88, 0xd9, 0x80, 0xe9, 0x02]); // MOV CL, BL; SUB CL, 2
    a.jmp(cs_out);
    a.mark(cs_end_not7);
    a.emit(&[0x84, 0xff]); // TEST BH, BH
    a.jnz(cs_end_scale);
    a.emit(&[0x30, 0xc9]); // XOR CL, CL
    a.jmp(cs_out);
    a.mark(cs_end_scale);
    a.emit(&[
        0x88, 0xf8, // MOV AL, BH
        0xf6, 0xe3, // MUL BL
        0xd1, 0xe8, // SHR AX, 1
        0xd1, 0xe8, // SHR AX, 1
        0xd1, 0xe8, // SHR AX, 1
        0x88, 0xc1, // MOV CL, AL
    ]);
    a.mark(cs_out);
    a.emit(&[
        0x8b, 0x16, 0x63, 0x00,             // MOV DX, [0063h]
        0xb0, 0x0a, 0xee, 0x42,             // MOV AL, 0Ah; OUT DX, AL; INC DX
        0x88, 0xe8, 0xee, 0x4a,             // MOV AL, CH; OUT DX, AL; DEC DX
        0xb0, 0x0b, 0xee, 0x42,             // MOV AL, 0Bh; OUT DX, AL; INC DX
        0x88, 0xc8, 0xee,                   // MOV AL, CL; OUT DX, AL
        0x1f, 0x5a, 0x59, 0x5b, 0x58, 0xcf, // POP DS, DX, CX, BX, AX; IRET
    ]);

    // ---------------------------------------------------------------------
    // AH = 02h: Set cursor position (BH = page, DH = row, DL = col)
    // ---------------------------------------------------------------------
    a.mark(fn_cursor_pos);
    a.emit(&[0x80, 0xff, 0x08]); // CMP BH, 8
    a.jnb(forward);
    let done_02 = a.label();
    a.emit(&[
        0x9d,                         // POPF
        0x50, 0x53, 0x51, 0x52, 0x1e, // PUSH AX, BX, CX, DX, DS
        0xb8, 0x40, 0x00, 0x8e, 0xd8, // MOV AX, 0040h; MOV DS, AX
        0x89, 0xd9,                   // MOV CX, BX (CH = page)
        0x31, 0xc0, 0x88, 0xf8,       // XOR AX, AX; MOV AL, BH
        0x00, 0xc0, 0x05, 0x50, 0x00, // ADD AL, AL; ADD AX, 0050h
        0x89, 0xc3, 0x89, 0x17,       // MOV BX, AX; MOV [BX], DX
        0x3a, 0x2e, 0x62, 0x00,       // CMP CH, [0062h]
    ]);
    a.jnz(done_02);
    a.emit(&[
        0x88, 0xd1,                   // MOV CL, DL (col)
        0x88, 0xf0,                   // MOV AL, DH (row)
        0xf6, 0x26, 0x4a, 0x00,       // MUL BYTE [004Ah]
        0x30, 0xed, 0x01, 0xc8,       // XOR CH, CH; ADD AX, CX
        0x8b, 0x0e, 0x4e, 0x00,       // MOV CX, [004Eh]
        0xd1, 0xe9, 0x01, 0xc8,       // SHR CX, 1; ADD AX, CX
        0x89, 0xc3,                   // MOV BX, AX
        0x8b, 0x16, 0x63, 0x00,       // MOV DX, [0063h]
        0xb0, 0x0e, 0xee, 0x42,       // MOV AL, 0Eh; OUT DX, AL; INC DX
        0x88, 0xf8, 0xee, 0x4a,       // MOV AL, BH; OUT DX, AL; DEC DX
        0xb0, 0x0f, 0xee, 0x42,       // MOV AL, 0Fh; OUT DX, AL; INC DX
        0x88, 0xd8, 0xee,             // MOV AL, BL; OUT DX, AL
    ]);
    a.mark(done_02);
    a.emit(&[0x1f, 0x5a, 0x59, 0x5b, 0x58, 0xcf]); // POP DS, DX, CX, BX, AX; IRET

    // ---------------------------------------------------------------------
    // AH = 05h: Select active display page (AL = page, text modes only)
    // ---------------------------------------------------------------------
    a.mark(fn_select_page);
    let page_text_ok = a.label();
    let page_not_text = a.label();
    a.emit(&[0x3c, 0x08]); // CMP AL, 8
    a.jnb(forward);
    a.emit(&[
        0x50, 0x1e,                   // PUSH AX; PUSH DS
        0xb8, 0x40, 0x00, 0x8e, 0xd8, // MOV AX, 0040h; MOV DS, AX
        0xa0, 0x49, 0x00,             // MOV AL, [0049h]
        0x3c, 0x03,                   // CMP AL, 3
    ]);
    a.jbe(page_text_ok);
    a.emit(&[0x3c, 0x07]); // CMP AL, 7
    a.jz(page_text_ok);
    a.mark(page_not_text);
    a.emit(&[0x1f, 0x58]); // POP DS; POP AX
    a.jmp(forward);

    a.mark(page_text_ok);
    a.emit(&[
        0x1f, 0x58, 0x9d,                   // POP DS; POP AX; POPF
        0x50, 0x53, 0x51, 0x52, 0x56, 0x1e, // PUSH AX, BX, CX, DX, SI, DS
        0xbb, 0x40, 0x00, 0x8e, 0xdb,       // MOV BX, 0040h; MOV DS, BX
        0xa2, 0x62, 0x00,                   // MOV [0062h], AL
        0x30, 0xe4,                         // XOR AH, AH
        0xf7, 0x26, 0x4c, 0x00,             // MUL WORD [004Ch]
        0xa3, 0x4e, 0x00,                   // MOV [004Eh], AX
        0xd1, 0xe8, 0x89, 0xc3,             // SHR AX, 1; MOV BX, AX
        0x8b, 0x16, 0x63, 0x00,             // MOV DX, [0063h]
        0xb0, 0x0c, 0xee, 0x42,             // MOV AL, 0Ch; OUT DX, AL; INC DX
        0x88, 0xf8, 0xee, 0x4a,             // MOV AL, BH; OUT DX, AL; DEC DX
        0xb0, 0x0d, 0xee, 0x42,             // MOV AL, 0Dh; OUT DX, AL; INC DX
        0x88, 0xd8, 0xee, 0x4a,             // MOV AL, BL; OUT DX, AL; DEC DX
        0x30, 0xe4, 0xa0, 0x62, 0x00,       // XOR AH, AH; MOV AL, [0062h]
        0x01, 0xc0, 0x89, 0xc6,             // ADD AX, AX; MOV SI, AX
        0x8b, 0x84, 0x50, 0x00,             // MOV AX, [SI+0050h]
        0x88, 0xc1, 0x88, 0xe0,             // MOV CL, AL; MOV AL, AH
        0xf6, 0x26, 0x4a, 0x00,             // MUL BYTE [004Ah]
        0x30, 0xed, 0x01, 0xc8, 0x01, 0xd8, // XOR CH, CH; ADD AX, CX; ADD AX, BX
        0x89, 0xc1,                         // MOV CX, AX
        0xb0, 0x0e, 0xee, 0x42,             // MOV AL, 0Eh; OUT DX, AL; INC DX
        0x88, 0xe8, 0xee, 0x4a,             // MOV AL, CH; OUT DX, AL; DEC DX
        0xb0, 0x0f, 0xee, 0x42,             // MOV AL, 0Fh; OUT DX, AL; INC DX
        0x88, 0xc8, 0xee,                   // MOV AL, CL; OUT DX, AL
        0x1f, 0x5e, 0x5a, 0x59, 0x5b, 0x58, // POP DS, SI, DX, CX, BX, AX
        0xcf,                               // IRET
    ]);

    // ---------------------------------------------------------------------
    // AH = 0Eh: Teletype output on the active text page (AL = character)
    // ---------------------------------------------------------------------
    a.mark(fn_teletype);
    let tt_forward = a.label();
    let tt_mode_ok = a.label();
    let tt_color_vram = a.label();
    let tt_got_vram = a.label();
    let tt_bs = a.label();
    let tt_cr = a.label();
    let tt_lf = a.label();
    let tt_check_scroll = a.label();
    let tt_fill_last = a.label();
    let tt_cursor = a.label();

    a.emit(&[0x3c, 0x07]); // CMP AL, 07h (BEL -> host speaker bell)
    a.jz(forward);
    a.emit(&[0x3c, 0x09]); // CMP AL, 09h (TAB -> host policy)
    a.jz(forward);

    a.emit(&[
        0x50, 0x53, 0x51, 0x52, 0x56, 0x57, 0x55, 0x1e, 0x06, // save AX..ES
        0xfc,                                                 // CLD
        0xbb, 0x40, 0x00, 0x8e, 0xdb,                         // MOV BX, 0040h; MOV DS, BX
        0x89, 0xc5,                                           // MOV BP, AX (saved char in AL)
        0xa0, 0x49, 0x00,                                     // MOV AL, [0049h]
        0x3c, 0x03,                                           // CMP AL, 03h
    ]);
    a.jbe(tt_mode_ok);
    a.emit(&[0x3c, 0x07]); // CMP AL, 07h
    a.jz(tt_mode_ok);
    a.jmp(tt_forward);

    a.mark(tt_mode_ok);
    a.emit(&[
        0x8a, 0x1e, 0x62, 0x00, // MOV BL, [0062h] (active page)
        0x80, 0xfb, 0x08,       // CMP BL, 8
    ]);
    a.jnb(tt_forward);
    a.emit(&[
        0x8b, 0x0e, 0x4a, 0x00, // MOV CX, [004Ah] (cols)
        0x85, 0xc9,             // TEST CX, CX
    ]);
    a.jz(tt_forward);
    a.emit(&[0x83, 0xf9, 0x50]); // CMP CX, 80
    a.ja(tt_forward);
    a.emit(&[
        0x8a, 0x3e, 0x84, 0x00, // MOV BH, [0084h] (rows - 1)
        0x80, 0xff, 0x3c,       // CMP BH, 60
    ]);
    a.jnb(tt_forward);
    a.emit(&[
        0xfe, 0xc7,       // INC BH (BH = rows in 1..=60)
        0x88, 0xf8,       // MOV AL, BH
        0xf6, 0xe1,       // MUL CL
        0xd1, 0xe0,       // SHL AX, 1
        0x89, 0xc7,       // MOV DI, AX (rows * cols * 2)
        0xa1, 0x4c, 0x00, // MOV AX, [004Ch] (stride)
        0xa8, 0x01,       // TEST AL, 1
    ]);
    a.jnz(tt_forward);
    a.emit(&[0x39, 0xf8]); // CMP AX, DI
    a.jcc(0x72, tt_forward);
    a.emit(&[
        0x30, 0xf6, // XOR DH, DH
        0x88, 0xda, // MOV DL, BL
        0xf7, 0xe2, // MUL DX (DX:AX = page * stride)
        0x85, 0xd2, // TEST DX, DX
    ]);
    a.jnz(tt_forward);
    a.emit(&[
        0x89, 0xc6, // MOV SI, AX (SI = page_off)
        0x01, 0xf8, // ADD AX, DI
    ]);
    a.jcc(0x72, tt_forward);
    a.emit(&[0x3d, 0x00, 0x80]); // CMP AX, 8000h
    a.ja(tt_forward);

    // Read and bounds-check BDA cursor DX = [0050h + 2*page].
    a.emit(&[
        0x30, 0xe4,             // XOR AH, AH
        0x88, 0xd8,             // MOV AL, BL
        0x01, 0xc0,             // ADD AX, AX
        0x89, 0xc7,             // MOV DI, AX
        0x8b, 0x95, 0x50, 0x00, // MOV DX, [DI+0050h] (DH = row, DL = col)
        0x38, 0xfe,             // CMP DH, BH
    ]);
    a.jnb(tt_forward);
    a.emit(&[0x38, 0xca]); // CMP DL, CL
    a.jnb(tt_forward);

    // Select VRAM segment ES (0B000h for mono CRTC 3B4h, else 0B800h).
    a.emit(&[0x81, 0x3e, 0x63, 0x00, 0xb4, 0x03]); // CMP WORD [0063h], 03B4h
    a.jnz(tt_color_vram);
    a.emit(&[0xb8, 0x00, 0xb0]); // MOV AX, 0B000h
    a.jmp(tt_got_vram);
    a.mark(tt_color_vram);
    a.emit(&[0xb8, 0x00, 0xb8]); // MOV AX, 0B800h
    a.mark(tt_got_vram);
    a.emit(&[
        0x8e, 0xc0,       // MOV ES, AX
        // Incoming cell byte offset DI = page_off + (row * cols + col) * 2
        0x88, 0xf0,       // MOV AL, DH
        0xf6, 0xe1,       // MUL CL
        0x00, 0xd0,       // ADD AL, DL
        0x80, 0xd4, 0x00, // ADC AH, 0
        0xd1, 0xe0,       // SHL AX, 1
        0x01, 0xf0,       // ADD AX, SI
        0x89, 0xc7,       // MOV DI, AX
        0x89, 0xe8,       // MOV AX, BP (AL = char)
    ]);
    a.emit(&[0x3c, 0x08]); a.jz(tt_bs);
    a.emit(&[0x3c, 0x0d]); a.jz(tt_cr);
    a.emit(&[0x3c, 0x0a]); a.jz(tt_lf);

    // Printable character: byte write only, preserving the cell's attribute.
    a.emit(&[
        0x26, 0x88, 0x05, // MOV ES:[DI], AL
        0xfe, 0xc2,       // INC DL
        0x38, 0xca,       // CMP DL, CL
    ]);
    a.jnz(tt_cursor);
    a.emit(&[0x30, 0xd2, 0xfe, 0xc6]); // XOR DL, DL; INC DH
    a.jmp(tt_check_scroll);

    a.mark(tt_bs);
    a.emit(&[0x84, 0xd2]); // TEST DL, DL
    a.jz(tt_cursor);
    a.emit(&[0xfe, 0xca]); // DEC DL
    a.jmp(tt_cursor);

    a.mark(tt_cr);
    a.emit(&[0x30, 0xd2]); // XOR DL, DL
    a.jmp(tt_cursor);

    a.mark(tt_lf);
    a.emit(&[0xfe, 0xc6]); // INC DH

    a.mark(tt_check_scroll);
    a.emit(&[0x38, 0xfe]); // CMP DH, BH
    a.jnz(tt_cursor);
    // Bottom-row scroll: preserve pre-scroll incoming cell's attribute.
    a.emit(&[
        0x26, 0x8a, 0x65, 0x01, // MOV AH, ES:[DI+1]
        0xb0, 0x20,             // MOV AL, 20h
        0x89, 0xc5,             // MOV BP, AX
        0x89, 0xf7,             // MOV DI, SI
        0x89, 0xc8,             // MOV AX, CX
        0xd1, 0xe0,             // SHL AX, 1
        0x01, 0xc6,             // ADD SI, AX
        0x88, 0xf8,             // MOV AL, BH
        0xfe, 0xc8,             // DEC AL
    ]);
    a.jz(tt_fill_last);
    a.emit(&[
        0xf6, 0xe1, // MUL CL
        0x51, 0x1e, // PUSH CX; PUSH DS
        0x89, 0xc1, // MOV CX, AX
        0x8c, 0xc0, // MOV AX, ES
        0x8e, 0xd8, // MOV DS, AX
        0xf3, 0xa5, // REP MOVSW
        0x1f, 0x59, // POP DS; POP CX
    ]);
    a.mark(tt_fill_last);
    a.emit(&[
        0x89, 0xe8, // MOV AX, BP
        0x51,       // PUSH CX
        0xf3, 0xab, // REP STOSW
        0x59,       // POP CX
        0xfe, 0xce, // DEC DH
    ]);

    a.mark(tt_cursor);
    a.emit(&[
        0x30, 0xe4,             // XOR AH, AH
        0x88, 0xd8,             // MOV AL, BL
        0x01, 0xc0,             // ADD AX, AX
        0x89, 0xc7,             // MOV DI, AX
        0x89, 0x95, 0x50, 0x00, // MOV [DI+0050h], DX
        0x88, 0xf0,             // MOV AL, DH
        0xf6, 0xe1,             // MUL CL
        0x00, 0xd0,             // ADD AL, DL
        0x80, 0xd4, 0x00,       // ADC AH, 0
        0x8b, 0x0e, 0x4e, 0x00, // MOV CX, [004Eh]
        0xd1, 0xe9,             // SHR CX, 1
        0x01, 0xc8,             // ADD AX, CX
        0x89, 0xc3,             // MOV BX, AX
        0x8b, 0x16, 0x63, 0x00, // MOV DX, [0063h]
        0xb0, 0x0e, 0xee, 0x42, // MOV AL, 0Eh; OUT DX, AL; INC DX
        0x88, 0xf8, 0xee, 0x4a, // MOV AL, BH; OUT DX, AL; DEC DX
        0xb0, 0x0f, 0xee, 0x42, // MOV AL, 0Fh; OUT DX, AL; INC DX
        0x88, 0xd8, 0xee,       // MOV AL, BL; OUT DX, AL
        0x07, 0x1f, 0x5d, 0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0x58, // POP ES..AX
        0x9d,                   // POPF
        0xcf,                   // IRET
    ]);

    a.mark(tt_forward);
    a.emit(&[0x07, 0x1f, 0x5d, 0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0x58]);
    a.jmp(forward);

    // ---------------------------------------------------------------------
    // AH = 00h: Set Video Mode (00h..=07h, 0Dh, 0Eh, 10h..=13h, bit 7 no-clear)
    // ---------------------------------------------------------------------
    a.mark(fn_set_mode);
    let mode_ok = a.label();
    let mode_reject = a.label();
    a.emit(&[0x50, 0x24, 0x7f]); // PUSH AX; AND AL, 7Fh
    a.emit(&[0x3c, 0x07]);       // CMP AL, 07h
    a.jbe(mode_ok);
    a.emit(&[0x3c, 0x0d]);       // CMP AL, 0Dh
    a.jz(mode_ok);
    a.emit(&[0x3c, 0x0e]);       // CMP AL, 0Eh
    a.jz(mode_ok);
    a.emit(&[0x3c, 0x10]);       // CMP AL, 10h
    a.jcc(0x72, mode_reject);    // JB mode_reject
    a.emit(&[0x3c, 0x13]);       // CMP AL, 13h
    a.jbe(mode_ok);
    a.mark(mode_reject);
    a.emit(&[0x58]); // POP AX
    a.jmp(forward);

    a.mark(mode_ok);
    a.emit(&[0x58, 0x9d]); // POP AX (original AX); POPF
    a.emit(&[
        0x50, 0x53, 0x51, 0x52, 0x56, 0x57, 0x55, 0x1e, 0x06, // save AX..ES
        0xfc,                                                 // CLD
        // Pack BX/BP = (orig_al << 8) | (orig_al & 7Fh)
        0x88, 0xc7,       // MOV BH, AL
        0x24, 0x7f,       // AND AL, 7Fh
        0x88, 0xc3,       // MOV BL, AL
        0x89, 0xdd,       // MOV BP, BX
        0xb8, 0x40, 0x00, // MOV AX, 0040h
        0x8e, 0xd8,       // MOV DS, AX
    ]);

    // Compute VGA video parameter table index (0..=28) into AX.
    let not_0_3 = a.label();
    let text_400 = a.label();
    let text_350 = a.label();
    let not_7 = a.label();
    let is_11_13 = a.label();
    let got_index = a.label();
    a.emit(&[0x89, 0xe8, 0x30, 0xe4]); // MOV AX, BP; XOR AH, AH (AL = mode)
    a.emit(&[0x3c, 0x03]);             // CMP AL, 03h
    a.ja(not_0_3);
    a.emit(&[0x8a, 0x0e, 0x89, 0x00]); // MOV CL, [0089h]
    a.emit(&[0xf6, 0xc1, 0x10]);       // TEST CL, 10h
    a.jnz(text_400);
    a.emit(&[0xf6, 0xc1, 0x80]);       // TEST CL, 80h
    a.jz(text_350);
    a.jmp(got_index);                  // 200 lines: index = mode
    a.mark(text_400);
    a.emit(&[0x3c, 0x01, 0xb0, 0x17]); // CMP AL, 1; MOV AL, 17h
    a.jbe(got_index);
    a.emit(&[0xb0, 0x18]);             // MOV AL, 18h
    a.jmp(got_index);
    a.mark(text_350);
    a.emit(&[0x04, 0x13]);             // ADD AL, 13h
    a.jmp(got_index);

    a.mark(not_0_3);
    a.emit(&[0x3c, 0x06]); // CMP AL, 06h
    a.jbe(got_index);      // modes 4, 5, 6 -> index 4, 5, 6
    a.emit(&[0x3c, 0x07]); // CMP AL, 07h
    a.jnz(not_7);
    a.emit(&[0xf6, 0x06, 0x89, 0x00, 0x10]); // TEST BYTE [0089h], 10h
    a.jz(got_index);
    a.emit(&[0xb0, 0x19]); // MOV AL, 19h (400-line mono text)
    a.jmp(got_index);

    a.mark(not_7);
    a.emit(&[0x3c, 0x0e]); // CMP AL, 0Eh
    a.jbe(got_index);      // modes 0Dh, 0Eh -> index 0Dh, 0Eh
    a.emit(&[0x3c, 0x10]); // CMP AL, 10h
    a.jnz(is_11_13);
    a.emit(&[0xb0, 0x12]); // MOV AL, 12h
    a.jmp(got_index);

    a.mark(is_11_13);
    a.emit(&[0x04, 0x09]); // ADD AL, 09h (11h->1Ah, 12h->1Bh, 13h->1Ch)

    a.mark(got_index);
    a.emit(&[
        0x30, 0xe4,             // XOR AH, AH
        0xb1, 0x06, 0xd3, 0xe0, // MOV CL, 6; SHL AX, CL (index * 64)
        0xc4, 0x36, 0xa8, 0x00, // LES SI, [00A8h]
        0x26, 0xc4, 0x34,       // LES SI, ES:[SI]
        0x01, 0xc6,             // ADD SI, AX (ES:SI = 64-byte record)
    ]);

    // 1. Sequencer synchronous reset (3C4h: 0 = 1)
    a.emit(&[
        0xba, 0xc4, 0x03, // MOV DX, 03C4h
        0x30, 0xc0, 0xee, // XOR AL, AL; OUT DX, AL
        0x42,             // INC DX (03C5h)
        0xb0, 0x01, 0xee, // MOV AL, 01h; OUT DX, AL
        0x4a,             // DEC DX (03C4h)
    ]);

    // 2. Sequencer registers 1..=4 from ES:[SI + 4 + BX]
    let loop_seq = a.label();
    a.emit(&[0xbb, 0x01, 0x00, 0xb9, 0x04, 0x00]); // MOV BX, 1; MOV CX, 4
    a.mark(loop_seq);
    a.emit(&[
        0x88, 0xd8, 0xee, 0x42,       // MOV AL, BL; OUT DX, AL; INC DX
        0x26, 0x8a, 0x40, 0x04, 0xee, // ES: MOV AL, [BX+SI+4]; OUT DX, AL
        0x4a, 0x43,                   // DEC DX; INC BX
    ]);
    a.emit(&[0xe2, (-13i8) as u8]); // LOOP loop_seq

    // 3. Misc Output (ES:[SI+9]) -> 3C2h, and pick CRTC base in DI (3D4h / 3B4h)
    let color_crtc = a.label();
    let got_crtc = a.label();
    a.emit(&[
        0x26, 0x8a, 0x44, 0x09, // ES: MOV AL, [SI+9]
        0xba, 0xc2, 0x03, 0xee, // MOV DX, 03C2h; OUT DX, AL
        0xa8, 0x01,             // TEST AL, 01h
    ]);
    a.jnz(color_crtc);
    a.emit(&[0xbf, 0xb4, 0x03]); // MOV DI, 03B4h
    a.jmp(got_crtc);
    a.mark(color_crtc);
    a.emit(&[0xbf, 0xd4, 0x03]); // MOV DI, 03D4h
    a.mark(got_crtc);

    // 4. End Sequencer reset (3C4h: 0 = 3)
    a.emit(&[
        0xba, 0xc4, 0x03, // MOV DX, 03C4h
        0x30, 0xc0, 0xee, // XOR AL, AL; OUT DX, AL
        0x42,             // INC DX
        0xb0, 0x03, 0xee, // MOV AL, 03h; OUT DX, AL
    ]);

    // 5. CRTC unlock (reg 11h &= 7Fh) + registers 0..=24 from ES:[SI+10+i]
    let loop_crtc = a.label();
    a.emit(&[
        0x89, 0xfa,                         // MOV DX, DI
        0xb0, 0x11, 0xee, 0x42,             // MOV AL, 11h; OUT DX, AL; INC DX
        0x26, 0x8a, 0x44, 0x1b, 0x24, 0x7f, // ES: MOV AL, [SI+27]; AND AL, 7Fh
        0xee, 0x4a,                         // OUT DX, AL; DEC DX
        0x31, 0xdb, 0xb9, 0x19, 0x00,       // XOR BX, BX; MOV CX, 25
    ]);
    a.mark(loop_crtc);
    a.emit(&[
        0x88, 0xd8, 0xee, 0x42,       // MOV AL, BL; OUT DX, AL; INC DX
        0x26, 0x8a, 0x40, 0x0a, 0xee, // ES: MOV AL, [BX+SI+10]; OUT DX, AL
        0x4a, 0x43,                   // DEC DX; INC BX
    ]);
    a.emit(&[0xe2, (-13i8) as u8]); // LOOP loop_crtc

    // 6. Graphics Controller 0..=8 from ES:[SI+55+i]
    let loop_gc = a.label();
    a.emit(&[
        0xba, 0xce, 0x03,             // MOV DX, 03CEh
        0x31, 0xdb, 0xb9, 0x09, 0x00, // XOR BX, BX; MOV CX, 9
    ]);
    a.mark(loop_gc);
    a.emit(&[
        0x88, 0xd8, 0xee, 0x42,       // MOV AL, BL; OUT DX, AL; INC DX
        0x26, 0x8a, 0x40, 0x37, 0xee, // ES: MOV AL, [BX+SI+55]; OUT DX, AL
        0x4a, 0x43,                   // DEC DX; INC BX
    ]);
    a.emit(&[0xe2, (-13i8) as u8]); // LOOP loop_gc

    // 7. Attribute Controller 0..=19, reg 20 = 0, and PAS (20h)
    let loop_attr = a.label();
    a.emit(&[
        0x89, 0xfa, 0x83, 0xc2, 0x06, 0xec, // MOV DX, DI; ADD DX, 6; IN AL, DX
        0x31, 0xdb, 0xb9, 0x14, 0x00,       // XOR BX, BX; MOV CX, 20
        0xba, 0xc0, 0x03,                   // MOV DX, 03C0h
    ]);
    a.mark(loop_attr);
    a.emit(&[
        0x88, 0xd8, 0xee,             // MOV AL, BL; OUT DX, AL
        0x26, 0x8a, 0x40, 0x23, 0xee, // ES: MOV AL, [BX+SI+35]; OUT DX, AL
        0x43,                         // INC BX
    ]);
    a.emit(&[0xe2, (-11i8) as u8]); // LOOP loop_attr
    a.emit(&[
        0xb0, 0x14, 0xee, 0x30, 0xc0, 0xee, // reg 14h = 00h
        0xb0, 0x20, 0xee,                   // index 20h (PAS)
        0x89, 0xfa, 0x83, 0xc2, 0x06, 0xec, // re-arm attr flip-flop
    ]);

    // 8. DAC Palette (unless BDA 40:89h bit 3 suppresses palette loading)
    let skip_dac = a.label();
    let dac_256 = a.label();
    let dac_cga = a.label();
    let dac_ega = a.label();
    let load_dac = a.label();
    let loop_dac = a.label();
    let dac_tbl_256 = a.label();
    let dac_tbl_ega = a.label();
    let dac_tbl_cga = a.label();

    a.emit(&[0xf6, 0x06, 0x89, 0x00, 0x08]); // TEST BYTE [0089h], 08h
    a.jnz(skip_dac);
    a.emit(&[
        0x56,                         // PUSH SI
        0xba, 0xc6, 0x03, 0xb0, 0xff, 0xee, // OUT 3C6h, FFh
        0xba, 0xc8, 0x03, 0x30, 0xc0, 0xee, // OUT 3C8h, 00h
        0x89, 0xe8,                   // MOV AX, BP (AL = mode)
        0x3c, 0x13,                   // CMP AL, 13h
    ]);
    a.jz(dac_256);
    a.emit(&[0x3c, 0x04]); a.jcc(0x72, dac_ega); // < 4 -> EGA
    a.emit(&[0x3c, 0x06]); a.jbe(dac_cga);       // 4..=6 -> CGA
    a.emit(&[0x3c, 0x0d]); a.jz(dac_cga);        // 0Dh -> CGA
    a.emit(&[0x3c, 0x0e]); a.jz(dac_cga);        // 0Eh -> CGA
    a.mark(dac_ega);
    a.mov_si_cs_label(dac_tbl_ega);
    a.emit(&[0xb9, 0xc0, 0x00]); // MOV CX, 192
    a.jmp(load_dac);
    a.mark(dac_cga);
    a.mov_si_cs_label(dac_tbl_cga);
    a.emit(&[0xb9, 0xc0, 0x00]); // MOV CX, 192
    a.jmp(load_dac);
    a.mark(dac_256);
    a.mov_si_cs_label(dac_tbl_256);
    a.emit(&[0xb9, 0x00, 0x03]); // MOV CX, 768
    a.mark(load_dac);
    a.emit(&[0xba, 0xc9, 0x03]); // MOV DX, 03C9h
    a.mark(loop_dac);
    a.emit(&[0x2e, 0xac, 0xee]); // CS: LODSB; OUT DX, AL
    a.emit(&[0xe2, (-5i8) as u8]); // LOOP loop_dac
    a.emit(&[0x5e]);             // POP SI
    a.mark(skip_dac);

    // 9. Text-mode font load into Plane 2 (modes 00h..=03h and 07h)
    let do_font = a.label();
    let after_font = a.label();
    let font_16 = a.label();
    let font_14 = a.label();
    let font_copied = a.label();
    let copy_glyphs = a.label();

    a.emit(&[0x89, 0xe8, 0x3c, 0x03]); // MOV AX, BP; CMP AL, 3
    a.jbe(do_font);
    a.emit(&[0x3c, 0x07]); // CMP AL, 7
    a.jnz(after_font);

    a.mark(do_font);
    a.emit(&[
        0x06, 0x56, 0x57, 0x1e,       // PUSH ES, SI, DI, DS
        0x26, 0x8a, 0x5c, 0x02,       // ES: MOV BL, [SI+2] (cell height)
        // Map Plane 2 linearly at A0000h: 3C4h (0=1, 2=4, 4=7, 0=3), 3CEh (4=2, 5=0, 6=4)
        0xba, 0xc4, 0x03,
        0xb0, 0x00, 0xee, 0x42, 0xb0, 0x01, 0xee, 0x4a,
        0xb0, 0x02, 0xee, 0x42, 0xb0, 0x04, 0xee, 0x4a,
        0xb0, 0x04, 0xee, 0x42, 0xb0, 0x07, 0xee, 0x4a,
        0xb0, 0x00, 0xee, 0x42, 0xb0, 0x03, 0xee,
        0xba, 0xce, 0x03,
        0xb0, 0x04, 0xee, 0x42, 0xb0, 0x02, 0xee, 0x4a,
        0xb0, 0x05, 0xee, 0x42, 0xb0, 0x00, 0xee, 0x4a,
        0xb0, 0x06, 0xee, 0x42, 0xb0, 0x04, 0xee,
        // Destination ES:DI = A000:0000, BH = 32 - BL
        0xb8, 0x00, 0xa0, 0x8e, 0xc0, // MOV AX, 0A000h; MOV ES, AX
        0x31, 0xff,                   // XOR DI, DI
        0xb7, 0x20, 0x28, 0xdf,       // MOV BH, 32; SUB BH, BL
        0x80, 0xfb, 0x10,             // CMP BL, 16
    ]);
    a.jz(font_16);
    a.emit(&[0x80, 0xfb, 0x0e]); // CMP BL, 14
    a.jz(font_14);
    // 8x8 ROM font: low 128 at F000:FA6Eh, upper 128 at C000:1000h
    a.emit(&[
        0xb8, 0x00, 0xf0, 0x8e, 0xd8, // MOV AX, 0F000h; MOV DS, AX
        0xbe, 0x6e, 0xfa,             // MOV SI, 0FA6Eh
        0xba, 0x80, 0x00,             // MOV DX, 128
    ]);
    a.call(copy_glyphs);
    a.emit(&[
        0xb8, 0x00, 0xc0, 0x8e, 0xd8, // MOV AX, 0C000h; MOV DS, AX
        0xbe, 0x00, 0x10,             // MOV SI, 1000h
        0xba, 0x80, 0x00,             // MOV DX, 128
    ]);
    a.call(copy_glyphs);
    a.jmp(font_copied);

    a.mark(font_16);
    a.emit(&[
        0xb8, 0x00, 0xc0, 0x8e, 0xd8, // MOV AX, 0C000h; MOV DS, AX
        0xbe, 0x00, 0x30,             // MOV SI, 3000h
        0xba, 0x00, 0x01,             // MOV DX, 256
    ]);
    a.call(copy_glyphs);
    a.jmp(font_copied);

    a.mark(font_14);
    a.emit(&[
        0xb8, 0x00, 0xc0, 0x8e, 0xd8, // MOV AX, 0C000h; MOV DS, AX
        0xbe, 0x00, 0x20,             // MOV SI, 2000h
        0xba, 0x00, 0x01,             // MOV DX, 256
    ]);
    a.call(copy_glyphs);

    a.mark(font_copied);
    // Restore DS=0040h, DI=crtc, ES:SI=parameter record, then restore 3C4h/3CEh
    a.emit(&[
        0x1f, 0x5f, 0x5e, 0x07, // POP DS, DI, SI, ES
        0xba, 0xc4, 0x03,
        0xb0, 0x00, 0xee, 0x42, 0xb0, 0x01, 0xee, 0x4a,
        0xb0, 0x02, 0xee, 0x42, 0x26, 0x8a, 0x44, 0x06, 0xee, 0x4a, // seq[2]
        0xb0, 0x04, 0xee, 0x42, 0x26, 0x8a, 0x44, 0x08, 0xee, 0x4a, // seq[4]
        0xb0, 0x00, 0xee, 0x42, 0xb0, 0x03, 0xee,
        0xba, 0xce, 0x03,
        0xb0, 0x04, 0xee, 0x42, 0x26, 0x8a, 0x44, 0x3b, 0xee, 0x4a, // gc[4]
        0xb0, 0x05, 0xee, 0x42, 0x26, 0x8a, 0x44, 0x3c, 0xee, 0x4a, // gc[5]
        0xb0, 0x06, 0xee, 0x42, 0x26, 0x8a, 0x44, 0x3d, 0xee,       // gc[6]
    ]);
    a.mark(after_font);

    // 10. Update BIOS Data Area (DS = 0040h, ES:SI = parameter record, DI = crtc)
    let clr_cur = a.label();
    let got_cga_mode = a.label();
    let cga_done = a.label();
    let not_pal6 = a.label();
    let int43_16 = a.label();
    let int43_14 = a.label();
    let int43_done = a.label();

    a.emit(&[
        0x89, 0xe8,                         // MOV AX, BP (AL = mode)
        0xa2, 0x49, 0x00,                   // MOV [0049h], AL
        0x26, 0x8a, 0x04, 0x30, 0xe4,       // ES: MOV AL, [SI]; XOR AH, AH
        0xa3, 0x4a, 0x00,                   // MOV [004Ah], AX (columns)
        0x26, 0x8b, 0x44, 0x03,             // ES: MOV AX, [SI+3]
        0xa3, 0x4c, 0x00,                   // MOV [004Ch], AX (page size)
        0xc7, 0x06, 0x4e, 0x00, 0x00, 0x00, // MOV WORD [004Eh], 0
        0xb9, 0x08, 0x00, 0xbb, 0x50, 0x00, // MOV CX, 8; MOV BX, 0050h
    ]);
    a.mark(clr_cur);
    a.emit(&[0xc7, 0x07, 0x00, 0x00, 0x83, 0xc3, 0x02]); // MOV WORD [BX], 0; ADD BX, 2
    a.emit(&[0xe2, (-9i8) as u8]); // LOOP clr_cur

    a.emit(&[
        0x26, 0x8a, 0x64, 0x14, // ES: MOV AH, [SI+20] (crtc[10] = start)
        0x26, 0x8a, 0x44, 0x15, // ES: MOV AL, [SI+21] (crtc[11] = end)
        0xa3, 0x60, 0x00,       // MOV [0060h], AX
        0xc6, 0x06, 0x62, 0x00, 0x00, // MOV BYTE [0062h], 0
        0x89, 0x3e, 0x63, 0x00, // MOV [0063h], DI
        // [0065h] CGA mode shadow
        0x89, 0xeb,             // MOV BX, BP (BL = mode, BH = orig_al)
        0xb0, 0x28, 0x80, 0xfb, 0x01, // MOV AL, 28h; CMP BL, 1
    ]);
    a.jbe(got_cga_mode);
    a.emit(&[0xb0, 0x2a, 0x80, 0xfb, 0x04]); a.jz(got_cga_mode);
    a.emit(&[0xb0, 0x2e, 0x80, 0xfb, 0x05]); a.jz(got_cga_mode);
    a.emit(&[0xb0, 0x1e, 0x80, 0xfb, 0x06]); a.jz(got_cga_mode);
    a.emit(&[0xb0, 0x29]);
    a.mark(got_cga_mode);
    a.emit(&[0xa2, 0x65, 0x00]); // MOV [0065h], AL
    // [0066h] CGA palette shadow
    a.emit(&[0xb0, 0x30, 0x80, 0xfb, 0x06]);
    a.jnz(not_pal6);
    a.emit(&[0xb0, 0x3f]);
    a.mark(not_pal6);
    a.emit(&[0xa2, 0x66, 0x00]); // MOV [0066h], AL
    let _ = cga_done;

    a.emit(&[
        0x26, 0x8a, 0x44, 0x01,       // ES: MOV AL, [SI+1]
        0xa2, 0x84, 0x00,             // MOV [0084h], AL (rows - 1)
        0x26, 0x8a, 0x44, 0x02,       // ES: MOV AL, [SI+2]
        0x30, 0xe4, 0xa3, 0x85, 0x00, // XOR AH, AH; MOV [0085h], AX (cell height)
        0x88, 0xc1,                   // MOV CL, AL (save cell height for INT 43h)
        // [0087h] bit 7 = no-clear bit
        0x80, 0xe7, 0x80,             // AND BH, 80h
        0xa0, 0x87, 0x00,             // MOV AL, [0087h]
        0x24, 0x7f, 0x08, 0xf8,       // AND AL, 7Fh; OR AL, BH
        0xa2, 0x87, 0x00,             // MOV [0087h], AL
        // INT 43h vector at 0000:010Ch
        0x31, 0xc0, 0x8e, 0xd8,       // XOR AX, AX; MOV DS, AX
        0x80, 0xf9, 0x10,             // CMP CL, 16
    ]);
    a.jz(int43_16);
    a.emit(&[0x80, 0xf9, 0x0e]); // CMP CL, 14
    a.jz(int43_14);
    a.emit(&[
        0xc7, 0x06, 0x0c, 0x01, 0x6e, 0xfa, // MOV WORD [010Ch], FA6Eh
        0xc7, 0x06, 0x0e, 0x01, 0x00, 0xf0, // MOV WORD [010Eh], F000h
    ]);
    a.jmp(int43_done);
    a.mark(int43_16);
    a.emit(&[
        0xc7, 0x06, 0x0c, 0x01, 0x00, 0x30, // MOV WORD [010Ch], 3000h
        0xc7, 0x06, 0x0e, 0x01, 0x00, 0xc0, // MOV WORD [010Eh], C000h
    ]);
    a.jmp(int43_done);
    a.mark(int43_14);
    a.emit(&[
        0xc7, 0x06, 0x0c, 0x01, 0x00, 0x20, // MOV WORD [010Ch], 2000h
        0xc7, 0x06, 0x0e, 0x01, 0x00, 0xc0, // MOV WORD [010Eh], C000h
    ]);
    a.mark(int43_done);

    // 11. Clear VRAM unless AL bit 7 was set
    let done_clear = a.label();
    let clr_text_color = a.label();
    let clr_text_mono = a.label();
    let clr_cga = a.label();
    let do_clear = a.label();

    a.emit(&[0x89, 0xe8, 0xf6, 0xc4, 0x80]); // MOV AX, BP; TEST AH, 80h
    a.jnz(done_clear);
    a.emit(&[0x3c, 0x03]); a.jbe(clr_text_color);
    a.emit(&[0x3c, 0x06]); a.jbe(clr_cga);
    a.emit(&[0x3c, 0x07]); a.jz(clr_text_mono);
    // Graphics 0Dh..=13h: ES=A000h, 0x8000 words of 0000h
    a.emit(&[0xb8, 0x00, 0xa0, 0xb9, 0x00, 0x80, 0x31, 0xdb]);
    a.jmp(do_clear);
    a.mark(clr_text_color);
    a.emit(&[0xb8, 0x00, 0xb8, 0xb9, 0x00, 0x40, 0xbb, 0x20, 0x07]);
    a.jmp(do_clear);
    a.mark(clr_text_mono);
    a.emit(&[0xb8, 0x00, 0xb0, 0xb9, 0x00, 0x40, 0xbb, 0x20, 0x07]);
    a.jmp(do_clear);
    a.mark(clr_cga);
    a.emit(&[0xb8, 0x00, 0xb8, 0xb9, 0x00, 0x20, 0x31, 0xdb]);
    a.mark(do_clear);
    a.emit(&[0x8e, 0xc0, 0x89, 0xd8, 0x31, 0xff, 0xf3, 0xab]); // MOV ES,AX; MOV AX,BX; XOR DI,DI; REP STOSW
    a.mark(done_clear);

    a.emit(&[0x07, 0x1f, 0x5d, 0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0x58, 0xcf]); // POP ES..AX; IRET

    // Helper: copy DX glyphs of BL bytes + BH zero padding from DS:SI to ES:DI.
    a.mark(copy_glyphs);
    a.emit(&[
        0x30, 0xed,       // XOR CH, CH
        0x88, 0xd9,       // MOV CL, BL
        0xf3, 0xa4,       // REP MOVSB
        0x88, 0xf9,       // MOV CL, BH
        0x30, 0xc0,       // XOR AL, AL
        0xf3, 0xaa,       // REP STOSB
        0x4a,             // DEC DX
    ]);
    a.jnz(copy_glyphs);
    a.emit(&[0xc3]); // RET

    // Embedded 6-bit DAC tables
    a.mark(dac_tbl_256);
    a.emit(&vga::default_palette_bytes());
    a.mark(dac_tbl_ega);
    a.emit(&vga::ega_dac_bytes());
    a.mark(dac_tbl_cga);
    a.emit(&vga::cga_dac_bytes());

    a.finish()
}

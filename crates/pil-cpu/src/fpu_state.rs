//! Architectural 80387 register state. No host floating-point arithmetic.
//! This module is deliberately independent of DOS and the x86 instruction decoder.
//! Registers retain all 80 bits, including the explicit integer bit.
// Not yet used by opcode dispatch; remove once the present backend is wired.
#![allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Extended80 {
    pub significand: u64,
    pub sign_exponent: u16,
}
impl Extended80 {
    pub const fn from_bits(significand: u64, sign_exponent: u16) -> Self {
        Self { significand, sign_exponent }
    }
    pub fn from_le_bytes(bytes: [u8; 10]) -> Self {
        let mut sig = [0; 8];
        sig.copy_from_slice(&bytes[..8]);
        Self { significand: u64::from_le_bytes(sig),
               sign_exponent: u16::from_le_bytes([bytes[8], bytes[9]]) }
    }
    pub fn to_le_bytes(self) -> [u8; 10] {
        let mut result = [0; 10];
        result[..8].copy_from_slice(&self.significand.to_le_bytes());
        result[8..].copy_from_slice(&self.sign_exponent.to_le_bytes());
        result
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tag { Valid = 0, Zero = 1, Special = 2, Empty = 3 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackError { Overflow, Underflow }
/// Logical ST(i) maps to physical register (TOP+i) modulo eight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X87State {
    registers: [Extended80; 8],
    tags: [Tag; 8],
    pub control: u16,
    pub status: u16,
    pub instruction_pointer: u32,
    pub instruction_selector: u16,
    pub operand_pointer: u32,
    pub operand_selector: u16,
    pub last_opcode: u16,
}
impl Default for X87State {
    fn default() -> Self { Self::new() }
}
impl X87State {
    pub fn new() -> Self {
        Self { registers: [Extended80::default(); 8], tags: [Tag::Empty; 8],
               control: 0x037f, status: 0, instruction_pointer: 0,
               instruction_selector: 0, operand_pointer: 0,
               operand_selector: 0, last_opcode: 0 }
    }
    pub fn finit(&mut self) { *self = Self::new(); }
    pub fn fnclex(&mut self) {
        // Clear busy, exception summary, stack fault and exception flags.
        self.status &= !0x80ff;
    }
    pub fn top(&self) -> usize { ((self.status >> 11) & 7) as usize }
    fn physical(&self, logical: usize) -> usize { (self.top() + logical) & 7 }
    fn set_top(&mut self, top: usize) {
        self.status = (self.status & !(7 << 11)) | (((top & 7) as u16) << 11);
    }
    pub fn tag(&self, logical: usize) -> Tag { self.tags[self.physical(logical)] }
    pub fn raw_st(&self, logical: usize) -> Extended80 { self.registers[self.physical(logical)] }
    /// Write a logical register's bits and leave its tag (FRSTOR takes the
    /// tags from the saved tag word).
    pub fn set_raw(&mut self, logical: usize, value: Extended80) {
        let physical = self.physical(logical);
        self.registers[physical] = value;
    }
    pub fn st(&self, logical: usize) -> Option<Extended80> {
        let p = self.physical(logical);
        if self.tags[p] == Tag::Empty { None } else { Some(self.registers[p]) }
    }
    pub fn tag_word(&self) -> u16 {
        self.tags.iter().enumerate().fold(0u16, |w, (i, tag)| w | ((*tag as u16) << (i * 2)))
    }
    /// Read physical MMX register `mm0..mm7` (low 64 bits of physical x87 register).
    pub fn mm(&self, idx: usize) -> u64 { self.registers[idx & 7].significand }
    /// Write physical MMX register `mm0..mm7`: sets exponent to 0xFFFF, TOP=0, all tags Valid.
    pub fn set_mm(&mut self, idx: usize, value: u64) {
        self.registers[idx & 7] = Extended80::from_bits(value, 0xffff);
        self.set_top(0);
        self.tags = [Tag::Valid; 8];
    }
    /// Enter MMX state without modifying a register (e.g. MOVD/MOVQ store).
    pub fn enter_mmx(&mut self) {
        self.set_top(0);
        self.tags = [Tag::Valid; 8];
    }
    /// EMMS: empty the x87/MMX tag word.
    pub fn emms(&mut self) {
        self.tags = [Tag::Empty; 8];
    }
    pub fn set_tag_word(&mut self, word: u16) {
        for (i, tag) in self.tags.iter_mut().enumerate() {
            *tag = match (word >> (i * 2)) & 3 {
                0 => Tag::Valid,
                1 => Tag::Zero,
                2 => Tag::Special,
                _ => Tag::Empty,
            };
        }
    }
    fn classify(value: Extended80) -> Tag {
        let exponent = value.sign_exponent & 0x7fff;
        if exponent == 0 && value.significand == 0 { Tag::Zero }
        else if exponent == 0 || exponent == 0x7fff ||
                value.significand & (1u64 << 63) == 0 { Tag::Special }
        else { Tag::Valid }
    }
    pub fn push(&mut self, value: Extended80) -> Result<(), StackError> {
        let next = (self.top() + 7) & 7;
        if self.tags[next] != Tag::Empty { return Err(StackError::Overflow); }
        self.set_top(next);
        self.registers[next] = value;
        self.tags[next] = Self::classify(value);
        Ok(())
    }
    /// Write a logical register (including an empty destination) without
    /// moving TOP. FST/FSTP ST(i) use this; only a valid source is required.
    pub fn store(&mut self, logical: usize, value: Extended80) {
        let physical = self.physical(logical);
        self.registers[physical] = value;
        self.tags[physical] = Self::classify(value);
    }
    pub fn pop(&mut self) -> Result<Extended80, StackError> {
        let top = self.top();
        if self.tags[top] == Tag::Empty { return Err(StackError::Underflow); }
        let value = self.registers[top];
        self.tags[top] = Tag::Empty;
        self.set_top((top + 1) & 7);
        Ok(value)
    }
    pub fn fxch(&mut self, logical: usize) -> Result<(), StackError> {
        let a = self.top();
        let b = self.physical(logical);
        if self.tags[a] == Tag::Empty || self.tags[b] == Tag::Empty {
            return Err(StackError::Underflow);
        }
        self.registers.swap(a, b);
        self.tags.swap(a, b);
        Ok(())
    }
    pub fn fdecstp(&mut self) {
        self.set_top((self.top() + 7) & 7);
        self.status &= !0x0200;
    }
    pub fn fincstp(&mut self) {
        self.set_top((self.top() + 1) & 7);
        self.status &= !0x0200;
    }
    pub fn ffree(&mut self, logical: usize) {
        let physical = self.physical(logical);
        self.tags[physical] = Tag::Empty;
    }
    pub(crate) fn raw_registers(&self) -> &[Extended80; 8] { &self.registers }
    pub(crate) fn raw_tags(&self) -> &[Tag; 8] { &self.tags }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_parts(
        registers: [Extended80; 8],
        tags: [Tag; 8],
        control: u16,
        status: u16,
        instruction_pointer: u32,
        instruction_selector: u16,
        operand_pointer: u32,
        operand_selector: u16,
        last_opcode: u16,
    ) -> Self {
        Self {
            registers,
            tags,
            control,
            status,
            instruction_pointer,
            instruction_selector,
            operand_pointer,
            operand_selector,
            last_opcode,
        }
    }
}
#[cfg(test)]
#[path = "../../../tests/unit/fpu_state.rs"]
mod tests;

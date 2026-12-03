//! Context supplied by a future decoder; no instruction fetch is performed.
#[derive(Clone, Copy, Debug)]
pub struct FlowContext {
    pub next_eip: u32,
    pub displacement: i32,
    pub displacement_bits: u8,
    pub code_limit: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecError {
    MemoryAccess { eip:u32, address:u32, bytes:u8, write:bool },
    StackSegment { eip: u32, error_code: u16 },
    InvalidBinding,
    InvalidContext,
    UnsupportedControl { eip:u32, register:u8, value:u32 },
    GeneralProtection { eip: u32, error_code: u16 },
    /// An exception without an error code, such as #DE (vector 0).
    Exception { eip: u32, vector: u8 },
    /// #PF (vector 14): the faulting linear address (for CR2) and the error
    /// code (bit 0 protection, bit 1 write, bit 2 user).
    PageFault { eip: u32, address: u32, error_code: u16 },
    /// #NP (vector 11): a descriptor that is not present; the error code
    /// names its selector.
    SegmentNotPresent { eip: u32, error_code: u16 },
    /// #TS (vector 10): the TSS cannot supply an inner-level stack; the
    /// error code names the TSS or the stack selector.
    InvalidTss { eip: u32, error_code: u16 },
    /// #AC (vector 17): unaligned user-mode memory access on 486+ with CR0.AM and EFLAGS.AC.
    AlignmentCheck { eip: u32 },
}

impl FlowContext {
    pub fn validate(self, operand_width: u8, uses_displacement: bool) -> Result<(), ExecError> {
        if uses_displacement {
            let fits = match self.displacement_bits {
                8 => (-128..=127).contains(&self.displacement),
                16 => (-32768..=32767).contains(&self.displacement),
                32 => true,
                _ => false,
            };
            if !fits || (self.displacement_bits != 8 && self.displacement_bits != operand_width) {
                return Err(ExecError::InvalidContext);
            }
        }
        Ok(())
    }
}

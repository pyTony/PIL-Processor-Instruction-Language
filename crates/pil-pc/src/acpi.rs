//! Minimal ACPI 1.0 fixed-function power-management registers.
//!
//! Exposes the SMI command/data ports (`B2h`/`B3h`), `PM1a_EVT` (`0600h..0603h`),
//! `PM1a_CNT` (`0604h..0605h`), and a 24-bit read-only `PM_TMR` (`0608h..060Bh`).
//! `GBL_EN` (bit 5 of `PM1a_EN`) is masked to zero so firmware reports no hardware
//! Global Lock. Writing `SLP_EN` with `SLP_TYP = 5` (S5) latches a power-off
//! request for the execution loop.

pub const SCI_IRQ: u16 = 9;
pub const SMI_CMD_PORT: u16 = 0x00b2;
pub const SMI_DATA_PORT: u16 = 0x00b3;
pub const ACPI_ENABLE: u8 = 0xf1;
pub const ACPI_DISABLE: u8 = 0xf0;

pub const PM1A_EVT_BLK: u16 = 0x0600;
pub const PM1_EVT_LEN: u8 = 4;
pub const PM1A_CNT_BLK: u16 = 0x0604;
pub const PM1_CNT_LEN: u8 = 2;
pub const PM_TMR_BLK: u16 = 0x0608;
pub const PM_TMR_LEN: u8 = 4;
pub const PM_TMR_HZ: u64 = 3_579_545;

pub const SLP_TYP_S5: u16 = 5;

/// Supported `PM1a_EN` bits: `TMR_EN` (0), `PWRBTN_EN` (8), `SLPBTN_EN` (9),
/// and `RTC_EN` (10). `GBL_EN` (5) is intentionally excluded.
const PM1_EN_MASK: u16 = 0x0701;
const PM1_CNT_SCI_EN: u16 = 0x0001;
const PM1_CNT_SLP_TYP_SHIFT: u16 = 10;
const PM1_CNT_SLP_TYP_MASK: u16 = 0x1c00;
const PM1_CNT_SLP_EN: u16 = 0x2000;

fn width_mask(width: u8) -> Result<u32, String> {
    match width {
        1 => Ok(0xff),
        2 => Ok(0xffff),
        4 => Ok(u32::MAX),
        _ => Err(format!("unsupported ACPI I/O width {width}")),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Acpi {
    smi_data: u8,
    pm1_sts: u16,
    pm1_en: u16,
    pm1_cnt: u16,
    unclocked_tmr: u32,
    power_off_request: bool,
}

impl Acpi {
    pub fn handles(port: u16) -> bool {
        matches!(port, SMI_CMD_PORT..=SMI_DATA_PORT | 0x0600..=0x0605 | 0x0608..=0x060b)
    }

    pub fn sci_enabled(&self) -> bool {
        self.pm1_cnt & PM1_CNT_SCI_EN != 0
    }

    pub fn take_power_off(&mut self) -> bool {
        std::mem::take(&mut self.power_off_request)
    }

    pub(crate) fn save_state<W: std::io::Write>(&self, w: &mut pil_cpu::savestate::Writer<W>) -> Result<(), String> {
        w.write_u8(self.smi_data)?;
        w.write_u16(self.pm1_sts)?;
        w.write_u16(self.pm1_en)?;
        w.write_u16(self.pm1_cnt)?;
        w.write_u32(self.unclocked_tmr)?;
        w.write_bool(self.power_off_request)
    }

    pub(crate) fn load_state<R: std::io::Read>(r: &mut pil_cpu::savestate::Reader<R>) -> Result<Self, String> {
        Ok(Self {
            smi_data: r.read_u8()?,
            pm1_sts: r.read_u16()?,
            pm1_en: r.read_u16()?,
            pm1_cnt: r.read_u16()?,
            unclocked_tmr: r.read_u32()?,
            power_off_request: r.read_bool()?,
        })
    }

    pub fn read(&mut self, port: u16, width: u8, timer_ticks: Option<u32>) -> Result<u32, String> {
        let mask = width_mask(width)?;
        let end = port
            .checked_add(u16::from(width))
            .ok_or_else(|| format!("ACPI read overflow at port {port:04X}h"))?;
        match port {
            SMI_CMD_PORT if width == 1 => Ok(0),
            SMI_DATA_PORT if width == 1 => Ok(u32::from(self.smi_data)),
            0x0600..=0x0603 if end <= 0x0604 && (width != 4 || port == 0x0600) => {
                let raw = u32::from(self.pm1_sts) | (u32::from(self.pm1_en) << 16);
                let shift = (port - PM1A_EVT_BLK) * 8;
                Ok((raw >> shift) & mask)
            }
            0x0604..=0x0605 if width <= 2 && end <= 0x0606 => {
                let raw = u32::from(self.pm1_cnt & !PM1_CNT_SLP_EN);
                let shift = (port - PM1A_CNT_BLK) * 8;
                Ok((raw >> shift) & mask)
            }
            0x0608..=0x060b if end <= 0x060c => {
                let val = match timer_ticks {
                    Some(t) => t & 0x00ff_ffff,
                    None => {
                        let cur = self.unclocked_tmr & 0x00ff_ffff;
                        self.unclocked_tmr = self.unclocked_tmr.wrapping_add(1) & 0x00ff_ffff;
                        cur
                    }
                };
                let shift = (port - PM_TMR_BLK) * 8;
                Ok((val >> shift) & mask)
            }
            _ => Err(format!("unsupported ACPI {width}-byte read at port {port:04X}h")),
        }
    }

    pub fn write(&mut self, port: u16, width: u8, value: u32) -> Result<(), String> {
        let mask = width_mask(width)?;
        let end = port
            .checked_add(u16::from(width))
            .ok_or_else(|| format!("ACPI write overflow at port {port:04X}h"))?;
        let val = value & mask;
        match port {
            SMI_CMD_PORT if width == 1 => {
                match val as u8 {
                    ACPI_ENABLE => {
                        self.pm1_cnt |= PM1_CNT_SCI_EN;
                        self.pm1_sts = 0;
                        self.pm1_en = 0;
                    }
                    ACPI_DISABLE => {
                        self.pm1_cnt &= !PM1_CNT_SCI_EN;
                    }
                    _ => {}
                }
                Ok(())
            }
            SMI_DATA_PORT if width == 1 => {
                self.smi_data = val as u8;
                Ok(())
            }
            0x0600..=0x0603 if end <= 0x0604 && (width != 4 || port == 0x0600) => {
                let shift = (port - PM1A_EVT_BLK) * 8;
                let full_mask = mask << shift;
                let full_val = val << shift;
                let sts_written = (full_val & full_mask) as u16;
                self.pm1_sts &= !sts_written;
                let en_mask = ((full_mask >> 16) & 0xffff) as u16;
                let en_val = ((full_val >> 16) & 0xffff) as u16;
                self.pm1_en = ((self.pm1_en & !en_mask) | (en_val & en_mask)) & PM1_EN_MASK;
                Ok(())
            }
            0x0604..=0x0605 if width <= 2 && end <= 0x0606 => {
                let shift = (port - PM1A_CNT_BLK) * 8;
                let byte_mask = (mask as u16) << shift;
                let merged = (self.pm1_cnt & !byte_mask) | ((val as u16) << shift);
                self.pm1_cnt = merged & (PM1_CNT_SCI_EN | PM1_CNT_SLP_TYP_MASK);
                if merged & PM1_CNT_SLP_EN != 0
                    && ((merged & PM1_CNT_SLP_TYP_MASK) >> PM1_CNT_SLP_TYP_SHIFT) == SLP_TYP_S5
                {
                    self.power_off_request = true;
                }
                Ok(())
            }
            0x0608..=0x060b if end <= 0x060c => Ok(()),
            _ => Err(format!("unsupported ACPI {width}-byte write at port {port:04X}h")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smi_cmd_toggles_sci_and_clears_pm1_event_registers() {
        let mut a = Acpi::default();
        assert!(!a.sci_enabled());
        assert_eq!(a.read(PM1A_CNT_BLK, 2, None).unwrap(), 0);
        a.pm1_sts = 0x0101;
        a.write(PM1A_EVT_BLK + 2, 2, 0x0101).unwrap();
        assert_eq!(a.read(PM1A_EVT_BLK + 2, 2, None).unwrap(), 0x0101);
        a.write(SMI_CMD_PORT, 1, u32::from(ACPI_ENABLE)).unwrap();
        assert!(a.sci_enabled());
        assert_eq!(a.read(PM1A_CNT_BLK, 2, None).unwrap(), 1);
        assert_eq!(a.read(PM1A_EVT_BLK, 4, None).unwrap(), 0);
        a.write(SMI_CMD_PORT, 1, 0x42).unwrap();
        assert!(a.sci_enabled());
        a.write(SMI_DATA_PORT, 1, 0xab).unwrap();
        assert_eq!(a.read(SMI_DATA_PORT, 1, None).unwrap(), 0xab);
        assert_eq!(a.read(SMI_CMD_PORT, 1, None).unwrap(), 0);
        a.write(SMI_CMD_PORT, 1, u32::from(ACPI_DISABLE)).unwrap();
        assert!(!a.sci_enabled());
    }

    #[test]
    fn pm1_sts_is_write_one_to_clear_and_en_masks_global_lock() {
        let mut a = Acpi::default();
        a.pm1_sts = 0x0521;
        a.write(PM1A_EVT_BLK, 2, 0x0021).unwrap();
        assert_eq!(a.read(PM1A_EVT_BLK, 2, None).unwrap(), 0x0500);
        a.write(PM1A_EVT_BLK, 1, 0x00).unwrap();
        a.write(PM1A_EVT_BLK + 1, 1, 0x01).unwrap();
        assert_eq!(a.read(PM1A_EVT_BLK, 2, None).unwrap(), 0x0400);
        a.write(PM1A_EVT_BLK + 2, 2, 0xffff).unwrap();
        assert_eq!(a.read(PM1A_EVT_BLK + 2, 2, None).unwrap(), u32::from(PM1_EN_MASK));
        assert_eq!(a.read(PM1A_EVT_BLK + 2, 2, None).unwrap() & 0x0020, 0);
        a.write(PM1A_EVT_BLK, 4, (0x0001u32 << 16) | 0x0400).unwrap();
        assert_eq!(a.read(PM1A_EVT_BLK, 4, None).unwrap(), 0x0001_0000);
    }

    #[test]
    fn pm_tmr_returns_24bit_clocked_and_monotonic_unclocked_values() {
        let mut a = Acpi::default();
        assert_eq!(a.read(PM_TMR_BLK, 4, Some(0x8765_4321)).unwrap(), 0x0065_4321);
        assert_eq!(a.read(PM_TMR_BLK + 1, 2, Some(0x1234_5678)).unwrap(), 0x3456);
        assert_eq!(a.read(PM_TMR_BLK, 4, None).unwrap(), 0);
        assert_eq!(a.read(PM_TMR_BLK, 4, None).unwrap(), 1);
        a.write(PM_TMR_BLK, 4, 0xffff_ffff).unwrap();
        assert_eq!(a.read(PM_TMR_BLK, 4, None).unwrap(), 2);
        assert!(a.read(PM_TMR_BLK + 1, 4, None).is_err());
        assert!(a.read(SMI_CMD_PORT, 2, None).is_err());
        assert!(a.write(PM1A_CNT_BLK, 4, 0).is_err());
    }

    #[test]
    fn pm1a_cnt_s5_requests_power_off_once_and_hides_slp_en() {
        let mut a = Acpi::default();
        a.write(SMI_CMD_PORT, 1, u32::from(ACPI_ENABLE)).unwrap();
        // Non-S5 sleep type does not request power-off.
        a.write(PM1A_CNT_BLK, 2, 0x2401).unwrap();
        assert!(!a.take_power_off());
        assert_eq!(a.read(PM1A_CNT_BLK, 2, None).unwrap(), 0x0401);
        // Word write of S5 (0x3400 = SLP_EN | (5 << 10)).
        a.write(PM1A_CNT_BLK, 2, 0x3400).unwrap();
        assert_eq!(a.read(PM1A_CNT_BLK, 2, None).unwrap(), 0x1400);
        assert!(a.take_power_off());
        assert!(!a.take_power_off());
        // Byte write to high byte (0605h) preserves low SCI_EN bit.
        a.write(SMI_CMD_PORT, 1, u32::from(ACPI_ENABLE)).unwrap();
        a.write(PM1A_CNT_BLK + 1, 1, 0x34).unwrap();
        assert_eq!(a.read(PM1A_CNT_BLK, 2, None).unwrap(), 0x1401);
        assert!(a.take_power_off());
    }
}

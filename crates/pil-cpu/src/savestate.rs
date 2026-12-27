//! Binary serialization primitives and architectural CPU/memory state codecs
//! for VM save-states. Zero external dependencies; multi-byte integers are
//! little-endian and byte buffers (RAM, VRAM, planar video memory) use a
//! 4 KiB zero-page bitset so untouched pages occupy one bit each.
use crate::address::{CpuModel, SegmentAccess, SegmentCache, SystemSegment};
use crate::fpu::{Extended80, Fpu, PresentFpu, Tag, X87State};
use crate::guest::Image;
use crate::memory::{Paging, Ram};
use crate::svga_vram::SvgaVram;
use crate::vga_planar::Planar;
use crate::Cpu;
use std::io::{Read, Write};

pub const SPARSE_PAGE_BYTES: usize = 4096;
/// Sanity cap for deserialized length-prefixed buffers (2 GiB).
pub const MAX_RAM_BYTES: usize = 2 * 1024 * 1024 * 1024;
const MAX_STRING_BYTES: usize = 64 * 1024;

pub struct Writer<W> {
    inner: W,
}

impl<W: Write> Writer<W> {
    pub fn new(inner: W) -> Self {
        Self { inner }
    }

    pub fn into_inner(self) -> W {
        self.inner
    }

    pub fn write_raw(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.inner
            .write_all(bytes)
            .map_err(|e| format!("save-state write error: {e}"))
    }

    pub fn write_u8(&mut self, v: u8) -> Result<(), String> {
        self.write_raw(&[v])
    }

    pub fn write_bool(&mut self, v: bool) -> Result<(), String> {
        self.write_u8(u8::from(v))
    }

    pub fn write_u16(&mut self, v: u16) -> Result<(), String> {
        self.write_raw(&v.to_le_bytes())
    }

    pub fn write_u32(&mut self, v: u32) -> Result<(), String> {
        self.write_raw(&v.to_le_bytes())
    }

    pub fn write_u64(&mut self, v: u64) -> Result<(), String> {
        self.write_raw(&v.to_le_bytes())
    }

    pub fn write_i64(&mut self, v: i64) -> Result<(), String> {
        self.write_raw(&v.to_le_bytes())
    }

    pub fn write_f32(&mut self, v: f32) -> Result<(), String> {
        self.write_u32(v.to_bits())
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.write_u64(bytes.len() as u64)?;
        self.write_raw(bytes)
    }

    pub fn write_str(&mut self, s: &str) -> Result<(), String> {
        self.write_bytes(s.as_bytes())
    }

    pub fn write_opt_u64(&mut self, v: Option<u64>) -> Result<(), String> {
        match v {
            None => self.write_bool(false),
            Some(x) => {
                self.write_bool(true)?;
                self.write_u64(x)
            }
        }
    }

    pub fn write_opt_u32(&mut self, v: Option<u32>) -> Result<(), String> {
        match v {
            None => self.write_bool(false),
            Some(x) => {
                self.write_bool(true)?;
                self.write_u32(x)
            }
        }
    }

    pub fn write_opt_u16(&mut self, v: Option<u16>) -> Result<(), String> {
        match v {
            None => self.write_bool(false),
            Some(x) => {
                self.write_bool(true)?;
                self.write_u16(x)
            }
        }
    }

    pub fn write_opt_u8(&mut self, v: Option<u8>) -> Result<(), String> {
        match v {
            None => self.write_bool(false),
            Some(x) => {
                self.write_bool(true)?;
                self.write_u8(x)
            }
        }
    }

    pub fn write_sparse_pages(&mut self, bytes: &[u8]) -> Result<(), String> {
        let total = bytes.len();
        self.write_u64(total as u64)?;
        let n_pages = total.div_ceil(SPARSE_PAGE_BYTES);
        let bitset_len = n_pages.div_ceil(8);
        let mut bitset = vec![0u8; bitset_len];
        for (i, chunk) in bytes.chunks(SPARSE_PAGE_BYTES).enumerate() {
            if chunk.iter().any(|&b| b != 0) {
                bitset[i / 8] |= 1 << (i % 8);
            }
        }
        self.write_raw(&bitset)?;
        for (i, chunk) in bytes.chunks(SPARSE_PAGE_BYTES).enumerate() {
            if bitset[i / 8] & (1 << (i % 8)) != 0 {
                self.write_raw(chunk)?;
            }
        }
        Ok(())
    }
}

pub struct Reader<R> {
    inner: R,
}

impl<R: Read> Reader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner }
    }

    pub fn read_raw(&mut self, buf: &mut [u8]) -> Result<(), String> {
        self.inner
            .read_exact(buf)
            .map_err(|e| format!("save-state read error: {e}"))
    }

    pub fn read_u8(&mut self) -> Result<u8, String> {
        let mut b = [0u8; 1];
        self.read_raw(&mut b)?;
        Ok(b[0])
    }

    pub fn read_bool(&mut self) -> Result<bool, String> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("invalid boolean byte {other:#04x} in save-state")),
        }
    }

    pub fn read_u16(&mut self) -> Result<u16, String> {
        let mut b = [0u8; 2];
        self.read_raw(&mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    pub fn read_u32(&mut self) -> Result<u32, String> {
        let mut b = [0u8; 4];
        self.read_raw(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    pub fn read_u64(&mut self) -> Result<u64, String> {
        let mut b = [0u8; 8];
        self.read_raw(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    pub fn read_i64(&mut self) -> Result<i64, String> {
        let mut b = [0u8; 8];
        self.read_raw(&mut b)?;
        Ok(i64::from_le_bytes(b))
    }

    pub fn read_f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    pub fn read_bytes(&mut self, max_len: usize) -> Result<Vec<u8>, String> {
        let len_u64 = self.read_u64()?;
        let len = usize::try_from(len_u64)
            .map_err(|_| "byte length overflow in save-state".to_string())?;
        if len > max_len {
            return Err(format!(
                "save-state byte field length {len} exceeds limit {max_len}"
            ));
        }
        let mut buf = vec![0u8; len];
        self.read_raw(&mut buf)?;
        Ok(buf)
    }

    pub fn read_str(&mut self, max_len: usize) -> Result<String, String> {
        let cap = max_len.min(MAX_STRING_BYTES);
        let bytes = self.read_bytes(cap)?;
        String::from_utf8(bytes).map_err(|e| format!("invalid UTF-8 string in save-state: {e}"))
    }

    pub fn read_opt_u64(&mut self) -> Result<Option<u64>, String> {
        if self.read_bool()? {
            Ok(Some(self.read_u64()?))
        } else {
            Ok(None)
        }
    }

    pub fn read_opt_u32(&mut self) -> Result<Option<u32>, String> {
        if self.read_bool()? {
            Ok(Some(self.read_u32()?))
        } else {
            Ok(None)
        }
    }

    pub fn read_opt_u16(&mut self) -> Result<Option<u16>, String> {
        if self.read_bool()? {
            Ok(Some(self.read_u16()?))
        } else {
            Ok(None)
        }
    }

    pub fn read_opt_u8(&mut self) -> Result<Option<u8>, String> {
        if self.read_bool()? {
            Ok(Some(self.read_u8()?))
        } else {
            Ok(None)
        }
    }

    pub fn read_sparse_pages(&mut self, max_len: usize) -> Result<Vec<u8>, String> {
        let total_u64 = self.read_u64()?;
        let total = usize::try_from(total_u64)
            .map_err(|_| "sparse buffer length overflow in save-state".to_string())?;
        if total > max_len {
            return Err(format!(
                "save-state sparse buffer length {total} exceeds limit {max_len}"
            ));
        }
        let n_pages = total.div_ceil(SPARSE_PAGE_BYTES);
        let bitset_len = n_pages.div_ceil(8);
        let mut bitset = vec![0u8; bitset_len];
        self.read_raw(&mut bitset)?;
        let mut out = vec![0u8; total];
        for (i, chunk) in out.chunks_mut(SPARSE_PAGE_BYTES).enumerate() {
            if bitset[i / 8] & (1 << (i % 8)) != 0 {
                self.read_raw(chunk)?;
            }
        }
        Ok(out)
    }
}

pub fn save_cpu<W: Write>(cpu: &Cpu, w: &mut Writer<W>) -> Result<(), String> {
    for &r in &cpu.regs {
        w.write_u32(r)?;
    }
    w.write_u32(cpu.eflags)?;
    w.write_u32(cpu.undefined_flags)?;
    w.write_u32(cpu.eip)
}

pub fn load_cpu<R: Read>(r: &mut Reader<R>) -> Result<Cpu, String> {
    let mut regs = [0u32; 8];
    for slot in &mut regs {
        *slot = r.read_u32()?;
    }
    Ok(Cpu {
        regs,
        eflags: r.read_u32()?,
        undefined_flags: r.read_u32()?,
        eip: r.read_u32()?,
    })
}

fn save_segment_cache<W: Write>(seg: &SegmentCache, w: &mut Writer<W>) -> Result<(), String> {
    w.write_u32(seg.base)?;
    w.write_u32(seg.limit)?;
    match seg.access {
        SegmentAccess::Unusable => w.write_u8(0),
        SegmentAccess::Data {
            writable,
            expand_down,
            big,
            dpl,
        } => {
            w.write_u8(1)?;
            w.write_bool(writable)?;
            w.write_bool(expand_down)?;
            w.write_bool(big)?;
            w.write_u8(dpl)
        }
        SegmentAccess::Code {
            readable,
            conforming,
            big,
            dpl,
        } => {
            w.write_u8(2)?;
            w.write_bool(readable)?;
            w.write_bool(conforming)?;
            w.write_bool(big)?;
            w.write_u8(dpl)
        }
    }
}

fn load_segment_cache<R: Read>(r: &mut Reader<R>) -> Result<SegmentCache, String> {
    let base = r.read_u32()?;
    let limit = r.read_u32()?;
    let access = match r.read_u8()? {
        0 => SegmentAccess::Unusable,
        1 => SegmentAccess::Data {
            writable: r.read_bool()?,
            expand_down: r.read_bool()?,
            big: r.read_bool()?,
            dpl: r.read_u8()?,
        },
        2 => SegmentAccess::Code {
            readable: r.read_bool()?,
            conforming: r.read_bool()?,
            big: r.read_bool()?,
            dpl: r.read_u8()?,
        },
        other => return Err(format!("invalid segment access tag {other} in save-state")),
    };
    Ok(SegmentCache {
        base,
        limit,
        access,
    })
}

fn save_system_segment<W: Write>(seg: &SystemSegment, w: &mut Writer<W>) -> Result<(), String> {
    w.write_u16(seg.selector)?;
    w.write_u32(seg.base)?;
    w.write_u32(seg.limit)?;
    w.write_u8(seg.kind)
}

fn load_system_segment<R: Read>(r: &mut Reader<R>) -> Result<SystemSegment, String> {
    Ok(SystemSegment {
        selector: r.read_u16()?,
        base: r.read_u32()?,
        limit: r.read_u32()?,
        kind: r.read_u8()?,
    })
}

pub fn save_image<W: Write>(img: &Image, w: &mut Writer<W>) -> Result<(), String> {
    w.write_u32(img.fetch_base)?;
    w.write_u32(img.start)?;
    w.write_u32(img.end)?;
    w.write_u32(img.system.len() as u32)?;
    for &(lo, hi) in &img.system {
        w.write_u32(lo)?;
        w.write_u32(hi)?;
    }
    for seg in &img.segments {
        save_segment_cache(seg, w)?;
    }
    for &sel in &img.selectors {
        w.write_u16(sel)?;
    }
    w.write_u16(img.msw)?;
    w.write_bool(img.real_mode)?;
    w.write_u8(img.ss_shadow)?;
    w.write_u8(img.sti_shadow)?;
    for &(lim, base) in &img.tables {
        w.write_u16(lim)?;
        w.write_u32(base)?;
    }
    for &cr in &img.controls {
        w.write_u32(cr)?;
    }
    match img.flag_checkpoint {
        None => w.write_bool(false)?,
        Some((a, b, c)) => {
            w.write_bool(true)?;
            w.write_u32(a)?;
            w.write_u32(b)?;
            w.write_u32(c)?;
        }
    }
    for sys in &img.ldt_tr {
        save_system_segment(sys, w)?;
    }
    w.write_bool(img.paging)?;
    for &d in &img.debug {
        w.write_u32(d)?;
    }
    w.write_u8(img.cpu_model as u8)?;
    w.write_u16(img.cr0_hi)?;
    w.write_u32(img.cr4)
}

pub fn load_image<R: Read>(r: &mut Reader<R>) -> Result<Image, String> {
    let fetch_base = r.read_u32()?;
    let start = r.read_u32()?;
    let end = r.read_u32()?;
    let mut system = [(0u32, 0u32); crate::guest::SYSTEM_RANGES];
    let n_sys = r.read_u32()? as usize;
    if n_sys != system.len() {
        return Err(format!(
            "save-state system range count {n_sys} != expected {}",
            system.len()
        ));
    }
    for slot in &mut system {
        *slot = (r.read_u32()?, r.read_u32()?);
    }
    let mut segments = [SegmentCache::real_mode(0); 6];
    for slot in &mut segments {
        *slot = load_segment_cache(r)?;
    }
    let mut selectors = [0u16; 6];
    for slot in &mut selectors {
        *slot = r.read_u16()?;
    }
    let msw = r.read_u16()?;
    let real_mode = r.read_bool()?;
    let ss_shadow = r.read_u8()?;
    let sti_shadow = r.read_u8()?;
    let tables = [
        (r.read_u16()?, r.read_u32()?),
        (r.read_u16()?, r.read_u32()?),
    ];
    let controls = [r.read_u32()?, r.read_u32()?];
    let flag_checkpoint = if r.read_bool()? {
        Some((r.read_u32()?, r.read_u32()?, r.read_u32()?))
    } else {
        None
    };
    let ldt_tr = [load_system_segment(r)?, load_system_segment(r)?];
    let paging = r.read_bool()?;
    let mut debug = [0u32; 6];
    for slot in &mut debug {
        *slot = r.read_u32()?;
    }
    let cpu_model = match r.read_u8()? {
        0 => CpuModel::I386,
        1 => CpuModel::I486Dx,
        2 => CpuModel::I586,
        3 => CpuModel::I686,
        other => return Err(format!("invalid CPU model tag {other} in save-state")),
    };
    let cr0_hi = r.read_u16()?;
    let cr4 = r.read_u32()?;
    Ok(Image {
        fetch_base,
        start,
        end,
        system,
        segments,
        selectors,
        msw,
        real_mode,
        ss_shadow,
        sti_shadow,
        tables,
        controls,
        flag_checkpoint,
        ldt_tr,
        paging,
        debug,
        cpu_model,
        cr0_hi,
        cr4,
    })
}

pub fn save_fpu<W: Write>(fpu: &Fpu, w: &mut Writer<W>) -> Result<(), String> {
    match fpu {
        Fpu::Absent(_) => w.write_u8(0),
        Fpu::Present(present) => {
            w.write_u8(1)?;
            let st = &present.state;
            for reg in st.raw_registers() {
                w.write_u64(reg.significand)?;
                w.write_u16(reg.sign_exponent)?;
            }
            for &tag in st.raw_tags() {
                w.write_u8(tag as u8)?;
            }
            w.write_u16(st.control)?;
            w.write_u16(st.status)?;
            w.write_u32(st.instruction_pointer)?;
            w.write_u16(st.instruction_selector)?;
            w.write_u32(st.operand_pointer)?;
            w.write_u16(st.operand_selector)?;
            w.write_u16(st.last_opcode)?;
            w.write_bool(present.error_irq)?;
            w.write_bool(present.busy)?;
            w.write_bool(present.native_ne)
        }
    }
}

pub fn load_fpu<R: Read>(r: &mut Reader<R>) -> Result<Fpu, String> {
    match r.read_u8()? {
        0 => Ok(Fpu::default()),
        1 => {
            let mut registers = [Extended80::default(); 8];
            for slot in &mut registers {
                let significand = r.read_u64()?;
                let sign_exponent = r.read_u16()?;
                *slot = Extended80::from_bits(significand, sign_exponent);
            }
            let mut tags = [Tag::Empty; 8];
            for slot in &mut tags {
                *slot = match r.read_u8()? {
                    0 => Tag::Valid,
                    1 => Tag::Zero,
                    2 => Tag::Special,
                    3 => Tag::Empty,
                    other => return Err(format!("invalid FPU tag {other} in save-state")),
                };
            }
            let control = r.read_u16()?;
            let status = r.read_u16()?;
            let instruction_pointer = r.read_u32()?;
            let instruction_selector = r.read_u16()?;
            let operand_pointer = r.read_u32()?;
            let operand_selector = r.read_u16()?;
            let last_opcode = r.read_u16()?;
            let error_irq = r.read_bool()?;
            let busy = r.read_bool()?;
            let native_ne = r.read_bool()?;
            let state = X87State::from_parts(
                registers,
                tags,
                control,
                status,
                instruction_pointer,
                instruction_selector,
                operand_pointer,
                operand_selector,
                last_opcode,
            );
            Ok(Fpu::Present(PresentFpu {
                state,
                error_irq,
                busy,
                native_ne,
            }))
        }
        other => Err(format!("invalid FPU tag {other} in save-state")),
    }
}

pub fn save_planar<W: Write>(planar: &Planar, w: &mut Writer<W>) -> Result<(), String> {
    w.write_u64(planar.plane_size() as u64)?;
    w.write_u16(planar.bank())?;
    for &b in &planar.latch_bytes() {
        w.write_u8(b)?;
    }
    w.write_raw(&planar.seq)?;
    w.write_raw(&planar.gc)?;
    w.write_u8(planar.seq_index)?;
    w.write_u8(planar.gc_index)?;
    w.write_sparse_pages(planar.raw_planes())
}

pub fn load_planar<R: Read>(r: &mut Reader<R>) -> Result<Planar, String> {
    let plane_size = usize::try_from(r.read_u64()?)
        .map_err(|_| "planar plane_size overflow in save-state".to_string())?;
    if !(crate::vga_planar::PLANE..=16 * 1024 * 1024).contains(&plane_size) {
        return Err(format!("invalid planar plane_size {plane_size}"));
    }
    let bank = r.read_u16()?;
    let mut latch = [0u8; 4];
    r.read_raw(&mut latch)?;
    let mut seq = [0u8; 5];
    r.read_raw(&mut seq)?;
    let mut gc = [0u8; 9];
    r.read_raw(&mut gc)?;
    let seq_index = r.read_u8()?;
    let gc_index = r.read_u8()?;
    let planes = r.read_sparse_pages(64 * 1024 * 1024)?;
    if planes.len() != plane_size * 4 {
        return Err(format!(
            "planar byte count {} != 4 * {plane_size}",
            planes.len()
        ));
    }
    Ok(Planar::from_parts(
        planes,
        plane_size,
        usize::from(bank) * crate::vga_planar::PLANE,
        latch,
        seq,
        gc,
        seq_index,
        gc_index,
    ))
}

pub fn save_svga<W: Write>(svga: &SvgaVram, w: &mut Writer<W>) -> Result<(), String> {
    w.write_sparse_pages(svga.bytes())?;
    w.write_u16(svga.bank())?;
    w.write_bool(svga.banked())?;
    w.write_bool(svga.lfb())
}

pub fn load_svga<R: Read>(r: &mut Reader<R>) -> Result<SvgaVram, String> {
    let vram = r.read_sparse_pages(crate::svga_vram::VRAM_BYTES)?;
    if vram.len() != crate::svga_vram::VRAM_BYTES {
        return Err("invalid SVGA memory size".into());
    }
    let bank = r.read_u16()?;
    let banked = r.read_bool()?;
    let lfb = r.read_bool()?;
    Ok(SvgaVram::from_parts(vram, bank, banked, lfb))
}

pub fn save_ram<W: Write>(ram: &mut Ram, w: &mut Writer<W>) -> Result<(), String> {
    ram.save_state(w)
}

pub fn load_ram<R: Read>(r: &mut Reader<R>) -> Result<Ram, String> {
    Ram::load_state(r)
}

pub(crate) fn save_paging<W: Write>(
    paging: Option<Paging>,
    w: &mut Writer<W>,
) -> Result<(), String> {
    match paging {
        None => w.write_bool(false),
        Some(p) => {
            w.write_bool(true)?;
            w.write_u32(p.directory)?;
            w.write_bool(p.user)?;
            w.write_bool(p.wp)
        }
    }
}

pub(crate) fn load_paging<R: Read>(r: &mut Reader<R>) -> Result<Option<Paging>, String> {
    if !r.read_bool()? {
        return Ok(None);
    }
    Ok(Some(Paging {
        directory: r.read_u32()?,
        user: r.read_bool()?,
        wp: r.read_bool()?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::SYSTEM_RANGES;

    #[test]
    fn sparse_pages_round_trip_and_skip_zeros() {
        let mut data = vec![0u8; 4096 * 16 + 137];
        data[5] = 0xab;
        data[4096 * 7 + 100] = 0x42;
        let last = data.len() - 1;
        data[last] = 0xfe;

        let mut buf = Vec::new();
        let mut w = Writer::new(&mut buf);
        w.write_sparse_pages(&data).unwrap();
        // Only 3 pages non-zero (~12 KiB) out of ~65 KiB.
        assert!(
            buf.len() < 13_000,
            "sparse encoding was {} bytes",
            buf.len()
        );

        let mut r = Reader::new(buf.as_slice());
        let restored = r.read_sparse_pages(MAX_RAM_BYTES).unwrap();
        assert_eq!(restored, data);
    }

    #[test]
    fn cpu_image_fpu_and_ram_round_trip() {
        let cpu = Cpu {
            regs: [1, 2, 3, 4, 5, 6, 7, 8],
            eflags: 0x246,
            undefined_flags: 0x10,
            eip: 0x1234,
        };
        let image = Image {
            fetch_base: 0,
            start: 0,
            end: 0x10_0000,
            system: [(0, 0); SYSTEM_RANGES],
            segments: [SegmentCache::real_mode(0x1000); 6],
            selectors: [0x1000; 6],
            msw: 0x11,
            real_mode: false,
            ss_shadow: 1,
            sti_shadow: 2,
            tables: [(0x3ff, 0), (0x7ff, 0x2000)],
            controls: [0x3000, 0x4000],
            flag_checkpoint: Some((0x11, 0x22, 0x33)),
            ldt_tr: [SystemSegment {
                selector: 8,
                base: 0x5000,
                limit: 0xff,
                kind: 2,
            }; 2],
            paging: true,
            debug: crate::address::DEBUG_RESET,
            cpu_model: CpuModel::I686,
            cr0_hi: 1,
            cr4: 0x10,
        };
        let mut fpu = Fpu::present();
        fpu.set_error_irq(true);
        fpu.state_mut()
            .unwrap()
            .push(Extended80::from_bits(0x8000_0000_0000_0000, 0x3fff))
            .unwrap();

        let mut ram = Ram::new(256 * 1024);
        ram.store(0x1000, crate::MemWidth::Dword, 0xdead_beef)
            .unwrap();
        ram.rom(0x20000, 0x4000).unwrap();
        ram.set_a20_enabled(false);
        let mut planar = Planar::new();
        planar.poke(1, 123, 0x5a);
        ram.set_planar(Some(planar));
        let mut svga = SvgaVram::new();
        svga.write_at(4099, 0x77);
        svga.set_bank(3);
        ram.set_svga(Some(svga));

        let mut buf = Vec::new();
        {
            let mut w = Writer::new(&mut buf);
            save_cpu(&cpu, &mut w).unwrap();
            save_image(&image, &mut w).unwrap();
            save_fpu(&fpu, &mut w).unwrap();
            save_ram(&mut ram, &mut w).unwrap();
        }
        let mut r = Reader::new(buf.as_slice());
        assert_eq!(load_cpu(&mut r).unwrap(), cpu);
        assert_eq!(load_image(&mut r).unwrap(), image);
        let fpu2 = load_fpu(&mut r).unwrap();
        assert_eq!(fpu2.state().unwrap().st(0), fpu.state().unwrap().st(0));
        let ram2 = load_ram(&mut r).unwrap();
        assert_eq!(
            ram2.load(0x1000, crate::MemWidth::Dword).unwrap(),
            0xdead_beef
        );
        assert!(!ram2.a20_enabled());
        assert_eq!(ram2.planar().unwrap().peek(1, 123), 0x5a);
        assert_eq!(ram2.svga().unwrap().read_at(4099), 0x77);
        assert_eq!(ram2.svga().unwrap().bank(), 3);
    }

    #[test]
    fn truncated_and_invalid_states_fail_cleanly() {
        let mut r = Reader::new(&[1u8, 2, 3][..]);
        assert!(load_cpu(&mut r).is_err());

        let mut r = Reader::new(&[2u8][..]);
        assert!(r.read_bool().is_err());
    }
}

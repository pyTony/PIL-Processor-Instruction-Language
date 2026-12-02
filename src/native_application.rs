//! Ahead-of-time application calls into the shared native CPU forms.
//!
//! The compiler is the same for every input. Application output contains only
//! prepared state, resources, instruction arguments and an address dispatcher;
//! CPU formulas and DOS execution stay in this library.
use crate::{
    address::{self, Address16, EffectiveAddress, Gpr, SegmentRegister},
    dos,
    guest::{Decoded, GuestError, Image, Operation},
    precompiled, Cpu, ExecError, FlowContext, Program, Ram, View,
};
use crate::dos::LoadedOps;
#[cfg(feature = "dine-library")]
use std::ffi::c_char;
use std::{cell::OnceCell, path::Path, rc::Rc};

const MAGIC: &[u8; 8] = b"PILAPP02";
const MAX_RECORDS: usize = dos::MAX_FILE + 1024 * 1024;
const MAX_ARTIFACT_BYTES: usize = 256 * 1024 * 1024;
const RESOURCE: u32 = 1 << 31;
pub(crate) type Dispatch = unsafe extern "C" fn(u32) -> u32;

#[derive(Clone)]
struct Record {
    offset: u32,
    length: u8,
    partial: bool,
    dst: View,
    src: View,
    displacement: i32,
    displacement_bits: u8,
    effective: Option<(EffectiveAddress, Option<SegmentRegister>)>,
    label: String,
    native: precompiled::Native,
}
pub(crate) struct Application {
    name: String,
    image: Vec<u8>,
    resource: Vec<u8>,
    records: Vec<Record>,
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or("application size overflow")?;
        let out = self
            .data
            .get(self.at..end)
            .ok_or("truncated native application")?;
        self.at = end;
        Ok(out)
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn varint(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let b = self.byte()?;
            value |= u32::from(b & 0x7f)
                .checked_shl(shift)
                .filter(|v| v >> shift == u32::from(b & 0x7f))
                .ok_or("native application varint overflow")?;
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("native application varint too long".into())
    }
    fn dword(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn qword(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}
fn register(n: u8) -> Result<Option<Gpr>, String> {
    Ok(match n {
        0 => Some(Gpr::Eax),
        1 => Some(Gpr::Ecx),
        2 => Some(Gpr::Edx),
        3 => Some(Gpr::Ebx),
        4 => Some(Gpr::Esp),
        5 => Some(Gpr::Ebp),
        6 => Some(Gpr::Esi),
        7 => Some(Gpr::Edi),
        255 => None,
        _ => return Err("invalid prepared register".into()),
    })
}
fn segment(n: u8) -> Result<Option<SegmentRegister>, String> {
    Ok(match n {
        0 => Some(SegmentRegister::Es),
        1 => Some(SegmentRegister::Cs),
        2 => Some(SegmentRegister::Ss),
        3 => Some(SegmentRegister::Ds),
        4 => Some(SegmentRegister::Fs),
        5 => Some(SegmentRegister::Gs),
        255 => None,
        _ => return Err("invalid prepared segment".into()),
    })
}
fn view(r: &mut Reader<'_>) -> Result<View, String> {
    let register = r.byte()? as usize;
    let low = r.byte()?;
    let width = r.byte()?;
    if register >= 8
        || !matches!(width, 8 | 16 | 32)
        || low > 24
        || u16::from(low) + u16::from(width) > 32
    {
        return Err("invalid prepared binding".into());
    }
    Ok(View {
        register,
        low,
        width,
    })
}

impl Application {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_ARTIFACT_BYTES {
            return Err("native application exceeds size bound".into());
        }
        let mut r = Reader { data: bytes, at: 0 };
        if r.take(8)? != MAGIC {
            return Err("unsupported native application format".into());
        }
        let image_len = r.dword()? as usize;
        let resource_len = r.dword()? as usize;
        let count = r.dword()? as usize;
        if image_len > dos::MAX_FILE || resource_len > dos::MAX_FILE || count > MAX_RECORDS {
            return Err("native application exceeds image/record bounds".into());
        }
        let name_len = r.word()? as usize;
        let name = std::str::from_utf8(r.take(name_len)?)
            .map_err(|_| "invalid native application name")?
            .to_string();
        let image = r.take(image_len)?.to_vec();
        let resource = r.take(resource_len)?.to_vec();
        let initial = dos::load(&image, &name)?;
        if initial.dos.relocations != 0 {
            return Err("prepared startup must not contain relocation work".into());
        }
        // Identical instruction forms are stored once and referenced by every
        // byte offset (module or resource) that decodes to them.
        let unique_count = r.dword()? as usize;
        if unique_count > count {
            return Err("native application has more forms than entries".into());
        }
        let mut unique: Vec<Record> = Vec::with_capacity(unique_count);
        for _ in 0..unique_count {
            let length = r.byte()?;
            let partial = match r.byte()? {
                0 => false,
                1 => true,
                _ => return Err("invalid prepared repeat flag".into()),
            };
            if length == 0 || length > 15 {
                return Err("invalid prepared instruction extent/order".into());
            }
            let dst = view(&mut r)?;
            let src = view(&mut r)?;
            let displacement = r.dword()? as i32;
            let displacement_bits = r.byte()?;
            if !matches!(displacement_bits, 0 | 8 | 16 | 32) {
                return Err("invalid prepared branch width".into());
            }
            let effective = match r.byte()? {
                0 => None,
                1 => {
                    let form = match r.byte()? {
                        0 => Address16::BxSi,
                        1 => Address16::BxDi,
                        2 => Address16::BpSi,
                        3 => Address16::BpDi,
                        4 => Address16::Si,
                        5 => Address16::Di,
                        6 => Address16::Bp,
                        7 => Address16::Bx,
                        8 => Address16::Direct,
                        _ => return Err("invalid prepared 16-bit address".into()),
                    };
                    let displacement = r.word()?;
                    Some((
                        EffectiveAddress::Bits16 { form, displacement },
                        segment(r.byte()?)?,
                    ))
                }
                2 => {
                    let base = register(r.byte()?)?;
                    let index = register(r.byte()?)?;
                    let scale = r.byte()?;
                    let displacement = r.dword()?;
                    if !matches!(scale, 1 | 2 | 4 | 8)
                        || index == Some(Gpr::Esp)
                        || (index.is_none() && scale != 1)
                    {
                        return Err("invalid prepared 32-bit address".into());
                    }
                    Some((
                        EffectiveAddress::Bits32 {
                            base,
                            index,
                            scale,
                            displacement,
                        },
                        segment(r.byte()?)?,
                    ))
                }
                _ => return Err("invalid prepared address kind".into()),
            };
            let lo = r.qword()?;
            let hi = r.qword()?;
            let n = r.word()? as usize;
            if n > 4096 {
                return Err("too many native constant arguments".into());
            }
            let mut constants = Vec::with_capacity(n);
            for _ in 0..n {
                constants.push(r.qword()?);
            }
            let native = precompiled::prepared(u128::from(lo) | (u128::from(hi) << 64), &constants)
                .ok_or(
                    "shared native form unavailable; rebuild the application with this library",
                )?;
            let len = r.byte()? as usize;
            let label = std::str::from_utf8(r.take(len)?)
                .map_err(|_| "invalid prepared instruction label")?
                .to_string();
            unique.push(Record {
                offset: 0,
                length,
                partial,
                dst,
                src,
                displacement,
                displacement_bits,
                effective,
                label,
                native,
            });
        }
        let mut records = Vec::with_capacity(count);
        let mut previous: Option<u32> = None;
        for _ in 0..count {
            let delta = r.varint()?;
            let offset = match previous {
                None => delta,
                Some(p) if delta > 0 => p
                    .checked_add(delta)
                    .ok_or("invalid prepared instruction extent/order")?,
                Some(_) => return Err("invalid prepared instruction extent/order".into()),
            };
            previous = Some(offset);
            let form = r.varint()? as usize;
            let mut record = unique
                .get(form)
                .ok_or("invalid prepared instruction form index")?
                .clone();
            let extent = if offset & RESOURCE != 0 {
                resource.len()
            } else {
                initial.dos.module_bytes
            };
            if (offset & !RESOURCE) as usize + usize::from(record.length) > extent {
                return Err("invalid prepared instruction extent/order".into());
            }
            record.offset = offset;
            records.push(record);
        }
        if r.at != bytes.len() {
            return Err("trailing native application data".into());
        }
        Ok(Self {
            name,
            image,
            resource,
            records,
        })
    }
    pub(crate) fn attach(
        self,
        session: &mut dos::session::Session,
        dispatch: Option<Dispatch>,
    ) -> Result<(), String> {
        let p = session.machine_mut().ok_or("session state lost")?;
        let start = p.dos.module_base as usize;
        let original = p.ram.bytes()[start..start + p.dos.module_bytes].to_vec();
        // Read-only executable resources (including overlays) remain available
        // to ordinary DOS file reads without an external original file.
        p.dos.own_file = std::sync::Arc::new(self.resource);
        let resource = p.dos.own_file.clone();
        p.ram
            .track_resource(std::sync::Arc::as_ptr(&resource) as usize);
        p.blocks.mode = Some(precompiled::Mode::Off);
        let module_base = p.dos.module_base;
        session.set_backend(Box::new(Backend {
            records: self.records,
            original,
            resource,
            module_base,
            dispatch,
            last: None,
            count: 0,
            blocks: 0,
            instructions: 0,
            reference: [0; 4],
            pending: None,
            sites: Default::default(),
        }));
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reference {
    Modified,
    Unavailable,
    Unprepared,
    Context,
}
impl Reference {
    fn name(self) -> &'static str {
        match self {
            Self::Modified => "modified",
            Self::Unavailable => "unavailable",
            Self::Unprepared => "unprepared",
            Self::Context => "context",
        }
    }
}
struct Backend {
    records: Vec<Record>,
    original: Vec<u8>,
    resource: std::sync::Arc<Vec<u8>>,
    module_base: u32,
    dispatch: Option<Dispatch>,
    last: Option<Rc<Decoded>>,
    count: u64,
    blocks: u64,
    instructions: u64,
    reference: [u64; 4],
    pending: Option<(Reference, u16, u32)>,
    sites: std::collections::BTreeMap<(u16, u32, Reference), u64>,
}
impl Backend {
    fn reason(&self, image: &Image, ram: &Ram, ip: u32, length: u32) -> Reference {
        if !image.real_mode
            || image.paging
            || image.segments[1].default_32()
            || matches!(
                image.segments[2].access,
                address::SegmentAccess::Data { big: true, .. }
            )
        {
            return Reference::Context;
        }
        let Some(linear) = image.segments[1].base.checked_add(ip) else {
            return Reference::Context;
        };
        let initial = linear
            .checked_sub(self.module_base)
            .filter(|n| (*n as usize) < self.original.len());
        let resource = ram
            .resource_origin(linear)
            .filter(|(id, _)| *id == std::sync::Arc::as_ptr(&self.resource) as usize)
            .map(|(_, offset)| RESOURCE | offset);
        let Ok(current) = image.fetch_signature(ram, ip, length) else {
            return Reference::Unprepared;
        };
        let mut changed = false;
        for offset in [initial, resource].into_iter().flatten() {
            let at = (offset & !RESOURCE) as usize;
            let original = if offset & RESOURCE != 0 {
                self.resource.as_slice()
            } else {
                self.original.as_slice()
            };
            if let Some(expected) = original.get(at..at + length as usize) {
                if current[..length as usize] == *expected {
                    return Reference::Unavailable;
                }
                changed = true;
            }
        }
        if changed {
            Reference::Modified
        } else {
            Reference::Unprepared
        }
    }
    fn record(&self, image: &Image, ram: &Ram, ip: u32) -> Option<Result<&Record, GuestError>> {
        if !image.real_mode
            || image.paging
            || image.segments[1].default_32()
            || matches!(
                image.segments[2].access,
                address::SegmentAccess::Data { big: true, .. }
            )
        {
            return None;
        }
        let linear = image.segments[1].base.checked_add(ip)?;
        let initial = linear
            .checked_sub(self.module_base)
            .filter(|n| (*n as usize) < self.original.len());
        let resource = ram
            .resource_origin(linear)
            .filter(|(id, _)| *id == std::sync::Arc::as_ptr(&self.resource) as usize)
            .map(|(_, offset)| RESOURCE | offset);
        for offset in [initial, resource].into_iter().flatten() {
            let index = match self.dispatch {
                Some(dispatch) => unsafe { dispatch(offset) },
                None => self
                    .records
                    .binary_search_by_key(&offset, |r| r.offset)
                    .map_or(u32::MAX, |i| i as u32),
            };
            if index == u32::MAX {
                continue;
            }
            let Some(record) = self
                .records
                .get(index as usize)
                .filter(|r| r.offset == offset)
            else {
                return Some(Err(GuestError::Decode(
                    "invalid native application dispatch".into(),
                )));
            };
            let bytes = match image.fetch_signature(ram, ip, u32::from(record.length)) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            if crate::block_compiler::engine::answered_by_loop(&bytes[..record.length as usize]) {
                continue;
            }
            let original = if offset & RESOURCE != 0 {
                self.resource.as_slice()
            } else {
                self.original.as_slice()
            };
            let at = (offset & !RESOURCE) as usize;
            if bytes[..record.length as usize] == original[at..at + record.length as usize] {
                return Some(Ok(record));
            }
        }
        None
    }
}
fn context(
    record: &Record,
    image: &Image,
    ip: u32,
) -> (FlowContext, Option<address::AddressContext>) {
    let flow = FlowContext {
        next_eip: ip + u32::from(record.length),
        displacement: record.displacement,
        displacement_bits: record.displacement_bits,
        code_limit: image.segments[1].limit,
    };
    let address = record
        .effective
        .map(|(effective, override_segment)| address::AddressContext {
            effective,
            override_segment,
            segments: image.segments,
        });
    (flow, address)
}
impl Backend {
    fn block_one(
        &mut self,
        image: &Image,
        cpu: &mut Cpu,
        ram: &mut Ram,
        machine: &mut address::SegmentState,
    ) -> Option<(usize, Result<(), ExecError>)> {
        let record = self.record(image, ram, cpu.eip)?.ok()?;
        if record.partial {
            return None;
        }
        let (flow, address) = context(record, image, cpu.eip);
        let dst = record.dst;
        let src = record.src;
        let native = &record.native;
        let result = (native.form)(
            &mut cpu.regs,
            &mut cpu.eflags,
            &mut cpu.undefined_flags,
            &mut cpu.eip,
            (dst.register, dst.low),
            (src.register, src.low),
            flow,
            ram,
            address,
            machine,
            &native.consts,
        );
        Some((usize::from(result.is_ok()), result))
    }
}
impl dos::InstructionBackend for Backend {
    fn reference_instruction(&mut self, image: &Image, ram: &Ram, ip: u32, decoded: &Decoded) {
        self.pending = Some((
            self.reason(image, ram, ip, decoded.length),
            image.selectors[1],
            ip,
        ));
    }
    fn fallback_mode(&self) -> Option<precompiled::Mode> {
        Some(precompiled::Mode::Off)
    }
    fn reference_stats(&self) -> Option<u64> {
        Some(self.reference.iter().sum())
    }
    fn block_stats(&self) -> (u64, u64) {
        (self.blocks, self.instructions)
    }
    fn single_stats(&self) -> u64 {
        self.count
    }
    fn reference_retired(&mut self) {
        let (reason, cs, ip) = self.pending.unwrap_or((Reference::Unprepared, 0, 0));
        self.reference[reason as usize] += 1;
        let site = (cs, ip, reason);
        if let Some(n) = self.sites.get_mut(&site) {
            *n += 1;
        } else if self.sites.keys().filter(|(_, _, r)| *r == reason).count() < 128 {
            self.sites.insert(site, 1);
        }
    }
    fn diagnostics(&self) -> String {
        let mut top = Vec::new();
        for reason in [
            Reference::Modified,
            Reference::Unavailable,
            Reference::Unprepared,
            Reference::Context,
        ] {
            let mut group: Vec<_> = self
                .sites
                .iter()
                .filter(|((_, _, r), _)| *r == reason)
                .collect();
            group.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
            top.extend(group.into_iter().take(8));
        }
        let sites = top
            .into_iter()
            .map(|(&(cs, ip, reason), n)| {
                format!(
                    "{{\"cs\":{cs},\"ip\":{ip},\"reason\":\"{}\",\"count\":{n}}}",
                    reason.name()
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(",\"prepared_reference_modified\":{},\"prepared_reference_unavailable\":{},\"prepared_reference_unprepared\":{},\"prepared_reference_context\":{},\"prepared_reference_sites\":[{sites}]",self.reference[0],self.reference[1],self.reference[2],self.reference[3])
    }
    fn block(
        &mut self,
        image: &Image,
        cpu: &mut Cpu,
        ram: &mut Ram,
        machine: &mut address::SegmentState,
        budget: usize,
        chain: bool,
    ) -> Option<(usize, Result<(), ExecError>)> {
        if budget == 0 {
            return None;
        }
        let entry = *machine;
        let entry_eflags = cpu.eflags;
        let (mut total, mut result) = self.block_one(image, cpu, ram, machine)?;
        // Keep going through consecutive prepared instructions without a trip
        // round the DOS loop each. `image` is only refreshed by the caller, so
        // stop at any change to segment/mode/flag state it holds, at an
        // interrupt shadow, at a fault, and at the caller's step budget.
        while chain && result.is_ok() && total < budget {
            if machine.ss_shadow != 0
                || machine.sti_shadow != 0
                || machine.flag_checkpoint.is_some()
                || machine.segments != entry.segments
                || machine.selectors != entry.selectors
                || machine.msw != entry.msw
                || machine.real_mode != entry.real_mode
                || machine.paging != entry.paging
                || (cpu.eflags ^ entry_eflags) & 0x300 != 0
            {
                break;
            }
            match self.block_one(image, cpu, ram, machine) {
                Some((n, r)) => {
                    total += n;
                    result = r;
                }
                None => break,
            }
        }
        self.blocks += 1;
        self.instructions += total as u64;
        Some((total, result))
    }
    fn decode(
        &mut self,
        image: &Image,
        ram: &Ram,
        ip: u32,
    ) -> Option<Result<Rc<Decoded>, GuestError>> {
        self.last = None;
        self.pending = None;
        let record = match self.record(image, ram, ip) {
            Some(Ok(record)) => record,
            Some(Err(error)) => return Some(Err(error)),
            None => {
                return None;
            }
        };
        let program = Program {
            tokens: Vec::new(),
            packed: Vec::new(),
            widths: Vec::new(),
            register_effects: 0,
            operand_width: record.dst.width,
            source_width: record.src.width,
            uses_flow: false,
            uses_displacement: false,
            uses_memory: record.effective.is_some(),
            has_read_address: false,
            flushes_lazy: true,
            partial: record.partial,
            checkpoint_flags: false,
        };
        let (flow, address) = context(record, image, ip);
        let native = OnceCell::new();
        native.set(Some(record.native.clone())).unwrap();
        let decoded = Rc::new(Decoded {
            label: record.label.clone(),
            length: u32::from(record.length),
            operation: Operation::Pil {
                program,
                dst: record.dst,
                src: record.src,
                flow,
                address,
            },
            native,
        });
        self.last = Some(decoded.clone());
        Some(Ok(decoded))
    }
    fn execute(
        &mut self,
        _: &Image,
        decoded: &Rc<Decoded>,
        cpu: &mut Cpu,
        ram: &mut Ram,
        machine: &mut address::SegmentState,
    ) -> Option<Result<(), ExecError>> {
        if !self
            .last
            .as_ref()
            .is_some_and(|last| Rc::ptr_eq(last, decoded))
        {
            return None;
        }
        let Operation::Pil {
            program,
            dst,
            src,
            flow,
            address,
        } = &decoded.operation
        else {
            return None;
        };
        let native = decoded.native()?;
        let old = cpu.eip;
        let result = (native.form)(
            &mut cpu.regs,
            &mut cpu.eflags,
            &mut cpu.undefined_flags,
            &mut cpu.eip,
            (dst.register, dst.low),
            (src.register, src.low),
            *flow,
            ram,
            *address,
            machine,
            &native.consts,
        );
        if result.is_ok() && (!program.partial || cpu.eip != old) {
            self.count += 1;
        }
        Some(result)
    }
}

fn put_varint(out: &mut Vec<u8>, mut n: u32) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}
fn put16(out: &mut Vec<u8>, n: u16) {
    out.extend(n.to_le_bytes());
}
fn put32(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_le_bytes());
}
fn put64(out: &mut Vec<u8>, n: u64) {
    out.extend(n.to_le_bytes());
}
fn binding(out: &mut Vec<u8>, v: View) {
    out.extend([v.register as u8, v.low, v.width]);
}
fn address(out: &mut Vec<u8>, a: Option<address::AddressContext>) {
    match a {
        None => out.push(0),
        Some(a) => {
            match a.effective {
                EffectiveAddress::Bits16 { form, displacement } => {
                    out.extend([1, form as u8]);
                    put16(out, displacement);
                }
                EffectiveAddress::Bits32 {
                    base,
                    index,
                    scale,
                    displacement,
                } => {
                    out.extend([
                        2,
                        base.map_or(255, |r| r as u8),
                        index.map_or(255, |r| r as u8),
                        scale,
                    ]);
                    put32(out, displacement);
                }
            }
            out.push(a.override_segment.map_or(255, |r| r as u8));
        }
    }
}

/// Runtime only needs the mnemonic (port-access checks and statistics), so
/// operands are omitted unless `debug-labels` is enabled. A trailing space
/// is kept so "IN " and "OUT " stay distinguishable from other mnemonics.
fn compact_label(label: &str) -> &str {
    if cfg!(feature = "debug-labels") {
        return label;
    }
    let skip = if label.starts_with("REP ") {
        4
    } else if label.starts_with("REPE ") {
        5
    } else if label.starts_with("REPNE ") {
        6
    } else {
        0
    };
    match label[skip..].find(' ') {
        Some(i) => &label[..skip + i + 1],
        None => label,
    }
}

fn prepare_startup(bytes: &[u8], name: &str) -> Result<(dos::Loaded, Vec<u8>, Vec<u8>), String> {
    let mut loaded = dos::load(bytes, name)?;
    // The loader installs DOS=UMB after allocating the process. Undo that
    // optional service setup while recording the original allocation request;
    // runtime configuration installs it normally on the prepared startup.
    loaded.select_xms(false)?;
    let base = loaded.dos.module_base as usize;
    let module = loaded.ram.bytes()[base..base + loaded.dos.module_bytes].to_vec();
    // A new, zero-relocation startup header carries the already relocated image.
    let total = 32 + module.len();
    let mut startup = vec![0u8; 32];
    startup[..2].copy_from_slice(b"MZ");
    let mut word = |at: usize, n: u16| startup[at..at + 2].copy_from_slice(&n.to_le_bytes());
    word(2, (total % 512) as u16);
    word(4, total.div_ceil(512) as u16);
    word(8, 2);
    let psp_base = usize::from(loaded.dos.psp) * 16;
    let load_segment = (loaded.dos.module_base >> 4) as u16;
    let extra = (loaded.dos.allocated_end as usize - psp_base) / 16 - 16 - module.len().div_ceil(16);
    word(12, extra.max(1) as u16);
    word(14, loaded.selectors[2].wrapping_sub(load_segment));
    word(16, loaded.cpu.regs[4] as u16);
    word(20, loaded.cpu.eip as u16);
    word(22, loaded.selectors[1].wrapping_sub(load_segment));
    startup.extend(&module);
    Ok((loaded, module, startup))
}

/// Compile every possible byte entry in the initial image, not just a trace.
/// Entry discovery therefore does not remove unvisited functions or indirect
/// targets. Unchanged entries call native forms; generated/modified code has
/// its own reference path. Resources are data, not a second execution engine.
pub(crate) fn compile(bytes: &[u8], name: &str) -> Result<(Vec<u8>, Vec<u32>), String> {
    let (loaded, module, startup) = prepare_startup(bytes, name)?;
    let mut unique: Vec<Vec<u8>> = Vec::new();
    let mut unique_index: std::collections::HashMap<Vec<u8>, u32> =
        std::collections::HashMap::new();
    let mut entries: Vec<(u32, u32)> = Vec::new();
    let mut offsets = Vec::new();
    let mut image = loaded.image.clone();
    let mut code = loaded.ram.clone();
    image.selectors[1] = (loaded.dos.module_base >> 4) as u16;
    image.segments[1] = address::SegmentCache::real_mode(image.selectors[1]);
    image.end = image.end.max(0x10000);
    for (tag, data) in [(0, module.as_slice()), (RESOURCE, bytes)] {
        for offset in 0..data.len() {
            // Normalize only the enumeration CS:IP. Relative branches, return IPs
            // and effective addresses are supplied from live state by the library.
            let remaining = (data.len() - offset).min(15);
            let mut encoded = [0u8; 15];
            encoded[..remaining].copy_from_slice(&data[offset..offset + remaining]);
            code.write_bytes(loaded.dos.module_base, &encoded)
                .map_err(|e| format!("enumeration access: {e:?}"))?;
            let Ok(decoded) = image.decode(&code, 0) else {
                continue;
            };
            if offset + decoded.length as usize > data.len() {
                continue;
            }
            if crate::block_compiler::engine::answered_by_loop(&encoded[..decoded.length as usize])
            {
                continue;
            }
            let Operation::Pil {
                program,
                dst,
                src,
                flow,
                address: operand,
            } = &decoded.operation
            else {
                continue;
            };
            if decoded.native().is_none() {
                continue;
            }
            let (text, constants) = precompiled::shape(program);
            let key = precompiled::key(&text);
            let mut records = Vec::new();
            records.extend([decoded.length as u8, u8::from(program.partial)]);
            binding(&mut records, *dst);
            binding(&mut records, *src);
            put32(&mut records, flow.displacement as u32);
            records.push(flow.displacement_bits);
            address(&mut records, *operand);
            put64(&mut records, key as u64);
            put64(&mut records, (key >> 64) as u64);
            put16(
                &mut records,
                constants
                    .len()
                    .try_into()
                    .map_err(|_| "native argument count overflow")?,
            );
            for c in constants {
                put64(&mut records, c);
            }
            let label = compact_label(&decoded.label).as_bytes();
            records.push(
                label
                    .len()
                    .try_into()
                    .map_err(|_| "instruction label exceeds artifact bounds")?,
            );
            records.extend(label);
            let form = match unique_index.get(&records) {
                Some(&i) => i,
                None => {
                    let i = unique.len() as u32;
                    unique_index.insert(records.clone(), i);
                    unique.push(records);
                    i
                }
            };
            entries.push((tag | offset as u32, form));
            offsets.push(tag | offset as u32);
        }
    }
    if offsets.is_empty() {
        return Err("input has no available native CPU forms".into());
    }
    let mut out = MAGIC.to_vec();
    put32(&mut out, startup.len() as u32);
    put32(&mut out, bytes.len() as u32);
    put32(&mut out, offsets.len() as u32);
    put16(
        &mut out,
        name.len()
            .try_into()
            .map_err(|_| "application name too long")?,
    );
    out.extend(name.as_bytes());
    out.extend(startup);
    out.extend(bytes);
    put32(&mut out, unique.len() as u32);
    for form in &unique {
        out.extend(form);
    }
    let mut previous = 0u32;
    for (n, &(offset, form)) in entries.iter().enumerate() {
        put_varint(&mut out, if n == 0 { offset } else { offset - previous });
        put_varint(&mut out, form);
        previous = offset;
    }
    if out.len() > MAX_ARTIFACT_BYTES || offsets.len() > MAX_RECORDS {
        return Err("compiled application exceeds artifact bounds".into());
    }
    Ok((out, offsets))
}

pub(crate) fn emit(input: &str, output: &str) -> Result<String, String> {
    let bytes = std::fs::read(input).map_err(|e| format!("input: {e}"))?;
    let name = Path::new(input)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid input filename")?;
    let (data, offsets) = compile(&bytes, name)?;
    let path = Path::new(output);
    let binary = path.with_extension("pilapp");
    let map_file = path.with_extension("pilmap");
    if path.exists() || binary.exists() || map_file.exists() {
        return Err("native application output already exists".into());
    }
    let include = binary
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid application output filename")?;
    let initial_len = offsets
        .iter()
        .copied()
        .filter(|n| n & RESOURCE == 0)
        .max()
        .map_or(0, |n| n as usize + 1);
    let resource_len = offsets
        .iter()
        .copied()
        .filter(|n| n & RESOURCE != 0)
        .map(|n| n & !RESOURCE)
        .max()
        .map_or(0, |n| n as usize + 1);
    // Bitmap of prepared byte offsets plus one running count per 64-bit word.
    // Offsets are sorted (module first, then resource), so a form's record
    // index equals the number of set bits before it.
    let total = initial_len + resource_len;
    let words = total.div_ceil(64);
    let mut bits = vec![0u64; words];
    let mut previous: Option<usize> = None;
    for &offset in offsets.iter() {
        let at = if offset & RESOURCE == 0 {
            offset as usize
        } else {
            initial_len + (offset & !RESOURCE) as usize
        };
        if bits[at / 64] >> (at % 64) & 1 != 0 || previous.is_some_and(|p| p >= at) {
            return Err("native application offsets are not strictly ascending".into());
        }
        bits[at / 64] |= 1 << (at % 64);
        previous = Some(at);
    }
    let mut map: Vec<u8> = bits.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut running = 0u32;
    for w in &bits {
        map.extend(running.to_le_bytes());
        running += w.count_ones();
    }
    let map_include = map_file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid application map filename")?;
    let mut source=String::from("// Generated application calls; CPU and DOS implementation is in Dine.\nuse std::ffi::{c_char,CString};\n#[cfg_attr(windows,link(name=\"dine\",kind=\"raw-dylib\"))]\n#[cfg_attr(not(windows),link(name=\"dine\"))]\nextern \"C\" { fn dine_run_application_v1(data:*const u8,len:usize,name:*const c_char,tail:*const c_char,dispatch:unsafe extern \"C\" fn(u32)->u32)->i32; fn dine_session_application_v1(data:*const u8,len:usize,name:*const c_char,tail:*const c_char,dispatch:unsafe extern \"C\" fn(u32)->u32)->i32; }\n");
    source.push_str(&format!("unsafe extern \"C\" fn dispatch(offset:u32)->u32{{\nlet map=include_bytes!({map_include:?});\nlet n=(offset&0x7fffffff)as usize;\nlet at=if offset&0x80000000==0{{if n>={initial_len}{{return u32::MAX;}}n}}else{{if n>={resource_len}{{return u32::MAX;}}n+{initial_len}}};\nlet w=u64::from_le_bytes(map[at/64*8..at/64*8+8].try_into().unwrap());\nlet bit=at%64;\nif w>>bit&1==0{{return u32::MAX;}}\nlet r={words}*8+at/64*4;\nu32::from_le_bytes(map[r..r+4].try_into().unwrap())+(w&((1u64<<bit)-1)).count_ones()\n}}\n"));
    source.push_str(&format!("fn main(){{\nlet data=include_bytes!({include:?});\nlet name=CString::new({name:?}).unwrap();\n"));
    source.push_str(
        r#"let protocol=std::env::var("DINE_PROTOCOL").is_ok_and(|v|v=="1");
let tail=std::env::args().skip(1).map(|arg| {
    if arg.is_empty()||arg.chars().any(char::is_whitespace){format!("\"{arg}\"")}else{arg}
}).collect::<Vec<_>>().join(" ");
let tail=CString::new(tail).expect("command tail contains NUL");
let status=unsafe{if protocol{
    dine_session_application_v1(data.as_ptr(),data.len(),name.as_ptr(),tail.as_ptr(),dispatch)
}else{
    dine_run_application_v1(data.as_ptr(),data.len(),name.as_ptr(),tail.as_ptr(),dispatch)
}};
std::process::exit(if status<0{1}else{status});
}
"#,
    );
    std::fs::write(&binary, data).map_err(|e| e.to_string())?;
    std::fs::write(&map_file, map).map_err(|e| e.to_string())?;
    std::fs::write(path, source).map_err(|e| e.to_string())?;
    Ok(format!("prepared {} native instruction entries; relocation completed at compilation; generated/modified code and executable resources retained separately",offsets.len()))
}

const PIL_IMG_MAGIC: &[u8; 8] = b"PILIMG01";

#[repr(C)]
pub struct DinePilCtx {
    pub regs: [u32; 8],
    pub eflags: u32,
    pub undefined: u32,
    pub eip: u32,
    pub selectors: [u16; 6],
    pub seg_bases: [u32; 6],
    pub seg_fast_mask: u8,
    pub code_limit: u32,
    pub ram_ptr: *mut u8,
    pub watch_ptr: *mut u64,
    pub ram_fast_limit: u32,
    pub code_start: u32,
    pub code_end: u32,
    pub steps_done: u32,
    pub exit_kind: u32,
    pub fault_eip: u32,
    pub fault_vector: u8,
    pub host: *mut std::ffi::c_void,
}

pub(crate) type PilEntryFn = unsafe extern "C" fn(*mut DinePilCtx, u32);

pub(crate) struct PilImage {
    image: Vec<u8>,
    resource: Vec<u8>,
    code_mask: Vec<u8>,
}

impl PilImage {
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_ARTIFACT_BYTES {
            return Err("PIL native image exceeds size bound".into());
        }
        let mut r = Reader { data: bytes, at: 0 };
        if r.take(8)? != PIL_IMG_MAGIC {
            return Err("unsupported PIL native image format".into());
        }
        let image_len = r.dword()? as usize;
        let resource_len = r.dword()? as usize;
        let mask_len = r.dword()? as usize;
        if image_len > dos::MAX_FILE || resource_len > dos::MAX_FILE || mask_len > dos::MAX_FILE {
            return Err("PIL native image exceeds bounds".into());
        }
        let name_len = r.word()? as usize;
        let name = std::str::from_utf8(r.take(name_len)?)
            .map_err(|_| "invalid PIL native image name")?
            .to_string();
        let image = r.take(image_len)?.to_vec();
        let resource = r.take(resource_len)?.to_vec();
        let code_mask = r.take(mask_len)?.to_vec();
        if r.at != bytes.len() {
            return Err("trailing PIL native image data".into());
        }
        let initial = dos::load(&image, &name)?;
        if initial.dos.relocations != 0 {
            return Err("prepared startup must not contain relocation work".into());
        }
        Ok(Self {
            image,
            resource,
            code_mask,
        })
    }

    pub(crate) fn attach(
        self,
        session: &mut dos::session::Session,
        entry: PilEntryFn,
    ) -> Result<(), String> {
        let p = session.machine_mut().ok_or("session state lost")?;
        let start = p.dos.module_base as usize;
        let original = p.ram.bytes()[start..start + p.dos.module_bytes].to_vec();
        p.dos.own_file = std::sync::Arc::new(self.resource);
        let resource = p.dos.own_file.clone();
        p.ram
            .track_resource(std::sync::Arc::as_ptr(&resource) as usize);
        let module_base = p.dos.module_base;
        let initial_cs = p.selectors[1];
        let cs_base = p.image.segments[1].base;
        let (code_start, code_end) = match (
            self.code_mask.iter().position(|&b| b != 0),
            self.code_mask.iter().rposition(|&b| b != 0),
        ) {
            (Some(first), Some(last)) => (
                module_base.saturating_add(first as u32),
                module_base.saturating_add(last as u32 + 1),
            ),
            _ => (0, 0),
        };
        let code_stamp = (code_start < code_end)
            .then(|| p.ram.watch_code(code_start, (code_end - code_start) as usize))
            .flatten();
        let has_leader_marks = self.code_mask.contains(&2);
        session.set_backend(Box::new(CompiledPilBackend {
            original,
            code_mask: self.code_mask,
            has_leader_marks,
            code_stamp,
            module_base,
            code_start,
            code_end,
            initial_cs,
            cs_base,
            entry,
            code_dirty: false,
            blocks: 0,
            instructions: 0,
        }));
        Ok(())
    }
}

pub(crate) fn compile_pil(
    bytes: &[u8],
    name: &str,
) -> Result<(Vec<u8>, crate::block_compiler::pil_rust::DiscoveredCfg), String> {
    let (loaded, module, startup) = prepare_startup(bytes, name)?;
    let mut image = loaded.image.clone();
    image.end = image
        .end
        .max(loaded.dos.module_base + module.len() as u32);
    let cfg = crate::block_compiler::pil_rust::discover_real16(
        &image,
        &loaded.ram,
        loaded.dos.module_base,
        module.len(),
        loaded.cpu.eip,
    );
    if cfg.sites.is_empty() {
        return Err("input has no compilable PIL basic blocks".into());
    }
    let mut out = PIL_IMG_MAGIC.to_vec();
    put32(&mut out, startup.len() as u32);
    put32(&mut out, bytes.len() as u32);
    put32(&mut out, cfg.code_mask.len() as u32);
    put16(
        &mut out,
        name.len()
            .try_into()
            .map_err(|_| "application name too long")?,
    );
    out.extend(name.as_bytes());
    out.extend(&startup);
    out.extend(bytes);
    out.extend(&cfg.code_mask);
    if out.len() > MAX_ARTIFACT_BYTES {
        return Err("compiled PIL native image exceeds artifact bounds".into());
    }
    Ok((out, cfg))
}

pub(crate) fn emit_pil(input: &str, output: &str) -> Result<String, String> {
    let bytes = std::fs::read(input).map_err(|e| format!("input: {e}"))?;
    let name = Path::new(input)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid input filename")?;
    let (img_data, cfg) = compile_pil(&bytes, name)?;
    let path = Path::new(output);
    let img_file = path.with_extension("pilimg");
    if path.exists() || img_file.exists() {
        return Err("native application output already exists".into());
    }
    let img_include = img_file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid PIL image filename")?;
    let source = crate::block_compiler::pil_rust::emit_application_rust(&cfg, img_include, name);
    std::fs::write(&img_file, img_data).map_err(|e| e.to_string())?;
    std::fs::write(path, source).map_err(|e| e.to_string())?;
    let covered_bytes: usize = cfg.code_mask.iter().filter(|&&b| b != 0).count();
    Ok(format!(
        "emitted {} PIL-lowered Rust blocks ({} instructions, {} bytes); relocation completed at compilation",
        cfg.blocks.len(),
        cfg.sites.len(),
        covered_bytes
    ))
}

struct HostMem<'a> {
    ram: *mut Ram,
    segments: &'a [address::SegmentCache; 6],
    module_base: u32,
    original: &'a [u8],
    code_mask: &'a [u8],
    code_dirty: &'a mut bool,
    fault: Option<ExecError>,
}

fn translate_seg(
    segments: &[address::SegmentCache; 6],
    seg: u8,
    offset: u64,
    bytes: u32,
    write: bool,
    eip: u32,
) -> Result<u32, ExecError> {
    if seg == 255 {
        return u32::try_from(offset).map_err(|_| ExecError::InvalidContext);
    }
    let reg = match seg {
        0 => SegmentRegister::Es,
        1 => SegmentRegister::Cs,
        2 => SegmentRegister::Ss,
        3 => SegmentRegister::Ds,
        4 => SegmentRegister::Fs,
        5 => SegmentRegister::Gs,
        _ => return Err(ExecError::InvalidContext),
    };
    address::MemoryContext {
        segment: reg,
        cache: segments[seg as usize],
    }
    .translate_span(offset, bytes, write, eip)
}

#[cfg(any(feature = "dine-library", test))]
#[no_mangle]
pub unsafe extern "C" fn dine_pil_read(
    host: *mut std::ffi::c_void,
    seg: u8,
    offset: u32,
    bytes: u8,
    eip: u32,
    out: *mut u32,
) -> i32 {
    let host = unsafe { &mut *(host as *mut HostMem<'_>) };
    let ram = unsafe { &*host.ram };
    let Some(width) = crate::MemWidth::from_bits(bytes.saturating_mul(8)) else {
        host.fault = Some(ExecError::InvalidContext);
        return -1;
    };
    let res = translate_seg(host.segments, seg, u64::from(offset), u32::from(bytes), false, eip)
        .and_then(|addr| ram.load(addr, width).map_err(|f| f.error(eip)));
    match res {
        Ok(val) => {
            unsafe { *out = val };
            0
        }
        Err(e) => {
            host.fault = Some(e);
            -1
        }
    }
}

#[cfg(any(feature = "dine-library", test))]
#[no_mangle]
pub unsafe extern "C" fn dine_pil_check_write(
    host: *mut std::ffi::c_void,
    seg: u8,
    offset: u32,
    bytes: u8,
    eip: u32,
) -> i32 {
    let host = unsafe { &mut *(host as *mut HostMem<'_>) };
    let ram = unsafe { &*host.ram };
    let Some(width) = crate::MemWidth::from_bits(bytes.saturating_mul(8)) else {
        host.fault = Some(ExecError::InvalidContext);
        return -1;
    };
    let res = translate_seg(host.segments, seg, u64::from(offset), u32::from(bytes), true, eip)
        .and_then(|addr| ram.check_write(addr, width).map_err(|f| f.error(eip)));
    match res {
        Ok(()) => 0,
        Err(e) => {
            host.fault = Some(e);
            -1
        }
    }
}

#[cfg(any(feature = "dine-library", test))]
#[no_mangle]
pub unsafe extern "C" fn dine_pil_check_span(
    host: *mut std::ffi::c_void,
    seg: u8,
    offset: u64,
    bytes: u32,
    eip: u32,
) -> i32 {
    let host = unsafe { &mut *(host as *mut HostMem<'_>) };
    match translate_seg(host.segments, seg, offset, bytes, false, eip) {
        Ok(_) => 0,
        Err(e) => {
            host.fault = Some(e);
            -1
        }
    }
}

#[cfg(any(feature = "dine-library", test))]
#[no_mangle]
pub unsafe extern "C" fn dine_pil_write(
    host: *mut std::ffi::c_void,
    seg: u8,
    offset: u32,
    bytes: u8,
    value: u32,
    eip: u32,
) -> i32 {
    let host = unsafe { &mut *(host as *mut HostMem<'_>) };
    let ram = unsafe { &mut *host.ram };
    let Some(width) = crate::MemWidth::from_bits(bytes.saturating_mul(8)) else {
        host.fault = Some(ExecError::InvalidContext);
        return -1;
    };
    let res = translate_seg(host.segments, seg, u64::from(offset), u32::from(bytes), true, eip)
        .and_then(|addr| {
            ram.store(addr, width, value)
                .map(|()| addr)
                .map_err(|f| f.error(eip))
        });
    let addr = match res {
        Ok(addr) => addr,
        Err(e) => {
            host.fault = Some(e);
            return -1;
        }
    };
    for i in 0..u32::from(bytes) {
        let p = ram.physical_address(addr.wrapping_add(i));
        if ram.planar().is_some() && (0xa0000..0xb0000).contains(&(p as usize)) {
            continue;
        }
        if let Some(rel) = p.checked_sub(host.module_base) {
            let idx = rel as usize;
            if idx < host.code_mask.len()
                && host.code_mask[idx] != 0
                && ram.bytes()[p as usize] != host.original[idx]
            {
                *host.code_dirty = true;
                return 1;
            }
        }
    }
    0
}

struct CompiledPilBackend {
    original: Vec<u8>,
    code_mask: Vec<u8>,
    has_leader_marks: bool,
    code_stamp: Option<crate::memory::CodeStamp>,
    module_base: u32,
    code_start: u32,
    code_end: u32,
    initial_cs: u16,
    cs_base: u32,
    entry: PilEntryFn,
    code_dirty: bool,
    blocks: u64,
    instructions: u64,
}

impl CompiledPilBackend {
    fn eligible(&self, image: &Image, cpu_eflags: u32, machine: &address::SegmentState) -> bool {
        !self.code_mask.is_empty()
            && image.real_mode
            && !image.paging
            && !image.segments[1].default_32()
            && !matches!(
                machine.segments[2].access,
                address::SegmentAccess::Data { big: true, .. }
            )
            && image.selectors[1] == self.initial_cs
            && image.segments[1].base == self.cs_base
            && machine.segments[1].limit >= 0xffff
            && cpu_eflags & 0x100 == 0
            && machine.ss_shadow == 0
            && machine.sti_shadow == 0
            && machine.flag_checkpoint.is_none()
    }
}

impl dos::InstructionBackend for CompiledPilBackend {
    fn may_block(&mut self, image: &Image, ram: &Ram, ip: u32) -> bool {
        if self.code_mask.is_empty()
            || self.code_start >= self.code_end
            || !image.real_mode
            || image.paging
            || image.segments[1].default_32()
            || image.selectors[1] != self.initial_cs
            || image.segments[1].base != self.cs_base
            || image.segments[1].limit < 0xffff
        {
            return false;
        }
        let Some(rel) = self
            .cs_base
            .checked_add(ip)
            .and_then(|lin| lin.checked_sub(self.module_base))
        else {
            return false;
        };
        let mark = self.code_mask.get(rel as usize).copied().unwrap_or(0);
        let at_compiled = if self.has_leader_marks {
            mark == 2
        } else {
            mark != 0
        };
        if !at_compiled {
            return false;
        }
        if !self.code_dirty
            && self.code_stamp.is_some_and(|s| {
                !ram.code_unchanged(s, self.code_start, (self.code_end - self.code_start) as usize)
            })
        {
            self.code_dirty = true;
        }
        if self.code_dirty
            && self
                .code_stamp
                .is_some_and(|s| ram.code_unchanged(s, self.code_start, (self.code_end - self.code_start) as usize))
        {
            return false;
        }
        true
    }
    fn may_execute(&mut self, _image: &Image, _ram: &Ram, _ip: u32) -> bool {
        false
    }
    fn fallback_blocks(&self) -> bool {
        true
    }
    fn covers_ip(&self, image: &Image, _ram: &Ram, ip: u32) -> bool {
        if self.code_mask.is_empty()
            || self.code_start >= self.code_end
            || self.code_dirty
            || !image.real_mode
            || image.paging
            || image.segments[1].default_32()
            || image.selectors[1] != self.initial_cs
            || image.segments[1].base != self.cs_base
            || image.segments[1].limit < 0xffff
        {
            return false;
        }
        let Some(rel) = self
            .cs_base
            .checked_add(ip)
            .and_then(|lin| lin.checked_sub(self.module_base))
        else {
            return false;
        };
        self.code_mask.get(rel as usize).copied().unwrap_or(0) != 0
    }
    fn block_stats(&self) -> (u64, u64) {
        (self.blocks, self.instructions)
    }
    fn diagnostics(&self) -> String {
        format!(
            ",\"pil_compiled_blocks\":{},\"pil_compiled_instructions\":{}",
            self.blocks, self.instructions
        )
    }
    fn block(
        &mut self,
        image: &Image,
        cpu: &mut Cpu,
        ram: &mut Ram,
        machine: &mut address::SegmentState,
        budget: usize,
        chain: bool,
    ) -> Option<(usize, Result<(), ExecError>)> {
        if budget == 0 || !self.eligible(image, cpu.eflags, machine) {
            return None;
        }
        if self.code_dirty {
            let ram_bytes = ram.bytes();
            let base = self.module_base as usize;
            let still_dirty = self.code_mask.iter().enumerate().any(|(i, &m)| {
                m != 0 && ram_bytes.get(base + i).copied() != Some(self.original[i])
            });
            if still_dirty {
                self.code_dirty = true;
                self.code_stamp = ram.watch_code(self.code_start, (self.code_end - self.code_start) as usize);
                return None;
            }
            self.code_dirty = false;
            self.code_stamp = ram.watch_code(self.code_start, (self.code_end - self.code_start) as usize);
        }
        let effective_budget = if chain { budget } else { 1 };
        let seg_bases = machine.segments.map(|s| s.base);
        let mut seg_fast_mask = 0u8;
        for (i, seg) in machine.segments.iter().enumerate() {
            if seg.base <= 0x10_0000
                && seg.limit == 0xffff
                && matches!(
                    seg.access,
                    address::SegmentAccess::Data {
                        writable: true,
                        expand_down: false,
                        ..
                    }
                )
            {
                seg_fast_mask |= 1u8 << i;
            }
        }
        let (ram_ptr, watch_ptr, ram_fast_limit) = ram.fast_conventional_mut();
        let mut host = HostMem {
            ram: ram as *mut Ram,
            segments: &machine.segments,
            module_base: self.module_base,
            original: &self.original,
            code_mask: &self.code_mask,
            code_dirty: &mut self.code_dirty,
            fault: None,
        };
        let mut ctx = DinePilCtx {
            regs: cpu.regs,
            eflags: cpu.eflags,
            undefined: cpu.undefined_flags,
            eip: cpu.eip,
            selectors: machine.selectors,
            seg_bases,
            seg_fast_mask,
            code_limit: machine.segments[1].limit,
            ram_ptr,
            watch_ptr,
            ram_fast_limit,
            code_start: self.code_start,
            code_end: self.code_end,
            steps_done: 0,
            exit_kind: 0,
            fault_eip: 0,
            fault_vector: 0,
            host: (&mut host as *mut HostMem<'_>).cast(),
        };
        unsafe { (self.entry)(&mut ctx, effective_budget as u32) };
        cpu.regs = ctx.regs;
        cpu.eflags = ctx.eflags;
        cpu.undefined_flags = ctx.undefined;
        cpu.eip = ctx.eip;
        let done = ctx.steps_done as usize;
        if done > 0 {
            self.blocks += 1;
            self.instructions += done as u64;
        }
        match ctx.exit_kind {
            0..=2 => (done > 0).then_some((done, Ok(()))),
            3 => Some((
                done,
                Err(host.fault.unwrap_or(ExecError::InvalidContext)),
            )),
            4 => Some((
                done,
                Err(ExecError::Exception {
                    eip: ctx.fault_eip,
                    vector: ctx.fault_vector,
                }),
            )),
            _ => Some((done, Err(ExecError::InvalidContext))),
        }
    }
    fn execute(
        &mut self,
        _image: &Image,
        _decoded: &Rc<Decoded>,
        _cpu: &mut Cpu,
        _ram: &mut Ram,
        _machine: &mut address::SegmentState,
    ) -> Option<Result<(), ExecError>> {
        None
    }
}

#[cfg(feature = "dine-library")]
#[no_mangle]
pub unsafe extern "C" fn dine_run_pil_v1(
    data: *const u8,
    len: usize,
    name: *const c_char,
    tail: *const c_char,
    entry: Option<PilEntryFn>,
) -> i32 {
    unsafe { pil_entry(data, len, name, tail, entry, false) }
}

#[cfg(feature = "dine-library")]
#[no_mangle]
pub unsafe extern "C" fn dine_session_pil_v1(
    data: *const u8,
    len: usize,
    name: *const c_char,
    tail: *const c_char,
    entry: Option<PilEntryFn>,
) -> i32 {
    unsafe { pil_entry(data, len, name, tail, entry, true) }
}

#[cfg(feature = "dine-library")]
unsafe fn pil_entry(
    data: *const u8,
    len: usize,
    name: *const c_char,
    tail: *const c_char,
    entry: Option<PilEntryFn>,
    protocol: bool,
) -> i32 {
    let run = || -> Result<i32, String> {
        if data.is_null() || name.is_null() || tail.is_null() || len > MAX_ARTIFACT_BYTES {
            return Err("invalid PIL native application arguments".into());
        }
        let img = PilImage::read(unsafe { std::slice::from_raw_parts(data, len) })?;
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let tail = unsafe { std::ffi::CStr::from_ptr(tail) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let entry = entry.ok_or("missing compiled PIL entry point")?;
        let config = application_config_path();
        let (mut session, mut options) =
            crate::dine_ffi::prepare(&img.image, name, tail, config.as_deref())?;
        options.window = cfg!(windows);
        img.attach(&mut session, entry)?;
        if protocol {
            dos::session::serve_native(session, name)?;
            Ok(0)
        } else {
            crate::dos_text_io::run(&mut session, &options, false)
        }
    };
    match std::panic::catch_unwind(run) {
        Ok(Ok(status)) => status,
        Ok(Err(e)) => {
            eprintln!("Dine native application: {e}");
            -1
        }
        Err(_) => {
            eprintln!("Dine native application panicked");
            -1
        }
    }
}

/// Foreign buffers, strings and dispatch callback must remain valid for the
/// synchronous call. The application contains no copy of the system runtime.
#[cfg(feature = "dine-library")]
#[no_mangle]
pub unsafe extern "C" fn dine_run_application_v1(
    data: *const u8,
    len: usize,
    name: *const c_char,
    tail: *const c_char,
    dispatch: Option<Dispatch>,
) -> i32 {
    unsafe { application_entry(data, len, name, tail, dispatch, false) }
}
#[cfg(feature = "dine-library")]
#[no_mangle]
pub unsafe extern "C" fn dine_session_application_v1(
    data: *const u8,
    len: usize,
    name: *const c_char,
    tail: *const c_char,
    dispatch: Option<Dispatch>,
) -> i32 {
    unsafe { application_entry(data, len, name, tail, dispatch, true) }
}
#[cfg(feature = "dine-library")]
unsafe fn application_entry(
    data: *const u8,
    len: usize,
    name: *const c_char,
    tail: *const c_char,
    dispatch: Option<Dispatch>,
    protocol: bool,
) -> i32 {
    let run = || -> Result<i32, String> {
        if data.is_null() || name.is_null() || tail.is_null() || len > MAX_ARTIFACT_BYTES {
            return Err("invalid native application arguments".into());
        }
        let application = Application::read(unsafe { std::slice::from_raw_parts(data, len) })?;
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let tail = unsafe { std::ffi::CStr::from_ptr(tail) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let dispatch = dispatch.ok_or("missing native application dispatcher")?;
        let config = application_config_path();
        let (mut session, mut options) = crate::dine_ffi::prepare(
            &application.image,
            name,
            tail,
            config.as_deref(),
        )?;
        // A native application is a desktop DOS program on Windows. The
        // window frontend supplies host mouse events to INT 33h; terminal
        // callers of the general Dine ABI keep their non-window default.
        options.window = cfg!(windows);
        application.attach(&mut session, Some(dispatch))?;
        if protocol {
            dos::session::serve_native(session, name)?;
            Ok(0)
        } else {
            crate::dos_text_io::run(&mut session, &options, false)
        }
    };
    match std::panic::catch_unwind(run) {
        Ok(Ok(status)) => status,
        Ok(Err(e)) => {
            eprintln!("Dine native application: {e}");
            -1
        }
        Err(_) => {
            eprintln!("Dine native application panicked");
            -1
        }
    }
}

/// Honor PILDOS_CONFIG and a config in the launch directory first (the
/// shared resolver handles both). Native apps are often launched from a
/// nested folder such as driveD/TP/BIN/native, so when neither is present,
/// search executable parents for the checkout's pildos.conf.
#[cfg(feature = "dine-library")]
fn application_config_path() -> Option<String> {
    let (selected, required) = crate::dos_config::selected_path(None);
    if required || selected.is_file() {
        return None;
    }
    let executable = std::env::current_exe().ok()?;
    executable
        .ancestors()
        .skip(1)
        .map(|directory| directory.join("pildos.conf"))
        .find(|candidate| candidate.is_file())
        .and_then(|path| path.to_str().map(str::to_owned))
}

/// Development inspection through the existing session protocol. Native
/// executables supply their own compiled dispatcher to the DLL entry point.
pub(crate) fn open(
    path: &str,
    mount: Option<&str>,
    args: Option<&str>,
    config: Option<&str>,
    fpu: Option<&str>,
    cpu: Option<&str>,
) -> Result<dos::session::Session, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let application = Application::read(&bytes)?;
    let mut drives = Vec::new();
    if let Some(mount) = mount {
        drives.push(dos::session::open_mount_source(mount)?);
    }
    drives.push(dos::Source::Memory(dos::MemDir::default()));
    let loaded = dos::load_with_drives(&application.image, &application.name, drives, None)?;
    let mut session = dos::session::configured(loaded, args, config, mount.map(|_| b'C'), fpu, cpu)?;
    application.attach(&mut session, None)?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compare(bytes: &[u8], name: &str, tail: &str) {
        if precompiled::forms() == 0 {
            return;
        }
        let (original, offsets) = compile(bytes, name).unwrap();
        assert!(!offsets.is_empty());
        let app = Application::read(&original).unwrap();
        assert_eq!(app.resource, bytes);
        let mut reference = dos::load(bytes, name).unwrap();
        reference.blocks.mode = Some(precompiled::Mode::Off);
        dos::set_command_tail(&mut reference, tail).unwrap();
        let mut prepared = dos::load(&app.image, name).unwrap();
        assert_eq!(prepared.dos.relocations, 0);
        dos::set_command_tail(&mut prepared, tail).unwrap();
        assert_eq!(prepared.cpu, reference.cpu);
        assert_eq!(prepared.image, reference.image);
        assert_eq!(prepared.ram.bytes(), reference.ram.bytes());
        prepared.dos.own_file = std::sync::Arc::new(Vec::new()); // attach restores resources, never a host file.
        let mut reference = dos::session::Session::new(reference);
        let mut prepared = dos::session::Session::new(prepared);
        app.attach(&mut prepared, None).unwrap();
        for budget in [1, 2, 3, 7, 16, 257, 1000].into_iter().cycle().take(100) {
            let a = reference.run(budget).unwrap();
            let b = prepared.run(budget).unwrap();
            assert_eq!(a, b);
            let a = reference.machine().unwrap();
            let b = prepared.machine().unwrap();
            assert_eq!(a.cpu, b.cpu);
            assert_eq!(a.image, b.image);
            assert_eq!(a.ram.bytes(), b.ram.bytes());
            assert_eq!(reference.exit_code(), prepared.exit_code());
            if reference.exit_code().is_some() {
                let (reply, _) = prepared.command(0, "snapshot").unwrap();
                assert!(reply.contains("\"interpreter_instructions\":0"), "{reply}");
                assert!(
                    !reply.contains("\"native_total_instructions\":0"),
                    "{reply}"
                );
                return;
            }
        }
        panic!("fixture did not terminate");
    }
    #[test]
    fn prepared_com_keeps_register_memory_and_repeat_state() {
        compare(
            &[
                0xb9, 3, 0, 0xbf, 0, 3, 0xb0, b'X', 0xf3, 0xaa, 0xb8, 42, 0x4c, 0xcd, 0x21,
            ],
            "PROOF.COM",
            "",
        );
    }
    #[test]
    fn prepared_mz_relocates_once_and_keeps_calls_segments_and_command_tail() {
        compare(
            include_bytes!("../programs/dos/MZARGS.EXE"),
            "MZARGS.EXE",
            "A B",
        );
    }
    #[test]
    fn file_loaded_code_uses_its_ahead_of_time_resource_entry() {
        // Open our executable resource, seek to its final five bytes, read
        // them to a separate buffer, then enter that loaded routine.
        let mut bytes = vec![
            0xb8, 0, 0x3d, 0xba, 0, 0, 0xcd, 0x21, 0x89, 0xc3, 0xb8, 2, 0x42, 0xb9, 0xff, 0xff,
            0xba, 0xfb, 0xff, 0xcd, 0x21, 0xb4, 0x3f, 0xb9, 5, 0, 0xba, 0, 6, 0xcd, 0x21, 0xe9, 0,
            0,
        ];
        let filename = 0x100 + bytes.len() as u16;
        bytes[4..6].copy_from_slice(&filename.to_le_bytes());
        let displacement = (0x600i32 - (0x100 + bytes.len() as i32)) as i16;
        bytes[32..34].copy_from_slice(&displacement.to_le_bytes());
        bytes.extend(b"RESOURCE.COM\0");
        bytes.extend([0xb8, 42, 0x4c, 0xcd, 0x21]);
        compare(&bytes, "RESOURCE.COM", "");
    }
    #[test]
    fn resource_origin_hints_preserve_overlap_a20_and_architectural_equality() {
        let mut ram = Ram::new(2 * 1024 * 1024);
        let reference = ram.clone();
        ram.track_resource(7);
        ram.resource_read(7, 0x100, 0, 10);
        ram.resource_read(7, 0x102, 100, 4);
        assert_eq!(ram.resource_origin(0x101), Some((7, 1)));
        assert_eq!(ram.resource_origin(0x102), Some((7, 100)));
        assert_eq!(ram.resource_origin(0x105), Some((7, 103)));
        assert_eq!(ram.resource_origin(0x106), Some((7, 6)));
        ram.resource_read(8, 0x100, 500, 10);
        assert_eq!(ram.resource_origin(0x100), Some((7, 0)));
        ram.set_a20_enabled(false);
        ram.resource_read(7, 0xffffe, 50, 4);
        assert_eq!(ram.resource_origin(0xfffff), Some((7, 51)));
        assert_eq!(ram.resource_origin(0x100000), Some((7, 52)));
        ram.set_a20_enabled(true);
        assert_eq!(ram, reference);
    }
    #[test]
    fn changed_code_default_size_uses_the_reference_instruction_width() {
        if precompiled::forms() == 0 {
            return;
        }
        let (bytes, _) = compile(&[0x40, 0xcd, 0x20], "WIDTH.COM").unwrap();
        let app = Application::read(&bytes).unwrap();
        let mut p = dos::load(&app.image, "WIDTH.COM").unwrap();
        p.cpu.regs[0] = 0x1234_ffff;
        p.image.segments[1].access = address::SegmentAccess::Code {
            readable: true,
            conforming: false,
            big: true,
            dpl: 0,
        };
        let mut session = dos::session::Session::new(p);
        app.attach(&mut session, None).unwrap();
        session.run(1).unwrap();
        assert_eq!(session.machine().unwrap().cpu.regs[0], 0x1235_0000);
        assert_eq!(
            session.machine().unwrap().blocks.interpreted_instructions,
            1
        );
    }
    #[test]
    fn prepared_port_instructions_keep_the_shared_dos_service_boundary() {
        if precompiled::forms() == 0 {
            return;
        }
        let bytes = [0x26, 0xe4, 0x91, 0xcd, 0x20];
        let mut original = dos::load(&bytes, "PORTS.COM").unwrap();
        original.blocks.mode = Some(precompiled::Mode::Off);
        let mut out = crate::host_io::CaptureOutput::new(crate::host_io::DOS_OUTPUT_LIMIT);
        let reference = dos::run_with_backend(original, 20, &mut out, None).unwrap();
        assert!(matches!(reference.stop, dos::Stop::Service(_)));
        let (data, _) = compile(&bytes, "PORTS.COM").unwrap();
        let app = Application::read(&data).unwrap();
        let mut session = dos::session::Session::new(dos::load(&app.image, "PORTS.COM").unwrap());
        app.attach(&mut session, None).unwrap();
        session.run(20).unwrap();
        assert_eq!(session.machine().unwrap().cpu, reference.loaded.cpu);
        assert_eq!(session.machine().unwrap().ram, reference.loaded.ram);
        assert_eq!(session.exit_code(), None);
        assert!(session
            .command(0, "snapshot")
            .unwrap()
            .0
            .contains("unimplemented service:"));
    }
    #[test]
    fn malformed_prepared_inputs_are_rejected_without_execution() {
        assert!(Application::read(b"PILAPP01").is_err());
        assert!(Application::read(b"PILAPP02").is_err());
        if precompiled::forms() == 0 {
            return;
        }
        let (bytes, _) = compile(&[0x40, 0xcd, 0x20], "PROOF.COM").unwrap();
        for n in [0, 7, 19, bytes.len() - 1] {
            assert!(Application::read(&bytes[..n]).is_err());
        }
        let mut invalid = bytes.clone();
        invalid[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Application::read(&invalid).is_err());
        let mut invalid = bytes;
        invalid.push(0);
        assert!(Application::read(&invalid).is_err());
    }
    #[test]
    fn compact_format_deduplicates_forms_and_compacts_labels() {
        if cfg!(feature = "debug-labels") {
            assert_eq!(compact_label("MOV AX, 1234"), "MOV AX, 1234");
        } else {
            assert_eq!(compact_label("MOV AX, 1234"), "MOV ");
            assert_eq!(compact_label("IN AL, 60"), "IN ");
            assert_eq!(compact_label("REP MOVSB"), "REP MOVSB");
            assert_eq!(compact_label("REPE CMPSB"), "REPE CMPSB");
        }
        if precompiled::forms() == 0 {
            return;
        }
        let mut com = vec![0x40; 32]; // 32x INC AX
        com.extend([0xcd, 0x20]);
        let (encoded, offsets) = compile(&com, "REPEAT.COM").unwrap();
        let app = Application::read(&encoded).unwrap();
        assert_eq!(app.records.len(), offsets.len());
        assert!(app.records.len() >= 64);
        assert!(app.records.iter().any(|r| r.offset & RESOURCE != 0));
        assert!(app.records.iter().zip(&offsets).all(|(r, &o)| r.offset == o));
        // Deduplicated forms should keep 64+ records well below 64 * ~30 bytes.
        assert!(encoded.len() < 1024, "encoded len={}", encoded.len());
    }
    #[test]
    fn prepared_backend_chains_consecutive_instructions_and_matches_reference() {
        if precompiled::forms() == 0 {
            return;
        }
        // MOV CX, 20; XOR AX, AX; INC AX; LOOP -3; MOV AX, 4C00h; INT 21h
        let com = [
            0xb9, 20, 0x00, 0x31, 0xc0, 0x40, 0xe2, 0xfd, 0xb8, 0x00, 0x4c, 0xcd, 0x21,
        ];
        let (bytes, _) = compile(&com, "CHAIN.COM").unwrap();
        let app = Application::read(&bytes).unwrap();
        let mut reference = dos::load(&com, "CHAIN.COM").unwrap();
        reference.blocks.mode = Some(precompiled::Mode::Off);
        let mut ref_session = dos::session::Session::new(reference);
        let mut prepared = dos::session::Session::new(dos::load(&app.image, "CHAIN.COM").unwrap());
        app.attach(&mut prepared, None).unwrap();
        ref_session.run(500).unwrap();
        prepared.run(500).unwrap();
        assert_eq!(ref_session.exit_code(), Some(0));
        assert_eq!(prepared.exit_code(), Some(0));
        assert_eq!(
            prepared.machine().unwrap().cpu.regs[0] & 0xffff,
            ref_session.machine().unwrap().cpu.regs[0] & 0xffff
        );
        assert_eq!(
            prepared.machine().unwrap().ram.bytes(),
            ref_session.machine().unwrap().ram.bytes()
        );
        let (reply, _) = prepared.command(0, "snapshot").unwrap();
        let blocks: u64 = reply
            .split("\"native_blocks\":")
            .nth(1)
            .and_then(|s| s.split(',').next())
            .and_then(|s| s.parse().ok())
            .unwrap();
        let total: u64 = reply
            .split("\"native_total_instructions\":")
            .nth(1)
            .and_then(|s| s.split(',').next())
            .and_then(|s| s.parse().ok())
            .unwrap();
        assert!(total >= 40, "expected >=40 native instructions, got {reply}");
        assert!(blocks < total, "expected block chaining (blocks={blocks} < total={total})");
        assert!(reply.contains("\"interpreter_instructions\":0"), "{reply}");
    }

    #[test]
    fn pil_rust_cfg_and_rust_emission_covers_calls_loops_memory_and_div() {
        // MOV CX, 4; XOR AX, AX; CALL +5; LOOP -3; MOV AX, 4C00h; INT 21h
        // callee: MOV BX, 0x200; ADD AX, [BX]; DIV CL; RET
        let com = [
            0xb9, 0x04, 0x00, // 0100: MOV CX, 4
            0x31, 0xc0, // 0103: XOR AX, AX
            0xe8, 0x07, 0x00, // 0105: CALL 010F
            0xe2, 0xfb, // 0108: LOOP 0105
            0xb8, 0x00, 0x4c, // 010A: MOV AX, 4C00h
            0xcd, 0x21, // 010D: INT 21h
            0xbb, 0x00, 0x02, // 010F: MOV BX, 0200h
            0x03, 0x07, // 0112: ADD AX, [BX]
            0xf6, 0xf1, // 0114: DIV CL
            0xc3, // 0116: RET
        ];
        let (img_bytes, cfg) = compile_pil(&com, "PILCFG.COM").unwrap();
        let parsed = PilImage::read(&img_bytes).unwrap();
        assert_eq!(parsed.resource, com);
        assert!(cfg.sites.contains_key(&0x100));
        assert!(cfg.sites.contains_key(&0x105));
        assert!(cfg.sites.contains_key(&0x108));
        assert!(cfg.sites.contains_key(&0x10a));
        assert!(cfg.sites.contains_key(&0x10f));
        assert!(cfg.sites.contains_key(&0x116));
        assert!(!cfg.sites.contains_key(&0x10d)); // INT 21h handled by Dine
        let rust = crate::block_compiler::pil_rust::emit_application_rust(
            &cfg,
            "app.pilimg",
            "PILCFG.COM",
        );
        assert!(rust.contains("pub unsafe extern \"C\" fn run_compiled"));
        assert!(rust.contains("dine_run_pil_v1"));
        assert!(rust.contains("dine_pil_read"));
        assert!(rust.contains("fast_read"));
        assert!(rust.contains("fast_write"));
    }

    #[test]
    fn pil_rust_cfg_discovers_blocks_after_int_21h() {
        // MOV AH, 9; INT 21h; INC AX; MOV AX, 4C00h; INT 21h; DB '$'
        let com = [
            0xb4, 0x09, // 0100: MOV AH, 9
            0xcd, 0x21, // 0102: INT 21h
            0x40, // 0104: INC AX (must be discovered after INT 21h!)
            0xb8, 0x00, 0x4c, // 0105: MOV AX, 4C00h
            0xcd, 0x21, // 0108: INT 21h
        ];
        let (_, cfg) = compile_pil(&com, "POSTINT.COM").unwrap();
        assert!(cfg.sites.contains_key(&0x100));
        assert!(!cfg.sites.contains_key(&0x102));
        assert!(cfg.sites.contains_key(&0x104));
        assert!(cfg.sites.contains_key(&0x105));
    }

    #[test]
    fn pil_rust_cfg_stops_at_terminating_int_21h_and_preserves_trailing_data() {
        let mut com = vec![
            0xba, 0x0c, 0x01, // 0100: MOV DX, 010Ch
            0xb4, 0x09, // 0103: MOV AH, 09h
            0xcd, 0x21, // 0105: INT 21h
            0xb8, 0x2a, 0x4c, // 0107: MOV AX, 4C2Ah
            0xcd, 0x21, // 010A: INT 21h
        ];
        com.extend_from_slice(b"Native proof\r\n$\0\0\0\0");
        let (_, cfg) = compile_pil(&com, "TRAIL.COM").unwrap();
        assert!(cfg.sites.contains_key(&0x100));
        assert!(cfg.sites.contains_key(&0x103));
        assert!(cfg.sites.contains_key(&0x107));
        assert!(
            !cfg.sites.keys().any(|&ip| ip >= 0x10c),
            "trailing data after terminating INT 21h must not be compiled: {:?}",
            cfg.sites.keys().collect::<Vec<_>>()
        );
        assert!(
            cfg.code_mask[0x0c..].iter().all(|&b| b == 0),
            "trailing data bytes must not be marked in code_mask"
        );

        // Register AL write between MOV AH, 4Ch and INT 21h still terminates.
        let com_al = [0xb4, 0x4c, 0x88, 0xc8, 0xcd, 0x21, 0x40];
        let (_, cfg2) = compile_pil(&com_al, "TERM_AL.COM").unwrap();
        assert!(!cfg2.sites.contains_key(&0x106));
        assert_eq!(cfg2.code_mask[6], 0);

        // Shared INT 21h reachable from both AH=4Ch and AH=09h must still discover fallthrough.
        let shared = [
            0x74, 0x04, // 0100: JE 0106
            0xb4, 0x4c, // 0102: MOV AH, 4Ch
            0xeb, 0x02, // 0104: JMP 0108
            0xb4, 0x09, // 0106: MOV AH, 09h
            0xcd, 0x21, // 0108: INT 21h
            0x40, // 010A: INC AX
            0xb8, 0x00, 0x4c, // 010B: MOV AX, 4C00h
            0xcd, 0x21, // 010E: INT 21h
        ];
        let (_, cfg3) = compile_pil(&shared, "SHARED21.COM").unwrap();
        assert!(
            cfg3.sites.contains_key(&0x10a),
            "shared INT 21h stub must keep fallthrough discovery"
        );
    }

    #[test]
    fn pil_rust_cfg_skips_fpu_instructions() {
        // FLDZ (D9 EE); INC AX (40); MOV AX, 4C00h; INT 21h
        let com = [0xd9, 0xee, 0x40, 0xb8, 0x00, 0x4c, 0xcd, 0x21];
        let (_, cfg) = compile_pil(&com, "FPUCFG.COM").unwrap();
        assert!(
            cfg.sites.contains_key(&0x102),
            "instruction after x87 escape must be discovered"
        );
    }

    #[test]
    fn pil_backend_detects_external_smc_via_code_stamp() {
        unsafe extern "C" fn mock_inc_ax(ctx: *mut DinePilCtx, _budget: u32) {
            if (*ctx).eip == 0x100 {
                (*ctx).regs[0] = (*ctx).regs[0].wrapping_add(1);
                (*ctx).eip = 0x101;
                (*ctx).steps_done = 1;
                (*ctx).exit_kind = 0;
            } else {
                (*ctx).exit_kind = 1;
            }
        }
        let com = [0x40, 0x90, 0xb8, 0x00, 0x4c, 0xcd, 0x21];
        let (img_bytes, _) = compile_pil(&com, "EXTSMC.COM").unwrap();
        let img = PilImage::read(&img_bytes).unwrap();
        let loaded = dos::load(&img.image, "EXTSMC.COM").unwrap();
        let module_base = loaded.dos.module_base;
        let mut session = dos::session::Session::new(loaded);
        img.attach(&mut session, mock_inc_ax).unwrap();

        session.run(1).unwrap();
        assert_eq!(session.machine().unwrap().cpu.regs[0], 1);
        assert_eq!(session.machine().unwrap().cpu.eip, 0x101);

        // External write directly to RAM (simulating REP STOSB / DOS read) bypassing dine_pil_write.
        {
            let p = session.machine_mut().unwrap();
            p.cpu.eip = 0x100;
            p.cpu.regs[0] = 0;
            p.cpu.regs[1] = 0;
            p.ram.store(module_base, crate::MemWidth::Byte, 0x41).unwrap();
        }
        session.run(1).unwrap();
        assert_eq!(session.machine().unwrap().cpu.regs[1], 1);
        assert_eq!(session.machine().unwrap().cpu.regs[0], 0);

        // Restoring original code byte and writing a non-code byte in the same 64-byte line
        // triggers re-validation without disabling compiled execution.
        {
            let p = session.machine_mut().unwrap();
            p.cpu.eip = 0x100;
            p.cpu.regs[0] = 0;
            p.ram.store(module_base, crate::MemWidth::Byte, 0x40).unwrap();
            p.ram
                .store(module_base + 16, crate::MemWidth::Byte, 0x99)
                .unwrap();
        }
        session.run(1).unwrap();
        assert_eq!(session.machine().unwrap().cpu.regs[0], 1);
    }

    #[test]
    fn pil_backend_may_block_filters_to_compiled_block_leaders_and_clean_stamp() {
        use crate::dos::InstructionBackend;
        unsafe extern "C" fn mock_entry(_ctx: *mut DinePilCtx, _budget: u32) {}
        // 0100: MOV CX, 1 (B9 01 00); 0103: INC AX (40); 0104: MOV AX, 4C00h; INT 21h
        let com = [0xb9, 0x01, 0x00, 0x40, 0xb8, 0x00, 0x4c, 0xcd, 0x21];
        let (img_bytes, cfg) = compile_pil(&com, "LEADER.COM").unwrap();
        // Leader at 0x100 (offset 0) is marked 2; interior instruction bytes are marked 1.
        assert_eq!(cfg.code_mask[0], 2);
        assert_eq!(cfg.code_mask[1], 1);
        assert_eq!(cfg.code_mask[3], 1);

        let img = PilImage::read(&img_bytes).unwrap();
        let mut p = dos::load(&img.image, "LEADER.COM").unwrap();
        let module_base = p.dos.module_base;
        let start = module_base as usize;
        let original = p.ram.bytes()[start..start + p.dos.module_bytes].to_vec();
        let (code_start, code_end) = (module_base, module_base + 7);
        let code_stamp = p.ram.watch_code(code_start, 7);
        let mut backend = CompiledPilBackend {
            original,
            code_mask: img.code_mask,
            has_leader_marks: true,
            module_base,
            code_start,
            code_end,
            initial_cs: p.selectors[1],
            cs_base: p.image.segments[1].base,
            entry: mock_entry,
            code_stamp,
            code_dirty: false,
            blocks: 0,
            instructions: 0,
        };
        // Leader IP returns true; interior byte & uncompiled IP return false.
        assert!(backend.may_block(&p.image, &p.ram, 0x100));
        assert!(!backend.may_block(&p.image, &p.ram, 0x101));
        assert!(!backend.may_block(&p.image, &p.ram, 0x103));
        assert!(!backend.may_block(&p.image, &p.ram, 0x120));

        // While code_dirty is true and stamp is unchanged, may_block returns false in O(1).
        backend.code_dirty = true;
        backend.code_stamp = p.ram.watch_code(code_start, 7);
        assert!(!backend.may_block(&p.image, &p.ram, 0x100));

        // After a new write touches the watched region, may_block returns true to re-check.
        p.ram.store(module_base + 3, crate::MemWidth::Byte, 0x41).unwrap();
        assert!(backend.may_block(&p.image, &p.ram, 0x100));
    }

    #[test]
    fn pil_ffi_helpers_enforce_bounds_readonly_and_smc_detection() {
        let mut ram = Ram::new(64 * 1024);
        let module_base = 0x1000u32;
        let original = vec![0x90, 0x40, 0xc3];
        ram.write_bytes(module_base, &original).unwrap();
        ram.protect(0x2000, 16).unwrap();
        let code_mask = vec![1, 1, 1];
        let mut segments = [address::SegmentCache::real_mode(0); 6];
        segments[3] = address::SegmentCache::real_mode(0x100); // DS base = 0x1000
        segments[2] = address::SegmentCache::real_mode(0x300); // SS base = 0x3000
        let mut dirty = false;
        let mut host = HostMem {
            ram: &mut ram as *mut Ram,
            segments: &segments,
            module_base,
            original: &original,
            code_mask: &code_mask,
            code_dirty: &mut dirty,
            fault: None,
        };
        let ptr = (&mut host as *mut HostMem<'_>).cast();
        let mut out = 0u32;
        unsafe {
            assert_eq!(dine_pil_read(ptr, 3, 0, 2, 0x100, &mut out), 0);
            assert_eq!(out, 0x4090);
            // Write to non-code DS offset 0x10 returns 0 and keeps code_dirty false.
            assert_eq!(dine_pil_check_write(ptr, 3, 0x10, 2, 0x100), 0);
            assert_eq!(dine_pil_write(ptr, 3, 0x10, 2, 0x1234, 0x100), 0);
            assert!(!*host.code_dirty);
            // Write to compiled code byte returns 1 and sets code_dirty.
            assert_eq!(dine_pil_write(ptr, 3, 1, 1, 0x41, 0x100), 1);
            assert!(*host.code_dirty);
            // Write to protected physical 0x2000 (DS offset 0x1000) returns -1 with MemoryAccess.
            assert_eq!(dine_pil_check_write(ptr, 3, 0x1000, 1, 0x100), -1);
            assert!(matches!(
                host.fault,
                Some(ExecError::MemoryAccess { write: true, .. })
            ));
            // Past segment limit faults with GeneralProtection / StackSegment.
            assert_eq!(dine_pil_read(ptr, 3, 0xffff, 2, 0x100, &mut out), -1);
            assert!(matches!(
                host.fault,
                Some(ExecError::GeneralProtection { eip: 0x100, .. })
            ));
            assert_eq!(dine_pil_check_write(ptr, 2, 0xffff, 2, 0x102), -1);
            assert!(matches!(
                host.fault,
                Some(ExecError::StackSegment { eip: 0x102, .. })
            ));
        }
    }

    #[test]
    fn pil_backend_uses_runtime_block_fallback_for_x87_and_uncompiled_code() {
        unsafe extern "C" fn mock_entry(ctx: *mut DinePilCtx, _budget: u32) {
            if (*ctx).eip == 0x100 {
                (*ctx).regs[1] = 20;
                (*ctx).eip = 0x103;
                (*ctx).steps_done = 1;
                (*ctx).exit_kind = 0;
            } else {
                (*ctx).exit_kind = 1;
            }
        }
        // 0100: MOV CX, 20; 0103: FLDZ; 0105: FSTP ST(0); 0107: LOOP 0103; 0109: MOV AX, 4C00h; 010C: INT 21h
        let com = [
            0xb9, 0x14, 0x00, 0xd9, 0xee, 0xdd, 0xd8, 0xe2, 0xfa, 0xb8, 0x00, 0x4c, 0xcd, 0x21,
        ];
        let (img_bytes, _) = compile_pil(&com, "X87FALLBACK.COM").unwrap();
        let img = PilImage::read(&img_bytes).unwrap();
        let mut loaded = dos::load(&img.image, "X87FALLBACK.COM").unwrap();
        loaded.select_fpu(true).unwrap();
        let mut session = dos::session::Session::new(loaded);
        img.attach(&mut session, mock_entry).unwrap();

        session.run(1000).unwrap();
        assert_eq!(session.exit_code(), Some(0));
        let blocks = &session.machine().unwrap().blocks;
        if precompiled::forms() > 0 {
            assert!(blocks.blocks > 0, "expected runtime block fallback for x87 loop");
            assert!(
                blocks.runs < blocks.blocks,
                "expected runtime fallback block chaining (runs={} < blocks={})",
                blocks.runs,
                blocks.blocks
            );
        }
        let (reply, _) = session.command(0, "snapshot").unwrap();
        assert!(reply.contains("\"pil_compiled_blocks\":1"), "{reply}");
        assert!(reply.contains("\"interpreter_instructions\":0"), "{reply}");
    }

    #[test]
    fn pil_image_supports_mz_executables_larger_than_one_mib() {
        let code = [0xb8, 0x00, 0x4c, 0xcd, 0x21];
        let mut bytes = vec![0u8; 32];
        bytes[..2].copy_from_slice(b"MZ");
        let declared = bytes.len() + code.len();
        bytes[2..4].copy_from_slice(&((declared % 512) as u16).to_le_bytes());
        bytes[4..6].copy_from_slice(&(declared.div_ceil(512) as u16).to_le_bytes());
        bytes[8..10].copy_from_slice(&2u16.to_le_bytes());
        bytes[12..14].copy_from_slice(&0xffffu16.to_le_bytes());
        bytes[16..18].copy_from_slice(&0xfffeu16.to_le_bytes());
        bytes[24..26].copy_from_slice(&28u16.to_le_bytes());
        bytes.extend_from_slice(&code);
        bytes.resize(1_200_000, 0);
        let (img_bytes, cfg) = compile_pil(&bytes, "BIGOVL.EXE").unwrap();
        let parsed = PilImage::read(&img_bytes).unwrap();
        assert_eq!(parsed.resource.len(), bytes.len());
        assert!(!cfg.sites.is_empty());
    }

    #[test]
    fn pil_rust_dce_and_scc_emission_eliminates_dead_flags_and_absorbs_leaf() {
        // 0100: MOV CX, 3; MOV AX, 1; MOV BX, 2; MOV DX, 0
        // 010C (loop): CALL 0124 (leaf: INC AX; RET)
        // 010F: XOR SI, SI; XOR DI, DI; ADD DX, AX; CMP DX, 400h; JG 011F; SUB BX, AX; LOOP 010C
        // 011F: MOV AX, 4C00h; INT 21h
        // 0123: INT3 (unreachable pad); 0124: INC AX; RET
        let com = [
            0xb9, 0x03, 0x00, // 0100: MOV CX, 3
            0xb8, 0x01, 0x00, // 0103: MOV AX, 1
            0xbb, 0x02, 0x00, // 0106: MOV BX, 2
            0xba, 0x00, 0x00, // 0109: MOV DX, 0
            0xe8, 0x12, 0x00, // 010C: CALL 0121
            0x31, 0xf6, // 010F: XOR SI, SI
            0x31, 0xff, // 0111: XOR DI, DI
            0x01, 0xc2, // 0113: ADD DX, AX
            0x81, 0xfa, 0x00, 0x04, // 0115: CMP DX, 0400h
            0x7f, 0x04, // 0119: JG 011F
            0x29, 0xc3, // 011B: SUB BX, AX
            0xe2, 0xed, // 011D: LOOP 010C
            0xb8, 0x00, 0x4c, // 011F: MOV AX, 4C00h
            0xcd, 0x21, // 0122: INT 21h
        ];
        let mut full = com.to_vec();
        // Replace relative CALL offset at 010D..010F to target 0x0124 after INT 21h:
        // next_eip = 0x010F, target = 0x0124 => disp = 0x0015.
        full[13] = 0x15;
        full[14] = 0x00;
        full.extend_from_slice(&[0x40, 0xc3]); // 0124: INC AX; RET

        let (_, cfg) = compile_pil(&full, "DCESCC.COM").unwrap();
        let rust = crate::block_compiler::pil_rust::emit_application_rust(
            &cfg,
            "app.pilimg",
            "DCESCC.COM",
        );

        let scc_pos = rust.find("'scc_0: loop").expect("expected loop SCC across CALL");
        let scc_body = &rust[scc_pos..];
        let scc_end = scc_body.find("_ => continue 'dispatch,").unwrap();
        let scc_section = &scc_body[..scc_end];
        // Leaf callee (0x124 = 292) must be absorbed inside 'scc_0.
        assert!(scc_section.contains("292u32 =>"), "{scc_section}");

        // Loop body block at 0x10F (= 271) chains XOR SI, XOR DI, ADD DX, CMP DX, JG, SUB BX, LOOP:
        // XOR SI, XOR DI, ADD DX are all dead-flag eliminated (no count_ones),
        // CMP DX defers its count_ones into `if branch_taken`, and only SUB BX has a hot count_ones.
        let arm_271 = scc_section
            .split("271u32 => {")
            .nth(1)
            .and_then(|s| s.split("283u32 => {").next())
            .expect("missing arm for 271u32");
        assert_eq!(arm_271.matches("count_ones").count(), 2, "{arm_271}");
        let taken_branch = arm_271.split("if branch_taken {").nth(1).unwrap();
        assert!(
            taken_branch.contains("count_ones"),
            "expected deferred parity in cold taken branch: {arm_271}"
        );
    }

    #[test]
    fn pil_rust_optimized_code_matches_interpreter_on_flags_faults_and_budgets() {
        use std::{
            fs,
            process::Command,
            time::{SystemTime, UNIX_EPOCH},
        };

        fn interp_run(com: &[u8], init_dx: u16, init_cx: u16, budget: usize) -> (u32, u32, u32, u32, u32, usize, Option<u16>) {
            let mut p = dos::load(com, "EXACT.COM").unwrap();
            p.blocks.mode = Some(crate::precompiled::Mode::Off);
            p.cpu.regs[2] = u32::from(init_dx);
            p.cpu.regs[1] = u32::from(init_cx);
            if budget == 0 {
                return (
                    p.cpu.regs[0] & 0xffff,
                    p.cpu.regs[1] & 0xffff,
                    p.cpu.regs[2] & 0xffff,
                    p.cpu.eflags & 0x8d5,
                    p.cpu.undefined_flags & 0x8d5,
                    0,
                    Some(p.cpu.eip as u16),
                );
            }
            let res = dos::run(p, budget).unwrap();
            let fault_eip = match &res.stop {
                dos::Stop::Exit(_) => res.loaded.cpu.eip.wrapping_sub(2),
                _ => res.loaded.cpu.eip,
            };
            (
                res.loaded.cpu.regs[0] & 0xffff,
                res.loaded.cpu.regs[1] & 0xffff,
                res.loaded.cpu.regs[2] & 0xffff,
                res.loaded.cpu.eflags & 0x8d5,
                res.loaded.cpu.undefined_flags & 0x8d5,
                res.completed,
                Some(fault_eip as u16),
            )
        }

        // Fixture 1: ADD + CMP + JG with deferred CF/PF/AF, taken branch reads flags via PUSHF; POP AX.
        // 0100: 01 CA       ADD DX, CX
        // 0102: 83 FA 05    CMP DX, 5
        // 0105: 7F 07       JG 010E
        // 0107: 29 CB       SUB BX, CX
        // 0109: B8 00 4C    MOV AX, 4C00h
        // 010C: CD 21       INT 21h
        // 010E: 9C          PUSHF
        // 010F: 58          POP AX
        // 0110: 89 C1       MOV CX, AX
        // 0112: B8 00 4C    MOV AX, 4C00h
        // 0115: CD 21       INT 21h
        let f_cmp = [
            0x01, 0xca, // 0100: ADD DX, CX
            0x83, 0xfa, 0x05, // 0102: CMP DX, 5
            0x7f, 0x07, // 0105: JG 010E
            0x29, 0xcb, // 0107: SUB BX, CX
            0xb8, 0x00, 0x4c, // 0109: MOV AX, 4C00h
            0xcd, 0x21, // 010C: INT 21h
            0x9c, // 010E: PUSHF
            0x58, // 010F: POP AX
            0x89, 0xc1, // 0110: MOV CX, AX
            0xb8, 0x00, 0x4c, // 0112: MOV AX, 4C00h
            0xcd, 0x21, // 0115: INT 21h
        ];

        // Fixture 2: ADD CX, DX followed by faulting MOV AX, [0FFFFh], followed by SUB CX, DX (kills ADD flags on fallthrough).
        // 0100: 01 D1       ADD CX, DX
        // 0102: A1 FF FF    MOV AX, [0FFFFh] (faults before retire: ADD's exact flags & undef must survive!)
        // 0105: 29 D1       SUB CX, DX
        // 0107: B8 00 4C    MOV AX, 4C00h
        // 010A: CD 21       INT 21h
        let f_fault = [
            0x01, 0xd1, 0xa1, 0xff, 0xff, 0x29, 0xd1, 0xb8, 0x00, 0x4c, 0xcd, 0x21,
        ];

        // Fixture 3: Chained loop + CALL leaf for tight budget checks (budget = 1..=25).
        // 0100: B9 04 00    MOV CX, 4
        // 0103: B8 01 00    MOV AX, 1
        // 0106: E8 06 00    CALL 010F
        // 0109: E2 FB       LOOP 0106
        // 010B: B8 00 4C    MOV AX, 4C00h
        // 010E: CD 21       INT 21h
        // 010F: 40          INC AX
        // 0110: C3          RET
        let f_loop = [
            0xb9, 0x04, 0x00, 0xb8, 0x01, 0x00, 0xe8, 0x06, 0x00, 0xe2, 0xfb, 0xb8, 0x00, 0x4c,
            0xcd, 0x21, 0x40, 0xc3,
        ];

        fn strip_for_harness(rust: &str) -> String {
            let no_use = rust
                .lines()
                .filter(|l| {
                    !l.starts_with("use std::ffi::")
                        && !l.contains("link(name = \"dine\"")
                        && !l.contains("fn dine_run_pil_v1")
                        && !l.contains("fn dine_session_pil_v1")
                })
                .collect::<Vec<_>>()
                .join("\n");
            let end = no_use.find("fn main()").unwrap();
            format!("use std::ffi::c_void;\n{}", &no_use[..end])
        }

        let (_, cfg1) = compile_pil(&f_cmp, "FCMP.COM").unwrap();
        let (_, cfg2) = compile_pil(&f_fault, "FFAULT.COM").unwrap();
        let (_, cfg3) = compile_pil(&f_loop, "FLOOP.COM").unwrap();
        let m1 = strip_for_harness(&crate::block_compiler::pil_rust::emit_application_rust(&cfg1, "a", "A"));
        let m2 = strip_for_harness(&crate::block_compiler::pil_rust::emit_application_rust(&cfg2, "b", "B"));
        let m3 = strip_for_harness(&crate::block_compiler::pil_rust::emit_application_rust(&cfg3, "c", "C"));

        let exp_cmp_fall = interp_run(&f_cmp, 2, 1, 1000);
        let exp_cmp_taken = interp_run(&f_cmp, 4, 3, 1000);
        let exp_cmp_eq = interp_run(&f_cmp, 5, 0, 1000);
        let exp_fault = interp_run(&f_fault, 0x1234, 0xf001, 1000);
        let mut loop_table = Vec::new();
        for s in 0..=25 {
            loop_table.push(interp_run(&f_loop, 0, 0, s));
        }

        let mut src = format!(
            "mod m1 {{\n{m1}\n}}\nmod m2 {{\n{m2}\n}}\nmod m3 {{\n{m3}\n}}\n\
             use std::ffi::c_void;\n\
             #[no_mangle] pub unsafe extern \"C\" fn dine_pil_read(_h: *mut c_void, _s: u8, off: u32, bytes: u8, _eip: u32, out: *mut u32) -> i32 {{\n\
                 let ram = &*(_h as *const Vec<u8>);\n\
                 if off + bytes as u32 > 0x10000 {{ return -1; }}\n\
                 let p = 0x10000usize + off as usize;\n\
                 *out = match bytes {{ 1 => ram[p] as u32, 2 => u16::from_le_bytes([ram[p], ram[p+1]]) as u32, _ => 0 }};\n\
                 0\n\
             }}\n\
             #[no_mangle] pub unsafe extern \"C\" fn dine_pil_write(_h: *mut c_void, _s: u8, off: u32, bytes: u8, val: u32, _eip: u32) -> i32 {{\n\
                 let ram = &mut *(_h as *mut Vec<u8>);\n\
                 if off + bytes as u32 > 0x10000 {{ return -1; }}\n\
                 let p = 0x10000usize + off as usize;\n\
                 match bytes {{ 1 => ram[p] = val as u8, 2 => ram[p..p+2].copy_from_slice(&(val as u16).to_le_bytes()), _ => return -1 }};\n\
                 0\n\
             }}\n\
             #[no_mangle] pub unsafe extern \"C\" fn dine_pil_check_write(_h: *mut c_void, _s: u8, off: u32, bytes: u8, _eip: u32) -> i32 {{\n\
                 if off + bytes as u32 > 0x10000 {{ -1 }} else {{ 0 }}\n\
             }}\n\
             #[no_mangle] pub unsafe extern \"C\" fn dine_pil_check_span(_h: *mut c_void, _s: u8, off: u64, bytes: u32, _eip: u32) -> i32 {{\n\
                 if off + bytes as u64 > 0x10000 {{ -1 }} else {{ 0 }}\n\
             }}\n\
             macro_rules! run_case {{\n\
                 ($m:ident, $code:expr, $dx:expr, $cx:expr, $budget:expr) => {{{{\n\
                     let mut ram = vec![0u8; 0x30000];\n\
                     ram[0x10100..0x10100+$code.len()].copy_from_slice($code);\n\
                     let mut watch = vec![0u64; 4096];\n\
                     let mut ctx = $m::DinePilCtx {{\n\
                         regs: [0, $cx, $dx, 0, 0xfffe, 0, 0, 0],\n\
                         eflags: 0x202, undefined: 0, eip: 0x100,\n\
                         selectors: [0x1000; 6], seg_bases: [0x10000; 6],\n\
                         seg_fast_mask: 0x3f, code_limit: 0xffff,\n\
                         ram_ptr: ram.as_mut_ptr(), watch_ptr: watch.as_mut_ptr(),\n\
                         ram_fast_limit: 0x20000, code_start: 0x10100, code_end: 0x10100 + $code.len() as u32,\n\
                         steps_done: 0, exit_kind: 0, fault_eip: 0, fault_vector: 0,\n\
                         host: (&mut ram as *mut Vec<u8>).cast(),\n\
                     }};\n\
                     unsafe {{ $m::run_compiled(&mut ctx, $budget); }}\n\
                     (ctx.regs[0] & 0xffff, ctx.regs[1] & 0xffff, ctx.regs[2] & 0xffff, ctx.eflags & 0x8d5, ctx.undefined & 0x8d5, ctx.steps_done, ctx.eip, ctx.exit_kind)\n\
                 }}}}\n\
             }}\n\
             fn main() {{\n\
                 let f_cmp = {f_cmp:?};\n\
                 let f_fault = {f_fault:?};\n\
                 let f_loop = {f_loop:?};\n\
                 let r = run_case!(m1, &f_cmp, 2, 1, 1000);\n\
                 assert_eq!((r.0, r.1, r.2, r.3, r.4, r.6), ({}, {}, {}, {}, {}, {}));\n\
                 let r = run_case!(m1, &f_cmp, 4, 3, 1000);\n\
                 assert_eq!((r.0, r.1, r.2, r.3, r.4, r.6), ({}, {}, {}, {}, {}, {}));\n\
                 let r = run_case!(m1, &f_cmp, 5, 0, 1000);\n\
                 assert_eq!((r.0, r.1, r.2, r.3, r.4, r.6), ({}, {}, {}, {}, {}, {}));\n\
                 let rf = run_case!(m2, &f_fault, 0x1234, 0xf001, 1000);\n\
                 assert_eq!(rf.7, 3);\n\
                 assert_eq!((rf.0, rf.1, rf.2, rf.3, rf.4, rf.6), ({}, {}, {}, {}, {}, {}));\n\
                 let loop_table: [(u32, u32, u32, u32, u32, u16); 26] = [\n",
            exp_cmp_fall.0, exp_cmp_fall.1, exp_cmp_fall.2, exp_cmp_fall.3, exp_cmp_fall.4, exp_cmp_fall.6.unwrap(),
            exp_cmp_taken.0, exp_cmp_taken.1, exp_cmp_taken.2, exp_cmp_taken.3, exp_cmp_taken.4, exp_cmp_taken.6.unwrap(),
            exp_cmp_eq.0, exp_cmp_eq.1, exp_cmp_eq.2, exp_cmp_eq.3, exp_cmp_eq.4, exp_cmp_eq.6.unwrap(),
            exp_fault.0, exp_fault.1, exp_fault.2, exp_fault.3, exp_fault.4, exp_fault.6.unwrap(),
        );
        for exp in &loop_table {
            use std::fmt::Write as _;
            writeln!(
                &mut src,
                "    ({}, {}, {}, {}, {}, {}),",
                exp.0, exp.1, exp.2, exp.3, exp.4, exp.6.unwrap()
            )
            .unwrap();
        }
        src.push_str(
            "    ];\n\
                 let rl = run_case!(m3, &f_loop, 0, 0, 1000);\n\
                 assert_eq!(rl.7, 1);\n\
                 assert_eq!((rl.0, rl.1, rl.2, rl.3, rl.4, rl.6 as u16), loop_table[rl.5 as usize]);\n\
                 for b in 1..=25u32 {\n\
                     let rb = run_case!(m3, &f_loop, 0, 0, b);\n\
                     assert!(rb.5 <= b);\n\
                     assert_eq!((rb.0, rb.1, rb.2, rb.3, rb.4, rb.6 as u16), loop_table[rb.5 as usize], \"budget={b}\");\n\
                 }\n\
             }\n",
        );

        let dir = std::env::temp_dir().join(format!(
            "pil-rust-opt-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("harness.rs");
        fs::write(&path, src).unwrap();
        let bin = dir.join(if cfg!(windows) { "harness.exe" } else { "harness" });
        let compiled = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition=2021", "-Awarnings", "-O"])
            .arg(&path)
            .arg("-o")
            .arg(&bin)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "rustc failed: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let executed = Command::new(&bin).output().unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(
            executed.status.success(),
            "harness failed: {}",
            String::from_utf8_lossy(&executed.stderr)
        );
    }
}

//! Minimal ACPI 1.0 firmware tables (`RSDP`, `RSDT`, `FADT`, `DSDT`) placed
//! in unused, 16-byte-aligned BIOS ROM space (`FC100h..FCFFFh`), leaving the
//! legacy `$PIR` table (`FC000h`), `INT 10h` ROM (`FD000h`), UMB range and
//! `E820h` memory map unchanged.
use pil_cpu::{MemWidth, Ram};
use pil_pc::acpi as pm;

pub const RSDP_ADDRESS: u32 = 0xfc100;
pub const RSDT_ADDRESS: u32 = 0xfc120;
pub const FADT_ADDRESS: u32 = 0xfc160;
pub const DSDT_ADDRESS: u32 = 0xfc1e0;
const ROM_END: u32 = 0xfd000;

const FADT_LEN: usize = 116;
const RSDT_LEN: usize = 40;
const RSDP_LEN: usize = 20;

const OEM_ID: &[u8; 6] = b"PILPC ";
const CREATOR_ID: &[u8; 4] = b"PIL ";

/// `WBINVD` (0) | `PROC_C1` (2) | `PWR_BUTTON` (4) | `SLP_BUTTON` (5).
/// `TMR_VAL_EXT` (8) is clear to advertise the 24-bit PM timer.
const FADT_FLAGS: u32 = 0x0000_0035;

fn checksum(bytes: &[u8]) -> u8 {
    0u8.wrapping_sub(bytes.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)))
}

fn sdt_header(sig: &[u8; 4], len: u32, rev: u8, table_id: &[u8; 8]) -> [u8; 36] {
    let mut h = [0u8; 36];
    h[0..4].copy_from_slice(sig);
    h[4..8].copy_from_slice(&len.to_le_bytes());
    h[8] = rev;
    h[10..16].copy_from_slice(OEM_ID);
    h[16..24].copy_from_slice(table_id);
    h[24..28].copy_from_slice(&1u32.to_le_bytes());
    h[28..32].copy_from_slice(CREATOR_ID);
    h[32..36].copy_from_slice(&1u32.to_le_bytes());
    h
}

fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'A'..=b'F' => b - b'A' + 10,
        b'a'..=b'f' => b - b'a' + 10,
        _ => panic!("invalid EISA ID hex digit: {b}"),
    }
}

/// Encode a 7-byte PNP/EISA identifier (3 uppercase letters + 4 hex digits)
/// into the little-endian ACPI `EISAID` dword format.
pub(super) fn eisa_id(id: &[u8; 7]) -> u32 {
    let c0 = u16::from(id[0] - 0x40) & 0x1f;
    let c1 = u16::from(id[1] - 0x40) & 0x1f;
    let c2 = u16::from(id[2] - 0x40) & 0x1f;
    let vendor = (c0 << 10) | (c1 << 5) | c2;
    let prod_hi = (hex_nibble(id[3]) << 4) | hex_nibble(id[4]);
    let prod_lo = (hex_nibble(id[5]) << 4) | hex_nibble(id[6]);
    u32::from_le_bytes([(vendor >> 8) as u8, vendor as u8, prod_hi, prod_lo])
}

/// Encode an AML `PkgLength` whose total value includes its own header length.
fn pkg_len(body_len: usize) -> Vec<u8> {
    if body_len + 1 <= 0x3f {
        vec![(body_len + 1) as u8]
    } else if body_len + 2 <= 0x0fff {
        let total = body_len + 2;
        vec![0x40 | ((total & 0x0f) as u8), ((total >> 4) & 0xff) as u8]
    } else {
        let total = body_len + 3;
        vec![
            0x80 | ((total & 0x0f) as u8),
            ((total >> 4) & 0xff) as u8,
            ((total >> 12) & 0xff) as u8,
        ]
    }
}

fn aml_int(value: u32) -> Vec<u8> {
    match value {
        0 => vec![0x00],
        1 => vec![0x01],
        2..=0xff => vec![0x0a, value as u8],
        0x100..=0xffff => {
            let b = (value as u16).to_le_bytes();
            vec![0x0b, b[0], b[1]]
        }
        _ => {
            let b = value.to_le_bytes();
            vec![0x0c, b[0], b[1], b[2], b[3]]
        }
    }
}

fn aml_name(name: &[u8; 4], value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + value.len());
    out.push(0x08);
    out.extend_from_slice(name);
    out.extend_from_slice(value);
    out
}

fn aml_package(elements: &[Vec<u8>]) -> Vec<u8> {
    let body_len = 1 + elements.iter().map(Vec::len).sum::<usize>();
    let len = pkg_len(body_len);
    let mut out = Vec::with_capacity(1 + len.len() + body_len);
    out.push(0x12);
    out.extend_from_slice(&len);
    out.push(elements.len() as u8);
    for elem in elements {
        out.extend_from_slice(elem);
    }
    out
}

fn aml_buffer(bytes: &[u8]) -> Vec<u8> {
    let size = aml_int(bytes.len() as u32);
    let body_len = size.len() + bytes.len();
    let len = pkg_len(body_len);
    let mut out = Vec::with_capacity(1 + len.len() + body_len);
    out.push(0x11);
    out.extend_from_slice(&len);
    out.extend_from_slice(&size);
    out.extend_from_slice(bytes);
    out
}

fn aml_scope(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = pkg_len(4 + body.len());
    let mut out = Vec::with_capacity(1 + len.len() + 4 + body.len());
    out.push(0x10);
    out.extend_from_slice(&len);
    out.extend_from_slice(name);
    out.extend_from_slice(body);
    out
}

fn aml_device(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = pkg_len(4 + body.len());
    let mut out = Vec::with_capacity(2 + len.len() + 4 + body.len());
    out.extend_from_slice(&[0x5b, 0x82]);
    out.extend_from_slice(&len);
    out.extend_from_slice(name);
    out.extend_from_slice(body);
    out
}

fn aml_processor(name: &[u8; 4], id: u8, pblk_addr: u32, pblk_len: u8) -> Vec<u8> {
    let len = pkg_len(10);
    let mut out = Vec::with_capacity(2 + len.len() + 10);
    out.extend_from_slice(&[0x5b, 0x83]);
    out.extend_from_slice(&len);
    out.extend_from_slice(name);
    out.push(id);
    out.extend_from_slice(&pblk_addr.to_le_bytes());
    out.push(pblk_len);
    out
}

pub(super) fn res_io(base: u16, length: u8) -> [u8; 8] {
    let [lo, hi] = base.to_le_bytes();
    [0x47, 0x01, lo, hi, lo, hi, 0x01, length]
}

/// ACPI 1.0b §6.4.3.5.3 Word Address Space Descriptor (Producer, PosDecode, MinFixed, MaxFixed).
fn res_word_space(res_type: u8, type_flags: u8, min: u16, max: u16, len: u16) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[0] = 0x88;
    b[1..3].copy_from_slice(&13u16.to_le_bytes());
    b[3] = res_type;
    b[4] = 0x0c;
    b[5] = type_flags;
    b[8..10].copy_from_slice(&min.to_le_bytes());
    b[10..12].copy_from_slice(&max.to_le_bytes());
    b[14..16].copy_from_slice(&len.to_le_bytes());
    b
}

/// ACPI 1.0b §6.4.3.5.2 DWord Memory Address Space Descriptor (Producer, PosDecode, MinFixed, MaxFixed).
fn res_dword_memory(type_flags: u8, min: u32, max: u32, len: u32) -> [u8; 26] {
    let mut b = [0u8; 26];
    b[0] = 0x87;
    b[1..3].copy_from_slice(&23u16.to_le_bytes());
    b[3] = 0x00;
    b[4] = 0x0c;
    b[5] = type_flags;
    b[10..14].copy_from_slice(&min.to_le_bytes());
    b[14..18].copy_from_slice(&max.to_le_bytes());
    b[22..26].copy_from_slice(&len.to_le_bytes());
    b
}

pub(super) fn res_irq(irq: u8) -> [u8; 3] {
    let mask = 1u16 << irq;
    [0x22, (mask & 0xff) as u8, (mask >> 8) as u8]
}

pub(super) fn res_dma(channel: u8) -> [u8; 3] {
    [0x2a, 1u8 << channel, 0x00]
}

fn resource_template(items: &[&[u8]]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for item in items {
        bytes.extend_from_slice(item);
    }
    bytes.extend_from_slice(&[0x79, 0x00]); // EndTag with zero checksum
    aml_buffer(&bytes)
}

fn legacy_device(name: &[u8; 4], hid: &[u8; 7], uid: Option<u32>, present: bool, res: &[&[u8]]) -> Vec<u8> {
    let mut body = aml_name(b"_HID", &aml_int(eisa_id(hid)));
    if let Some(u) = uid {
        body.extend_from_slice(&aml_name(b"_UID", &aml_int(u)));
    }
    if present {
        body.extend_from_slice(&aml_name(b"_STA", &aml_int(0x0f)));
    }
    body.extend_from_slice(&aml_name(b"_CRS", &resource_template(res)));
    aml_device(name, &body)
}

fn build_dsdt() -> Vec<u8> {
    let mut aml = Vec::new();
    // _S5_ package: PM1a_TYP = 5, PM1b_TYP = 0, reserved = 0, 0.
    aml.extend_from_slice(&aml_name(
        b"_S5_",
        &aml_package(&[
            aml_int(u32::from(pm::SLP_TYP_S5)),
            aml_int(0),
            aml_int(0),
            aml_int(0),
        ]),
    ));
    aml.extend_from_slice(&aml_scope(b"_PR_", &aml_processor(b"CPU0", 0, 0, 0)));

    let mut sb = Vec::new();
    // PCI root bridge with static INTA# routing matching $PIR.
    let mut pci = Vec::new();
    pci.extend_from_slice(&aml_name(b"_HID", &aml_int(eisa_id(b"PNP0A03"))));
    pci.extend_from_slice(&aml_name(b"_ADR", &aml_int(0)));
    pci.extend_from_slice(&aml_name(b"_BBN", &aml_int(0)));
    pci.extend_from_slice(&aml_name(b"_UID", &aml_int(0)));
    let prt_entries: Vec<Vec<u8>> = super::pci::PIR_ROUTES
        .iter()
        .map(|&(devfn, irq)| {
            let slot = u32::from(devfn >> 3);
            aml_package(&[
                aml_int((slot << 16) | 0xffff),
                aml_int(0),
                aml_int(0),
                aml_int(u32::from(irq)),
            ])
        })
        .collect();
    pci.extend_from_slice(&aml_name(b"_PRT", &aml_package(&prt_entries)));
    // Standard PCI host-bridge resource windows covering legacy I/O (including
    // compatibility-mode IDE ports 1F0h/3F6h/170h/376h), PCI I/O BARs, the
    // VGA memory aperture, and 32-bit PCI MMIO BARs below local APIC/ROM.
    pci.extend_from_slice(&aml_name(
        b"_CRS",
        &resource_template(&[
            &res_word_space(0x02, 0x00, 0x0000, 0x00ff, 0x0100),
            &res_io(0x0cf8, 8),
            &res_word_space(0x01, 0x03, 0x0000, 0x0cf7, 0x0cf8),
            &res_word_space(0x01, 0x03, 0x0d00, 0xffff, 0xf300),
            &res_dword_memory(0x01, 0x000a_0000, 0x000b_ffff, 0x0002_0000),
            &res_dword_memory(0x01, 0xc000_0000, 0xfebf_ffff, 0x3ec0_0000),
        ]),
    ));
    sb.extend_from_slice(&aml_device(b"PCI0", &pci));

    // Core AT platform devices.
    sb.extend_from_slice(&legacy_device(
        b"PIC0",
        b"PNP0000",
        None,
        false,
        &[&res_io(0x0020, 2), &res_io(0x00a0, 2), &res_irq(2)],
    ));
    sb.extend_from_slice(&legacy_device(
        b"DMA0",
        b"PNP0200",
        None,
        false,
        &[
            &res_io(0x0000, 16),
            &res_io(0x0081, 15),
            &res_io(0x00c0, 32),
            &res_dma(4),
        ],
    ));
    sb.extend_from_slice(&legacy_device(
        b"TMR0",
        b"PNP0100",
        None,
        false,
        &[&res_io(0x0040, 4), &res_irq(0)],
    ));
    sb.extend_from_slice(&legacy_device(
        b"RTC0",
        b"PNP0B00",
        None,
        false,
        &[&res_io(0x0070, 2), &res_irq(8)],
    ));
    sb.extend_from_slice(&legacy_device(
        b"SPKR",
        b"PNP0800",
        None,
        false,
        &[&res_io(0x0061, 1)],
    ));
    sb.extend_from_slice(&legacy_device(
        b"MATH",
        b"PNP0C04",
        None,
        false,
        &[&res_io(0x00f0, 16), &res_irq(13)],
    ));
    sb.extend_from_slice(&legacy_device(
        b"KBD0",
        b"PNP0303",
        None,
        true,
        &[&res_io(0x0060, 1), &res_io(0x0064, 1), &res_irq(1)],
    ));
    // PS/2 auxiliary port declares IRQ 12 only (no I/O ports).
    sb.extend_from_slice(&legacy_device(
        b"MOU0",
        b"PNP0F13",
        None,
        true,
        &[&res_irq(12)],
    ));
    sb.extend_from_slice(&legacy_device(
        b"COM1",
        b"PNP0501",
        Some(1),
        true,
        &[&res_io(0x03f8, 8), &res_irq(4)],
    ));
    aml.extend_from_slice(&aml_scope(b"_SB_", &sb));

    let total_len = 36 + aml.len();
    let mut table = Vec::with_capacity(total_len);
    table.extend_from_slice(&sdt_header(b"DSDT", total_len as u32, 1, b"PILDSDT "));
    table.extend_from_slice(&aml);
    table[9] = checksum(&table);
    table
}

fn build_fadt() -> [u8; FADT_LEN] {
    let mut t = [0u8; FADT_LEN];
    t[0..36].copy_from_slice(&sdt_header(b"FACP", FADT_LEN as u32, 1, b"PILFACP "));
    // FIRMWARE_CTRL (offset 36) stays zero: no FACS.
    t[40..44].copy_from_slice(&DSDT_ADDRESS.to_le_bytes());
    // INT_MODEL (offset 44) = 0 (dual 8259A PIC).
    t[46..48].copy_from_slice(&pm::SCI_IRQ.to_le_bytes());
    t[48..52].copy_from_slice(&u32::from(pm::SMI_CMD_PORT).to_le_bytes());
    t[52] = pm::ACPI_ENABLE;
    t[53] = pm::ACPI_DISABLE;
    t[56..60].copy_from_slice(&u32::from(pm::PM1A_EVT_BLK).to_le_bytes());
    t[64..68].copy_from_slice(&u32::from(pm::PM1A_CNT_BLK).to_le_bytes());
    t[76..80].copy_from_slice(&u32::from(pm::PM_TMR_BLK).to_le_bytes());
    t[88] = pm::PM1_EVT_LEN;
    t[89] = pm::PM1_CNT_LEN;
    t[91] = pm::PM_TMR_LEN;
    t[96..98].copy_from_slice(&0x0fffu16.to_le_bytes());
    t[98..100].copy_from_slice(&0x0fffu16.to_le_bytes());
    t[108] = 0x32; // CMOS century register index
    t[112..116].copy_from_slice(&FADT_FLAGS.to_le_bytes());
    t[9] = checksum(&t);
    t
}

fn build_rsdt() -> [u8; RSDT_LEN] {
    let mut t = [0u8; RSDT_LEN];
    t[0..36].copy_from_slice(&sdt_header(b"RSDT", RSDT_LEN as u32, 1, b"PILRSDT "));
    t[36..40].copy_from_slice(&FADT_ADDRESS.to_le_bytes());
    t[9] = checksum(&t);
    t
}

fn build_rsdp() -> [u8; RSDP_LEN] {
    let mut t = [0u8; RSDP_LEN];
    t[0..8].copy_from_slice(b"RSD PTR ");
    t[9..15].copy_from_slice(OEM_ID);
    t[15] = 0; // ACPI 1.0
    t[16..20].copy_from_slice(&RSDT_ADDRESS.to_le_bytes());
    t[8] = checksum(&t);
    t
}

fn write_unused_rom(ram: &mut Ram, addr: u32, bytes: &[u8], label: &str) -> Result<(), String> {
    let end = addr
        .checked_add(bytes.len() as u32)
        .ok_or_else(|| format!("{label} address overflow"))?;
    if end > ROM_END {
        return Err(format!("{label} ({addr:05X}h..{end:05X}h) exceeds reserved ROM end {ROM_END:05X}h"));
    }
    for offset in 0..bytes.len() as u32 {
        if ram.load(addr + offset, MemWidth::Byte).ok() != Some(0xff) {
            return Err(format!("{label} overlaps existing BIOS ROM data at {:05X}h", addr + offset));
        }
    }
    ram.write_bytes(addr, bytes)
        .map_err(|e| format!("{label}: {e:?}"))
}

/// Install the static ACPI 1.0 tables into BIOS ROM before write protection.
pub(super) fn install_rom(ram: &mut Ram) -> Result<(), String> {
    let rsdp = build_rsdp();
    let rsdt = build_rsdt();
    let fadt = build_fadt();
    let dsdt = build_dsdt();
    write_unused_rom(ram, RSDP_ADDRESS, &rsdp, "ACPI RSDP")?;
    write_unused_rom(ram, RSDT_ADDRESS, &rsdt, "ACPI RSDT")?;
    write_unused_rom(ram, FADT_ADDRESS, &fadt, "ACPI FADT")?;
    write_unused_rom(ram, DSDT_ADDRESS, &dsdt, "ACPI DSDT")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(bytes: &[u8]) -> u8 {
        bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b))
    }

    fn decode_pkg_len(encoded: &[u8]) -> (usize, usize) {
        let lead = encoded[0];
        let extra = (lead >> 6) as usize;
        let mut total = (lead & if extra == 0 { 0x3f } else { 0x0f }) as usize;
        for i in 0..extra {
            total |= (encoded[1 + i] as usize) << (4 + i * 8);
        }
        (total, 1 + extra)
    }

    fn read_slice(ram: &Ram, addr: u32, len: usize) -> Vec<u8> {
        (0..len as u32)
            .map(|i| ram.load(addr + i, MemWidth::Byte).unwrap() as u8)
            .collect()
    }

    #[test]
    fn eisa_id_and_pkg_len_encodings_match_acpi_spec() {
        assert_eq!(eisa_id(b"PNP0A03"), 0x030a_d041);
        assert_eq!(eisa_id(b"PNP0303"), 0x0303_d041);
        assert_eq!(eisa_id(b"PNP0F13"), 0x130f_d041);
        assert_eq!(eisa_id(b"PNP0501"), 0x0105_d041);

        for body_len in [0usize, 10, 62, 63, 128, 4093, 4094, 5000] {
            let enc = pkg_len(body_len);
            let (total, used) = decode_pkg_len(&enc);
            assert_eq!(used, enc.len(), "body_len={body_len}");
            assert_eq!(total, body_len + used, "body_len={body_len}");
        }
    }

    #[test]
    fn acpi_tables_are_discoverable_valid_and_read_only() {
        let mut disk = vec![0u8; 1440 * 1024];
        disk[510..512].copy_from_slice(&[0x55, 0xaa]);
        let mut p = crate::boot::boot_bios(&disk, 0).unwrap();

        // Paragraph scan finds unique RSDP in E0000h..FFFFFh.
        let mut hits = Vec::new();
        for addr in (0xe0000..0x100000u32).step_by(16) {
            if read_slice(&p.ram, addr, 8) == b"RSD PTR " {
                hits.push(addr);
            }
        }
        assert_eq!(hits, [RSDP_ADDRESS]);

        let rsdp = read_slice(&p.ram, RSDP_ADDRESS, RSDP_LEN);
        assert_eq!(sum(&rsdp), 0);
        assert_eq!(rsdp[15], 0);
        let rsdt_addr = u32::from_le_bytes(rsdp[16..20].try_into().unwrap());
        assert_eq!(rsdt_addr, RSDT_ADDRESS);

        let rsdt = read_slice(&p.ram, rsdt_addr, RSDT_LEN);
        assert_eq!(&rsdt[0..4], b"RSDT");
        assert_eq!(u32::from_le_bytes(rsdt[4..8].try_into().unwrap()), RSDT_LEN as u32);
        assert_eq!(sum(&rsdt), 0);
        let fadt_addr = u32::from_le_bytes(rsdt[36..40].try_into().unwrap());
        assert_eq!(fadt_addr, FADT_ADDRESS);

        let fadt = read_slice(&p.ram, fadt_addr, FADT_LEN);
        assert_eq!(&fadt[0..4], b"FACP");
        assert_eq!(u32::from_le_bytes(fadt[4..8].try_into().unwrap()), FADT_LEN as u32);
        assert_eq!(sum(&fadt), 0);
        assert_eq!(u32::from_le_bytes(fadt[36..40].try_into().unwrap()), 0);
        let dsdt_addr = u32::from_le_bytes(fadt[40..44].try_into().unwrap());
        assert_eq!(dsdt_addr, DSDT_ADDRESS);
        assert_eq!(u16::from_le_bytes(fadt[46..48].try_into().unwrap()), pm::SCI_IRQ);
        assert_eq!(u32::from_le_bytes(fadt[48..52].try_into().unwrap()), u32::from(pm::SMI_CMD_PORT));
        assert_eq!((fadt[52], fadt[53]), (pm::ACPI_ENABLE, pm::ACPI_DISABLE));
        assert_eq!(u32::from_le_bytes(fadt[56..60].try_into().unwrap()), u32::from(pm::PM1A_EVT_BLK));
        assert_eq!(u32::from_le_bytes(fadt[64..68].try_into().unwrap()), u32::from(pm::PM1A_CNT_BLK));
        assert_eq!(u32::from_le_bytes(fadt[76..80].try_into().unwrap()), u32::from(pm::PM_TMR_BLK));
        assert_eq!((fadt[88], fadt[89], fadt[91]), (pm::PM1_EVT_LEN, pm::PM1_CNT_LEN, pm::PM_TMR_LEN));
        assert_eq!(fadt[108], 0x32);
        assert_eq!(u32::from_le_bytes(fadt[112..116].try_into().unwrap()), FADT_FLAGS);

        let dsdt_hdr = read_slice(&p.ram, dsdt_addr, 36);
        assert_eq!(&dsdt_hdr[0..4], b"DSDT");
        let dsdt_len = u32::from_le_bytes(dsdt_hdr[4..8].try_into().unwrap()) as usize;
        assert!(dsdt_addr + dsdt_len as u32 <= ROM_END);
        let dsdt = read_slice(&p.ram, dsdt_addr, dsdt_len);
        assert_eq!(sum(&dsdt), 0);
        for token in [b"_S5_", b"PCI0", b"_PRT", b"KBD0", b"MOU0", b"COM1"] {
            assert!(
                dsdt.windows(4).any(|w| w == token),
                "DSDT missing {}",
                String::from_utf8_lossy(token)
            );
        }

        // Verify PCI0 declares _CRS with bus, I/O and memory bridge windows.
        let pci_pos = dsdt.windows(4).position(|w| w == b"PCI0").unwrap();
        assert_eq!(&dsdt[pci_pos - 4..pci_pos - 2], &[0x5b, 0x82]);
        let (pci_total, _) = decode_pkg_len(&dsdt[pci_pos - 2..]);
        let pci_body = &dsdt[pci_pos - 2..pci_pos - 2 + pci_total];
        let pci_crs_pos = pci_body.windows(4).position(|w| w == b"_CRS").unwrap();
        let pci_crs = &pci_body[pci_crs_pos + 4..];
        for expected in [
            res_word_space(0x02, 0x00, 0x0000, 0x00ff, 0x0100).as_slice(),
            res_io(0x0cf8, 8).as_slice(),
            res_word_space(0x01, 0x03, 0x0000, 0x0cf7, 0x0cf8).as_slice(),
            res_word_space(0x01, 0x03, 0x0d00, 0xffff, 0xf300).as_slice(),
            res_dword_memory(0x01, 0x000a_0000, 0x000b_ffff, 0x0002_0000).as_slice(),
            res_dword_memory(0x01, 0xc000_0000, 0xfebf_ffff, 0x3ec0_0000).as_slice(),
        ] {
            assert!(
                pci_crs.windows(expected.len()).any(|w| w == expected),
                "PCI0 _CRS missing descriptor {expected:02x?}"
            );
        }

        // Verify MOU0 declares only IRQ 12 with no I/O port descriptor (0x47).
        let mou_pos = dsdt.windows(4).position(|w| w == b"MOU0").unwrap();
        // Preceded by 0x5B, 0x82, and a 1-byte PkgLength (device body < 63 bytes).
        assert_eq!(&dsdt[mou_pos - 3..mou_pos - 1], &[0x5b, 0x82]);
        let (mou_total, _mou_hdr) = decode_pkg_len(&dsdt[mou_pos - 1..]);
        let mou_body = &dsdt[mou_pos - 1..mou_pos - 1 + mou_total];
        let crs_pos = mou_body.windows(4).position(|w| w == b"_CRS").unwrap();
        let crs_data = &mou_body[crs_pos + 4..];
        assert!(crs_data.windows(3).any(|w| w == [0x22, 0x00, 0x10]), "MOU0 missing IRQ 12");
        assert!(!crs_data.contains(&0x47), "MOU0 must not declare I/O port descriptors");

        // Guest writes must not corrupt ROM tables.
        p.ram.store(RSDP_ADDRESS, MemWidth::Dword, 0).unwrap();
        assert_eq!(read_slice(&p.ram, RSDP_ADDRESS, 8), b"RSD PTR ");
    }
}

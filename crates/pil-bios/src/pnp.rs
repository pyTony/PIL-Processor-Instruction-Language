//! Minimal Plug and Play BIOS Specification v1.0A (`$PnP`) ROM table and
//! 16-bit `cdecl` `RETF` entry point placed in unused, paragraph-aligned BIOS
//! ROM space (`FC800h..FCFFFh`).
//!
//! Exposes the same static AT/PCI platform devices as `acpi.rs` (plus the
//! floppy controller) using pure 16-bit x86 code that executes identically in
//! real mode, virtual-8086 mode, and 16-bit protected mode with no CPU traps.
use super::acpi::{eisa_id, res_dma, res_io, res_irq};
use pil_cpu::{MemWidth, Ram};

pub const PNP_ADDRESS: u32 = 0xfc800;
pub const PNP_ENTRY_ADDRESS: u32 = 0xfc830;
pub const PNP_ENTRY_OFFSET: u16 = 0xc830;
const NODE_TABLE_OFFSET: u16 = 0xc8c0;
const NODE_TABLE_ADDRESS: u32 = 0xf0000 + NODE_TABLE_OFFSET as u32;
const DEV_NODES_OFFSET: u16 = 0xc900;
const DEV_NODES_ADDRESS: u32 = 0xf0000 + DEV_NODES_OFFSET as u32;
const ROM_END: u32 = 0xfd000;

const HEADER_LEN: usize = 33;
const END_TAG: [u8; 2] = [0x79, 0x00];
/// Static-only device node attributes (`0x0180`).
const NODE_ATTR_STATIC: u16 = 0x0180;

pub const PNP_FUNCTION_NOT_SUPPORTED: u16 = 0x0082;
pub const PNP_INVALID_HANDLE: u16 = 0x0083;
pub const PNP_INVALID_VALUE: u16 = 0x0085;

struct NodeSpec<'a> {
    eisa: &'static [u8; 7],
    type_code: [u8; 3],
    resources: &'a [&'a [u8]],
}

fn build_dev_nodes() -> (Vec<Vec<u8>>, u16) {
    let io_0cf8 = res_io(0x0cf8, 8);
    let io_0020 = res_io(0x0020, 2);
    let io_00a0 = res_io(0x00a0, 2);
    let irq_2 = res_irq(2);
    let io_0000 = res_io(0x0000, 16);
    let io_0081 = res_io(0x0081, 15);
    let io_00c0 = res_io(0x00c0, 32);
    let dma_4 = res_dma(4);
    let io_0040 = res_io(0x0040, 4);
    let irq_0 = res_irq(0);
    let io_0070 = res_io(0x0070, 2);
    let irq_8 = res_irq(8);
    let io_0061 = res_io(0x0061, 1);
    let io_00f0 = res_io(0x00f0, 16);
    let irq_13 = res_irq(13);
    let io_0060 = res_io(0x0060, 1);
    let io_0064 = res_io(0x0064, 1);
    let irq_1 = res_irq(1);
    let irq_12 = res_irq(12);
    let io_03f8 = res_io(0x03f8, 8);
    let irq_4 = res_irq(4);
    let io_03f2 = res_io(0x03f2, 4);
    let io_03f7 = res_io(0x03f7, 1);
    let irq_6 = res_irq(6);
    let dma_2 = res_dma(2);

    let specs = [
        NodeSpec { eisa: b"PNP0A03", type_code: [0x06, 0x00, 0x00], resources: &[&io_0cf8] },
        NodeSpec { eisa: b"PNP0000", type_code: [0x08, 0x00, 0x01], resources: &[&io_0020, &io_00a0, &irq_2] },
        NodeSpec { eisa: b"PNP0200", type_code: [0x08, 0x01, 0x01], resources: &[&io_0000, &io_0081, &io_00c0, &dma_4] },
        NodeSpec { eisa: b"PNP0100", type_code: [0x08, 0x02, 0x01], resources: &[&io_0040, &irq_0] },
        NodeSpec { eisa: b"PNP0B00", type_code: [0x08, 0x03, 0x01], resources: &[&io_0070, &irq_8] },
        NodeSpec { eisa: b"PNP0800", type_code: [0x08, 0x00, 0x00], resources: &[&io_0061] },
        NodeSpec { eisa: b"PNP0C04", type_code: [0x0b, 0x00, 0x00], resources: &[&io_00f0, &irq_13] },
        NodeSpec { eisa: b"PNP0303", type_code: [0x09, 0x00, 0x00], resources: &[&io_0060, &io_0064, &irq_1] },
        NodeSpec { eisa: b"PNP0F13", type_code: [0x09, 0x02, 0x00], resources: &[&irq_12] },
        NodeSpec { eisa: b"PNP0501", type_code: [0x07, 0x00, 0x02], resources: &[&io_03f8, &irq_4] },
        NodeSpec { eisa: b"PNP0700", type_code: [0x01, 0x02, 0x00], resources: &[&io_03f2, &io_03f7, &irq_6, &dma_2] },
    ];

    let mut nodes = Vec::with_capacity(specs.len());
    let mut max_size = 0u16;
    for (handle, spec) in specs.iter().enumerate() {
        let mut node = Vec::with_capacity(48);
        node.extend_from_slice(&0u16.to_le_bytes()); // size placeholder
        node.push(handle as u8);
        node.extend_from_slice(&eisa_id(spec.eisa).to_le_bytes());
        node.extend_from_slice(&spec.type_code);
        node.extend_from_slice(&NODE_ATTR_STATIC.to_le_bytes());
        for res in spec.resources {
            node.extend_from_slice(res);
        }
        node.extend_from_slice(&END_TAG); // Allocated resources end
        node.extend_from_slice(&END_TAG); // Possible resources (none)
        node.extend_from_slice(&END_TAG); // Compatible IDs (none)
        let size = u16::try_from(node.len()).expect("PnP node fits in u16");
        node[0..2].copy_from_slice(&size.to_le_bytes());
        max_size = max_size.max(size);
        nodes.push(node);
    }
    (nodes, max_size)
}

fn checksum(bytes: &[u8]) -> u8 {
    0u8.wrapping_sub(bytes.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)))
}

fn build_header() -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[0..4].copy_from_slice(b"$PnP");
    h[4] = 0x10; // Version 1.0 BCD
    h[5] = HEADER_LEN as u8;
    // h[6..8] control field = 0 (no event notification)
    // h[9..13] event notification flag address = 0
    h[13..15].copy_from_slice(&PNP_ENTRY_OFFSET.to_le_bytes()); // RM entry offset
    h[15..17].copy_from_slice(&0xf000u16.to_le_bytes()); // RM code segment
    h[17..19].copy_from_slice(&PNP_ENTRY_OFFSET.to_le_bytes()); // PM16 entry offset
    h[19..23].copy_from_slice(&0x000f_0000u32.to_le_bytes()); // PM16 code base
    h[23..27].copy_from_slice(&eisa_id(b"PIL0000").to_le_bytes()); // OEM identifier
    h[27..29].copy_from_slice(&0xf000u16.to_le_bytes()); // RM data segment
    h[29..33].copy_from_slice(&0x000f_0000u32.to_le_bytes()); // PM16 data base
    h[8] = checksum(&h);
    h
}

/// Pure 16-bit `cdecl` `RETF` entry point implementing PnP BIOS functions
/// `0x0000` (GetNumberOfSystemDeviceNodes) and `0x0001` (GetSystemDeviceNode).
fn build_entry_code(num_nodes: u8, max_node_size: u16) -> Vec<u8> {
    let mut c = Vec::with_capacity(128);
    let mut labels = std::collections::BTreeMap::<&'static str, usize>::new();
    let mut fixups = Vec::<(usize, &'static str)>::new();
    let rel8 = |c: &mut Vec<u8>, fixups: &mut Vec<(usize, &'static str)>, op: u8, target: &'static str| {
        c.push(op);
        fixups.push((c.len(), target));
        c.push(0);
    };

    // Prologue: save BP, FLAGS, DS, ES, BX, CX, DX, SI, DI.
    c.extend_from_slice(&[0x55, 0x89, 0xe5, 0x9c, 0x1e, 0x06, 0x53, 0x51, 0x52, 0x56, 0x57]);
    // mov ax, [bp+6] (Function)
    c.extend_from_slice(&[0x8b, 0x46, 0x06]);
    // test ax, ax; je fn0
    c.extend_from_slice(&[0x85, 0xc0]);
    rel8(&mut c, &mut fixups, 0x74, "fn0");
    // cmp ax, 1; je fn1
    c.extend_from_slice(&[0x3d, 0x01, 0x00]);
    rel8(&mut c, &mut fixups, 0x74, "fn1");
    // mov ax, PNP_FUNCTION_NOT_SUPPORTED; jmp done
    c.extend_from_slice(&[0xb8]);
    c.extend_from_slice(&PNP_FUNCTION_NOT_SUPPORTED.to_le_bytes());
    rel8(&mut c, &mut fixups, 0xeb, "done");

    // fn0: GetNumberOfSystemDeviceNodes(NumNodes=[bp+8], NodeSize=[bp+12], BiosSel=[bp+16])
    labels.insert("fn0", c.len());
    c.extend_from_slice(&[0xc4, 0x7e, 0x08]); // les di, [bp+8]
    c.extend_from_slice(&[0x26, 0xc6, 0x05, num_nodes]); // mov byte es:[di], num_nodes
    c.extend_from_slice(&[0xc4, 0x7e, 0x0c]); // les di, [bp+12]
    c.extend_from_slice(&[0x26, 0xc7, 0x05]); // mov word es:[di], max_node_size
    c.extend_from_slice(&max_node_size.to_le_bytes());
    c.extend_from_slice(&[0x31, 0xc0]); // xor ax, ax (PNP_SUCCESS)
    rel8(&mut c, &mut fixups, 0xeb, "done");

    // fn1: GetSystemDeviceNode(Node=[bp+8], Buffer=[bp+12], Control=[bp+16], BiosSel=[bp+18])
    labels.insert("fn1", c.len());
    c.extend_from_slice(&[0x8b, 0x46, 0x10]); // mov ax, [bp+16] (Control)
    c.extend_from_slice(&[0xa8, 0x03]); // test al, 3
    rel8(&mut c, &mut fixups, 0x74, "err_val");
    c.extend_from_slice(&[0x8e, 0x5e, 0x12]); // mov ds, [bp+18] (BiosSelector)
    c.extend_from_slice(&[0xc4, 0x7e, 0x08]); // les di, [bp+8] (Node ptr)
    c.extend_from_slice(&[0x26, 0x8a, 0x1d]); // mov bl, es:[di]
    c.extend_from_slice(&[0x30, 0xff]); // xor bh, bh
    c.extend_from_slice(&[0x83, 0xfb, num_nodes]); // cmp bx, num_nodes
    rel8(&mut c, &mut fixups, 0x73, "err_handle");
    // Compute next handle: bl + 1 if < num_nodes else 0xFF.
    c.extend_from_slice(&[0x88, 0xd8, 0xfe, 0xc0, 0x3c, num_nodes, 0x72, 0x02, 0xb0, 0xff]);
    c.extend_from_slice(&[0x26, 0x88, 0x05]); // mov es:[di], al
    // Copy node bytes from DS:[NODE_TABLE_OFFSET + bx*4] to ES:[DI] = [bp+12].
    c.extend_from_slice(&[0xc1, 0xe3, 0x02]); // shl bx, 2
    c.extend_from_slice(&[0x8b, 0xb7]); // mov si, [bx + NODE_TABLE_OFFSET]
    c.extend_from_slice(&NODE_TABLE_OFFSET.to_le_bytes());
    c.extend_from_slice(&[0x8b, 0x8f]); // mov cx, [bx + NODE_TABLE_OFFSET + 2]
    c.extend_from_slice(&(NODE_TABLE_OFFSET + 2).to_le_bytes());
    c.extend_from_slice(&[0xc4, 0x7e, 0x0c]); // les di, [bp+12]
    c.extend_from_slice(&[0xfc, 0xf3, 0xa4]); // cld; rep movsb
    c.extend_from_slice(&[0x31, 0xc0]); // xor ax, ax (PNP_SUCCESS)
    rel8(&mut c, &mut fixups, 0xeb, "done");

    labels.insert("err_handle", c.len());
    c.extend_from_slice(&[0xb8]);
    c.extend_from_slice(&PNP_INVALID_HANDLE.to_le_bytes());
    rel8(&mut c, &mut fixups, 0xeb, "done");

    labels.insert("err_val", c.len());
    c.extend_from_slice(&[0xb8]);
    c.extend_from_slice(&PNP_INVALID_VALUE.to_le_bytes());

    labels.insert("done", c.len());
    // Epilogue: pop di, si, dx, cx, bx, es, ds, popf, pop bp, retf.
    c.extend_from_slice(&[0x5f, 0x5e, 0x5a, 0x59, 0x5b, 0x07, 0x1f, 0x9d, 0x5d, 0xcb]);

    for (pos, target) in fixups {
        let dest = labels[target] as isize;
        let next = (pos + 1) as isize;
        let delta = dest - next;
        assert!((-128..=127).contains(&delta), "PnP rel8 out of range for {target}: {delta}");
        c[pos] = delta as i8 as u8;
    }
    c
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

/// Install the static Plug and Play BIOS 1.0A (`$PnP`) header, 16-bit entry
/// point, node directory, and device nodes into BIOS ROM before write protection.
pub(super) fn install_rom(ram: &mut Ram) -> Result<(), String> {
    let (nodes, max_size) = build_dev_nodes();
    let header = build_header();
    let entry_code = build_entry_code(nodes.len() as u8, max_size);
    if PNP_ENTRY_ADDRESS + entry_code.len() as u32 > NODE_TABLE_ADDRESS {
        return Err("PnP BIOS entry code overlaps node directory".into());
    }
    let mut table = Vec::with_capacity(nodes.len() * 4);
    let mut blob = Vec::new();
    for node in &nodes {
        let off = DEV_NODES_OFFSET
            .checked_add(u16::try_from(blob.len()).map_err(|_| "PnP node blob overflow")?)
            .ok_or("PnP node offset overflow")?;
        let len = u16::try_from(node.len()).map_err(|_| "PnP node length overflow")?;
        table.extend_from_slice(&off.to_le_bytes());
        table.extend_from_slice(&len.to_le_bytes());
        blob.extend_from_slice(node);
    }
    if NODE_TABLE_ADDRESS + table.len() as u32 > DEV_NODES_ADDRESS {
        return Err("PnP BIOS node directory overlaps node records".into());
    }
    write_unused_rom(ram, PNP_ADDRESS, &header, "PnP header")?;
    write_unused_rom(ram, PNP_ENTRY_ADDRESS, &entry_code, "PnP entry")?;
    write_unused_rom(ram, NODE_TABLE_ADDRESS, &table, "PnP node table")?;
    write_unused_rom(ram, DEV_NODES_ADDRESS, &blob, "PnP device nodes")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(bytes: &[u8]) -> u8 {
        bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b))
    }

    fn read_slice(ram: &Ram, addr: u32, len: usize) -> Vec<u8> {
        (0..len as u32)
            .map(|i| ram.load(addr + i, MemWidth::Byte).unwrap() as u8)
            .collect()
    }

    #[test]
    fn pnp_installation_structure_is_discoverable_valid_and_read_only() {
        let mut disk = vec![0; 1440 * 1024];
        disk[510..512].copy_from_slice(&[0x55, 0xaa]);
        let mut p = crate::boot::boot_bios(&disk, 0).unwrap();

        let hits: Vec<u32> = (0xf0000..0x100000)
            .step_by(16)
            .filter(|&addr| read_slice(&p.ram, addr, 4) == b"$PnP")
            .collect();
        assert_eq!(hits, [PNP_ADDRESS]);

        let hdr = read_slice(&p.ram, PNP_ADDRESS, HEADER_LEN);
        assert_eq!(hdr[4], 0x10);
        assert_eq!(hdr[5] as usize, HEADER_LEN);
        assert_eq!(sum(&hdr), 0);
        assert_eq!(u16::from_le_bytes(hdr[13..15].try_into().unwrap()), PNP_ENTRY_OFFSET);
        assert_eq!(u16::from_le_bytes(hdr[15..17].try_into().unwrap()), 0xf000);
        assert_eq!(u16::from_le_bytes(hdr[17..19].try_into().unwrap()), PNP_ENTRY_OFFSET);
        assert_eq!(u32::from_le_bytes(hdr[19..23].try_into().unwrap()), 0x000f_0000);
        assert_eq!(u16::from_le_bytes(hdr[27..29].try_into().unwrap()), 0xf000);
        assert_eq!(u32::from_le_bytes(hdr[29..33].try_into().unwrap()), 0x000f_0000);

        // Read-only ROM protection preserves signature and checksum.
        p.ram.store(PNP_ADDRESS, MemWidth::Dword, 0).unwrap();
        assert_eq!(read_slice(&p.ram, PNP_ADDRESS, 4), b"$PnP");
        assert_eq!(sum(&read_slice(&p.ram, PNP_ADDRESS, HEADER_LEN)), 0);
    }
}

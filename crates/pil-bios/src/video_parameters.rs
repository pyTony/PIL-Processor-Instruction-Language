//! Read-only VGA BIOS parameter and save-pointer tables.
//! Layout: RBIL MEMORY.LST, 0040:00A8; HelpPC Video Information Tables.
//! These are the modeled PIL VGA profiles, not an external ROM image.
use super::*;
use pil_pc::vga::{Controllers,Vga};

pub const POINTER_TABLE:u32=0xc000_5000;
pub const PARAMETER_TABLE:u32=0xc000_5100;
const SECONDARY_TABLE:u32=0xc000_5900;
const DCC_TABLE:u32=0xc000_5920;
pub const STATIC_FUNC_TABLE:u32=0xc000_5940;
const RECORD_SIZE:usize=64;
const RECORD_COUNT:usize=29;

fn record(mut v:Vga,columns:u8,rows:u8,cell:u8,page:u16)->[u8;RECORD_SIZE]{
    let mut out=[0;RECORD_SIZE];
    out[0]=columns;out[1]=rows-1;out[2]=cell;
    out[3..5].copy_from_slice(&page.to_le_bytes());
    out[5..9].copy_from_slice(&v.idle.seq[1..]);
    out[9]=v.io(0x3cc,true,0).expect("miscellaneous output readable").expect("VGA port");
    out[10..35].copy_from_slice(v.crtc());
    out[35..55].copy_from_slice(&v.attr[..20]);
    out[55..64].copy_from_slice(&v.idle.gc);
    out
}

fn text(mode:u32)->[u8;RECORD_SIZE]{
    text_lines(mode,400)
}

fn text_lines(mode:u32,scanlines:u16)->[u8;RECORD_SIZE]{
    let mut v=Vga::default();
    v.idle=Controllers::standard(mode);
    v.reset_text_mode(mode<2);
    v.bios_cga_mode(mode);
    if mode==7{v.select_mono();}else{v.select_color();}
    let shape=match scanlines{200=>0x0607,350=>0x0b0c,_=>0x0d0e};
    let cell=match scanlines{200=>8,350=>14,_=>16};
    v.bios_sync(Some(0),Some(0),Some(shape));
    let mut out=record(v,if mode<2{40}else{80},25,cell,if mode<2{0x800}else{0x1000});
    if scanlines==200{
        out[5]=if mode<2{9}else{1};
        out[10+9]=0xc7;
        out[35+16]=0x08;
    }else if scanlines==350{
        out[5]=if mode==7{0}else if mode<2{9}else{1};
        out[9]=if mode==7{0xa2}else{0xa3};
        out[10+7]=0x1f;
        out[10+9]=0x4d;
        out[10+16]=0x83;
        out[10+17]=0x85;
        out[10+18]=0x5d;
        out[10+21]=0x63;
        out[10+22]=0xba;
        out[35+16]=if mode==7{0x0e}else{0x08};
    }
    out
}

fn cga_graphics(mode:u32)->[u8;RECORD_SIZE]{
    let mut v=Vga::default();
    v.graphics_registers(mode);
    v.bios_cga_mode(mode);
    v.select_color();
    let cols=if mode==6{80}else{40};
    let mut out=record(v,cols,25,8,0x4000);
    out[9]=0x63;
    if mode==6{
        out[10+9]=0xc1;
        out[10+19]=0x28;
        out[10+23]=0xc2;
        out[35]=0x00;
        out[35+1]=0x17;
        out[35+16]=0x01;
        out[35+18]=0x01;
    }else{
        out[10..16].copy_from_slice(&[0x2d,0x27,0x28,0x90,0x2b,0x80]);
        out[10+9]=0xc1;
        out[10+19]=0x14;
        out[10+23]=0xa2;
        out[35..39].copy_from_slice(&[0x00,0x13,0x15,0x17]);
        out[35+16]=0x01;
        out[35+18]=0x03;
    }
    out
}

fn graphics_mono_350()->[u8;RECORD_SIZE]{
    let mut out=graphics(0x10);
    out[9]=0xa2;
    out[35]=0x00;
    out[35+1]=0x08;
    out[35+18]=0x05;
    out[55+6]=0x05;
    out
}

fn graphics(mode:u32)->[u8;RECORD_SIZE]{
    let mut v=Vga::default();
    v.graphics_registers(mode);
    v.bios_cga_mode(mode);
    if let Some(g)=planar::geometry(mode){
        v.planar_palette(g.height==200);
        if mode==0x11{v.attr[0]=0;v.attr[1]=0x3f;v.attr[18]=1;}
        v.select_color();
        let page=match mode{0x0d=>0x2000,0x0e=>0x4000,0x10=>0x8000,0x11=>0x9600,_=>0xa000};
        return record(v,g.columns() as u8,g.rows as u8,g.cell as u8,page);
    }
    // Mode 13h uses the modeled 256-color register profile.
    record(v,40,25,8,0xfa00)
}

/// Install the VGA pointer chain before the ROM range is protected.
/// The 29 entries follow VGA's published index layout. Entries 08h-0Ch
/// remain zero (unused PCjr profiles). POST advertises the modeled
/// 400-line text profile in 40:89h.
pub(crate) fn install_rom(ram:&mut Ram)->Result<(),String>{
    let mut table=[[0u8;RECORD_SIZE];RECORD_COUNT];
    table[0x00]=text_lines(0,200);
    table[0x01]=text_lines(1,200);
    table[0x02]=text_lines(2,200);
    table[0x03]=text_lines(3,200);
    table[0x04]=cga_graphics(4);
    table[0x05]=cga_graphics(5);
    table[0x06]=cga_graphics(6);
    table[0x07]=text_lines(7,350);
    table[0x0d]=graphics(0x0d);
    table[0x0e]=graphics(0x0e);
    table[0x0f]=graphics_mono_350();
    table[0x10]=graphics(0x10);
    table[0x11]=graphics_mono_350();
    table[0x12]=graphics(0x10); // 256 KiB EGA-compatible mode 10h
    table[0x13]=text_lines(0,350);
    table[0x14]=text_lines(1,350);
    table[0x15]=text_lines(2,350);
    table[0x16]=text_lines(3,350);
    table[0x17]=text(1);
    table[0x18]=text(3);
    table[0x19]=text(7);
    table[0x1a]=graphics(0x11);
    table[0x1b]=graphics(0x12);
    table[0x1c]=graphics(0x13);
    let bytes:Vec<u8>=table.into_iter().flatten().collect();
    ram.write_bytes(rom_font::linear(PARAMETER_TABLE),&bytes).map_err(|e|format!("VGA parameter table: {e:?}"))?;
    let mut pointers=[0u8;28];
    pointers[..4].copy_from_slice(&PARAMETER_TABLE.to_le_bytes());
    pointers[16..20].copy_from_slice(&SECONDARY_TABLE.to_le_bytes());
    ram.write_bytes(rom_font::linear(POINTER_TABLE),&pointers).map_err(|e|format!("VGA save pointers: {e:?}"))?;
    let mut secondary=[0u8;26];
    secondary[..2].copy_from_slice(&26u16.to_le_bytes());
    secondary[2..6].copy_from_slice(&DCC_TABLE.to_le_bytes());
    ram.write_bytes(rom_font::linear(SECONDARY_TABLE),&secondary).map_err(|e|format!("VGA secondary pointers: {e:?}"))?;
    // One supported display combination: active color VGA, no alternate.
    ram.write_bytes(rom_font::linear(DCC_TABLE),&[1,1,8,0,8,0]).map_err(|e|format!("VGA display combinations: {e:?}"))?;
    // IBM VGA static functionality table (modes 00h-07h, 0Dh-0Eh, 10h-13h;
    // 200/350/400 scanlines; 8 font blocks, 2 active; misc flags; DCC support).
    const STATIC_FUNC:[u8;16]=[
        0xff,0x60,0x0f,0x00,0x00,0x00,0x00,0x07,
        0x08,0x02,0xf7,0x0c,0x00,0x00,0x04,0x00,
    ];
    ram.write_bytes(rom_font::linear(STATIC_FUNC_TABLE),&STATIC_FUNC).map_err(|e|format!("VGA static functionality table: {e:?}"))?;
    Ok(())
}

pub(crate) fn initialize_bda(ram:&mut Ram)->Result<(),String>{
    ram.store(0x4a8,MemWidth::Dword,POINTER_TABLE).map_err(|e|format!("VGA BDA save pointer: {e:?}"))?;
    ram.store(0x48a,MemWidth::Byte,0).map_err(|e|format!("VGA DCC index: {e:?}"))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn post_and_reset_publish_read_only_vga_parameter_table(){
        let mut disk=vec![0;1440*1024];
        disk[510..512].copy_from_slice(&[0x55,0xaa]);
        let mut m=boot::boot_bios(&disk,0).unwrap();
        let check=|m:&Machine<Bios>|{
            let pointer=m.ram.load(0x4a8,MemWidth::Dword).unwrap();
            assert_eq!(pointer,POINTER_TABLE);
            let table=m.ram.load(rom_font::linear(pointer),MemWidth::Dword).unwrap();
            assert_eq!(table,PARAMETER_TABLE);
            let at=rom_font::linear(table)+0x18*64;
            let data=&m.ram.bytes()[at as usize..at as usize+64];
            assert_eq!(&data[..5],&[80,24,16,0,16]);
            assert_eq!(data[0x0b],0x4f);
            assert_eq!(data[0x13],0x4f);
            assert_eq!(data[0x1d],0x28);
            assert_eq!(data[0x33],0x0c);
            assert_eq!(data[0x3d],0x0e);
            assert_eq!(m.ram.load(0x489,MemWidth::Byte).unwrap(),0x11);
        };
        check(&m);
        let at=rom_font::linear(PARAMETER_TABLE)+0x18*64+0x0b;
        m.ram.store(at,MemWidth::Byte,0).unwrap();
        assert_eq!(m.ram.load(at,MemWidth::Byte).unwrap(),0x4f);
        m.cpu.regs[0]=3;
        dispatch(&mut m,0x10).unwrap();
        let data=&m.ram.bytes()[(at-0x0b)as usize..(at-0x0b)as usize+64];
        assert_eq!(&data[5..9],&m.vga.idle.seq[1..]);
        assert_eq!(&data[10..35],m.vga.crtc());
        assert_eq!(&data[35..55],&m.vga.attr[..20]);
        assert_eq!(&data[55..64],&m.vga.idle.gc);
        m.ram.store(0x4a8,MemWidth::Dword,0).unwrap();
        boot::reset(&mut m).unwrap();
        check(&m);
        let table=m.ram.load(rom_font::linear(POINTER_TABLE),MemWidth::Dword).unwrap();
        for index in 0..RECORD_COUNT{
            let at=rom_font::linear(table)+(index*RECORD_SIZE) as u32;
            let entry=&m.ram.bytes()[at as usize..at as usize+RECORD_SIZE];
            if (0x08..=0x0c).contains(&index){
                assert!(entry.iter().all(|&b|b==0),"reserved entry {index:#x}");
            }else{
                assert!(entry[0]==40||entry[0]==80,"entry {index:#x} columns");
                assert!(entry.iter().any(|&b|b!=0),"entry {index:#x} empty");
            }
        }
    }
}

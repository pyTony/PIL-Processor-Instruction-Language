// EGA/VGA graphics controller behaviour, with expected bytes worked out by
// hand from the register definitions (FreeVGA graphics registers), and the
// Ram window/alias routing.
use super::*;
use crate::memory::{Ram,MemWidth,PLANE_ALIAS};
fn filled(values:[u8;4])->Planar{let mut p=Planar::new();for n in 0..4{p.poke(n,7,values[n]);}p}
#[test]
fn reads_load_latches_and_select_a_plane_or_compare_colours(){
    let mut p=filled([0x0f,0x33,0x55,0xff]);
    p.gc[4]=2;assert_eq!(p.read(7),0x55);assert_eq!(p.latch.get(),[0x0f,0x33,0x55,0xff]);
    // Read mode 1, colour compare 0Fh: bits set in all planes,
    // 0Fh & 33h & 55h & FFh = 01h. Colour 1011b: p0 & p1 & !p2 & p3 = 02h.
    p.gc[5]=8;p.gc[2]=0x0f;assert_eq!(p.read(7),0x01);
    p.gc[2]=0x0b;assert_eq!(p.read(7),0x02);
    // Planes 2 and 3 don't care: compare planes 0/1 with 11b, 0Fh & 33h = 03h.
    p.gc[7]=0x03;p.gc[2]=0x03;assert_eq!(p.read(7),0x03);
}
#[test]
fn write_mode_zero_rotates_uses_set_reset_function_and_bit_mask(){
    let mut p=filled([0xff,0x00,0xf0,0x0f]);p.read(7);
    p.gc[3]=1;assert_eq!(p.peek(0,7),0xff);
    p.write(7,0x81);            // ROR 1 -> C0
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0xc0;4]);
    // Set/reset 0101b enabled on planes 0 and 1; AND with latches; mask F0h.
    let mut p=filled([0xff,0xff,0x0f,0xaa]);p.read(7);
    p.gc[0]=0b0101;p.gc[1]=0b0011;p.gc[3]=1<<3;p.gc[8]=0xf0;
    p.write(7,0x3c);
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0xff,0x0f,0x0f,0x2a]);
    // The map mask leaves disabled planes untouched.
    let mut p=filled([1,2,3,4]);p.read(7);p.seq[2]=0b1010;p.write(7,0xee);
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[1,0xee,3,0xee]);
}
#[test]
fn write_modes_one_two_and_three(){
    // Mode 1 copies the latches from offset 7 to offset 9, ignoring the mask.
    let mut p=filled([0x11,0x22,0x33,0x44]);p.read(7);p.gc[5]=1;p.gc[8]=0;p.write(9,0);
    assert_eq!([0,1,2,3].map(|n|p.peek(n,9)),[0x11,0x22,0x33,0x44]);
    // Mode 2: colour 0110b into the masked pixels, latches elsewhere.
    let mut p=filled([0xff,0x00,0xff,0x00]);p.read(7);p.gc[5]=2;p.gc[8]=0x18;p.write(7,0x06);
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0xe7,0x18,0xff,0x00]);
    assert_eq!(p.pixel(7,3),6);assert_eq!(p.pixel(7,0),5);
    // Mode 3: set/reset colour, mask = bit mask AND rotated data. The
    // Function Select bits (XOR here) do not participate in write mode 3.
    let mut p=filled([0x0f,0,0,0]);p.read(7);p.gc[5]=3;p.gc[0]=0b0001;p.gc[3]=3<<3;p.gc[8]=0x3c;p.write(7,0xff);
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0x3f,0,0,0]);
}
#[test]
fn write_mode_three_preserves_masked_cursor_background_even_with_xor_selected(){
    // A VGA16 cursor draws and restores narrow masks on coloured pixels.
    // The XOR flag may be left in GC03 by the previous raster operation,
    // but write mode 3 bypasses it. Verify all four planes independently.
    let mut p=filled([0x55,0xaa,0x33,0xcc]);
    p.read(7); // load the background for a read/modify/write
    p.gc[5]=3;                 // write mode 3
    p.gc[0]=0b0101;           // draw colour 5 in the selected pixels
    p.gc[1]=0;                // ignored in mode 3
    p.gc[3]=(3<<3)|1;         // XOR selected + rotate right by 1
    p.gc[8]=0b0011_1110;     // programmed bit mask
    p.write(7,0b0000_1111);  // rotated host mask 1000_0111, effective mask 0000_0110
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0x57,0xa8,0x37,0xc8]);
    // The guest can restore the original 16-colour pattern with latch copy.
    let restored=[0x55,0xaa,0x33,0xcc];
    for (n,&byte) in restored.iter().enumerate(){p.poke(n,9,byte);}
    p.read(9);p.gc[5]=1;p.write(7,0);
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),restored);
}

#[test]
fn write_mode_two_xor_still_uses_the_logical_function(){
    let mut p=filled([0x55,0xaa,0,0]);
    p.read(7);
    p.gc[5]=2;p.gc[3]=3<<3;p.gc[8]=0xff;p.write(7,0b0001);
    // Plane 0 XORs FF into 55; planes 1-3 XOR 00, so are unchanged.
    assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0xaa,0xaa,0,0]);
}

#[test]
fn ram_routes_the_window_only_while_planar_memory_is_mapped(){
    let mut ram=Ram::new(0x110000);
    ram.store(0xa0005,MemWidth::Byte,0x5a).unwrap();assert_eq!(ram.bytes()[0xa0005],0x5a);
    assert!(ram.load(PLANE_ALIAS,MemWidth::Byte).is_err());
    ram.set_planar(Some(Planar::new()));
    ram.store(0xa0005,MemWidth::Word,0x1234).unwrap();
    assert_eq!(ram.bytes()[0xa0005],0x5a,"RAM behind the window is not written");
    for n in 0..4{assert_eq!(ram.planar().unwrap().peek(n,5),0x34);assert_eq!(ram.planar().unwrap().peek(n,6),0x12);}
    ram.planar_mut().unwrap().gc[4]=1;ram.store(PLANE_ALIAS+0x10000+5,MemWidth::Byte,0x77).unwrap();
    assert_eq!(ram.load(0xa0005,MemWidth::Byte).unwrap(),0x77);
    assert_eq!(ram.planar().unwrap().latch.get(),[0x34,0x77,0x34,0x34]);
    assert_eq!(ram.load(0xb0000,MemWidth::Byte).unwrap(),0,"outside the 64 KiB window");
    ram.set_planar(None);assert_eq!(ram.load(0xa0005,MemWidth::Byte).unwrap(),0x5a);
}

#[test]
fn graphics_controller_map_selects_the_128k_aperture(){
    let mut planar=Planar::new();
    planar.controller_io(0x3ce,false,6,false).unwrap();
    planar.controller_io(0x3cf,false,1,false).unwrap();
    assert_eq!(planar.gc[6],1);
    let mut ram=Ram::new(0x110000);
    ram.set_planar(Some(planar));
    ram.store(0xb0005,MemWidth::Byte,0x6b).unwrap();
    assert_eq!(ram.planar().unwrap().peek(0,5),0x6b);
    assert_eq!(ram.bytes()[0xb0005],0);
}

#[test]
fn chain4_selects_address_low_bits_and_still_respects_map_mask(){
 let mut p=Planar::new();p.seq[4]=14;
 for n in 0..4{p.write(28+n,0x10+n as u8);}
 assert_eq!([0,1,2,3].map(|n|p.peek(n,7)),[0x10,0x11,0x12,0x13]);
 p.gc[4]=3;assert_eq!(p.read(28),0x10,"chain address overrides read-map select");
 p.seq[2]=1;p.write(29,0xff);assert_eq!(p.peek(1,7),0x11);
 p.seq[4]=6;p.seq[2]=15;p.write(28,0x88);
 assert_eq!([0,1,2,3].map(|n|p.peek(n,28)),[0x88;4]);
}

#[test]
fn planar_trace_records_only_chosen_columns_and_rows_with_the_site(){
    let mut ram=Ram::new(0x110000);
    ram.set_planar(Some(Planar::new()));
    assert!(ram.planar_trace_json().contains(r#""enabled":false"#));
    ram.start_planar_trace(vec![6],(370,430));
    ram.text_watch_site(0x34d0,0xa8b1);
    ram.store(0xa0000+380*80+6,MemWidth::Byte,0x01).unwrap();
    ram.store(0xa0000+380*80+7,MemWidth::Byte,0x01).unwrap();
    ram.store(0xa0000+100*80+6,MemWidth::Byte,0x01).unwrap();
    let json=ram.planar_trace_json();
    assert!(json.contains(r#""matching_writes":1"#),"{json}");
    assert!(json.contains(r#""site":"34D0:A8B1","row":380,"col":6"#),"{json}");
    ram.stop_planar_trace();
    assert!(ram.planar_trace_json().contains(r#""enabled":false"#));
}

#[test]
fn planar_mask_trace_catches_cyan_on_unwanted_pixels_with_registers_and_code(){
    let mut ram=Ram::new(0x110000);
    let mut p=Planar::new();
    p.gc[0]=11;p.gc[1]=15;p.gc[8]=0x80;p.seq[2]=15;
    ram.set_planar(Some(p));
    let mut mask=vec![1u8;640*480];
    for y in 0..480{mask[y*640+48]=2;}
    ram.start_planar_mask_trace(mask);
    ram.text_watch_site(0x0010,0x20);
    ram.planar_trace_context(0x0010,[1,2,3,4,0x100,6,7,8]);
    ram.store(0xa0000+5*80+6,MemWidth::Byte,0).unwrap();   // pixel x=48: unwanted
    ram.store(0xa0000+5*80+7,MemWidth::Byte,0).unwrap();   // x=56: allowed
    let json=ram.planar_trace_json();
    assert!(json.contains(r#""matching_writes":1"#),"{json}");
    assert!(json.contains("00000001 00000002 00000003 00000004 00000100"),"{json}");
    assert!(json.contains(r#""code_dumps":[{"site":"0010:20""#),"{json}");
}

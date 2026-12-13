use super::*;
use crate::pc::storage::MemoryStorage;

fn disk()->MemoryStorage{
    let mut d=vec![0;16*512];
    d[510..512].copy_from_slice(&[0x55,0xaa]);
    d[446]=0x80;d[450]=6;d[454]=1;d[458]=15;
    let b=&mut d[512..1024];
    b[..3].copy_from_slice(&[0xeb,0x3c,0x90]);
    b[12]=2;b[13]=1;b[14]=1;b[16]=2;b[17]=16;b[19]=15;b[22]=1;
    b[62..64].copy_from_slice(&[0xcd,0x18]);
    b[510..].copy_from_slice(&[0x55,0xaa]);
    let root=&mut d[4*512..];
    root[..11].copy_from_slice(b"DEMO    SYS");root[11]=7;root[28]=100;
    root[32..43].copy_from_slice(b"PRIVATE TXT");root[43]=32;
    MemoryStorage(d)
}

#[test]
fn detects_boot_failure_even_with_signature_and_files(){
    let mut d=disk();
    let s=report(&d).unwrap();
    assert!(s.contains("Primary 1: active, type 06h"));
    assert!(s.contains("Partition sector: 55 AA, entry calls INT 18h"));
    assert!(s.contains("DEMO.SYS (100 bytes)")&&!s.contains("PRIVATE"));
    d.0[515..523].copy_from_slice(b"PIL 1.0 ");
    d.0[574]=0xfa;
    assert!(!report(&d).unwrap().contains("INT 18h"));
    d.0[..2].copy_from_slice(&[0xcd,0x18]);
    assert!(report(&d).unwrap().contains("Sector 0: 55 AA, entry calls INT 18h"));
}

#[test]
fn rejects_out_of_range_sectors_and_reports_active_flags(){
    assert!(report(&MemoryStorage(vec![0;511])).unwrap().contains("Missing sector 0"));
    let mut d=disk();
    d.0[446]=0;d.0[454..458].fill(0xff);
    let s=report(&d).unwrap();
    assert!(s.contains("No active")&&s.contains("Invalid type or partition extent"));
    d.0[446]=0x80;d.0[462]=0x80;
    assert!(report(&d).unwrap().contains("Multiple active"));
    d.0[510]=0;
    assert!(report(&d).unwrap().contains("missing 55 AA"));
}

#[test]
fn fat32_root_is_relative_to_data_area_and_bounded(){
    let mut d=disk();d.0[450]=0x0c;
    let b=&mut d.0[512..1024];
    b[17]=0;b[22]=0;b[36]=1;b[44]=2;
    assert!(report(&d).unwrap().contains("DEMO.SYS"));
    d.0[556..560].fill(0xff);
    assert!(report(&d).unwrap().contains("Invalid or unsupported FAT"));
}

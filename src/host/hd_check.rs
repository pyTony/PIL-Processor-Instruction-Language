//! Read-only raw disk triage. Never start the machine or execute boot code.
use crate::pc::storage::Storage;
use std::fmt::Write;

fn dword(b:&[u8],i:usize)->u64{
    u64::from(u32::from_le_bytes(b[i..i+4].try_into().unwrap()))
}

fn boot_code(b:&[u8;512])->&'static str{
    // Recognize a direct failure or a conventional initial near jump to it.
    // OEM text and a valid signature alone say nothing about bootability.
    let start=match b[0]{
        0xeb=>2i32+i32::from(b[1] as i8),
        0xe9=>3i32+i32::from(i16::from_le_bytes([b[1],b[2]])),
        _=>0,
    };
    if (0..=508).contains(&start)&&b[start as usize..].starts_with(&[0xcd,0x18]){
        "entry calls INT 18h (boot failure)"
    }else if b[..440].iter().all(|&v|v==0){"empty bootstrap area"}
    else{"boot code unverified"}
}

fn describe(b:&[u8;512])->String{
    let sig=if b[510..]==[0x55,0xaa]{"55 AA"}else{"missing 55 AA"};
    format!("{sig}, {}",boot_code(b))
}

// Inspect just the first sector of a FAT root, even for a corrupt or huge BPB.
// All sector arithmetic is widened from on-disk fields before multiplication.
fn root_sector(b:&[u8;512],count:u64,fat32:bool)->Option<u64>{
    let word=|i|u64::from(u16::from_le_bytes([b[i],b[i+1]]));
    let spc=u64::from(b[13]);
    let reserved=word(14);
    let fats=u64::from(b[16]);
    let total=if word(19)==0{dword(b,32)}else{word(19)};
    if word(11)!=512||!spc.is_power_of_two()||reserved==0||!(1..=2).contains(&fats)||total>count{return None;}
    let root=if fat32{
        let cluster=dword(b,44);
        if word(17)!=0||word(22)!=0||dword(b,36)==0||cluster<2{return None;}
        reserved+fats*dword(b,36)+(cluster-2)*spc
    }else{
        if word(17)<16||word(22)==0{return None;}
        reserved+fats*word(22)
    };
    (root<total).then_some(root)
}

fn system_files(root:&[u8;512])->String{
    let mut files=Vec::new();
    for e in root.chunks_exact(32){
        if e[0]==0{break;}
        if e[0]==0xe5||e[11]&0x1c!=4{continue;} // system files only, skip labels, LFN and directories
        let name:String=e[..11].iter().map(|&v|if (32..=126).contains(&v){char::from(v)}else{'?'}).collect();
        let (base,ext)=name.split_at(8);
        let mut file=base.trim_end().to_owned();
        if !ext.trim_end().is_empty(){file.push('.');file.push_str(ext.trim_end());}
        files.push(format!("{file} ({} bytes)",dword(e,28)));
    }
    if files.is_empty(){"none seen".into()}else{files.join(", ")}
}

pub(crate) fn report(disk:&dyn Storage)->std::io::Result<String>{
    let sectors=disk.len()/512;
    let mut out=format!("Raw disk, read-only, {sectors} full 512-byte sectors\n");
    if sectors==0{out.push_str("Missing sector 0\n");return Ok(out);}
    let mut mbr=[0;512];
    disk.read_at(0,&mut mbr)?;
    writeln!(out,"Sector 0: {}",describe(&mbr)).unwrap();
    if mbr[510..]!=[0x55,0xaa]{return Ok(out);}
    let mut active=0;
    for (i,e) in mbr[446..510].chunks_exact(16).enumerate(){
        if e.iter().all(|&v|v==0){continue;}
        let flag=match e[0]{0=>"inactive",0x80=>{active+=1;"active"},_=>"invalid boot flag"};
        let (start,count)=(dword(e,8),dword(e,12));
        writeln!(out,"Primary {}: {flag}, type {:02X}h, LBA {start}, {count} sectors",i+1,e[4]).unwrap();
        if e[4]==0||start==0||count==0||start+count>sectors{
            out.push_str("  Invalid type or partition extent\n");continue;
        }
        let mut b=[0;512];
        disk.read_at(start*512,&mut b)?;
        writeln!(out,"  Partition sector: {}",describe(&b)).unwrap();
        if b[510..]!=[0x55,0xaa]||!matches!(e[4],1|4|6|0x0b|0x0c|0x0e){continue;}
        if let Some(offset)=root_sector(&b,count,matches!(e[4],0x0b|0x0c)){
            let mut root=[0;512];
            disk.read_at((start+offset)*512,&mut root)?;
            writeln!(out,"  System files in first FAT root sector: {}",system_files(&root)).unwrap();
        }else{out.push_str("  Invalid or unsupported FAT layout\n");}
    }
    match active{
        0=>out.push_str("No active MBR partition\n"),
        1=>{},
        _=>out.push_str("Multiple active MBR partitions\n"),
    }
    Ok(out)
}

#[cfg(test)]
#[path="../../tests/unit/hd_check.rs"]
mod tests;

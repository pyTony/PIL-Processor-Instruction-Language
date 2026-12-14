use super::*;

fn page(text:&[u8],origin:Option<u16>)->Page{
    Page{columns:4,origin,text:text.to_vec()}
}

#[test]
fn software_scroll_preserves_wraps_and_does_not_log_partial_prompts(){
    let mut out=Vec::new();
    let mut old=page(b"abcdEFGHijkl$   ",None);
    for text in [b"abcdEFGHijkl$ d ",b"abcdEFGHijkl$ dm",b"ijkl$ dmxxxx    ",b"ijkl$ dmxxxx    "]{
        let next=page(text,None);
        old.write_rows(&mut out,old.scrolled(&next)).unwrap();
        old=next;
    }
    old.finish(&mut out).unwrap();
    assert_eq!(out,b"abcd\nEFGH\nijkl\n$ dm\nxxxx\n");
}

#[test]
fn hardware_scroll_counts_repeated_rows_and_wrapped_video_addresses(){
    let old=page(b"testtesttesttest",Some(16380));
    assert_eq!(old.scrolled(&page(&old.text,Some(4))),2);
    assert_eq!(old.scrolled(&old),0);
}

#[test]
fn capture_records_hundreds_of_lines_and_closes_on_stop_or_exit(){
    let mut disk=vec![0;1_474_560];disk[510..512].copy_from_slice(&[0x55,0xaa]);
    let mut session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    for stop in [true,false]{
        let mut slot=None;
        let mut expected=String::new();
        for row in 0..300{
            let p=session.machine_mut().unwrap();
            let text=format!("log line {row:03}");
            expected.push_str(&format!("{text}\n"));
            let start=(row*80)%16384;
            for (col,b) in text.bytes().chain(std::iter::repeat(b' ')).take(80).enumerate(){
                p.ram.write_bytes(0xb8000+2*((start+col as u32)%16384),&[b,7]).unwrap();
            }
            if row>=24{
                p.vga.bios_sync(Some((((row-24)*80)%16384) as u16),None,None);
                if row==24{Capture::toggle(&mut slot,&session).unwrap();}
                if row%3==2||row==299{slot.as_mut().unwrap().sample(&session).unwrap();}
            }
        }
        let path=slot.as_ref().unwrap().path.clone();
        if stop{Capture::toggle(&mut slot,&session).unwrap();assert!(slot.is_none());}
        drop(slot);
        let got=std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(got,expected);
    }
}

#[test]
fn partial_software_scroll_does_not_lose_the_departing_line(){
    let first=page(b"aaaabbbbccccddddeeeeffff",None);
    let mid=page(b"bbbbccccddddddddeeeeffff",None);
    let last=page(b"bbbbccccddddeeeeffffgggg",None);
    assert_eq!(first.scrolled(&mid)+mid.scrolled(&last),1);
}

#[test]
fn appending_below_repeated_lines_is_not_a_scroll(){
    let first=page(b"testtesttest    ",None);
    let last=page(b"testtesttestnext",None);
    assert_eq!(first.scrolled(&last),0);
}

#[test]
fn software_scroll_with_a_changing_bottom_line_keeps_a_long_transcript(){
    let mut old=page(b"000000010002000300040005",None);
    let mut out=Vec::new();
    for i in 6..200{
        let mut text=old.text.clone();
        text.copy_within(4..,0);
        text[20..].copy_from_slice(format!("{i:04}").as_bytes());
        let next=page(&text,None);
        old.write_rows(&mut out,old.scrolled(&next)).unwrap();
        old=next;
    }
    old.finish(&mut out).unwrap();
    let expected:String=(0..200).map(|i|format!("{i:04}\n")).collect();
    assert_eq!(out,expected.as_bytes());
}

#[test]
fn first_scroll_can_also_fill_the_unused_bottom_rows(){
    let old=page(b"aaaabbbbccccdddd        ",None);
    let next=page(b"ccccddddeeeeffffgggghhhh",None);
    assert_eq!(old.scrolled(&next),2);
}

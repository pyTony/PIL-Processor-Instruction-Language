use super::*;

fn keys(bytes:&[u8])->Vec<Event>{
    let mut parser=VtParser::default();let mut out=Vec::new();
    for &b in bytes{parser.feed(b,&mut out);}
    parser.flush(&mut out);
    out
}
fn words(bytes:&[u8])->Vec<u16>{
    keys(bytes).into_iter().filter_map(|e|match e{Event::Key(k,m)=>bios_word(k,m),_=>None}).collect()
}
const NONE:Mods=Mods{shift:false,ctrl:false,alt:false};
const CTRL:Mods=Mods{shift:false,ctrl:true,alt:false};
const ALT:Mods=Mods{shift:false,ctrl:false,alt:true};
const SHIFT:Mods=Mods{shift:true,ctrl:false,alt:false};

use crate::dine_window::Input;
fn physical(vk:u16,scan:u8,extended:bool,down:bool,m:Mods)->Input{
    Input::Physical{vk,scan,extended,down,repeat:1,shift:m.shift,ctrl:m.ctrl,alt:m.alt}
}
fn text(scan:u8,ch:char,m:Mods)->Input{
    Input::Text{scan,extended:false,ch,shift:m.shift,ctrl:m.ctrl,alt:m.alt}
}
fn native(scan:u8,extended:bool,down:bool,key:Option<(Key,Mods)>)->Event{
    Event::NativeKey{scan,extended,down,repeat:false,key}
}
fn native_repeat(scan:u8,extended:bool,key:Option<(Key,Mods)>)->Event{
    Event::NativeKey{scan,extended,down:true,repeat:true,key}
}
#[test]
fn native_printable_hold_repeat_release_and_layout_identity(){
    let mut keys=host_keys::WindowKeys::default();
    assert!(keys.input(physical(0x57,0x11,false,true,NONE)).is_empty());
    assert_eq!(keys.input(text(0x11,'w',NONE)),[native(0x11,false,true,Some((Key::Char('w'),NONE)))]);
    // Repeated WM_CHAR is a repeated make, never a break or a duplicate tap.
    assert!(keys.input(physical(0x57,0x11,false,true,SHIFT)).is_empty());
    assert_eq!(keys.input(text(0x11,'W',SHIFT)),[native_repeat(0x11,false,Some((Key::Char('W'),SHIFT)))]);
    assert_eq!(keys.input(physical(0x57,0x11,false,false,NONE)),[native(0x11,false,false,None)]);
    // A non-US layout can type a different letter from the same physical key.
    keys.input(physical(0x5a,0x15,false,true,NONE));
    assert_eq!(keys.input(text(0x15,'z',NONE)),[native(0x15,false,true,Some((Key::Char('z'),NONE)))]);
    assert_eq!(keys.input(physical(0x5a,0x15,false,false,SHIFT)),[native(0x15,false,false,None)]);
}
#[test]
fn native_focus_loss_releases_simultaneous_keys_once_and_discards_late_text(){
    let mut keys=host_keys::WindowKeys::default();
    assert_eq!(keys.input(physical(0x26,0x48,true,true,NONE)),[native(0x48,true,true,Some((Key::Up,NONE)))]);
    keys.input(physical(0x41,0x1e,false,true,NONE));keys.input(text(0x1e,'a',NONE));
    assert_eq!(keys.input(Input::FocusLost),[native(0x48,true,false,None),native(0x1e,false,false,None)]);
    assert!(keys.input(Input::FocusLost).is_empty());
    assert!(keys.input(physical(0x41,0x1e,false,false,NONE)).is_empty());
    assert!(keys.input(text(0x1e,'a',NONE)).is_empty());
}
#[test]
fn menu_belongs_to_host_and_ctrl_alt_belong_to_guest(){
    let mut keys=host_keys::WindowKeys::default();
    let both=Mods{alt:true,..CTRL};
    assert_eq!(keys.input(physical(0x11,0x1d,false,true,CTRL)),[native(0x1d,false,true,None)]);
    assert_eq!(keys.input(physical(0x12,0x38,false,true,both)),[native(0x38,false,true,None)]);
    assert_eq!(keys.input(physical(0x5d,0x5d,true,true,both)),[Event::HostMenu]);
    assert!(keys.input(physical(0x5d,0x5d,true,false,both)).is_empty());
    assert_eq!(keys.input(Input::FocusLost),[native(0x1d,false,false,None),native(0x38,false,false,None)]);
}

#[test]
fn menu_shortcuts_send_one_complete_chord_to_booted_guests_only(){
    let mut disk=vec![0u8;1_474_560];disk[510]=0x55;disk[511]=0xaa;
    let session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    let codes=|id|{
        let mut bytes=Vec::new();
        for edge in guest_shortcut(&session,id).unwrap(){
            let PendingKey::Native{scan,extended,down,..}=edge else{panic!("expected scan code")};
            if extended{bytes.push(0xe0);}
            bytes.push(if down{scan}else{scan|0x80});
        }
        bytes
    };
    assert_eq!(codes(40),[0x38,0x0f,0x8f,0xb8]);
    assert_eq!(codes(41),[0x38,0x2a,0x0f,0x8f,0xaa,0xb8]);
    assert_eq!(codes(42),[0x38,0x01,0x81,0xb8]);
    assert_eq!(codes(43),[0x1d,0x01,0x81,0x9d]);
    assert_eq!(codes(44),[0x38,0x39,0xb9,0xb8]);
    assert_eq!(codes(45),[0x2a,0x44,0xc4,0xaa]);
    assert_eq!(codes(46),[0x2a,0xe0,0x52,0xe0,0xd2,0xaa]);
    assert_eq!(codes(47),[0x38,0x3e,0xbe,0xb8]);
    assert_eq!(codes(48),[0x1d,0x38,0xe0,0x53,0xe0,0xd3,0xb8,0x9d]);
    assert!(guest_shortcut(&session,0).is_none());
    let mut dos=crate::dos::boot::boot(&disk,0).unwrap();dos.booted=false;
    assert!(guest_shortcut(&Session::new(dos),40).is_none());
}

#[test]
fn native_alt_f_reaches_edit_even_without_syschar_and_does_not_duplicate(){
    // Windows may consume WM_SYSCHAR on the host. Physical Alt+F still needs
    // the IBM BIOS key word 2100h for FreeDOS EDIT's File menu.
    let mut keys=host_keys::WindowKeys::default();
    let alt=Mods{alt:true,..NONE};
    assert_eq!(keys.input(physical(0x12,0x38,false,true,alt)),
        [native(0x38,false,true,None)]);
    let press=keys.input(physical(0x46,0x21,false,true,alt));
    assert_eq!(press,[native(0x21,false,true,Some((Key::Char('F'),alt)))]);
    assert_eq!(native_bios_word(0x21,Some((Key::Char('F'),alt))),Some(0x2100));
    // If Win32 also sends WM_SYSCHAR, suppress it rather than enqueueing
    // the same Alt+F action twice.
    assert!(keys.input(text(0x21,'f',alt)).is_empty());
    assert_eq!(keys.input(physical(0x46,0x21,false,false,alt)),
        [native(0x21,false,false,None)]);
    assert_eq!(keys.input(physical(0x12,0x38,false,false,NONE)),
        [native(0x38,false,false,None)]);
    assert!(keys.input(Input::FocusLost).is_empty());
}

#[test]
fn native_alt_f_key_repeats_focus_and_layout_scan_are_consistent(){
    let mut keys=host_keys::WindowKeys::default();
    let alt=Mods{alt:true,..NONE};
    let mut repeat=physical(0x46,0x21,false,true,alt);
    if let Input::Physical{ref mut repeat,..}=repeat{*repeat=3;}
    assert_eq!(keys.input(repeat),vec![
        native(0x21,false,true,Some((Key::Char('F'),alt))),
        native_repeat(0x21,false,Some((Key::Char('F'),alt))),
        native_repeat(0x21,false,Some((Key::Char('F'),alt))),
    ]);
    assert_eq!(keys.input(Input::FocusLost),
        [native(0x21,false,false,None)]);
    assert!(keys.input(text(0x21,'f',alt)).is_empty());
    // BIOS Alt+letter word uses the physical scan even when the layout
    // reports a different letter on that key position.
    assert_eq!(native_bios_word(0x21,Some((Key::Char('g'),alt))),Some(0x2100));
    assert_eq!(native_bios_word(0x1e,Some((Key::Char('a'),NONE))),Some(0x1e61));
    // Right-Alt/AltGr is Ctrl+Alt and must type the layout-translated symbol,
    // never turn into the left-Alt menu shortcut.
    let altgr=Mods{ctrl:true,alt:true,..NONE};
    let mut keys=host_keys::WindowKeys::default();
    assert!(keys.input(physical(0x51,0x10,false,true,altgr)).is_empty());
    assert_eq!(keys.input(text(0x10,'@',NONE)),
        [native(0x10,false,true,Some((Key::Char('@'),NONE)))]);
}

#[test]
fn native_bios_modifier_state_is_visible_without_a_guest_irq_handler(){
    // Original BIOS client: repeatedly query INT16/AH02 and save AL. No INT09
    // hook: translated keys enter the BIOS ring directly, but modifiers must
    // still be visible to a guest that polls the shift-state byte.
    let code=[0xb4,0x02,0xcd,0x16,0xa2,0x00,0x02,0xeb,0xf7];
    let mut session=Session::new(crate::dos::load(&code,"bios-modifiers.com").unwrap());
    let p=session.machine_mut().unwrap();
    p.ram.store(0x417,MemWidth::Byte,0xf0).unwrap();
    let saved=u32::from(p.selectors[3])*16+0x200;
    let mut keys=host_keys::WindowKeys::default();
    let mut deliver=|input:Input,expected:u8|{
        for event in keys.input(input){
            if let Event::NativeKey{scan,extended,down,key,..}=event{
                assert!(PendingKey::Native{scan,extended,down,word:native_bios_word(scan,key)}.send(&mut session).unwrap());
            }else{panic!("unexpected event {event:?}");}
        }
        session.run(30).unwrap();
        let p=session.machine().unwrap();
        assert_eq!(p.ram.load(0x417,MemWidth::Byte).unwrap(),u32::from(expected));
        assert_eq!(p.ram.load(saved,MemWidth::Byte).unwrap(),u32::from(expected));
    };
    deliver(physical(0x12,0x38,false,true,ALT),0xf8);
    deliver(physical(0x46,0x21,false,true,ALT),0xf8);
    deliver(physical(0x46,0x21,false,false,ALT),0xf8);
    deliver(physical(0x12,0x38,false,false,NONE),0xf0);
    deliver(physical(0x10,0x2a,false,true,SHIFT),0xf2);
    deliver(physical(0x11,0x1d,true,true,Mods{shift:true,ctrl:true,alt:false}),0xf6);
    deliver(Input::FocusLost,0xf0);
    let p=session.machine().unwrap();
    assert_eq!(p.ram.load(0x41e,MemWidth::Word).unwrap(),0x2100);
    assert_eq!(p.ram.load(0x41c,MemWidth::Word).unwrap(),0x20,"modifiers and releases must not type extra keys");
}

#[test]
fn native_text_controls_altgr_and_host_shortcuts_keep_their_bios_mapping(){
    let mut keys=host_keys::WindowKeys::default();
    for (vk,scan,ch,key) in [(0x0d,0x1c,'\r',Key::Enter),(9,0x0f,'\t',Key::Tab),(8,0x0e,'\u{8}',Key::Backspace)]{
        keys.input(physical(vk,scan,false,true,NONE));
        assert_eq!(keys.input(text(scan,ch,NONE)),[native(scan,false,true,Some((key,NONE)))]);
        keys.input(physical(vk,scan,false,false,NONE));
    }
    // Win32 normalizes AltGr text while physical Ctrl/Alt edges stay independent.
    keys.input(physical(0x51,0x10,false,true,Mods{ctrl:true,alt:true,..NONE}));
    assert_eq!(keys.input(text(0x10,'@',NONE)),[native(0x10,false,true,Some((Key::Char('@'),NONE)))]);
    keys.input(Input::FocusLost);
    for (vk,scan,ch,event) in [(0x43,0x2e,'\u{3}',Event::Copy),(0x56,0x2f,'\u{16}',Event::Paste),(0x0d,0x1c,'\r',Event::HostMenu),(0x0d,0x1c,'\n',Event::HostMenu)]{
        let m=Mods{ctrl:true,shift:true,..NONE};keys.input(physical(vk,scan,false,true,m));
        assert_eq!(keys.input(text(scan,ch,m)),[event]);
        assert!(keys.input(physical(vk,scan,false,false,NONE)).is_empty());
    }
    assert_eq!(keys.input(physical(0x2d,0x52,true,true,SHIFT)),[Event::Paste]);
    assert!(keys.input(physical(0x2d,0x52,true,false,NONE)).is_empty());
    assert_eq!(keys.input(physical(0x79,0x44,false,true,SHIFT)),[Event::HostMenu]);
}
#[test]
fn native_modifiers_dead_keys_and_function_repeats_have_balanced_edges(){
    let mut keys=host_keys::WindowKeys::default();
    assert_eq!(keys.input(physical(0x11,0x1d,true,true,CTRL)),[native(0x1d,true,true,None)]);
    keys.input(physical(0xde,0x28,false,true,NONE));
    assert_eq!(keys.input(Input::DeadKey),[native(0x28,false,true,None)]);
    for i in 0..2{
        let expected=if i==0{native(0x3b,false,true,Some((Key::F(1),NONE)))}else{native_repeat(0x3b,false,Some((Key::F(1),NONE)))};
        assert_eq!(keys.input(physical(0x70,0x3b,false,true,NONE)),[expected]);
    }
    assert_eq!(keys.input(Input::FocusLost),[native(0x1d,true,false,None),native(0x28,false,false,None),native(0x3b,false,false,None)]);
}
#[test]
fn native_batched_repeats_and_changed_shortcuts_release_previously_delivered_keys(){
    let mut keys=host_keys::WindowKeys::default();
    let mut input=physical(0x26,0x48,true,true,NONE);
    if let Input::Physical{ref mut repeat,..}=input{*repeat=3;}
    assert_eq!(keys.input(input),vec![
        native(0x48,true,true,Some((Key::Up,NONE))),
        native_repeat(0x48,true,Some((Key::Up,NONE))),
        native_repeat(0x48,true,Some((Key::Up,NONE))),
    ]);
    keys.input(physical(0x43,0x2e,false,true,NONE));keys.input(text(0x2e,'c',NONE));
    let m=Mods{shift:true,ctrl:true,..NONE};
    keys.input(physical(0x43,0x2e,false,true,m));
    assert_eq!(keys.input(text(0x2e,'\u{3}',m)),[native(0x2e,false,false,None),Event::Copy]);
    assert_eq!(keys.input(Input::FocusLost),[native(0x48,true,false,None)]);
}
#[test]
fn cancel_paste_finishes_shifted_character_and_preserves_physical_input(){
    let mut disk=vec![0u8;1_474_560];disk[510]=0x55;disk[511]=0xaa;
    let session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    let first=pasted(&session,Some("A".into()));
    let start=first.iter().position(|k|matches!(k,PendingKey::Paste{start:true,..})).unwrap();
    let mut q:std::collections::VecDeque<_>=pasted(&session,Some("Abc".into())).into_iter().skip(start+1).collect();
    let physical=PendingKey::Native{scan:0x1e,extended:false,down:false,word:None};
    q.push_back(physical);
    q.extend(pasted(&session,Some("de".into())));
    assert_eq!(cancel_paste(&mut q),4);
    let mut expected=first[start+1..].to_vec();
    expected.push(physical);
    assert_eq!(q,expected);
    assert_eq!(cancel_paste(&mut q),0);
    assert_eq!(q,expected);
}

#[test]
fn boot_clipboard_keeps_complete_multiline_text_and_paces_character_starts(){
    let mut disk=vec![0u8;1_474_560];disk[510]=0x55;disk[511]=0xaa;
    let mut session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    session.keymap=super::super::guest_keymap::Keymap::Fi;
    let text="import sys\r\nprint sys.version\r\nimport math\r\nprint math.sqrt(2)\r\n";
    let keys=pasted(&session,Some(text.into()));
    let edges:Vec<_>=keys.iter().map(|key|match *key{
        PendingKey::Paste{scan,extended,down,word,..}=>(scan,extended,down,word),
        _=>panic!("expected paced paste edge"),
    }).collect();
    let expected:Vec<_>=super::super::guest_keymap::RELEASE_MODIFIERS.into_iter()
        .chain(super::super::guest_keymap::edges(session.keymap,text)).collect();
    assert_eq!(edges,expected);
    assert_eq!(keys.iter().filter(|k|matches!(k,PendingKey::Paste{start:true,..})).count(),
        text.replace("\r\n","\n").chars().count());
    // Simulate a delayed guest and rejected sends: only accepted edges
    // advance the FIFO and only a character's first edge sets the deadline.
    let mut pending=std::collections::VecDeque::from(keys.clone());
    let mut pacer=PastePacer::new(None);
    let at=Instant::now();let mut now=at;let mut steps=0usize;
    let mut sent=Vec::new();
    for tick in 0..20_000{
        if let Some(&key)=pending.front(){
            if pacer.ready(key,now,steps,false)&&tick%3==0{
                pending.pop_front();pacer.sent(key,now,steps);sent.push(key);
            }
        }else{break;}
        now+=Duration::from_millis(1);
        steps+=2_000;
    }
    assert!(pending.is_empty());assert_eq!(sent,keys);
    assert!(now-at>=Duration::from_millis(66*(text.replace("\r\n","\n").chars().count()as u64-1)));
    let first=keys.into_iter().find(|k|matches!(k,PendingKey::Paste{start:true,..})).unwrap();
    // Default rate (15 cps): wall-clock interval and guest step floor apply.
    let mut def=PastePacer::new(None);
    def.sent(first,at,1_000);
    assert!(!def.ready(first,at+Duration::from_millis(60),100_000,false));
    assert!(!def.ready(first,at+Duration::from_millis(70),49_999,false));
    assert!(def.ready(first,at+Duration::from_millis(70),51_000,false));
    // When guest is waiting for input, the step floor is bypassed after wall-clock interval.
    assert!(def.ready(first,at+Duration::from_millis(70),1_000,true));
    // Enter release adds a longer newline settle delay and step floor.
    let enter_rel=PendingKey::Paste{scan:0x1c,extended:false,down:false,word:None,start:false};
    def.sent(enter_rel,at,1_000);
    assert!(!def.ready(first,at+Duration::from_millis(190),200_000,false));
    assert!(!def.ready(first,at+Duration::from_millis(210),150_999,false));
    assert!(def.ready(first,at+Duration::from_millis(210),151_000,false));
    assert!(def.ready(first,at+Duration::from_millis(210),1_000,true));
    let mut slow=PastePacer::new(Some("10"));
    slow.sent(first,at,0);
    assert!(!slow.ready(first,at+Duration::from_millis(99),100_000,false));
    assert!(slow.ready(first,at+Duration::from_millis(100),100_000,false));
    slow.sent(first,at+Duration::from_secs(10),100_000);
    assert!(!slow.ready(first,at+Duration::from_secs(10),100_000,false));
    assert!(slow.ready(PendingKey::Tap(0x1e61),at,0,false));
}

#[test]
fn native_pending_fifo_retries_full_bios_input_before_its_release_and_paste(){
    let loaded=crate::dos::load(&[0xfb,0xeb,0xfe],"fifo.com").unwrap();
    let mut session=Session::new(loaded);
    for _ in 0..15{assert!(session.key(b'x',0x2d).unwrap());}
    let mut queue=std::collections::VecDeque::from([
        PendingKey::Native{scan:0x11,extended:false,down:true,word:Some(0x1177)},
        PendingKey::Native{scan:0x11,extended:false,down:false,word:None},
        PendingKey::Tap(0x1e61),
    ]);
    assert!(!queue[0].send(&mut session).unwrap());assert_eq!(queue.len(),3);
    // Consume the existing BIOS ring, then retry the same queued make.
    let p=session.machine_mut().unwrap();
    let tail=p.ram.load(0x41c,MemWidth::Word).unwrap();p.ram.store(0x41a,MemWidth::Word,tail).unwrap();
    while let Some(&key)=queue.front(){assert!(key.send(&mut session).unwrap());queue.pop_front();}
    let p=session.machine().unwrap();
    // Ring wrapped: the make is at the last slot; the paste tap is at the first.
    assert_eq!(p.ram.load(0x400+tail,MemWidth::Word).unwrap(),0x1177);
    assert_eq!(p.ram.load(0x41e,MemWidth::Word).unwrap(),0x1e61);
}
#[test]
fn native_window_events_keep_guest_sampled_state_until_focus_releases_it(){
    // Original COM fixture: hook INT09 at 0140h; STI; JMP $. The ISR stores
    // the last scan code at 0210h, sends EOI and IRETs without chaining BIOS.
    let mut code=vec![0x90;0x60];
    let main=[0xba,0x40,0x01,0xb8,0x09,0x25,0xcd,0x21,0xfb,0xeb,0xfe];
    let handler=[0x50,0xe4,0x60,0x2e,0xa2,0x10,0x02,0xb0,0x20,0xe6,0x20,0x58,0xcf];
    code[..main.len()].copy_from_slice(&main);code[0x40..0x40+handler.len()].copy_from_slice(&handler);
    let mut session=Session::new(crate::dos::load(&code,"held-state.com").unwrap());session.run(50).unwrap();
    let mut keys=host_keys::WindowKeys::default();
    keys.input(physical(0x57,0x11,false,true,NONE));
    let deliver=|session:&mut Session,events:Vec<Event>|{
        for event in events{
            if let Event::NativeKey{scan,extended,down,key,..}=event{
                assert!(PendingKey::Native{scan,extended,down,word:key.and_then(|(k,m)|bios_word(k,m))}.send(session).unwrap());
            }else{panic!("unexpected host event: {event:?}");}
        }
    };
    deliver(&mut session,keys.input(text(0x11,'w',NONE)));
    for _ in 0..4{
        session.run(200).unwrap();let p=session.machine().unwrap();
        assert_eq!(p.ram.load(u32::from(p.selectors[3])*16+0x210,MemWidth::Byte).unwrap(),0x11);
    }
    deliver(&mut session,keys.input(Input::FocusLost));session.run(200).unwrap();
    let p=session.machine().unwrap();
    assert_eq!(p.ram.load(u32::from(p.selectors[3])*16+0x210,MemWidth::Byte).unwrap(),0x91);
    assert_eq!(p.ram.load(0x41a,MemWidth::Word).unwrap(),p.ram.load(0x41c,MemWidth::Word).unwrap(),"unchained IRQ handler must not get duplicate BIOS text");
}

#[cfg(windows)]
#[test]
fn windows_menu_key_opens_host_media_controls(){
    use crate::dine_window::Input;
    for (vk,shift) in [(0x5d,false),(0x79,true)] {
        assert_eq!(window_event(Input::Key{vk,shift,ctrl:false,alt:false}),Some(Event::HostMenu));
    }
    assert_eq!(window_event(Input::Key{vk:0x79,shift:false,ctrl:false,alt:false}),
        Some(Event::Key(Key::F(10),Mods::default())));
}

#[cfg(windows)]
#[test]
fn windows_control_characters_become_native_dos_keys(){
    use crate::dine_window::Input;
    for (ch,key,bios) in [
        ('\r',Key::Enter,0x1c0d),
        ('\n',Key::Enter,0x1c0d),
        ('\t',Key::Tab,0x0f09),
        ('\u{1b}',Key::Escape,0x011b),
        ('\u{8}',Key::Backspace,0x0e08),
    ] {
        let mapped=window_event(Input::Char{ch,shift:false,ctrl:false,alt:false});
        assert_eq!(mapped,Some(Event::Key(key,NONE)),"char {ch:?}");
        if let Some(Event::Key(mapped_key,mods))=mapped {
            assert_eq!(bios_word(mapped_key,mods),Some(bios),"char {ch:?}");
        }
    }
    // Preserve ordinary typed characters and function-key routing.
    assert_eq!(window_event(Input::Char{ch:'S',shift:true,ctrl:false,alt:false}),
        Some(Event::Key(Key::Char('S'),SHIFT)));
    assert_eq!(window_event(Input::Key{vk:0x79,shift:false,ctrl:false,alt:false}),
        Some(Event::Key(Key::F(10),NONE)));
}

#[test]
fn bios_words_follow_the_at_bios_tables(){
    assert_eq!(bios_word(Key::Char('a'),NONE),Some(0x1e61));
    assert_eq!(bios_word(Key::Char('A'),SHIFT),Some(0x1e41));
    assert_eq!(bios_word(Key::Char('c'),CTRL),Some(0x2e03));
    assert_eq!(bios_word(Key::Char('x'),ALT),Some(0x2d00));
    assert_eq!(bios_word(Key::Char('1'),ALT),Some(0x7800));
    assert_eq!(bios_word(Key::Char('!'),SHIFT),Some(0x0221));
    assert_eq!(bios_word(Key::Char('|'),NONE),Some(0x2b7c));
    assert_eq!(bios_word(Key::Char(' '),NONE),Some(0x3920));
    assert_eq!(bios_word(Key::Enter,NONE),Some(0x1c0d));
    assert_eq!(bios_word(Key::Backspace,NONE),Some(0x0e08));
    assert_eq!(bios_word(Key::Escape,NONE),Some(0x011b));
    assert_eq!(bios_word(Key::Tab,SHIFT),Some(0x0f00));
    assert_eq!(bios_word(Key::Up,NONE),Some(0x4800));
    assert_eq!(bios_word(Key::Left,CTRL),Some(0x7300));
    assert_eq!(bios_word(Key::Delete,NONE),Some(0x5300));
    assert_eq!(bios_word(Key::F(1),NONE),Some(0x3b00));
    assert_eq!(bios_word(Key::F(9),CTRL),Some(0x6600));
    assert_eq!(bios_word(Key::F(10),SHIFT),Some(0x5d00));
    assert_eq!(bios_word(Key::F(2),ALT),Some(0x6900));
    assert_eq!(bios_word(Key::F(11),NONE),Some(0x8500));
    assert_eq!(bios_word(Key::F(12),ALT),Some(0x8c00));
    // Code page 437 beyond ASCII, with the Nordic key positions.
    assert_eq!(bios_word(Key::Char('ä'),NONE),Some(0x2884));
    assert_eq!(bios_word(Key::Char('Ö'),SHIFT),Some(0x2799));
    assert_eq!(bios_word(Key::Char('é'),NONE),Some(0x0082));
    assert_eq!(bios_word(Key::Char('€'),NONE),None);
}

#[test]
fn terminal_bytes_become_bios_keys(){
    assert_eq!(words(b"dir\r"),[0x2064,0x1769,0x1372,0x1c0d]);
    // Arrows (normal and application mode), the editing block, F-keys.
    assert_eq!(words(b"\x1b[A\x1bOB\x1b[C\x1b[D"),[0x4800,0x5000,0x4d00,0x4b00]);
    assert_eq!(words(b"\x1b[H\x1b[F\x1b[1~\x1b[4~\x1b[2~\x1b[3~\x1b[5~\x1b[6~"),[0x4700,0x4f00,0x4700,0x4f00,0x5200,0x5300,0x4900,0x5100]);
    assert_eq!(words(b"\x1bOP\x1b[15~\x1b[21~\x1b[24~"),[0x3b00,0x3f00,0x4400,0x8600]);
    // xterm modifiers: Ctrl+Left, Shift+F5.
    assert_eq!(words(b"\x1b[1;5D\x1b[15;2~"),[0x7300,0x5800]);
    // Backspace (DEL and BS), Tab, Ctrl+C, Alt+F (ESC f), Esc alone.
    assert_eq!(words(b"\x7f\x08\t\x03\x1bf"),[0x0e08,0x0e08,0x0f09,0x2e03,0x2100]);
    assert_eq!(words(b"\x1b"),[0x011b]);
    // UTF-8 from the host layout.
    assert_eq!(words("åö".as_bytes()),[0x1a86,0x2794]);
    // Ctrl+] ends the console.
    assert_eq!(keys(b"a\x1d"),[Event::Key(Key::Char('a'),NONE),Event::Quit]);
}

#[test]
fn an_unfinished_sequence_waits_for_its_end(){
    let mut parser=VtParser::default();let mut out=Vec::new();
    for &b in b"\x1b[1;"{parser.feed(b,&mut out);}
    assert!(out.is_empty()&&parser.waiting());
    for &b in b"5A"{parser.feed(b,&mut out);}
    assert_eq!(out,[Event::Key(Key::Up,CTRL)]);
    assert!(!parser.waiting());
}

#[test]
fn ansi_frame_redraws_only_changed_rows(){
    let mut cells=vec![0u8;80*25*2];
    for c in cells.chunks_mut(2){c[0]=b' ';c[1]=0x07;}
    let first=ansi_frame(&cells,80,(0,0),true,None);
    assert_eq!(first.matches("\x1b[").filter(|_|true).count()>25,true);
    assert!(first.contains("\x1b[25;1H"));
    cells[2*80*3]=b'C';cells[2*80*3+1]=0x1e;cells[2*80*3+2]=0xc9;
    let next=ansi_frame(&cells,80,(3,1),false,Some(&first_cells()));
    assert!(next.starts_with("\x1b[4;1H\x1b[0;93;44mC\x1b[0;37;40m╔"),"{next:?}");
    assert!(!next.contains("\x1b[1;1H"));
    assert!(next.ends_with("\x1b[0m\x1b[4;2H\x1b[?25l"));
}
fn first_cells()->Vec<u8>{let mut c=vec![0u8;80*25*2];for x in c.chunks_mut(2){x[0]=b' ';x[1]=0x07;}c}

#[test]
fn text_pixels_draw_vga_cells_with_the_8x16_font_and_the_cursor(){
    let font=super::super::vga_text::font().unwrap();
    assert_eq!(font.len(),256*16);
    let mut cells=first_cells();
    cells[0]=b'A';cells[1]=0x1f;
    cells[4]=0xc4;cells[5]=0x07;   // a horizontal line (C0h-DFh) in column 2
    cells[6]=0xb3;cells[7]=0x07;   // a vertical line (B3h) in column 3
    let (w,h,pixels)=text_pixels(&cells,80,&font,Some((0,1,13,14)));
    assert_eq!((w,h),(720,400));
    // Each font line is one pixel row; the ninth column is the background.
    for y in 0..16{
        for x in 0..8{
            let lit=font[usize::from(b'A')*16+y]&(0x80>>x)!=0;
            assert_eq!(pixels[y*720+x],if lit{0xffffff}else{0x0000aa},"A row {y} column {x}");
        }
        assert_eq!(pixels[y*720+8],0x0000aa);
    }
    // Lines C0h-DFh repeat their eighth column in the ninth; B3h does not.
    let row=(0..16).find(|&y|font[0xc4*16+y]!=0).unwrap();
    assert!(pixels[row*720+18..row*720+27].iter().all(|p|*p==0xaaaaaa));
    assert!((0..16).all(|y|pixels[y*720+27+8]==0));
    // The cursor in cell (0,1): lines 13-14 in the cell's foreground, 15 not.
    assert!(pixels[13*720+9..13*720+18].iter().all(|p|*p==0xaaaaaa));
    assert!(pixels[14*720+9..14*720+18].iter().all(|p|*p==0xaaaaaa));
    assert!(pixels[15*720+9..15*720+18].iter().all(|p|*p==0));
    // 40 columns are drawn 360 wide and doubled to 720.
    let (w,h,wide)=text_pixels(&cells[..40*25*2],40,&font,None);
    assert_eq!((w,h),(720,400));
    assert_eq!(wide[0..2],[wide[0],wide[0]]);
}

#[test]
fn bios_cursor_shapes_map_to_vga_cell_lines(){
    use super::super::vga_text::cursor_lines;
    assert_eq!(cursor_lines(6,7),Some((13,14)));     // the BIOS default underline
    assert_eq!(cursor_lines(0,7),Some((0,14)));      // a CGA block
    assert_eq!(cursor_lines(13,14),Some((13,14)));   // a VGA shape stays
    assert_eq!(cursor_lines(0x20,7),None);           // bit 5: hidden
    assert_eq!(cursor_lines(7,6),None);              // start after end: hidden
}

/// FreeCOM-style editing works because keys arrive as BIOS words: a
/// program reading with INT 16h sees Up as 4800h, not COM1 bytes.
#[test]
fn console_keys_reach_int16_as_bios_words(){
    // MOV AH,0; INT 16h; MOV [0200h],AX; MOV AH,0; INT 16h; MOV [0202h],AX; MOV AX,4C00h; INT 21h
    let code=[0xb4,0x00,0xcd,0x16,0xa3,0x00,0x02,0xb4,0x00,0xcd,0x16,0xa3,0x02,0x02,0xb8,0x00,0x4c,0xcd,0x21];
    let loaded=crate::dos::load(&code,"KEYS.COM").unwrap();
    let mut session=Session::new(loaded);
    session.run(1000).unwrap();
    assert_eq!(session.status().0,"waiting_input");
    for (k,m) in [(Key::Up,NONE),(Key::F(3),NONE)]{
        let w=bios_word(k,m).unwrap();assert!(session.key(w as u8,(w>>8) as u8).unwrap());
    }
    session.run(1000).unwrap();
    assert_eq!(session.status().0,"exit");
    let p=session.machine().unwrap();
    let base=u32::from(p.selectors[3])*16;
    assert_eq!(p.ram.load(base+0x200,MemWidth::Word).unwrap(),0x4800);
    assert_eq!(p.ram.load(base+0x202,MemWidth::Word).unwrap(),0x3d00);
}

/// Issue #177: graphics a child program sets after EXEC from a parent
/// (a shell) reach the console's frame, and the parent resumes in text mode.
#[test]
fn a_child_started_by_exec_shows_its_graphics_frame(){
    // Parent: shrink to 1 KiB, EXEC CHILD.COM, exit. Child: mode 12h, wait
    // for a key, mode 3, exit. (Original fixtures, assembled with NASM.)
    let parent=[0xbc,0x00,0x04,0xb4,0x4a,0xbb,0x40,0x00,0xcd,0x21,0x8c,0x0e,0x2c,0x01,0xba,0x1e,0x01,0xbb,0x28,0x01,0xb8,0x00,0x4b,0xcd,0x21,0xb8,0x00,0x4c,0xcd,0x21,
        0x43,0x48,0x49,0x4c,0x44,0x2e,0x43,0x4f,0x4d,0x00,0x00,0x00,0x80,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00];
    let child=[0xb8,0x12,0x00,0xcd,0x10,0xb4,0x00,0xcd,0x16,0xb8,0x03,0x00,0xcd,0x10,0xb8,0x00,0x4c,0xcd,0x21];
    let unique=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir=std::env::temp_dir().join(format!("pil-console-exec-{}-{unique}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("CHILD.COM"),child).unwrap();
    let loaded=crate::dos::load_with_drives(&parent,"PARENT.COM",vec![crate::dos::Source::Host(dir.clone())],None).unwrap();
    let mut session=Session::new(loaded);
    assert!(!graphics_mode(session.machine().unwrap()));
    for _ in 0..50{session.run(20_000).unwrap();if session.status().0!="running"{break;}}
    assert_eq!(session.status().0,"waiting_input","{:?}",session.status());
    let p=session.machine().unwrap();
    assert!(graphics_mode(p));
    let (w,h,_)=crate::dos::desktop_vga_frame(p).expect("mode 12h frame");
    assert_eq!((w,h),(640,480));
    let esc=bios_word(Key::Escape,NONE).unwrap();
    assert!(session.key(esc as u8,(esc>>8) as u8).unwrap());
    for _ in 0..50{session.run(20_000).unwrap();if session.status().0!="running"{break;}}
    assert_eq!(session.status(),("exit","exit code 0".into()));
    assert!(!graphics_mode(session.machine().unwrap()));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Native pixels are the minimum whenever they fit.
#[test]
fn window_view_uses_whole_number_scaling(){
    use crate::dine_window::{view,initial_scale};
    assert_eq!(view(1440,800,720,400),(0,0,1440,800));
    assert_eq!(view(1500,900,720,400),(30,50,1440,800));
    assert_eq!(view(1439,800,720,400),(359,200,720,400));     // one pixel short of 2x
    assert_eq!(view(1440,800,640,480),(400,160,640,480));     // 1x with borders
    assert_eq!(view(1500,1000,640,480),(110,20,1280,960));    // 2x fits
    assert_eq!(view(1500,900,640,480),(430,210,640,480));
    assert_eq!(view(1300,850,1200,800),(50,25,1200,800));     // 1x uses 94%: kept
    assert_eq!(view(360,300,720,400),(0,50,360,200));       // smaller: shrunk, proportions kept
    assert_eq!(view(0,0,720,400),(0,0,0,0));
    // 1920x1080 desktop less the window frame and taskbar.
    assert_eq!(initial_scale(None,1904,1001,720,400),2);
    assert_eq!(initial_scale(None,1904,1001,640,480),2);
    assert_eq!(initial_scale(None,1904,1001,320,200),2);
    assert_eq!(initial_scale(None,700,380,720,400),1);
    assert_eq!(initial_scale(Some("3"),1904,1001,720,400),3);
    assert_eq!(initial_scale(Some("0"),1904,1001,720,400),2);
}

#[test]
fn automatic_window_size_follows_boot_video_modes_until_manually_resized(){
    use crate::dine_window::AutoSize;
    let room=(1904,1001);
    let text=AutoSize::new((720,400),room,None);
    assert_eq!(text.client,(1440,800));
    assert!(!text.changed((720,400),text.client));
    assert!(!text.changed((640,480),(1500,850)));
    assert!(text.changed((640,480),text.client));
    let graphics=AutoSize::new((640,480),room,None);
    assert_eq!(graphics.client,(1280,960));
    assert!(graphics.changed((720,400),graphics.client));
    assert_eq!(AutoSize::new((640,480),(1904,959),None).client,(640,480));
    assert_eq!(AutoSize::new((640,480),room,Some("1")).client,(640,480));
}

#[test]
fn window_selection_follows_the_pointer_in_reading_order(){
    use select::*;
    // A 720x400 picture of 80x25 cells; the pointer clamps to the screen.
    assert_eq!(cell_at(0,0,720,400,80,25),(0,0));
    assert_eq!(cell_at(719,399,720,400,80,25),(24,79));
    assert_eq!(cell_at(-5,9999,720,400,80,25),(24,0));
    assert_eq!(cell_at(9*10+4,16*3+15,720,400,80,25),(3,10));
    // Press, drag backwards, release: the cells between, in reading order.
    let mut s=Selecting::default();
    assert_eq!(s.pointer((2,5),1),Gesture::None);assert!(s.dragging());
    s.pointer((1,70),1);s.pointer((1,70),0);assert!(!s.dragging());
    let sel=s.selection.unwrap();
    assert!(sel.contains(1,70)&&sel.contains(1,79)&&sel.contains(2,0)&&sel.contains(2,5));
    assert!(!sel.contains(1,69)&&!sel.contains(2,6));
    // A right press copies a selection; without one it pastes.
    assert_eq!(s.pointer((0,0),2),Gesture::Copy);s.pointer((0,0),0);
    s.clear();assert_eq!(s.pointer((0,0),2),Gesture::Paste);s.pointer((0,0),0);
    // A click that does not move clears the selection.
    s.pointer((3,3),1);s.pointer((3,3),0);assert_eq!(s.selection,None);
    // The right press that opened the host menu: a move with the button
    // still down is not a second press (the menu's Paste pasted twice).
    s.hold(2);assert_eq!(s.pointer((0,1),2),Gesture::None);
    s.pointer((0,1),0);assert_eq!(s.pointer((0,1),2),Gesture::Paste);
}

#[test]
fn closing_text_repeats_the_last_screen_lines(){
    // Four columns, five rows: a blank row inside is kept, blank rows
    // before the first kept line and after the last one are not.
    let text=[&b"one two thr four"[..],&[b' ';12]].concat();
    assert_eq!(last_lines(&text,4,2),"thr\nfour");
    assert_eq!(last_lines(&text,4,9),"one\ntwo\nthr\nfour");
    let text=b"    a       b   ";
    assert_eq!(last_lines(text,4,3),"a\n\nb");
    assert_eq!(last_lines(&[b' ';8],4,4),"");
}

#[test]
fn copied_text_trims_lines_and_pasted_text_becomes_keys(){
    use select::*;
    // Four columns, three rows; CP437 bytes come out as host characters.
    let text=b"ab  cd\x84 \x00\x00\x00\x00";
    assert_eq!(copy_text(text,4,None),"ab\r\ncd\u{e4}");
    let sel=Selection{anchor:(1,1),head:(0,1)};
    assert_eq!(copy_text(text,4,Some(sel)),"b\r\ncd");
    // Past the screen: clamped.
    assert_eq!(copy_text(text,4,Some(Selection{anchor:(0,3),head:(9,9)})),"\r\ncd\u{e4}");
    assert_eq!(paste_keys("a\r\nB\t\u{e4}\u{263a}"),vec![0x1e61,0x1c0d,0x3042,0x0f09,0x2884]);
    // The selected cells are inverted on the picture.
    let mut frame=(4usize,2usize,vec![0x000000u32,0x0000aa,0xffffff,0x123456,0,0,0,0]);
    highlight(&mut frame,2,1,Selection{anchor:(0,1),head:(0,1)});
    assert_eq!(frame.2,vec![0x000000,0x0000aa,0x000000,0xedcba9,0,0,0xffffff,0xffffff]);
}

#[test]
fn altgr_characters_type_plainly_in_the_terminal(){
    // AltGr arrives as Ctrl+Alt with the typed character (Windows consoles).
    let altgr=Mods{shift:false,ctrl:true,alt:true};
    for (c,word) in [('@',0x0340u16),('\\',0x2b5c),('|',0x2b7c),('{',0x1a7b),(']',0x1b5d),('$',0x0524)]{
        assert_eq!(bios_word(Key::Char(c),typed_mods(c,altgr)),Some(word),"{c:?}");
    }
    // A real Ctrl or Alt combination keeps its modifiers.
    assert_eq!(typed_mods('\u{3}',altgr),altgr);
    assert_eq!(typed_mods(']',CTRL),CTRL);
    assert_eq!(typed_mods('x',ALT),ALT);
}

#[test]
fn catalog_launch_inherits_normal_configured_drives_and_ram_drive(){
    let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root=std::env::temp_dir().join(format!("pil-catalog-{}-{nonce}",std::process::id()));
    std::fs::create_dir(&root).unwrap();
    for folder in ["cdrive","ddrive","edrive"]{
        std::fs::create_dir(root.join(folder)).unwrap();std::fs::write(root.join(folder).join("NOTE.TXT"),folder.as_bytes()).unwrap();
    }
    let program=root.join("sample.com");std::fs::write(&program,[0xf4]).unwrap();
    let config=root.join("normal.conf");std::fs::write(&config,"C=cdrive\nD=ddrive\nE=edrive\ncountry=358\nfpu=80387\n").unwrap();
    let session=catalog::open_program(program.to_str().unwrap(),None,Some(config.to_str().unwrap())).unwrap();
    let p=session.machine().unwrap();
    for (drive,expected) in [("C:\\NOTE.TXT","cdrive"),("D:\\NOTE.TXT","ddrive"),("E:\\NOTE.TXT","edrive")]{
        assert_eq!(&crate::dos::files::program(p,drive.as_bytes()).unwrap().unwrap().0[..],expected.as_bytes());
    }
    assert_eq!(p.dos.drive.memory_letter(),Some(b'Z'));assert_eq!(p.dos.country,358);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn catalog_parse_reports_the_line_and_accepts_crlf_bom_and_comments(){
    let text="\u{feff}# group\ttitle\tdescription\tfolder\tlauncher\treserved\r\n\r\nTools\tEditor\tA text editor.\tD:\\APP\tD:\\MENUS\\R1.BAT\t\r\n";
    let entries=catalog::parse(text).unwrap();
    assert_eq!(entries,vec![vec!["Tools","Editor","A text editor.","D:\\APP","D:\\MENUS\\R1.BAT",""]]);
    // A trimmed trailing tab leaves five fields; the reserved sixth becomes empty.
    assert_eq!(catalog::parse("A\tB\tC\tD\tE\n").unwrap(),vec![vec!["A","B","C","D","E",""]]);
    assert_eq!(catalog::parse("# only a comment\n").unwrap_err(),"no entries (only blank or # lines)");
    let err=catalog::parse("# header\nTools\tEditor\tA text editor.\n").unwrap_err();
    assert_eq!(err,"line 2: 3 tab-separated fields, a catalog entry needs 6");
}

#[cfg(windows)]
#[test]
fn host_media_shortcut_never_becomes_a_guest_enter(){
    use crate::dine_window::Input;
    assert_eq!(window_event(Input::Char{ch:'\r',shift:true,ctrl:true,alt:false}),Some(Event::HostMenu));
    assert_eq!(window_event(Input::Char{ch:'\r',shift:false,ctrl:false,alt:false}),Some(Event::Key(Key::Enter,Mods::default())));
    assert_eq!(window_event(Input::Menu{id:104}),Some(Event::HostCommand(104)));
    assert_eq!(window_event(Input::Menu{id:3}),Some(Event::HostCommand(3)));
    assert_eq!(window_event(Input::Menu{id:4}),Some(Event::HostCommand(4)));
    assert_eq!(window_event(Input::Char{ch:'\u{1b}',shift:false,ctrl:false,alt:false}),Some(Event::Key(Key::Escape,Mods::default())));
}

use crate::dos::ports::wave::{Synth,Wave,PIT_HZ,BELL_CLOCKS,MIN_PULSE};
/// Samples of `wave` from PIT clock 1000 for `ms`, at 22050 Hz and full volume.
fn synth_samples(waves:&[(u64,Wave)],ms:u64)->Vec<i16>{
    let mut s=Synth::new(22050,100,0);for &(at,w) in waves{s.wave(at,w);}
    let mut out=Vec::new();s.render(PIT_HZ*ms/1000,&mut out);out
}
/// Rising zero crossings per second over the last half of `samples`.
fn pitch(samples:&[i16])->f64{
    let half=&samples[samples.len()/2..];
    let rises=half.windows(2).filter(|w|w[0]<0&&w[1]>=0).count();
    rises as f64*22050.0/half.len() as f64
}
#[test]
fn speaker_square_wave_sounds_at_the_pit_frequency(){
    // Count 1193: 1000 Hz; count 2712: 440 Hz.
    for (count,hz) in [(1193u32,1000.0),(2712,440.0)]{
        let out=synth_samples(&[(1000,Wave::Periodic{period:count,high:count.div_ceil(2)})],500);
        assert_eq!(out.len(),11025);
        let f=pitch(&out);assert!((f-hz).abs()<hz*0.02,"count {count}: {f} Hz");
        // A square wave from 0 to 1 through the high-pass filter swings about +-0.5.
        let peak=out[5000..].iter().map(|s|s.unsigned_abs()).max().unwrap();
        assert!((14000..=20000).contains(&peak),"peak {peak}");
    }
    // Count 2 (596 kHz), as GW-BASIC leaves between notes: far above hearing,
    // averaged to a steady level, so only the switch-on is heard.
    let out=synth_samples(&[(1000,Wave::Periodic{period:2,high:1})],500);
    assert!(out[2000..].iter().all(|s|s.unsigned_abs()<200),"ultrasonic count is quiet");
}
#[test]
fn speaker_volume_scales_and_silence_ends_quiet(){
    let mut s=Synth::new(22050,5,0);s.wave(0,Wave::Periodic{period:1193,high:597});s.wave(PIT_HZ/4,Wave::Level(false));
    let mut out=Vec::new();s.render(PIT_HZ/5,&mut out);
    let peak=out[1000..].iter().map(|s|s.unsigned_abs()).max().unwrap();
    assert!((700..=1000).contains(&peak),"5% of full scale for a +-0.5 swing, got {peak}");
    assert!(!s.quiet());
    s.render(PIT_HZ,&mut out);assert!(s.quiet(),"the step decays");
    let silent=Synth::new(22050,0,0);assert!(silent.quiet());
}
#[test]
fn speaker_lone_tick_is_held_to_a_millisecond(){
    // On for 2 PIT clocks after silence: held to MIN_PULSE, so a click is heard.
    let out=synth_samples(&[(PIT_HZ/10,Wave::Level(true)),(PIT_HZ/10+2,Wave::Level(false))],200);
    let peak=out.iter().map(|s|s.unsigned_abs()).max().unwrap();
    assert!(peak>10000,"tick peak {peak}");
    // Back to back changes after the first (a tone) are not held.
    let mut s=Synth::new(22050,100,0);
    s.wave(PIT_HZ/10,Wave::Periodic{period:1193,high:597});s.wave(PIT_HZ/10+MIN_PULSE*5,Wave::Periodic{period:2386,high:1193});
    s.wave(PIT_HZ/10+MIN_PULSE*5+10,Wave::Level(false));
    let mut out=Vec::new();s.render(PIT_HZ/10+MIN_PULSE*5+MIN_PULSE/2,&mut out);
    let tail=&out[out.len()-5..];assert!(tail.iter().all(|v|v.unsigned_abs()<20000));
}
#[test]
fn bios_beep_is_896_hz_for_31_64_second_and_queues(){
    let mut s=Synth::new(22050,100,0);s.bell(1000);s.bell(1000);
    let mut out=Vec::new();s.render(1000+2*BELL_CLOCKS+PIT_HZ/10,&mut out);
    let first=&out[..(22050*31/64) as usize];
    let f=pitch(first);assert!((f-896.0).abs()<20.0,"{f} Hz");
    // The second beep follows the first; then silence.
    let second=&out[(22050*31/64) as usize+200..(22050*62/64) as usize];assert!(second.iter().any(|v|v.unsigned_abs()>10000));
    let after=&out[(22050*62/64) as usize+1500..];assert!(after.iter().all(|v|v.unsigned_abs()<500));
    assert!(s.quiet());
}
/// A test output that records what the audio thread sends.
struct Recorded(std::sync::Arc<std::sync::Mutex<Vec<i16>>>);
impl audio::Output for Recorded{fn write(&mut self,samples:&[i16])->bool{self.0.lock().unwrap().extend_from_slice(samples);true}}
#[test]
fn audio_thread_streams_a_programs_tone(){
    use std::sync::{Arc,Mutex,atomic::{AtomicUsize,Ordering}};
    let got=Arc::new(Mutex::new(Vec::new()));let opened=Arc::new(AtomicUsize::new(0));
    let (g,o)=(got.clone(),opened.clone());
    let mut sound=speaker::Sound::new(50,Box::new(move|rate|{assert_eq!(rate,speaker::RATE);o.fetch_add(1,Ordering::SeqCst);Some(Box::new(Recorded(g.clone())) as Box<dyn audio::Output>)}));
    // MOV AL,B6h; OUT 43h; count 04A9h (1000 Hz); OUT 61h,3; CLI; HLT.
    let code=[0xb0,0xb6,0xe6,0x43,0xb0,0xa9,0xe6,0x42,0xb0,0x04,0xe6,0x42,0xb0,0x03,0xe6,0x61,0xfa,0xf4];
    let mut p=crate::dos::load(&code,"tone.com").unwrap();p.clock_offset=Some(0);
    let mut r=crate::dos::run(p,20).unwrap();
    sound.take(&mut r.loaded.speaker);
    std::thread::sleep(Duration::from_millis(300));
    drop(sound);
    assert_eq!(opened.load(Ordering::SeqCst),1);
    let samples=got.lock().unwrap().clone();
    assert!(samples.len()>22050/10,"{} samples",samples.len());
    let loud:Vec<i16>=samples.iter().copied().skip_while(|v|*v==0).collect();
    assert!(loud.len()>1000);let f=pitch(&loud[..loud.len().min(4000)]);assert!((f-1000.0).abs()<50.0,"{f} Hz");
    // Volume 0 starts no thread and opens nothing.
    let o2=Arc::new(AtomicUsize::new(0));let o3=o2.clone();
    let mut muted=speaker::Sound::new(0,Box::new(move|_|{o3.fetch_add(1,Ordering::SeqCst);None}));
    let mut p=crate::dos::load(&code,"tone.com").unwrap();p.clock_offset=Some(0);let mut r=crate::dos::run(p,20).unwrap();
    muted.take(&mut r.loaded.speaker);drop(muted);assert_eq!(o2.load(Ordering::SeqCst),0);
}

#[test]
fn clipboard_mount_path_accepts_windows_explorer_quotes_and_rejects_bad_input(){
    assert_eq!(clipboard_mount_path(r#"  "C:\DOS Images\Prince 1.3.img"  "#).unwrap(),
        r"C:\DOS Images\Prince 1.3.img");
    assert_eq!(clipboard_mount_path(r"X:\retro\source").unwrap(),r"X:\retro\source");
    assert_eq!(clipboard_mount_path(" images/prince.img ").unwrap(),"images/prince.img");
    for bad in ["", "   ", "\"" , "C:\\games\\bad\npath", "one\r\ntwo", "\0"] {
        assert!(clipboard_mount_path(bad).is_err(),"bad clipboard contents: {bad:?}");
    }
}

#[test]
fn terminal_keys_reach_a_booted_machine_as_key_presses(){
    // Dine's DOS takes BIOS words; a booted machine gets scan-code edges,
    // so Linux sees Backspace as key 0Eh and Up as E0 48h.
    let mut disk=vec![0u8;1_474_560];disk[0]=0xfa;disk[1]=0xf4;disk[510]=0x55;disk[511]=0xaa;
    let session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    assert_eq!(typed(&session,Key::Backspace,NONE),[PendingKey::Native{scan:0x0e,extended:false,down:true,word:Some(0x0e08)},
        PendingKey::Native{scan:0x0e,extended:false,down:false,word:None}]);
    assert_eq!(typed(&session,Key::Up,NONE)[0],PendingKey::Native{scan:0x48,extended:true,down:true,word:Some(0x4800)});
    let mut dos=crate::dos::boot::boot(&disk,0).unwrap();dos.booted=false;
    assert_eq!(typed(&Session::new(dos),Key::Backspace,NONE),[PendingKey::Tap(0x0e08)]);
}

#[test]
fn host_pointer_menu_marks_active_choice_and_maps_commands(){
    let auto_items=host_pointer_menu_items(HostPointer::Auto);
    assert_eq!(auto_items.len(),3);
    assert!(auto_items[0].1.starts_with("* "));
    assert!(!auto_items[1].1.starts_with("* "));
    assert!(!auto_items[2].1.starts_with("* "));

    let hide_items=host_pointer_menu_items(HostPointer::Hide);
    assert!(hide_items[2].1.starts_with("* "));
    assert_eq!(host_pointer_command(11).map(|(m,_)|m),Some(HostPointer::Auto));
    assert_eq!(host_pointer_command(12).map(|(m,_)|m),Some(HostPointer::Show));
    assert_eq!(host_pointer_command(13).map(|(m,_)|m),Some(HostPointer::Hide));
    assert_eq!(host_pointer_command(10),None);
}

#[test]
fn guest_keymap_menu_marks_active_choice_and_maps_commands(){
    use super::super::guest_keymap::Keymap;
    let us_items=guest_keymap_menu_items(Keymap::Us);
    assert_eq!(us_items.len(),3);
    assert_eq!(us_items[0].0,33);
    assert!(us_items[0].1.starts_with("* "));
    assert!(!us_items[1].1.starts_with("* "));
    assert!(!us_items[2].1.starts_with("* "));

    let fi_items=guest_keymap_menu_items(Keymap::Fi);
    assert_eq!(fi_items[2].0,35);
    assert!(!fi_items[0].1.starts_with("* "));
    assert!(!fi_items[1].1.starts_with("* "));
    assert!(fi_items[2].1.starts_with("* "));

    assert_eq!(guest_keymap_command(33).map(|(m,_)|m),Some(Keymap::Us));
    assert_eq!(guest_keymap_command(34).map(|(m,_)|m),Some(Keymap::Uk));
    assert_eq!(guest_keymap_command(35).map(|(m,_)|m),Some(Keymap::Fi));
    assert_eq!(guest_keymap_command(32),None);
    assert_eq!(guest_keymap_command(36),None);
}

#[test]
fn booted_menu_has_no_dos_specific_entries(){
    let mut loaded=load(&[0xf4],"BOOT").unwrap();
    loaded.booted=true;
    let mut session=Session::new(loaded);
    session.folder_menu=super::super::session::FolderMenu::Available;
    let front=Front{
        #[cfg(any(unix,windows))]
        viewer:None,
        tty:None,
        #[cfg(any(windows,all(unix,feature="x11")))]
        window:None,
        #[cfg(windows)]
        window_tx:None,
        held:Vec::new(),
        previous:None,
        previous_cursor:None,
        graphics_note:false,
        graphics_cache:None,
        selecting:select::Selecting::default(),
        grid:(80,25),
        host_pointer:HostPointer::Auto,
        cpu_khz:None,
    };
    let groups=front.media_menu_groups(&session,false);
    assert!(groups.iter().any(|(t,_)|t=="State"));
    assert!(groups.iter().any(|(t,_)|t=="Second hard disk (HD1)"));
    assert!(!groups.iter().any(|(t,_)|t=="CD-ROM"));
    session.machine_mut().unwrap().ata.enable_secondary();
    let groups=front.media_menu_groups(&session,false);
    assert!(groups.iter().any(|(t,_)|t=="CD-ROM"));
    assert!(groups[0].1.iter().any(|(_,l)|l.contains("Paste keymap:")));
    for (title,items) in &groups{
        assert!(!title.to_ascii_uppercase().contains("DOS"),"group title mentions DOS: {title}");
        assert!(!title.contains("(D:)"),"group title mentions (D:): {title}");
        assert!(!title.contains("Drive E:"),"group title mentions Drive E: {title}");
        for (_,label) in items{
            assert!(!label.to_ascii_uppercase().contains("DOS"),"menu item mentions DOS: {label}");
            if title.starts_with("Floppy "){
                assert_ne!(label,"Mount folder...","booted floppy menu should not offer Mount folder...");
            }
        }
    }
}

#[test]
fn cpu_speed_menu_and_pacer_throttle_and_clamp_backlog(){
    let max_items=cpu_speed_menu_items(None);
    assert_eq!(max_items.len(),6);
    assert!(max_items[0].1.starts_with("* "));
    assert!(!max_items[1].1.starts_with("* "));

    let xt_items=cpu_speed_menu_items(Some(4_770));
    assert!(xt_items[1].1.starts_with("* 4.77 MHz"));
    let custom_items=cpu_speed_menu_items(Some(12_000));
    assert_eq!(custom_items.len(),7);
    assert_eq!(custom_items[6].1,"* 12 MHz (custom)");

    assert_eq!(cpu_speed_command(20).map(|(k,_)|k),Some(None));
    assert_eq!(cpu_speed_command(21).map(|(k,_)|k),Some(Some(4_770)));
    assert_eq!(cpu_speed_command(24).map(|(k,_)|k),Some(Some(33_000)));
    assert_eq!(cpu_speed_command(19),None);

    let t0=Instant::now();
    let mut pacer=CpuPacer::new(None,t0);
    assert!(!pacer.is_throttled());
    assert_eq!(pacer.take_slice(20_000),20_000);

    // 4 MHz at 4 cycles/step = 1,000,000 steps/sec = 10,000 steps per 10 ms.
    pacer.set_khz(Some(4_000),t0);
    assert!(pacer.is_throttled());
    assert_eq!(pacer.take_slice(20_000),0);
    pacer.refill(t0+Duration::from_millis(10));
    assert_eq!(pacer.take_slice(20_000),10_000);
    pacer.spend(6_000);
    assert_eq!(pacer.take_slice(20_000),4_000);
    pacer.spend(4_000);
    assert_eq!(pacer.take_slice(20_000),0);

    // Long pause (5 seconds) must be clamped to PACER_MAX_BACKLOG (50 ms = 50,000 steps).
    pacer.refill(t0+Duration::from_secs(5));
    assert_eq!(pacer.take_slice(100_000),50_000);
    pacer.reset(t0+Duration::from_secs(6));
    assert_eq!(pacer.take_slice(100_000),0);
}

#[test]
fn interactive_com1_capture_drains_guest_transmit_bytes_exactly_once(){
    let mut disk=vec![0u8;1_474_560];disk[510]=0x55;disk[511]=0xaa;
    let code=[
        0xfa,                            // CLI
        0xba,0xfb,0x03,0xb0,0x80,0xee, // DLAB on
        0xba,0xf8,0x03,0xb0,0x01,0xee, // divisor low, not transmitted
        0xba,0xfb,0x03,0xb0,0x03,0xee, // DLAB off, 8N1
        0xba,0xf8,0x03,0xb0,b'A',0xee,  // THR byte
        0xb0,0xff,0xee,0xf4,
    ];
    disk[..code.len()].copy_from_slice(&code);
    let mut session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    session.run(64).unwrap();
    assert_eq!(session.machine().unwrap().com1.as_ref().unwrap().tx,[b'A',0xff]);
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir=std::env::temp_dir().join(format!("pil-test-com1-drain-{}-{stamp}",std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut log=Some(serial_capture::Log::open_in(&dir).unwrap());
    let path=log.as_ref().unwrap().path().to_owned();
    assert!(drain_com1(&mut session,&mut log).is_none());
    assert!(session.machine().unwrap().com1.as_ref().unwrap().tx.is_empty());
    assert!(drain_com1(&mut session,&mut log).is_none());
    assert_eq!(std::fs::read(&path).unwrap(),[b'A',0xff]);
    drop(log);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn booted_serial_mouse_range_and_visibility_track_guest_port_state(){
    let mut disk=vec![0u8;1_474_560];disk[0]=0xfa;disk[1]=0xf4;disk[510]=0x55;disk[511]=0xaa;
    let mut session=Session::new(crate::dos::boot::boot(&disk,0).unwrap());
    session.command(1,"mouse on").unwrap();
    assert!(!serial_mouse_active(&session));
    {
        let p=session.machine_mut().unwrap();
        assert!(!guest_mouse_visible(p));
        let port=p.com1.as_mut().unwrap();
        port.mcr=0x0b;port.ier=0x01;
        assert!(guest_mouse_visible(p));
        assert_eq!(serial_mouse_range(p),(640,200));
        p.vga.display=crate::pc::vga::Display{mode:0x13,columns:40,rows:25};
        assert_eq!(serial_mouse_range(p),(320,200));
    }
    assert!(serial_mouse_active(&session));
}

#[test]
fn native_backspace_repeats_are_tagged_and_dead_key_fallback_is_not(){
    let mut keys=host_keys::WindowKeys::default();
    assert!(keys.input(physical(0x08,0x0e,false,true,NONE)).is_empty());
    assert_eq!(keys.input(text(0x0e,'\u{8}',NONE)),[native(0x0e,false,true,Some((Key::Backspace,NONE)))]);
    // Held Backspace via repeated Physical + Text and coalesced WM_CHAR repeats.
    assert!(keys.input(physical(0x08,0x0e,false,true,NONE)).is_empty());
    assert_eq!(keys.input(text(0x0e,'\u{8}',NONE)),[native_repeat(0x0e,false,Some((Key::Backspace,NONE)))]);
    assert_eq!(keys.input(text(0x0e,'\u{8}',NONE)),[native_repeat(0x0e,false,Some((Key::Backspace,NONE)))]);
    assert_eq!(keys.input(physical(0x08,0x0e,false,false,NONE)),[native(0x0e,false,false,None)]);

    // Dead-key fallback can emit two different characters on the same scan
    // after one physical press; the second character must not be tagged repeat.
    assert!(keys.input(physical(0x5a,0x15,false,true,NONE)).is_empty());
    assert_eq!(keys.input(text(0x15,'^',NONE)),[native(0x15,false,true,Some((Key::Char('^'),NONE)))]);
    assert_eq!(keys.input(text(0x15,'z',NONE)),[native(0x15,false,true,Some((Key::Char('z'),NONE)))]);
    assert_eq!(keys.input(physical(0x5a,0x15,false,false,NONE)),[native(0x15,false,false,None)]);
}

#[test]
fn repeat_pacer_drops_when_pending_busy_or_within_interval(){
    let mut pacer=RepeatPacer::default();
    let t0=Instant::now();
    pacer.note_press(t0);
    assert!(!pacer.accept(t0+Duration::from_millis(32),true,false));
    assert!(!pacer.accept(t0+Duration::from_millis(64),true,false));
    // Dropped when host queue or guest buffer is busy, without advancing timer.
    assert!(!pacer.accept(t0+Duration::from_millis(80),false,false));
    assert!(!pacer.accept(t0+Duration::from_millis(80),true,true));
    // Once idle and >= REPEAT_INTERVAL, accept and advance timer.
    assert!(pacer.accept(t0+Duration::from_millis(80),true,false));
    assert!(!pacer.accept(t0+Duration::from_millis(120),true,false));
    assert!(pacer.accept(t0+Duration::from_millis(160),true,false));
    // Fresh press resets the repeat interval.
    let t1=t0+Duration::from_millis(170);
    pacer.note_press(t1);
    assert!(!pacer.accept(t1+Duration::from_millis(50),true,false));
    assert!(pacer.accept(t1+Duration::from_millis(80),true,false));
}

#[test]
fn session_repeat_busy_tracks_bios_ring_and_irq_queue(){
    // Unhooked COM program: BIOS ring tracks busy state.
    let mut session=Session::new(crate::dos::load(&[0xfb,0xeb,0xfe],"ring-busy.com").unwrap());
    assert!(!session.repeat_busy(true));
    assert!(session.key(8,0x0e).unwrap());
    assert!(session.repeat_busy(true));
    assert!(!session.repeat_busy(false));
    let p=session.machine_mut().unwrap();
    let tail=p.ram.load(0x41c,MemWidth::Word).unwrap();
    p.ram.store(0x41a,MemWidth::Word,tail).unwrap();
    assert!(!session.repeat_busy(true));

    // Hooked INT 09h handler: IRQ1 keyboard queue tracks busy state.
    let mut code=vec![0x90;0x60];
    let main=[0xba,0x40,0x01,0xb8,0x09,0x25,0xcd,0x21,0xfb,0xeb,0xfe];
    let handler=[0x50,0xe4,0x60,0xb0,0x20,0xe6,0x20,0x58,0xcf];
    code[..main.len()].copy_from_slice(&main);
    code[0x40..0x40+handler.len()].copy_from_slice(&handler);
    let mut hooked=Session::new(crate::dos::load(&code,"irq-busy.com").unwrap());
    hooked.run(50).unwrap();
    assert!(!hooked.repeat_busy(true));
    assert!(hooked.native_key(0x0e,false,true,Some(0x0e08)).unwrap());
    assert!(hooked.repeat_busy(true));
    assert!(hooked.repeat_busy(false));
    hooked.run(200).unwrap();
    assert!(!hooked.repeat_busy(true));
}

#[test]
fn window_raw_mouse_events_map_and_feed_session_deltas(){
    assert_eq!(
        window_event(crate::dine_window::Input::Mouse{x:10,y:20,width:800,height:600,buttons:1,shift:false,raw_deltas:true}),
        Some(Event::Mouse{x:10,y:20,width:800,height:600,buttons:1,shift:false,raw_deltas:true})
    );
    assert_eq!(
        window_event(crate::dine_window::Input::MouseDelta{dx:-15,dy:8,shift:false}),
        Some(Event::MouseDelta{dx:-15,dy:8,shift:false})
    );

    let code=vec![
        0xb8,0x00,0x00,0xcd,0x33, // reset mouse
        0xeb,0xfe,                // spin
    ];
    let mut session=Session::new(crate::dos::load(&code,"raw-session.com").unwrap());
    session.command(1,"mouse on").unwrap();
    session.run(16).unwrap();
    session.mouse_position(0,0,1).unwrap();
    session.mouse_raw_delta(-20,12).unwrap();
    let p=session.machine_mut().unwrap();
    p.cpu.regs[0]=0x000b;
    crate::dos::service(p,0x33,&mut Vec::new()).unwrap();
    assert_eq!((p.cpu.regs[1] as i16,p.cpu.regs[2] as i16),(-20,12));
}

#[test]
fn numlock_strips_win32_extended_flag_and_maps_host_toggle_state(){
    let mut keys=host_keys::WindowKeys::default();
    assert_eq!(keys.input(physical(0x90,0x45,true,true,NONE)),[native(0x45,false,true,None)]);
    assert_eq!(keys.input(physical(0x90,0x45,true,false,NONE)),[native(0x45,false,false,None)]);
    assert!(keys.input(Input::FocusLost).is_empty());

    assert_eq!(keys.input(physical(0x90,0x45,true,true,NONE)),[native(0x45,false,true,None)]);
    assert_eq!(keys.input(Input::FocusLost),[native(0x45,false,false,None)]);

    assert_eq!(window_event(Input::NumLock(true)),Some(Event::HostNumLock(true)));
    assert_eq!(window_event(Input::NumLock(false)),Some(Event::HostNumLock(false)));
    assert_eq!(keys.input(Input::NumLock(true)),[Event::HostNumLock(true)]);

    assert!(keys.input(physical(0x31,0x02,false,true,NONE)).is_empty());
    assert_eq!(keys.input(text(0x02,'1',NONE)),[native(0x02,false,true,Some((Key::Char('1'),NONE)))]);
    assert_eq!(keys.input(physical(0x31,0x02,false,false,NONE)),[native(0x02,false,false,None)]);

    assert!(keys.input(physical(0x61,0x4f,false,true,NONE)).is_empty());
    assert_eq!(keys.input(text(0x4f,'1',NONE)),[native(0x4f,false,true,Some((Key::Char('1'),NONE)))]);
    assert_eq!(keys.input(physical(0x61,0x4f,false,false,NONE)),[native(0x4f,false,false,None)]);
}

#[test]
fn numlock_sync_aligns_hooked_guest_leds_with_host_numlock_and_respects_cooldown(){
    // Unhooked DOS never receives synthetic 45h/C5h toggles.
    let mut unhooked=Session::new(crate::dos::load(&[0xfb,0xeb,0xfe],"unhooked.com").unwrap());
    let mut sync=NumLockSync::default();
    let t0=Instant::now();
    sync.note_host(true);
    assert!(!sync.sync(&mut unhooked,t0).unwrap());
    assert!(!unhooked.machine().unwrap().speaker.kbd.pending());

    // Original INT 09h recorder at 0140h (stores scan bytes at 0212h+, count at 0211h).
    let mut code=vec![0x90;0x70];
    let main=[
        0xb8,0x09,0x35,0xcd,0x21,0x89,0x1e,0x00,0x02,0x8c,0x06,0x02,0x02,
        0xba,0x40,0x01,0xb8,0x09,0x25,0xcd,0x21,0xfb,0xeb,0xfe,
    ];
    let handler=[
        0x50,0x53,0xe4,0x60,0x2e,0x8a,0x1e,0x11,0x02,0x32,0xff,0x2e,0x88,0x87,0x12,0x02,
        0x2e,0xfe,0x06,0x11,0x02,0xb0,0x20,0xe6,0x20,0x5b,0x58,0xcf,
    ];
    code[..main.len()].copy_from_slice(&main);
    code[0x40..0x40+handler.len()].copy_from_slice(&handler);
    let mut session=Session::new(crate::dos::load(&code,"sync.com").unwrap());
    session.run(60).unwrap();

    // Hooked guest with leds == None (never issued EDh): never injects 45h.
    assert!(!sync.sync(&mut session,t0).unwrap());
    assert!(!session.machine().unwrap().speaker.kbd.pending());

    // Guest sends EDh 00h (NumLock OFF) -> mismatch with host ON injects 45h/C5h and holds keypad.
    {
        let kbd=&mut session.machine_mut().unwrap().speaker.kbd;
        kbd.command(0xed,false);assert_eq!(kbd.read(),0xfa);
        kbd.command(0x00,false);assert_eq!(kbd.read(),0xfa);
    }
    assert!(sync.sync(&mut session,t0).unwrap());
    assert!(NumLockSync::is_keypad(&PendingKey::Native{scan:0x4f,extended:false,down:true,word:Some(0x4f31)}));
    assert!(!NumLockSync::is_keypad(&PendingKey::Native{scan:0x1e,extended:false,down:true,word:Some(0x1e61)}));
    session.run(400).unwrap();
    let p=session.machine().unwrap();
    let base=u32::from(p.selectors[3])*16;
    assert_eq!(p.ram.load(base+0x211,MemWidth::Byte).unwrap(),2);
    assert_eq!((p.ram.load(base+0x212,MemWidth::Byte).unwrap(),p.ram.load(base+0x213,MemWidth::Byte).unwrap()),(0x45,0xc5));

    // Past the 50 ms hold, if the guest ignored 45h (leds still 0), sync must not spam another toggle.
    assert!(!sync.sync(&mut session,t0+Duration::from_millis(60)).unwrap());
    assert!(!session.machine().unwrap().speaker.kbd.pending());

    // Guest updates LEDs to NumLock ON (02h): sync becomes idle.
    {
        let kbd=&mut session.machine_mut().unwrap().speaker.kbd;
        kbd.command(0xed,false);assert_eq!(kbd.read(),0xfa);
        kbd.command(0x02,false);assert_eq!(kbd.read(),0xfa);
    }
    assert!(!sync.sync(&mut session,t0+Duration::from_millis(70)).unwrap());

    // User presses NumLock: 250 ms cooldown suppresses immediate counter-toggle.
    let t1=t0+Duration::from_millis(100);
    sync.note_user_numlock(t1);
    sync.note_host(false);
    assert!(!sync.sync(&mut session,t1+Duration::from_millis(100)).unwrap());
    assert!(!session.machine().unwrap().speaker.kbd.pending());
    assert!(sync.sync(&mut session,t1+Duration::from_millis(300)).unwrap());
}

#[test]
fn capslock_maps_host_toggle_state_and_syncs_hooked_guest_leds(){
    let mut keys=host_keys::WindowKeys::default();
    assert_eq!(window_event(Input::CapsLock(true)),Some(Event::HostCapsLock(true)));
    assert_eq!(window_event(Input::CapsLock(false)),Some(Event::HostCapsLock(false)));
    assert_eq!(keys.input(Input::CapsLock(true)),[Event::HostCapsLock(true)]);

    // Unhooked DOS never receives synthetic 3Ah/BAh toggles.
    let mut unhooked=Session::new(crate::dos::load(&[0xfb,0xeb,0xfe],"unhooked.com").unwrap());
    let mut sync=CapsLockSync::default();
    let t0=Instant::now();
    sync.note_host(true);
    assert!(!sync.sync(&mut unhooked,t0).unwrap());
    assert!(!unhooked.machine().unwrap().speaker.kbd.pending());

    // Original INT 09h recorder at 0140h (stores scan bytes at 0212h+, count at 0211h).
    let mut code=vec![0x90;0x70];
    let main=[
        0xb8,0x09,0x35,0xcd,0x21,0x89,0x1e,0x00,0x02,0x8c,0x06,0x02,0x02,
        0xba,0x40,0x01,0xb8,0x09,0x25,0xcd,0x21,0xfb,0xeb,0xfe,
    ];
    let handler=[
        0x50,0x53,0xe4,0x60,0x2e,0x8a,0x1e,0x11,0x02,0x32,0xff,0x2e,0x88,0x87,0x12,0x02,
        0x2e,0xfe,0x06,0x11,0x02,0xb0,0x20,0xe6,0x20,0x5b,0x58,0xcf,
    ];
    code[..main.len()].copy_from_slice(&main);
    code[0x40..0x40+handler.len()].copy_from_slice(&handler);
    let mut session=Session::new(crate::dos::load(&code,"caps_sync.com").unwrap());
    session.run(60).unwrap();

    // Hooked guest with leds == None (never issued EDh): never injects 3Ah.
    assert!(!sync.sync(&mut session,t0).unwrap());
    assert!(!session.machine().unwrap().speaker.kbd.pending());

    // Guest sends EDh 00h (Caps Lock OFF) -> mismatch with host ON injects 3Ah/BAh and holds affected keys.
    {
        let kbd=&mut session.machine_mut().unwrap().speaker.kbd;
        kbd.command(0xed,false);assert_eq!(kbd.read(),0xfa);
        kbd.command(0x00,false);assert_eq!(kbd.read(),0xfa);
    }
    assert!(sync.sync(&mut session,t0).unwrap());
    assert!(CapsLockSync::is_affected(&PendingKey::Native{scan:0x1e,extended:false,down:true,word:Some(0x1e61)}));
    assert!(CapsLockSync::is_affected(&PendingKey::Paste{scan:0x1e,extended:false,down:true,word:Some(0x1e61),start:true}));
    assert!(!CapsLockSync::is_affected(&PendingKey::Native{scan:0x3a,extended:false,down:true,word:None}));
    session.run(400).unwrap();
    let p=session.machine().unwrap();
    let base=u32::from(p.selectors[3])*16;
    assert_eq!(p.ram.load(base+0x211,MemWidth::Byte).unwrap(),2);
    assert_eq!((p.ram.load(base+0x212,MemWidth::Byte).unwrap(),p.ram.load(base+0x213,MemWidth::Byte).unwrap()),(0x3a,0xba));

    // Past the 50 ms hold, if the guest ignored 3Ah (leds still 0), sync must not spam another toggle.
    assert!(!sync.sync(&mut session,t0+Duration::from_millis(60)).unwrap());
    assert!(!session.machine().unwrap().speaker.kbd.pending());

    // Guest updates LEDs to Caps Lock ON (04h): sync becomes idle.
    {
        let kbd=&mut session.machine_mut().unwrap().speaker.kbd;
        kbd.command(0xed,false);assert_eq!(kbd.read(),0xfa);
        kbd.command(0x04,false);assert_eq!(kbd.read(),0xfa);
    }
    assert!(!sync.sync(&mut session,t0+Duration::from_millis(70)).unwrap());

    // User presses Caps Lock: 250 ms cooldown suppresses immediate counter-toggle.
    let t1=t0+Duration::from_millis(100);
    sync.note_user_capslock(t1);
    sync.note_host(false);
    assert!(!sync.sync(&mut session,t1+Duration::from_millis(100)).unwrap());
    assert!(!session.machine().unwrap().speaker.kbd.pending());
    assert!(sync.sync(&mut session,t1+Duration::from_millis(300)).unwrap());
}

#[test]
fn raw_vga_bmp_is_exact_bottom_up_rgb_and_rejects_bad_geometry(){
    // Two rows: top red, green; bottom blue, white. A 24-bit BMP stores BGR
    // pixels bottom-up, with each 6-byte scanline padded to 8 bytes.
    let bytes=guest_frame_bmp(2,2,&[0xff0000,0x00ff00,0x0000ff,0xffffff]).unwrap();
    assert_eq!(&bytes[..2],b"BM");
    assert_eq!(u32::from_le_bytes(bytes[2..6].try_into().unwrap()),70);
    assert_eq!(u32::from_le_bytes(bytes[10..14].try_into().unwrap()),54);
    assert_eq!(u32::from_le_bytes(bytes[18..22].try_into().unwrap()),2);
    assert_eq!(u32::from_le_bytes(bytes[22..26].try_into().unwrap()),2);
    assert_eq!(u16::from_le_bytes(bytes[28..30].try_into().unwrap()),24);
    assert_eq!(&bytes[54..62],[0xff,0,0,0xff,0xff,0xff,0,0]);
    assert_eq!(&bytes[62..70],[0,0,0xff,0,0xff,0,0,0]);
    assert!(guest_frame_bmp(2,2,&[0;3]).is_err());
    assert!(guest_frame_bmp(0,480,&[]).is_err());
    assert!(guest_frame_bmp(8192,8192,&[]).is_err());
}

#[test]
fn win95_vga12_uses_com1_serial_mouse_not_ps2_and_hides_host_pointer(){
    // Reproduces the user's captured pointer mode: COM1 mouse active,
    // PS/2 inactive and BIOS VGA mode 12h at 640x480.
    let mut p=crate::dos::load(&[0x90],"WIN95-COM1.COM").unwrap();
    p.booted=true;
    p.cpu.regs[0]=0x12;
    crate::bios::console::display(&mut p,0).unwrap();
    crate::pc::serial::attach(&mut p).unwrap();
    p.com1.as_mut().unwrap().attach_mouse();
    crate::pc::serial::io(&mut p,0x3fc,false,0x0b).unwrap(); // RTS, DTR and OUT2
    crate::pc::serial::io(&mut p,0x3f9,false,0x01).unwrap(); // RX interrupt enable
    assert!(p.com1.as_ref().unwrap().mouse_active());
    assert!(!p.speaker.ps2_mouse_active());
    assert_eq!(serial_mouse_range(&p),(640,480));
    assert!(relative_mouse_active(&p));
    assert!(guest_mouse_visible(&p));
    assert!(HostPointer::Auto.hides(guest_mouse_visible(&p)));
    assert_eq!(crate::dos::desktop_vga_frame(&p).unwrap().2,
               crate::dos::desktop_vga_raw(&p).unwrap().2,
               "the serial driver, not a DOS software overlay, draws the VGA cursor");

    let mut session=Session::new(p);
    // Initial Microsoft serial identification 'M' from RTS+DTR.
    assert_eq!(crate::pc::serial::io(session.machine_mut().unwrap(),0x3f8,true,0).unwrap(),Some(b'M'));
    session.serial_mouse(200,100,1).unwrap();
    let mut totals=(0i32,0i32);
    for _ in 0..2{
        let mut next=||crate::pc::serial::io(session.machine_mut().unwrap(),0x3f8,true,0)
            .unwrap().unwrap();
        let a=next();let b=next();let c=next();
        assert_eq!(a&0x70,0x60,"Microsoft packet header and left button");
        totals.0+=i32::from((((a&3)<<6)|(b&0x3f)) as i8);
        totals.1+=i32::from(((((a>>2)&3)<<6)|(c&0x3f)) as i8);
    }
    assert_eq!(totals,(200,100),"serial pointer displacement through VGA12 driver path");
}

#[test]
fn serial_mouse_routes_to_ps2_only_when_ps2_mouse_is_active(){
    let mut p=crate::dos::load(&[0x90],"PS2-AND-COM1.COM").unwrap();
    p.booted=true;
    crate::pc::serial::attach(&mut p).unwrap();
    p.com1.as_mut().unwrap().attach_mouse();
    crate::pc::serial::io(&mut p,0x3fc,false,0x0b).unwrap(); // RTS, DTR, OUT2
    assert_eq!(crate::pc::serial::io(&mut p,0x3f8,true,0).unwrap(),Some(b'M'));
    crate::pc::serial::io(&mut p,0x3f9,false,0x01).unwrap(); // RX interrupt enable
    // Enable 8042 AUX interrupt and PS/2 mouse data reporting (F4h).
    let port_io=|m:&mut Loaded,first:u8,port:u16,value:u32|->u32{
        m.cpu.regs[0]=value;
        crate::pc::ports::transfer(m,first,port,1).unwrap();
        m.cpu.regs[0]&0xff
    };
    port_io(&mut p,0xee,0x64,0x60);
    port_io(&mut p,0xee,0x60,0x47);
    port_io(&mut p,0xee,0x64,0xd4);
    port_io(&mut p,0xee,0x60,0xf4);
    assert_eq!(port_io(&mut p,0xec,0x60,0),0xfa);
    assert!(p.com1.as_ref().unwrap().mouse_active());
    assert!(p.speaker.ps2_mouse_active());

    let mut session=Session::new(p);
    session.serial_mouse(12,-8,1).unwrap();
    let m=session.machine().unwrap();
    assert!(m.com1.as_ref().unwrap().rx.is_empty(),"PS/2 active must not flood COM1 RX");
    assert!(m.speaker.ps2_mouse_irq_pending(),"PS/2 mouse must receive the motion packet");
    let status=port_io(session.machine_mut().unwrap(),0xec,0x64,0);
    assert_eq!(status&0x21,0x21);
}

#[test]
fn halt_with_if_clear_holds_only_booted_window(){
    let halt="monitor stop: HLT with IF=0 never resumes; monitor stop is not DOS process termination";
    assert!(hold_window_on_halt(true,true,"stopped",halt));
    assert!(!hold_window_on_halt(false,true,"stopped",halt));
    assert!(!hold_window_on_halt(true,false,"stopped",halt));
    assert!(!hold_window_on_halt(true,true,"exit",halt));
    assert!(!hold_window_on_halt(true,true,"running",halt));
    assert!(!hold_window_on_halt(true,true,"stopped","unimplemented service: dword I/O at port 01f0h"));
    assert!(!hold_window_on_halt(true,true,"stopped","fault: unhandled #GP"));
}

#[test]
fn text_capture_shortcut_toggles_once_and_leaves_plain_f11_alone(){
    let mut mapping=host_keys::WindowKeys::default();
    let both=Mods{ctrl:true,shift:true,alt:false};
    let press=physical(0x7a,0x57,false,true,both);
    assert_eq!(mapping.input(press),[Event::Key(Key::F(11),both)]);
    assert!(mapping.input(press).is_empty());
    assert!(mapping.input(physical(0x7a,0x57,false,false,NONE)).is_empty());
    assert_eq!(mapping.input(physical(0x7a,0x57,false,true,NONE)),[native(0x57,false,true,Some((Key::F(11),NONE)))]);
}

#[test]
fn shift_drag_survives_native_modifiers_until_clipboard_copy(){
    let mut keys=host_keys::WindowKeys::default();
    let mut s=select::Selecting::default();
    keys.input(physical(0x10,0x2a,false,true,SHIFT));
    s.pointer((0,2),1);
    s.pointer((0,4),1);
    let both=Mods{shift:true,ctrl:true,..NONE};
    let mut copied=None;
    for input in [
        physical(0x10,0x2a,false,false,NONE),
        Input::Mouse{x:4,y:0,width:7,height:1,buttons:0,shift:true,raw_deltas:false},
        physical(0x11,0x1d,false,true,CTRL),
        physical(0x10,0x36,false,true,both),
        physical(0x43,0x2e,false,true,both),
        text(0x2e,'\u{3}',both),
    ]{
        for event in keys.input(input){
            match event{
                Event::NativeKey{scan,down,..}=>s.native_key(scan,down),
                Event::Mouse{buttons,..}=>{assert!(s.dragging());s.pointer((0,4),buttons);},
                Event::Copy=>copied=Some(select::copy_text(b"abcdefg",7,s.selection)),
                _=>panic!("unexpected input {event:?}"),
            }
        }
    }
    assert_eq!(copied.as_deref(),Some("cde"));
    s.native_key(0x1e,true);
    assert!(s.selection.is_none());
}

#[test]
fn native_alt_f4_delivers_balanced_guest_edges_even_if_alt_is_released_first(){
    for alt_first in [false,true]{
        let mut keys=host_keys::WindowKeys::default();
        let alt=Mods{alt:true,..NONE};
        assert_eq!(keys.input(physical(0x12,0x38,false,true,alt)),[native(0x38,false,true,None)]);
        assert_eq!(keys.input(physical(0x73,0x3e,false,true,alt)),[native(0x3e,false,true,Some((Key::F(4),alt)))]);
        assert_eq!(native_bios_word(0x3e,Some((Key::F(4),alt))),Some(0x6b00));
        if alt_first{
            assert_eq!(keys.input(physical(0x12,0x38,false,false,NONE)),[native(0x38,false,false,None)]);
            assert_eq!(keys.input(physical(0x73,0x3e,false,false,NONE)),[native(0x3e,false,false,None)]);
        }else{
            assert_eq!(keys.input(physical(0x73,0x3e,false,false,alt)),[native(0x3e,false,false,None)]);
            assert_eq!(keys.input(physical(0x12,0x38,false,false,NONE)),[native(0x38,false,false,None)]);
        }
        assert!(keys.input(Input::FocusLost).is_empty());
    }
}

#[test]
fn native_ctrl_letters_retain_translated_bios_control_bytes(){
    let mut keys=host_keys::WindowKeys::default();
    assert_eq!(keys.input(physical(0x11,0x1d,false,true,CTRL)),[native(0x1d,false,true,None)]);
    for (vk,scan,ch,word) in [
        (0x43,0x2e,'\u{3}',0x2e03u16),
        (0x56,0x2f,'\u{16}',0x2f16),
        (0x58,0x2d,'\u{18}',0x2d18),
        (0x41,0x1e,'\u{1}',0x1e01),
    ]{
        assert!(keys.input(physical(vk,scan,false,true,CTRL)).is_empty());
        let events=keys.input(text(scan,ch,CTRL));
        assert_eq!(events,[native(scan,false,true,Some((Key::Char(ch),CTRL)))]);
        let Event::NativeKey{key,..}=events[0]else{panic!("expected native key")};
        assert_eq!(native_bios_word(scan,key),Some(word));
        assert_eq!(keys.input(physical(vk,scan,false,false,CTRL)),[native(scan,false,false,None)]);
    }
    assert_eq!(keys.input(physical(0x11,0x1d,false,false,NONE)),[native(0x1d,false,false,None)]);
}

#[test]
fn native_windows_keys_and_ctrl_tab_forward_balanced_physical_edges(){
    let mut keys=host_keys::WindowKeys::default();
    for vk in [0x5bu16,0x5c]{
        let scan=vk as u8;
        assert_eq!(keys.input(physical(vk,scan,true,true,NONE)),[native(scan,true,true,None)]);
        assert_eq!(keys.input(physical(vk,scan,true,false,NONE)),[native(scan,true,false,None)]);
        assert_eq!(keys.input(physical(vk,scan,true,true,NONE)),[native(scan,true,true,None)]);
        assert_eq!(keys.input(Input::FocusLost),[native(scan,true,false,None)]);
        assert!(keys.input(physical(vk,scan,true,false,NONE)).is_empty());
    }
    assert_eq!(keys.input(physical(0x11,0x1d,false,true,CTRL)),[native(0x1d,false,true,None)]);
    let press=keys.input(physical(9,0x0f,false,true,CTRL));
    assert_eq!(press,[native(0x0f,false,true,Some((Key::Tab,CTRL)))]);
    assert_eq!(native_bios_word(0x0f,Some((Key::Tab,CTRL))),Some(0x9400));
    // No duplicate if Windows emits WM_CHAR after the physical chord.
    assert!(keys.input(text(0x0f,'\t',CTRL)).is_empty());
    assert_eq!(keys.input(physical(9,0x0f,false,false,CTRL)),[native(0x0f,false,false,None)]);
    assert_eq!(keys.input(physical(0x11,0x1d,false,false,NONE)),[native(0x1d,false,false,None)]);
}

#[test]
fn native_alt_switching_chords_keep_physical_make_and_break_edges(){
    for shift in [false,true]{
        let mut keys=host_keys::WindowKeys::default();
        let mods=Mods{shift,alt:true,..NONE};
        assert_eq!(keys.input(physical(0x12,0x38,false,true,ALT)),[native(0x38,false,true,None)]);
        if shift{
            assert_eq!(keys.input(physical(0x10,0x2a,false,true,mods)),[native(0x2a,false,true,None)]);
        }
        let tab=physical(0x09,0x0f,false,true,mods);
        assert_eq!(keys.input(tab),[native(0x0f,false,true,Some((Key::Tab,mods)))]);
        assert_eq!(native_bios_word(0x0f,Some((Key::Tab,mods))),Some(0xa500));
        assert!(keys.input(text(0x0f,'\t',mods)).is_empty());
        assert_eq!(keys.input(tab),[native_repeat(0x0f,false,Some((Key::Tab,mods)))]);
        // Alt can be released before Tab. Do not lose Tab's break.
        let remaining=Mods{shift,..NONE};
        assert_eq!(keys.input(physical(0x12,0x38,false,false,remaining)),[native(0x38,false,false,None)]);
        assert_eq!(keys.input(physical(0x09,0x0f,false,false,remaining)),[native(0x0f,false,false,None)]);
        if shift{
            assert_eq!(keys.input(physical(0x10,0x2a,false,false,NONE)),[native(0x2a,false,false,None)]);
        }
        assert!(keys.input(Input::FocusLost).is_empty());
    }
    let mut keys=host_keys::WindowKeys::default();
    keys.input(physical(0x12,0x38,false,true,ALT));
    assert_eq!(keys.input(physical(0x1b,0x01,false,true,ALT)),[native(0x01,false,true,Some((Key::Escape,ALT)))]);
    assert!(keys.input(text(0x01,'\u{1b}',ALT)).is_empty());
    assert_eq!(keys.input(Input::FocusLost),[native(0x38,false,false,None),native(0x01,false,false,None)]);
    assert!(keys.input(physical(0x1b,0x01,false,false,NONE)).is_empty());
}

#[test]
fn vbe_screen_text_copy_fails_cleanly_with_stale_text_bda(){
    let mut disk=vec![0u8;1_474_560];
    disk[510]=0x55;disk[511]=0xaa;
    let mut p=crate::dos::boot::boot(&disk,0).unwrap();
    p.cpu.regs[0]=0x4f02;
    p.cpu.regs[3]=0x4122;
    crate::bios::vbe::service(&mut p).unwrap();
    // Simulate a windowed text prompt inside a VBE desktop with blank B8000h VRAM.
    p.ram.store(0x449,MemWidth::Byte,0x03).unwrap();
    p.ram.store(0x44a,MemWidth::Word,80).unwrap();
    p.ram.store(0x44c,MemWidth::Word,0x1000).unwrap();
    p.ram.store(0x484,MemWidth::Byte,24).unwrap();
    assert!(p.vga.vbe.active.is_some());
    let session=Session::new(p);
    let err=select::screen_text(&session).unwrap_err();
    assert!(err.contains("VBE graphics mode"),"{err}");
    let mut selecting=select::Selecting::default();
    selecting.selection=Some(select::Selection{anchor:(0,0),head:(0,5)});
    let err=select::copy_selection(&mut selecting,&session).unwrap_err();
    assert!(err.contains("VBE graphics mode"),"{err}");
    assert!(selecting.selection.is_none());

    // Framebuffer fallback builds a valid 24-bit DIB payload for clipboard copy.
    let p=session.machine().unwrap();
    let (width,height,pixels)=crate::dos::desktop_vga_raw(p).unwrap();
    let bmp=guest_frame_bmp(width,height,&pixels).unwrap();
    assert!(bmp.len()>54);
    assert_eq!(&bmp[0..2],b"BM");
    assert_eq!(u32::from_le_bytes(bmp[14..18].try_into().unwrap()),40);
}

#[test]
fn vbe_copy_reads_mapped_text_buffer_passively_and_falls_back_in_gui_mode(){
    let mut disk=vec![0u8;1_474_560];
    disk[510]=0x55;disk[511]=0xaa;
    let mut p=crate::dos::boot::boot(&disk,0).unwrap();
    p.cpu.regs[0]=0x4f02;
    p.cpu.regs[3]=0x4122;
    crate::bios::vbe::service(&mut p).unwrap();
    // Map linear 0xB8000 -> physical 0x50000 with Accessed/Dirty bits clear.
    p.ram.store(0x1000,MemWidth::Dword,0x2007).unwrap();
    for i in 0..1024u32{p.ram.store(0x2000+4*i,MemWidth::Dword,(i<<12)|7).unwrap();}
    p.ram.store(0x2000+4*0xb8,MemWidth::Dword,0x50007).unwrap();
    p.ram.store(0x449,MemWidth::Byte,0x03).unwrap();
    p.ram.store(0x44a,MemWidth::Word,80).unwrap();
    p.ram.store(0x44c,MemWidth::Word,0x1000).unwrap();
    p.ram.store(0x484,MemWidth::Byte,24).unwrap();
    for i in 0..25*80u32{p.ram.store(0x50000+i*2,MemWidth::Word,0x0720).unwrap();}
    for (i,&ch) in b"C:\\WINDOWS>".iter().enumerate(){
        p.ram.store(0x50000+i as u32*2,MemWidth::Byte,u32::from(ch)).unwrap();
    }
    p.image.paging=true;
    p.image.controls[1]=0x1000;
    p.ram.set_paging(p.image.segment_state().ram_paging());
    let session=Session::new(p);

    let (cols,rows,_)=select::screen_text(&session).unwrap();
    assert_eq!((cols,rows),(80,25));
    let mut selecting=select::Selecting::default();
    assert_eq!(select::copy_selection(&mut selecting,&session).unwrap(),"C:\\WINDOWS>");
    // Passive diagnostic read must not set Accessed/Dirty bits in the PTE.
    let mut p=session.machine().unwrap().clone();
    assert_eq!(p.ram.load(0x2000+4*0xb8,MemWidth::Dword).unwrap(),0x50007);

    // Non-text BDA mode (e.g. VBE GUI mode 6Fh) falls back cleanly to DIB image copy.
    p.ram.store(0x449,MemWidth::Byte,0x6f).unwrap();
    let gui_session=Session::new(p);
    assert!(select::screen_text(&gui_session).is_err());
    let machine=gui_session.machine().unwrap();
    let (width,height,pixels)=crate::dos::desktop_vga_raw(machine).unwrap();
    let bmp=guest_frame_bmp(width,height,&pixels).unwrap();
    assert_eq!(u32::from_le_bytes(bmp[14..18].try_into().unwrap()),40);
}

#[test]
fn desktop_graphics_stamp_tracks_vram_palette_and_mouse_only(){
    // INT 33h AX=0 (reset), AX=1 (show cursor), JMP $.
    let mut p=crate::dos::load(&[
        0xb8,0x00,0x00,0xcd,0x33,
        0xb8,0x01,0x00,0xcd,0x33,
        0xeb,0xfe,
    ],"stamp.com").unwrap();
    p.ram.set_svga(Some(crate::svga_vram::SvgaVram::new()));
    let s0=crate::dos::desktop_graphics_stamp(&p);
    assert_eq!(crate::dos::desktop_graphics_stamp(&p),s0);
    // Non-video RAM write must not change the graphics stamp.
    p.ram.store(0x2000,MemWidth::Dword,0xdead_beef).unwrap();
    assert_eq!(crate::dos::desktop_graphics_stamp(&p),s0);
    // Video memory write changes video_generation().
    p.ram.store(crate::svga_vram::LFB_BASE,MemWidth::Dword,0x0011_2233).unwrap();
    let s1=crate::dos::desktop_graphics_stamp(&p);
    assert_ne!(s1,s0);
    // Palette/DAC write changes render_hash().
    let _=p.vga.io(0x3c8,false,1).unwrap();
    let _=p.vga.io(0x3c9,false,63).unwrap();
    let s2=crate::dos::desktop_graphics_stamp(&p);
    assert_ne!(s2,s1);
    // Enabling and showing the DOS software mouse changes the mouse stamp.
    let mut session=Session::new(p);
    assert!(session.command(1,"mouse on").unwrap().0.contains("DOS mouse enabled"));
    session.run(10).unwrap();
    let s3=crate::dos::desktop_graphics_stamp(session.machine().unwrap());
    assert_ne!(s3,s2);
    // Moving the cursor via INT 33h AX=4 changes the mouse stamp again.
    let p=session.machine_mut().unwrap();
    p.ram.write_bytes(p.image.segments[1].base+0x100,&[0xb8,0x04,0x00,0xb9,0x78,0x00,0xba,0x50,0x00,0xcd,0x33,0xeb,0xfe]).unwrap();
    p.cpu.eip=0x100;
    session.run(10).unwrap();
    assert_ne!(crate::dos::desktop_graphics_stamp(session.machine().unwrap()),s3);
}

#[cfg(any(unix,windows))]
#[test]
fn viewer_front_skips_tty_and_window_even_when_window_requested(){
    let (tx,_rx)=mpsc::channel();
    let front=Front::open_console(true,tx,true).unwrap();
    assert!(front.viewer.is_some());
    assert!(front.tty.is_none());
    #[cfg(any(windows,all(unix,feature="x11")))]
    assert!(front.window.is_none());
    #[cfg(windows)]
    assert!(front.window_tx.is_none());
}

#[test]
fn serial_mouse_press_with_jump_moves_before_clicking(){
    assert_eq!(serial_mouse_steps(120,-40,0,1,false),[Some((120,-40,0)),Some((0,0,1))]);
    assert_eq!(serial_mouse_steps(10,5,1,1,false),[Some((10,5,1)),None]);
    assert_eq!(serial_mouse_steps(10,5,1,0,false),[Some((10,5,0)),None]);
    assert_eq!(serial_mouse_steps(10,5,0,0,false),[Some((10,5,0)),None]);
    assert_eq!(serial_mouse_steps(0,0,0,1,false),[Some((0,0,1)),None]);
    assert_eq!(serial_mouse_steps(0,0,0,0,false),[None,None]);
    assert_eq!(serial_mouse_steps(50,20,0,1,true),[Some((0,0,1)),None]);
}

#[test]
fn window_close_requested_maps_to_event(){
    assert_eq!(window_event(crate::dine_window::Input::CloseRequested),Some(Event::CloseRequested));
}

#[cfg(windows)]
#[test]
fn close_prompt_text_distinguishes_existing_and_new_snapshots(){
    let path=std::path::Path::new("images/session.pilstate");
    let update=media_dialog::close_prompt_text(path,true);
    assert!(update.contains("Update snapshot 'session.pilstate' before closing?"));
    assert!(update.contains("Yes: Update snapshot and close"));
    let create=media_dialog::close_prompt_text(path,false);
    assert!(create.contains("Save a snapshot to 'session.pilstate' before closing?"));
    assert!(create.contains("Yes: Save snapshot and close"));
}

#[test]
fn startup_monitor_uses_manual_command_only_when_requested(){
    assert_eq!(super::startup_perf_command(None),None);
    assert_eq!(super::startup_perf_command(Some("0")),None);
    assert_eq!(super::startup_perf_command(Some("1")),Some(super::Event::HostCommand(30)));
}

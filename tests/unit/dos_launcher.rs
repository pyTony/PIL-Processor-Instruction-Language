use super::*;

#[test]
fn picker_shows_profiles_in_order_without_running_or_copying_anything(){
    let dir=std::env::temp_dir().join(format!("pil-picker-{}",std::process::id()));
    std::fs::create_dir_all(dir.join("programs/dos")).unwrap();
    std::fs::create_dir_all(dir.join("drive")).unwrap();
    std::fs::write(dir.join("programs/dos/demo.com"),[0xc3]).unwrap();
    std::fs::write(dir.join("pil.conf"),"guest_keymap=fi\n").unwrap();
    std::fs::write(dir.join("First.conf"),"program=demo.com\nD=drive\n").unwrap();
    std::fs::write(dir.join("second.conf"),"boot_hd=guest.img\ncow=true\n").unwrap();
    std::fs::write(dir.join("ignore.conf.example"),"").unwrap();
    let mut picker=Picker::new(&dir,Some(Path::new("second.conf"))).unwrap();
    assert_eq!(picker.files.len(),2);
    assert_eq!(picker.selected,1);
    let text=|p:&Picker|p.render(&dir).chunks_exact(2).map(|c|char::from(c[0])).collect::<String>();
    assert!(text(&picker).contains("Copy-on-write"));
    for (_,label,_) in ACTIONS {assert!(text(&picker).contains(label));}
    assert!(text(&picker).contains("fi"));
    picker.select(0);
    assert!(text(&picker).contains("DOS program"));
    assert!(std::fs::read_dir(dir.join("drive")).unwrap().next().is_none());
    for name in ["","../other","First","pil","dir/other","A.conf"]{assert!(new_path(&dir,name).is_err());}
    let path=new_path(&dir,"New guest").unwrap();
    assert!(!path.exists());
    let mut s=Setup::profile(path.clone(),None,None).unwrap();
    s.create_only=true;
    std::fs::write(&path,"program=existing.com\n").unwrap();
    assert!(!s.save());
    assert_eq!(std::fs::read_to_string(path).unwrap(),"program=existing.com\n");
    std::fs::remove_dir_all(dir).unwrap();
}

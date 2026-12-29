//! Host-side VM save-state file handling (`PILSTAT1`), portable relative disk
//! paths, atomic writes, and CLI validation helpers.
use super::{session::Session, Loaded};
use crate::pc::savestate::{DiskOrigin, DiskRecord, SaveStateHeader};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

pub(crate) fn default_state_path(boot_image: &str) -> PathBuf {
    let p = Path::new(boot_image);
    if p.extension().is_some() {
        p.with_extension("pilstate")
    } else {
        let mut s = p.as_os_str().to_os_string();
        s.push(".pilstate");
        PathBuf::from(s)
    }
}

// Keep only paths below the snapshot directory. External media require
// an explicit path at resume, never a guess relative to the process CWD.
fn portable_rel(target: &Path, base_dir: &Path) -> String {
    let relative = || {
        let path = target.canonicalize().ok()?;
        let base = base_dir.canonicalize().ok()?;
        Some(path.strip_prefix(base).ok()?.to_str()?.replace('\\', "/"))
    };
    relative().unwrap_or_default()
}

fn resolve_rel(saved: &str, state_file: &Path) -> Result<PathBuf, String> {
    let parent = state_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let base = parent.canonicalize().map_err(|e| e.to_string())?;
    if saved.is_empty()
        || saved.contains([':', '\\'])
        || Path::new(saved)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(
            "supply the backing image explicitly for media outside the snapshot directory".into(),
        );
    }
    let path = base
        .join(saved)
        .canonicalize()
        .map_err(|e| format!("{saved}: {e}"))?;
    if !path.starts_with(&base) || !path.is_file() {
        return Err("saved media must be a regular file below the snapshot directory".into());
    }
    Ok(path)
}

pub(crate) fn peek_file(path: &Path) -> Result<SaveStateHeader, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    crate::pc::savestate::peek_header(&mut reader)
}

pub(crate) fn save_session(
    session: &mut Session,
    path: &Path,
    folder_disk: Option<&Path>,
    cdrom_path: Option<&Path>,
) -> Result<String, String> {
    let started = Instant::now();
    let base_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let machine = session.machine_mut().ok_or("session state lost")?;
    if !machine.booted {
        return Err("VM save-state is only supported for booted machines".into());
    }

    fs::create_dir_all(&base_dir).map_err(|e| e.to_string())?;
    let destination = path.canonicalize().ok();
    if destination.is_some() {
        let mut magic = [0; 8];
        if File::open(path)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_err()
            || &magic != crate::pc::savestate::MAGIC
        {
            return Err("refusing to overwrite a file that is not a PIL snapshot".into());
        }
    }
    let mut records = Vec::new();
    let slots: [(u8, u8); 5] = [(0, 0x00), (1, 0x01), (2, 0x80), (3, 0x81), (4, 0xe0)];
    for (slot, drive) in slots {
        let Some(disk) = machine.disks.get(drive) else {
            continue;
        };
        if let Some(target) = &destination {
            let source = if slot == 4 {
                cdrom_path
            } else {
                disk.file.as_deref()
            };
            if source.and_then(|p| p.canonicalize().ok()).as_ref() == Some(target) {
                return Err("cannot replace mounted media with a snapshot".into());
            }
        }
        let origin = if let Some(folder) = folder_disk.filter(|_| {
            slot == if machine.disks.get(0x81).is_some() {
                3
            } else {
                2
            }
        }) {
            DiskOrigin::Folder(portable_rel(folder, &base_dir))
        } else if slot == 4 {
            if let Some(cd) = cdrom_path {
                DiskOrigin::File(portable_rel(cd, &base_dir))
            } else if let Some(fp) = &disk.file {
                DiskOrigin::File(portable_rel(fp, &base_dir))
            } else {
                DiskOrigin::File(String::new())
            }
        } else if let Some(fp) = &disk.file {
            DiskOrigin::File(portable_rel(fp, &base_dir))
        } else if matches!(slot, 0 | 1) {
            DiskOrigin::Memory(disk.data.clone())
        } else {
            DiskOrigin::File(String::new())
        };
        let overlay = disk.overlay_entries();
        let fingerprint = disk.base_fingerprint()?;
        records.push(DiskRecord {
            slot,
            origin,
            len: disk.byte_len(),
            fingerprint,
            cylinders: disk.cylinders,
            heads: disk.heads,
            sectors: disk.sectors,
            sector_size: disk.sector_size,
            el_torito: disk.el_torito,
            overlay,
        });
    }

    let tmp_path = {
        let mut s = path.as_os_str().to_os_string();
        s.push(".tmp");
        PathBuf::from(s)
    };
    // Never truncate or remove another writer's temporary file.
    let file = File::create_new(&tmp_path).map_err(|e| format!("{}: {e}", tmp_path.display()))?;
    let write_res = (|| -> Result<(), String> {
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        crate::pc::savestate::save_machine(machine, &records, &mut writer)?;
        writer
            .flush()
            .map_err(|e| format!("{}: {e}", tmp_path.display()))?;
        writer.get_ref().sync_all().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    fs::rename(&tmp_path, path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("{}: {e}", path.display())
    })?;
    let bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mib = bytes as f64 / (1024.0 * 1024.0);
    let ms = started.elapsed().as_millis();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Ok(format!("Saved state to {name} ({mib:.1} MiB in {ms} ms)"))
}

pub(crate) fn load_into_machine(
    machine: &mut Loaded,
    path: &Path,
    force: bool,
) -> Result<String, String> {
    let started = Instant::now();
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    crate::pc::savestate::load_machine(machine, &mut reader, force)?;
    let ms = started.elapsed().as_millis();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Ok(format!("Loaded state from {name} in {ms} ms"))
}

/// Build the disk layout directly. Resuming must neither execute a boot
/// sector nor require that a formerly bootable disk is still bootable.
pub(crate) fn resume(
    state: &Path,
    hd0: Option<&Path>,
    hd1: Option<&Path>,
    folder_image: Option<&Path>,
    cd: Option<&Path>,
    cow: bool,
    net: bool,
    force: bool,
) -> Result<Session, String> {
    use super::LoadedOps;
    use crate::pc::disks::Disk;
    let header = peek_file(state)?;
    if folder_image.is_some()
        && !header
            .disks
            .iter()
            .any(|d| matches!(d.origin, DiskOrigin::Folder(_)))
    {
        return Err("snapshot has no folder-backed disk".into());
    }
    let mut machine = super::load(&[0xf4], "BOOT")?;
    machine.select_xms(false)?;
    if net {
        machine.nic = Some(crate::pc::rtl8139::Rtl8139::new(true));
    }
    let mut cdrom_path = None;
    for rec in &header.disks {
        let drive = rec.bios_drive().ok_or("invalid disk slot")?;
        let disk = match (&rec.origin, rec.slot) {
            (DiskOrigin::Memory(_), 0 | 1) => continue,
            (DiskOrigin::File(rel), 0 | 1) => {
                let path = resolve_rel(rel, state)?;
                Disk::floppy(fs::read(path).map_err(|e| e.to_string())?)?
            }
            (DiskOrigin::File(rel), 2 | 3) => {
                let explicit = if rec.slot == 2 { hd0 } else { hd1 };
                let path = match explicit {
                    Some(path) => path.to_owned(),
                    None => resolve_rel(rel, state)?,
                };
                // A snapshot alone cannot grant write access to host files.
                let overlay = explicit.is_none() || cow || rec.overlay.is_some();
                if overlay {
                    eprintln!("{} uses copy-on-write. Changes are discarded on exit unless saved in a snapshot.", path.display());
                }
                Disk::open_fixed(&path, overlay)?
            }
            (DiskOrigin::Folder(_), 2 | 3) => Disk::open_fixed(
                folder_image.ok_or("resume requires the original --hd-folder")?,
                cow || rec.overlay.is_some(),
            )?,
            (DiskOrigin::File(rel), 4) => {
                let resolved = match cd {
                    Some(path) => Some(path.to_owned()),
                    None => match resolve_rel(rel, state) {
                        Ok(path) => Some(path),
                        Err(err) if rec.el_torito.is_none() => {
                            eprintln!("CD-ROM unavailable ({err}); resuming with empty tray.");
                            None
                        }
                        Err(err) => return Err(err),
                    },
                };
                let Some(path) = resolved else {
                    continue;
                };
                let bytes = fs::read(&path).map_err(|e| e.to_string())?;
                cdrom_path = Some(path);
                if rec.el_torito.is_some() {
                    Disk::cdrom(bytes)?
                } else {
                    Disk::data_cdrom(bytes)?
                }
            }
            _ => return Err("unsupported media layout in snapshot".into()),
        };
        machine.disks.attach(drive, disk)?;
    }
    if let Some(path) = cd {
        if !header.disks.iter().any(|r| r.slot == 4) {
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            machine.disks.attach(0xe0, Disk::data_cdrom(bytes)?)?;
            cdrom_path = Some(path.to_owned());
        }
    }
    drop(header);
    eprintln!("{}", load_into_machine(&mut machine, state, force)?);
    let mut session = Session::new(machine);
    session.restored_state = true;
    session.state_path = Some(state.to_owned());
    session.cdrom_path = cdrom_path;
    Ok(session)
}

pub(crate) fn validate_load_state_flags(
    has_cpu: bool,
    has_fpu: bool,
    has_ram: bool,
) -> Result<(), String> {
    if has_cpu || has_fpu || has_ram {
        return Err("--load-state restores CPU, FPU and RAM from the state file; omit --cpu, --fpu and --ram".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pil-savestate-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    fn minimal_mbr_image() -> Vec<u8> {
        // 1 MiB synthetic fixed disk (32 cyl, 1 head, 64 sectors) with boot code:
        //   mov ax, 0x1234 ; inc ax ; jmp $
        let mut img = vec![0u8; 512 * 64 * 32];
        let code = [0xb8, 0x34, 0x12, 0x40, 0xeb, 0xfe];
        img[..code.len()].copy_from_slice(&code);
        img[510] = 0x55;
        img[511] = 0xaa;
        img
    }

    #[test]
    fn reject_hardware_flags_with_load_state() {
        assert!(validate_load_state_flags(false, false, false).is_ok());
        assert!(validate_load_state_flags(true, false, false).is_err());
        assert!(validate_load_state_flags(false, true, false).is_err());
        assert!(validate_load_state_flags(false, false, true).is_err());
    }

    #[test]
    fn resume_embedded_floppy_without_a_fixed_disk() {
        let path = temp_path("floppy.pilstate");
        let mut data = minimal_mbr_image();
        data.resize(1_474_560, 0);
        let mut session = Session::new(super::super::boot(&data, 0).unwrap());
        session.run(8).unwrap();
        save_session(&mut session, &path, None, None).unwrap();
        let mut restored = resume(&path, None, None, None, None, false, false, false).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(
            restored.machine().unwrap().cpu,
            session.machine().unwrap().cpu
        );
        restored.run(4).unwrap();
        assert_eq!(restored.machine().unwrap().cpu.regs[0] & 0xffff, 0x1235);
    }

    #[test]
    fn boot_save_load_and_fingerprint_mismatch() {
        let img_path = temp_path("disk.img");
        let state_path = temp_path("disk.pilstate");
        struct Cleanup(PathBuf, PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
                let _ = fs::remove_file(&self.1);
            }
        }
        let _cleanup = Cleanup(img_path.clone(), state_path.clone());
        let img = minimal_mbr_image();
        fs::write(&img_path, &img).unwrap();

        // Boot, step a few instructions, and save state.
        let machine = super::super::boot_with_overlay(
            img_path.to_str().unwrap(),
            0x80,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        let mut session = Session::new(machine);
        session.run(10).unwrap();
        let ax_saved = session.machine().unwrap().cpu.regs[0];
        let ip_saved = session.machine().unwrap().cpu.eip;
        let msg = save_session(&mut session, &state_path, None, None).unwrap();
        assert!(msg.starts_with("Saved state to "), "{msg}");
        drop(session);

        let mut automatic =
            resume(&state_path, None, None, None, None, false, false, false).unwrap();
        assert_eq!(automatic.machine().unwrap().cpu.regs[0], ax_saved);
        assert!(automatic
            .machine()
            .unwrap()
            .disks
            .get(0x80)
            .unwrap()
            .overlay_entries()
            .is_some());
        // A pre-existing temporary file belongs to another operation. Never
        // truncate it, or lose the last complete snapshot when saving fails.
        let tmp = state_path.with_file_name(format!(
            "{}.tmp",
            state_path.file_name().unwrap().to_string_lossy()
        ));
        fs::write(&tmp, b"busy").unwrap();
        let snapshot = fs::read(&state_path).unwrap();
        assert!(save_session(&mut automatic, &state_path, None, None).is_err());
        assert_eq!(fs::read(&tmp).unwrap(), b"busy");
        assert_eq!(fs::read(&state_path).unwrap(), snapshot);
        fs::remove_file(tmp).unwrap();
        assert!(save_session(&mut automatic, &img_path, None, None).is_err());
        drop(automatic);

        // Load into a fresh machine attached to the identical image.
        let mut fresh = super::super::boot_with_overlay(
            img_path.to_str().unwrap(),
            0x80,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        let load_msg = load_into_machine(&mut fresh, &state_path, false).unwrap();
        assert!(load_msg.starts_with("Loaded state from "), "{load_msg}");
        assert_eq!(fresh.cpu.regs[0], ax_saved);
        assert_eq!(fresh.cpu.eip, ip_saved);

        // Modifying the backing disk triggers a fingerprint error unless forced.
        drop(fresh);
        let mut modified = img;
        modified[100] ^= 0xff;
        fs::write(&img_path, &modified).unwrap();

        let mut mismatch = super::super::boot_with_overlay(
            img_path.to_str().unwrap(),
            0x80,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        assert!(load_into_machine(&mut mismatch, &state_path, false).is_err());
        assert!(load_into_machine(&mut mismatch, &state_path, true).is_ok());
        let mut folder_session = Session::new(mismatch);
        // With a floppy boot the folder image can be the first fixed disk.
        save_session(
            &mut folder_session,
            &state_path,
            Some(img_path.parent().unwrap()),
            None,
        )
        .unwrap();
        drop(folder_session);
        assert!(resume(&state_path, None, None, None, None, false, false, false).is_err());
        let folder = resume(
            &state_path,
            None,
            None,
            Some(&img_path),
            None,
            false,
            false,
            false,
        )
        .unwrap();
        drop(folder);
    }
}

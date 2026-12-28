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
                let path = match cd {
                    Some(path) => path.to_owned(),
                    None => resolve_rel(rel, state)?,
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

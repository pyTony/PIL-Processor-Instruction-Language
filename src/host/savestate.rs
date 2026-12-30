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

// Keep paths below the snapshot directory, or one parent level up for sibling
// media folders (e.g. `../driveD`). Deeper or external paths require an
// explicit argument at resume, never a guess relative to the process CWD.
fn portable_rel(target: &Path, base_dir: &Path) -> String {
    let relative = || {
        let path = target.canonicalize().ok()?;
        let base = base_dir.canonicalize().ok()?;
        if path == base {
            return None;
        }
        if let Ok(rel) = path.strip_prefix(&base) {
            return Some(rel.to_str()?.replace('\\', "/"));
        }
        let parent = base.parent()?;
        let rel = path.strip_prefix(parent).ok()?;
        if rel.as_os_str().is_empty() {
            return None;
        }
        Some(format!("../{}", rel.to_str()?.replace('\\', "/")))
    };
    relative().unwrap_or_default()
}

fn resolve_rel_path(saved: &str, state_file: &Path, expect_dir: bool) -> Result<PathBuf, String> {
    let parent = state_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let state_base = parent.canonicalize().map_err(|e| e.to_string())?;
    let reject = || {
        Err(
            "supply the backing image explicitly for media outside the snapshot directory"
                .to_string(),
        )
    };
    if saved.is_empty() || saved.contains([':', '\\']) {
        return reject();
    }
    let mut comps = Path::new(saved).components();
    let (base, first) = match comps.next() {
        Some(Component::ParentDir) => {
            let Some(up) = state_base.parent() else {
                return reject();
            };
            (up.to_path_buf(), None)
        }
        Some(c @ Component::Normal(_)) => (state_base, Some(c)),
        _ => return reject(),
    };
    let mut joined = base.clone();
    let mut count = 0usize;
    for comp in first.into_iter().chain(comps) {
        let Component::Normal(part) = comp else {
            return reject();
        };
        joined.push(part);
        count += 1;
    }
    if count == 0 {
        return reject();
    }
    let path = joined.canonicalize().map_err(|e| format!("{saved}: {e}"))?;
    let valid_kind = if expect_dir {
        path.is_dir()
    } else {
        path.is_file()
    };
    if !path.starts_with(&base) || path == base || !valid_kind {
        return Err(if expect_dir {
            "saved folder must be a directory within the snapshot directory or its parent".into()
        } else {
            "saved media must be a regular file within the snapshot directory or its parent".into()
        });
    }
    Ok(path)
}

fn resolve_rel(saved: &str, state_file: &Path) -> Result<PathBuf, String> {
    resolve_rel_path(saved, state_file, false)
}

#[derive(Debug, Clone)]
pub(crate) struct SavedFolderInfo {
    pub(crate) dir: Option<PathBuf>,
    pub(crate) cylinders: u32,
}

pub(crate) fn saved_folder_info(
    state: &Path,
    resolve_dir: bool,
) -> Result<Option<SavedFolderInfo>, String> {
    let header = peek_file(state)?;
    for rec in &header.disks {
        if let DiskOrigin::Folder(rel) = &rec.origin {
            let dir = if resolve_dir && !rel.is_empty() {
                Some(resolve_rel_path(rel, state, true)?)
            } else {
                None
            };
            return Ok(Some(SavedFolderInfo {
                dir,
                cylinders: rec.cylinders,
            }));
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) fn saved_folder_dir(state: &Path) -> Result<Option<PathBuf>, String> {
    Ok(saved_folder_info(state, true)?.and_then(|i| i.dir))
}

pub(crate) fn peek_file(path: &Path) -> Result<SaveStateHeader, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    crate::pc::savestate::peek_header(&mut reader)
}

#[cfg(any(windows, unix, test))]
pub(crate) fn thumbnail_path(state: &Path) -> PathBuf {
    let mut s = state.as_os_str().to_os_string();
    s.push(".ppm");
    PathBuf::from(s)
}

#[cfg(any(windows, unix, test))]
fn encode_thumbnail_ppm(
    width: usize,
    height: usize,
    pixels: &[u32],
    max_w: usize,
    max_h: usize,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || max_w == 0 || max_h == 0 {
        return None;
    }
    if pixels.len() != width.checked_mul(height)? {
        return None;
    }
    let (tw, th) = if width <= max_w && height <= max_h {
        (width, height)
    } else if width.saturating_mul(max_h) >= height.saturating_mul(max_w) {
        (max_w, ((height.saturating_mul(max_w)) / width).max(1))
    } else {
        (((width.saturating_mul(max_h)) / height).max(1), max_h)
    };
    let header = format!("P6\n{tw} {th}\n255\n");
    let mut out = Vec::with_capacity(header.len() + tw * th * 3);
    out.extend_from_slice(header.as_bytes());
    for y in 0..th {
        let sy = (y * height) / th;
        let row = sy * width;
        for x in 0..tw {
            let sx = (x * width) / tw;
            let px = pixels[row + sx];
            out.push((px >> 16) as u8);
            out.push((px >> 8) as u8);
            out.push(px as u8);
        }
    }
    Some(out)
}

#[cfg(any(windows, unix, test))]
fn write_thumbnail(machine: &Loaded, state_path: &Path) {
    let Some((w, h, pixels)) = crate::dos::desktop_vga_raw(machine) else {
        return;
    };
    let Some(ppm) = encode_thumbnail_ppm(w, h, &pixels, 240, 180) else {
        return;
    };
    let thumb = thumbnail_path(state_path);
    let mut tmp = thumb.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let ok = File::create_new(&tmp)
        .and_then(|mut f| {
            f.write_all(&ppm)?;
            f.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, &thumb));
    if ok.is_err() {
        let _ = fs::remove_file(&tmp);
    }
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
    #[cfg(any(windows, unix, test))]
    write_thumbnail(machine, path);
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
    let outcome = crate::pc::savestate::load_machine_with_report(machine, &mut reader, force)?;
    for note in &outcome.notes {
        eprintln!("  storage: {note}");
    }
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
    floppies: &[PathBuf],
    cow: bool,
    folder_cow: bool,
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
    if header.has_nic {
        // Restore offline NIC hardware automatically; host network I/O still
        // requires an explicit `--net` flag in the current session.
        machine.nic = Some(crate::pc::rtl8139::Rtl8139::new(net));
    } else if net {
        return Err("snapshot was saved without a network adapter; omit --net".into());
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
                cow || folder_cow || rec.overlay.is_some(),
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
    if let Some(first) = floppies.first() {
        let had_floppy = machine.disks.has_floppy(0);
        let bytes = fs::read(first).map_err(|e| format!("{}: {e}", first.display()))?;
        let disk = Disk::floppy(bytes)?;
        crate::bios::disk::set_floppy(&mut machine, 0, Some(disk))?;
        let verb = if had_floppy { "swapped to" } else { "inserted" };
        eprintln!(
            "  storage: Floppy A: {verb} {} (media change signalled)",
            first.display()
        );
    }
    let mut session = Session::new(machine);
    session.restored_state = true;
    session.state_path = Some(state.to_owned());
    session.cdrom_path = cdrom_path;
    if floppies.len() > 1 {
        session.boot_diskettes(floppies.to_vec())?;
    }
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
        let mut restored =
            resume(&path, None, None, None, None, &[], false, false, false, false).unwrap();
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
                let _ = fs::remove_file(thumbnail_path(&self.1));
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
        let thumb = thumbnail_path(&state_path);
        if thumb.exists() {
            let bytes = fs::read(&thumb).unwrap();
            assert!(bytes.starts_with(b"P6\n"), "thumbnail should be binary P6 PPM");
            let text_end = bytes.windows(4).position(|w| w == b"255\n").unwrap();
            let header = std::str::from_utf8(&bytes[..text_end + 4]).unwrap();
            let mut lines = header.lines();
            assert_eq!(lines.next(), Some("P6"));
            let dims: Vec<usize> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            assert_eq!(dims.len(), 2);
            assert!((1..=240).contains(&dims[0]) && (1..=180).contains(&dims[1]));
            assert_eq!(bytes.len(), text_end + 4 + dims[0] * dims[1] * 3);
        }
        drop(session);

        let mut automatic =
            resume(&state_path, None, None, None, None, &[], false, false, false, false).unwrap();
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
        assert!(saved_folder_dir(&state_path).unwrap().is_none());
        assert!(
            resume(&state_path, None, None, None, None, &[], false, false, false, false).is_err()
        );
        let folder = resume(
            &state_path,
            None,
            None,
            Some(&img_path),
            None,
            &[],
            false,
            false,
            false,
            false,
        )
        .unwrap();
        drop(folder);
    }

    #[test]
    fn sibling_relative_paths_and_traversal_guards() {
        let root = temp_path("rel-root");
        let images_dir = root.join("images");
        let folder_dir = root.join("drive_test");
        let other_dir = root.join("other");
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(&images_dir).unwrap();
        fs::create_dir_all(&folder_dir).unwrap();
        fs::create_dir_all(&other_dir).unwrap();
        let disk_file = other_dir.join("disk.img");
        let state_file = images_dir.join("vm.pilstate");
        fs::write(&disk_file, minimal_mbr_image()).unwrap();
        fs::write(&state_file, b"").unwrap();

        assert_eq!(portable_rel(&images_dir, &images_dir), "");
        assert_eq!(portable_rel(&root, &images_dir), "");
        assert_eq!(portable_rel(&folder_dir, &images_dir), "../drive_test");
        assert_eq!(portable_rel(&disk_file, &images_dir), "../other/disk.img");

        assert_eq!(
            resolve_rel_path("../drive_test", &state_file, true).unwrap(),
            folder_dir.canonicalize().unwrap()
        );
        assert_eq!(
            resolve_rel_path("../other/disk.img", &state_file, false).unwrap(),
            disk_file.canonicalize().unwrap()
        );
        for bad in [
            "",
            "../",
            "..",
            "../../escape",
            "sub/../drive_test",
            "./vm.pilstate",
            "/abs/path",
            "C:/abs/path",
            "..\\drive_test",
            "other\\disk.img",
        ] {
            assert!(
                resolve_rel_path(bad, &state_file, false).is_err(),
                "expected rejection for file path {bad:?}"
            );
            assert!(
                resolve_rel_path(bad, &state_file, true).is_err(),
                "expected rejection for dir path {bad:?}"
            );
        }

        // Symlink escaping outside root must also be rejected when supported.
        let outside_dir = temp_path("rel-outside");
        let _cleanup_outside = Cleanup(outside_dir.clone());
        fs::create_dir_all(&outside_dir).unwrap();
        let outside_file = outside_dir.join("secret.img");
        fs::write(&outside_file, b"x").unwrap();
        #[cfg(unix)]
        {
            let link = root.join("escape_link");
            std::os::unix::fs::symlink(&outside_file, &link).unwrap();
            assert!(resolve_rel_path("../escape_link", &state_file, false).is_err());
        }
        #[cfg(windows)]
        {
            let link = root.join("escape_link");
            if std::os::windows::fs::symlink_dir(&outside_dir, &link).is_ok() {
                assert!(resolve_rel_path("../escape_link", &state_file, true).is_err());
            }
        }

        // Save a snapshot referencing a sibling folder and confirm auto-discovery.
        let mut machine = super::super::boot_with_overlay(
            disk_file.to_str().unwrap(),
            0x80,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        let _ = &mut machine;
        let _ = fs::remove_file(&state_file);
        let mut session = Session::new(machine);
        save_session(&mut session, &state_file, Some(&folder_dir), None).unwrap();
        assert_eq!(
            saved_folder_dir(&state_file).unwrap(),
            Some(folder_dir.canonicalize().unwrap())
        );
        let header = peek_file(&state_file).unwrap();
        assert_eq!(
            header.disks[0].origin,
            DiskOrigin::Folder("../drive_test".into())
        );
    }

    #[test]
    fn resume_restores_nic_offline_by_default_and_rejects_unrequested_net() {
        let root = temp_path("nic-resume");
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(&root).unwrap();
        let img_path = root.join("disk.img");
        let nic_state = root.join("with_nic.pilstate");
        let plain_state = root.join("no_nic.pilstate");
        fs::write(&img_path, minimal_mbr_image()).unwrap();

        let mut with_nic = super::super::boot_with_overlay(
            img_path.to_str().unwrap(),
            0x80,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        let nic = crate::pc::rtl8139::Rtl8139::new(true);
        nic.sync_mmio(&mut with_nic.ram);
        with_nic.nic = Some(nic);
        let mut session = Session::new(with_nic);
        save_session(&mut session, &nic_state, None, None).unwrap();
        drop(session);

        // Without --net: hardware is restored, host network I/O remains off.
        let offline =
            resume(&nic_state, None, None, None, None, &[], false, false, false, false).unwrap();
        assert!(!offline
            .machine()
            .unwrap()
            .nic
            .as_ref()
            .unwrap()
            .allows_host_io());
        drop(offline);

        // With --net: host network I/O is enabled.
        let online =
            resume(&nic_state, None, None, None, None, &[], false, false, true, false).unwrap();
        assert!(online
            .machine()
            .unwrap()
            .nic
            .as_ref()
            .unwrap()
            .allows_host_io());
        drop(online);

        // Without NIC in snapshot: passing --net is rejected.
        let no_nic = super::super::boot_with_overlay(
            img_path.to_str().unwrap(),
            0x80,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        let mut plain_session = Session::new(no_nic);
        save_session(&mut plain_session, &plain_state, None, None).unwrap();
        drop(plain_session);
        assert!(
            resume(&plain_state, None, None, None, None, &[], false, false, true, false).is_err()
        );
    }

    #[test]
    fn encode_thumbnail_ppm_scales_preserving_aspect_ratio() {
        let pixels = vec![0x0011_2233u32; 640 * 480];
        let ppm = encode_thumbnail_ppm(640, 480, &pixels, 240, 180).unwrap();
        let header = b"P6\n240 180\n255\n";
        assert!(ppm.starts_with(header));
        assert_eq!(ppm.len(), header.len() + 240 * 180 * 3);
        assert_eq!(&ppm[header.len()..header.len() + 3], &[0x11, 0x22, 0x33]);

        let wide = vec![0x00aa_bbccu32; 1024 * 256];
        let ppm_wide = encode_thumbnail_ppm(1024, 256, &wide, 240, 180).unwrap();
        assert!(ppm_wide.starts_with(b"P6\n240 60\n255\n"));

        let small = vec![0x0044_5566u32; 80 * 50];
        let ppm_small = encode_thumbnail_ppm(80, 50, &small, 240, 180).unwrap();
        assert!(ppm_small.starts_with(b"P6\n80 50\n255\n"));

        assert!(encode_thumbnail_ppm(0, 10, &[], 240, 180).is_none());
        assert!(encode_thumbnail_ppm(10, 10, &[0; 5], 240, 180).is_none());
    }

    #[test]
    fn resume_refreshes_modified_folder_with_matching_geometry_and_clears_stale_overlay() {
        let root = temp_path("folder-refresh-e2e");
        let shared = root.join("shared");
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(&shared).unwrap();
        let img_path = root.join("disk.img");
        let state_path = root.join("vm.pilstate");
        fs::write(&img_path, minimal_mbr_image()).unwrap();
        fs::write(shared.join("old.txt"), b"v1").unwrap();

        let (initial_folder, _) = super::super::FolderDisk::create(&shared).unwrap();
        let initial_image = initial_folder.image.clone();
        let mut machine = super::super::boot_with_overlay(
            img_path.to_str().unwrap(),
            0x80,
            None,
            Some(&initial_image),
            None,
            true,
        )
        .unwrap();
        machine
            .disks
            .write_sector(0x81, 100, &[0xcc; 512])
            .unwrap();
        let mut session = Session::new(machine);
        save_session(&mut session, &state_path, Some(&shared), None).unwrap();
        drop(session);
        let _ = fs::remove_file(&initial_image);

        fs::write(shared.join("old.txt"), b"v2").unwrap();
        fs::write(shared.join("added.bin"), vec![0x5au8; 64 * 1024]).unwrap();

        let info = saved_folder_info(&state_path, true).unwrap().unwrap();
        assert_eq!(info.dir, Some(shared.canonicalize().unwrap()));
        assert!(info.cylinders >= 65);

        let (rebuilt, _) = super::super::FolderDisk::create_with_cylinders(
            &shared,
            Some(info.cylinders as usize),
        )
        .unwrap();
        let rebuilt_image = rebuilt.image.clone();
        let restored = resume(
            &state_path,
            None,
            None,
            Some(&rebuilt_image),
            None,
            &[],
            true,
            true,
            false,
            false,
        )
        .unwrap();
        let hd1 = restored.machine().unwrap().disks.get(0x81).unwrap();
        assert!(hd1.overlay_entries().unwrap().is_empty());
        assert_eq!(hd1.cylinders, info.cylinders);

        let bytes = fs::read(&rebuilt_image).unwrap();
        let tree = crate::containers::fat_tree_with_limits(&bytes, 1024 * 1024, 1024 * 1024).unwrap();
        let old_entry = tree.dirs[0]
            .iter()
            .find(|e| e.name == *b"OLD     TXT")
            .unwrap();
        let crate::containers::FatNode::File(old_idx) = old_entry.node else {
            panic!("OLD.TXT missing");
        };
        assert_eq!(&tree.files[old_idx][..], b"v2");
        let added_entry = tree.dirs[0]
            .iter()
            .find(|e| e.name == *b"ADDED   BIN")
            .unwrap();
        let crate::containers::FatNode::File(added_idx) = added_entry.node else {
            panic!("ADDED.BIN missing");
        };
        assert_eq!(tree.files[added_idx].len(), 64 * 1024);

        drop(restored);
        let _ = fs::remove_file(&rebuilt_image);
    }

    #[test]
    fn resume_allows_hot_swapping_floppy_with_media_change() {
        let root = temp_path("floppy-hotswap");
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir_all(&root).unwrap();
        let img_path = root.join("disk.img");
        let state_path = root.join("vm.pilstate");
        let floppy1 = root.join("floppy1.img");
        let floppy2 = root.join("floppy2.img");
        fs::write(&img_path, minimal_mbr_image()).unwrap();
        let mut f1 = vec![0u8; 1_474_560];
        f1[..5].copy_from_slice(b"DISK1");
        let mut f2 = vec![0u8; 1_474_560];
        f2[..5].copy_from_slice(b"DISK2");
        fs::write(&floppy1, &f1).unwrap();
        fs::write(&floppy2, &f2).unwrap();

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
        save_session(&mut session, &state_path, None, None).unwrap();
        drop(session);

        let floppies = [floppy1, floppy2];
        let mut restored = resume(
            &state_path,
            None,
            None,
            None,
            None,
            &floppies,
            false,
            false,
            false,
            false,
        )
        .unwrap();
        let m = restored.machine().unwrap();
        assert!(m.disks.has_floppy(0));
        assert!(m.disks.changed(0));
        assert_eq!(&m.disks.read_sector(0, 0).unwrap()[..5], b"DISK1");
        let eq = m
            .ram
            .load(0x410, pil_cpu::MemWidth::Word)
            .unwrap();
        assert_eq!(eq & 1, 1);

        restored.disk(b'A', Some("2")).unwrap();
        assert_eq!(
            &restored
                .machine()
                .unwrap()
                .disks
                .read_sector(0, 0)
                .unwrap()[..5],
            b"DISK2"
        );
    }
}

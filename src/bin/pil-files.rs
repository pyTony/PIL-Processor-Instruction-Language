//! Archive and disk-image operations, separate from guest execution.
use dine::media_files as media;

const HELP: &str = "Usage: pil-files COMMAND
  --dos-list [--all] IMAGE|ZIP
  --dos-read IMAGE|ZIP INNER [DEST]
  --dos-extract IMAGE|ZIP NEW_DIR
  --dos-unpack-drive IMAGE NEW_DIR
  --dos-drive-name IMAGE
  --check-hd IMAGE
  --new-hd-image FILE MEGABYTES
  --new-tar-floppy IMAGE [--size KB] FILE...";

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() == 1 || matches!(args[1].as_str(), "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--dos-list") {
        if args.len() < 3 || args.len() > 4 || (args.len() == 4 && args[2] != "--all") {
            return Err("usage: pil-files --dos-list [--all] IMAGE.img|ARCHIVE.zip".into());
        }
        let (all, path) = if args[2] == "--all" {
            (true, args.get(3).ok_or("missing image path")?)
        } else {
            (false, &args[2])
        };
        println!(
            "{}",
            if all {
                media::listing_all(std::path::Path::new(path))?
            } else {
                media::listing(std::path::Path::new(path))?
            }
        );
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--dos-read") {
        if args.len() < 4 || args.len() > 5 {
            return Err(
                "usage: pil-files --dos-read IMAGE.img|ARCHIVE.zip INNER_PATH [DEST]".into(),
            );
        }
        let bytes = media::read_entry(std::path::Path::new(&args[2]), &args[3])?;
        if let Some(dest) = args.get(4) {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dest)
                .map_err(|e| e.to_string())?;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
            println!("extracted {} ({} bytes) to {}", args[3], bytes.len(), dest);
        } else {
            use std::io::Write;
            std::io::stdout()
                .write_all(&bytes)
                .map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--dos-extract") {
        if args.len() != 4 {
            return Err(
                "usage: pil-files --dos-extract IMAGE.img|ARCHIVE.zip NEW_DIRECTORY".into(),
            );
        }
        println!(
            "{}",
            media::extract(
                std::path::Path::new(&args[2]),
                std::path::Path::new(&args[3])
            )?
        );
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--dos-unpack-drive") {
        if args.len() != 4 {
            return Err("usage: pil-files --dos-unpack-drive IMAGE.img NEW_DIRECTORY".into());
        }
        println!(
            "{}",
            media::extract_drive(
                std::path::Path::new(&args[2]),
                std::path::Path::new(&args[3])
            )?
        );
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--dos-drive-name") {
        if args.len() != 3 {
            return Err("usage: pil-files --dos-drive-name IMAGE.img".into());
        }
        println!(
            "{}",
            media::drive_image_name(std::path::Path::new(&args[2]))?
        );
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--new-tar-floppy") {
        let usage="usage: pil-files --new-tar-floppy IMAGE [--size 360|720|1200|1440|2880] FILE... (a diskette holding a ustar archive of the files, read in the guest with `cpio -i -H ustar </dev/fd0` or `tar xf /dev/fd0`)";
        let image = args.get(2).ok_or(usage)?;
        let mut kilobytes = 1200usize;
        let mut files = Vec::new();
        let mut at = 3;
        while at < args.len() {
            if args[at] == "--size" {
                kilobytes = args.get(at + 1).ok_or(usage)?.parse().map_err(|_| usage)?;
                at += 2;
                continue;
            }
            files.push(args[at].clone());
            at += 1;
        }
        if files.is_empty() || ![360, 720, 1200, 1440, 2880].contains(&kilobytes) {
            return Err(usage.into());
        }
        use std::io::Write;
        let bytes = media::tar_floppy(&files, kilobytes * 1024)?;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(image)
            .map_err(|e| format!("{image}: {e}"))?;
        f.write_all(&bytes).map_err(|e| format!("{image}: {e}"))?;
        println!(
            "{image}: {} file(s) in a {kilobytes} KB ustar diskette",
            files.len()
        );
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--check-hd") {
        let [_, _, file] = args.as_slice() else {
            return Err("usage: pil-files --check-hd IMAGE".into());
        };
        let disk = pil_pc::storage::FileStorage::open(std::path::Path::new(file), false)
            .map_err(|e| format!("{file}: {e}"))?;
        print!(
            "{}",
            media::report(&disk).map_err(|e| format!("{file}: {e}"))?
        );
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--new-hd-image") {
        let usage="usage: pil-files --new-hd-image FILE MEGABYTES (a new, empty fixed-disk image: 16 heads, 63 sectors, up to 1024 cylinders)";
        let (Some(file), Some(size), None) = (args.get(2), args.get(3), args.get(4)) else {
            return Err(usage.into());
        };
        let megabytes: u64 = size.parse().map_err(|_| usage)?;
        if !(1..=504).contains(&megabytes) {
            return Err(usage.into());
        }
        let cylinders = megabytes * 1024 * 1024 / (16 * 63 * 512);
        if !(1..=1024).contains(&cylinders) {
            return Err(format!(
                "{megabytes} MB gives {cylinders} cylinders; 1-1024 (1-504 MB) fit"
            ));
        }
        let bytes = cylinders * 16 * 63 * 512;
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(file)
            .map_err(|e| format!("{file}: {e}"))?;
        f.set_len(bytes).map_err(|e| format!("{file}: {e}"))?;
        println!("{file}: {cylinders} cylinders, 16 heads, 63 sectors ({bytes} bytes)");
        return Ok(());
    }
    Err(HELP.into())
}

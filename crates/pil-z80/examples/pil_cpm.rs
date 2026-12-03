//! Portable CLI runner for CP/M programs on the `pil-z80` CPU canary.
use std::env;
use std::path::PathBuf;
use std::time::Instant;

use pil_z80::cpm::{CpmMachine, StopReason};

fn main() -> Result<(), String> {
    let mut args = env::args().skip(1).peekable();
    let mut dir: Option<PathBuf> = None;
    let mut disk_root: Option<PathBuf> = None;
    let mut drive_mounts: Vec<(u8, PathBuf)> = Vec::new();
    let mut show_time = false;
    let mut max_steps = 10_000_000_000u64;
    let mut program: Option<String> = None;
    let mut prog_args: Vec<String> = Vec::new();

    while let Some(arg) = args.next() {
        if program.is_some() {
            prog_args.push(arg);
            continue;
        }
        match arg.as_str() {
            "--dir" => dir = Some(PathBuf::from(args.next().ok_or("--dir needs a path")?)),
            "--disk" => disk_root = Some(PathBuf::from(args.next().ok_or("--disk needs a path")?)),
            "--drive" => {
                let spec = args.next().ok_or("--drive needs LETTER=PATH")?;
                let (lhs, rhs) = spec.split_once('=').ok_or("--drive expects LETTER=PATH")?;
                let ch = lhs
                    .bytes()
                    .next()
                    .map(|b| b.to_ascii_uppercase())
                    .filter(|b| (b'A'..=b'P').contains(b))
                    .ok_or("drive letter must be A..P")?;
                drive_mounts.push((ch - b'A', PathBuf::from(rhs)));
            }
            "--time" => show_time = true,
            "--max-steps" => {
                max_steps = args
                    .next()
                    .ok_or("--max-steps needs an integer")?
                    .parse()
                    .map_err(|e| format!("bad --max-steps: {e}"))?;
            }
            _ => program = Some(arg),
        }
    }

    let prog = program.ok_or("usage: pil_cpm [--dir DIR] [--disk DISKS] [--drive X=PATH] [--time] [--max-steps N] PROGRAM [ARGS...]")?;
    let mut machine = CpmMachine::new();
    machine.set_stream_stdout(true);
    if let Some(root) = disk_root {
        machine.mount_disk_root(root)?;
    }
    if let Some(d) = dir {
        machine.mount_drive(0, d)?;
    } else if machine.drives[0].is_none() {
        if let Some(parent) = PathBuf::from(&prog).parent().filter(|p| !p.as_os_str().is_empty()) {
            machine.mount_drive(0, parent)?;
        } else {
            machine.mount_drive(0, ".")?;
        }
    }
    for (idx, path) in drive_mounts {
        machine.mount_drive(idx, path)?;
    }

    machine.load_host_command(&prog, &prog_args.join(" "))?;
    let started = Instant::now();
    let summary = machine.run(max_steps);
    if show_time || summary.reason != StopReason::WarmBoot {
        let elapsed = started.elapsed().as_secs_f64();
        eprintln!(
            "\n[{:?}] {:.3}s, {} instructions, {} T-states ({:.2}s @ 4MHz)",
            summary.reason,
            elapsed,
            summary.instructions,
            summary.tstates,
            summary.tstates as f64 / 4_000_000.0
        );
    }
    Ok(())
}

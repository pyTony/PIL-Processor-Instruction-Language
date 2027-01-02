"""PIL Launcher. Discover local media, download starter software, and manage setup."""
from dataclasses import dataclass, replace
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import webbrowser

_LAUNCHER_DIR = Path(__file__).resolve().parent
if str(_LAUNCHER_DIR) not in sys.path:
    sys.path.insert(0, str(_LAUNCHER_DIR))

import make_launcher_shortcut as shortcut
import pil_installer as installer
import pil_launch_settings as settings
import pil_media as boot
import pil_snapshots as snapshots

ROOT = _LAUNCHER_DIR.parent
WINDOWS = sys.platform == "win32"
STARTER_PACK = ("freedos", "edit", "cpm22", "kolibri")
GITHUB_REPO = "https://github.com/pyTony/PIL-Processor-Instruction-Language"


def performance_logs(root: Path = ROOT) -> list[tuple[int, Path]]:
    """Newest first, including reports still being written by a guest."""
    logs = []
    for path in (*root.glob("PILpc-perf-*.csv"), *root.glob("PILdos-perf-*.csv")):
        try:
            if path.is_file():
                logs.append((path.stat().st_mtime_ns, path))
        except OSError:
            continue
    return sorted(logs, reverse=True)


def open_performance_graph(path: Path) -> Path:
    tools = str(ROOT / "tools")
    if tools not in sys.path:
        sys.path.insert(0, tools)
    from plot_perf import plot

    # Leave existing reports beside the CSV untouched, even on read-only media.
    with tempfile.NamedTemporaryFile(prefix="PILpc-perf-", suffix=".svg", delete=False) as temp:
        output = Path(temp.name)
    try:
        plot(path, output=output)
    except Exception:
        output.unlink(missing_ok=True)
        raise
    if not webbrowser.open(output.resolve().as_uri()):
        raise OSError(f"Could not open a browser. Open the graph manually at {output}")
    return output


def documentation_links(root: Path = ROOT) -> list[dict]:
    """Return Usage / Features documentation entries with local path (if present) and GitHub URL."""
    root = Path(root)
    specs = [
        ("Overview & Features", "Current capabilities, supported guests, and quick start.",
         ("README.md",), f"{GITHUB_REPO}#readme"),
        ("Usage Reference", "CLI flags, guest profiles, PC boot, ELF32/PE32, and AOT native builds.",
         ("docs/USAGE.md", "delivery/source/USAGE.md"), f"{GITHUB_REPO}/blob/main/docs/USAGE.md"),
        ("PIL Launcher Guide", "Graphical launcher, icons, desktop shortcut, downloads, and installer.",
         ("launcher/README.md",), f"{GITHUB_REPO}/blob/main/launcher/README.md"),
        ("Runnable Examples", "Self-contained DOS, PC boot, ELF32/PE32, CP/M, and debugger examples.",
         ("docs/EXAMPLES.md", "delivery/source/EXAMPLES.md"), f"{GITHUB_REPO}/blob/main/docs/EXAMPLES.md"),
        ("Python Extras & Tools", "Native compiler wrapper, guest env installer, and catalog downloader.",
         ("docs/PYTHON_EXTRAS.md", "delivery/source/PYTHON_EXTRAS.md"), f"{GITHUB_REPO}/blob/main/docs/PYTHON_EXTRAS.md"),
        ("Credits & Provenance", "References, licensing status, and delivery metadata.",
         ("docs/CREDITS.md", "delivery/source/CREDITS.md"), f"{GITHUB_REPO}/blob/main/docs/CREDITS.md"),
        ("Project Milestone Timeline", "Interactive HTML history with GitHub commits & checkout commands.",
         ("docs/TIMELINE.html",), f"{GITHUB_REPO}/blob/main/docs/TIMELINE.html"),
    ]
    entries = []
    for title, summary, candidates, url in specs:
        local = next((root / rel for rel in candidates if (root / rel).is_file()), None)
        entries.append({"title": title, "summary": summary, "path": local, "url": url})
    return entries


@dataclass(frozen=True)
class Card:
    name: str
    detail: str
    badge: str
    color: str
    command: tuple
    problem: str = ""
    icon: str = ""
    source: Path | None = None
    shell: str = ""
    separate_terminal: bool = False


def _load_downloader():
    tools_dir = ROOT / "tools"
    if str(tools_dir) not in sys.path:
        sys.path.insert(0, str(tools_dir))
    import download_software
    return download_software


def catalog_status(root: Path = ROOT) -> tuple[list[dict], list[dict]]:
    """Return (packages_with_status, sources) from docs/software/catalog.json without network access."""
    root = Path(root)
    cat_path = root / "docs" / "software" / "catalog.json"
    if not cat_path.is_file():
        return [], []
    dl = _load_downloader()
    catalog = dl.load_catalog(cat_path)
    downloads_dir = root / "images" / "downloads"
    disk_root = boot.resolve_disk_root(None, root=root)
    rows = []
    for item in catalog.get("packages", []):
        archive = downloads_dir / item["group"] / item["filename"]
        status = "Available"
        if item["install"] == "cpm" and dl.installed_cpm(item, disk_root):
            status = "Installed"
        elif item["install"] == "dos" and (root / "driveD" / "APPS" / item.get("folder", item["id"].upper())).is_dir():
            status = "Installed"
        elif item["install"] == "media" and (root / "images" / "software" / item["group"] / item["id"]).is_dir():
            status = "Installed"
        elif archive.is_file():
            status = "Cached"
        rows.append({**item, "status": status, "archive": archive})
    return rows, list(catalog.get("sources", []))


def library(root=ROOT):
    cards = []
    try:
        engine = str(boot.find_engine(root).resolve())
    except SystemExit:
        engine = ""

    def system(name, badge, color, path, hint, ram, *, hd=False, disk=None, icon="", devices=True):
        if not path or not path.is_file():
            cards.append(Card(name, hint, badge, color, (), "Missing media", icon))
            return
        source = boot.rel_path(root, path)
        args = [engine, "--dos-console", "--window"]
        cow = path.suffix.lower() == ".vmdk" or bool(disk and disk.suffix.lower() == ".vmdk")
        terminal = False
        if path.suffix.lower() == ".conf":
            args.extend(["--config", source])
            config = snapshots.profile(path)
            if "boot_hd" in config and str(config["boot_hd"]).lower().endswith(".vmdk"):
                cow = True
            try:
                local = settings.read_settings(path)
            except (OSError, ValueError):
                local = {}
            terminal = local.get("separate_terminal", "").lower() in ("true", "1")
            if local.get("cow", "").lower() in ("true", "1"):
                cow = False
            if "load_state" in config:
                # An explicit boot disk suppresses the profile's default resume.
                if "boot_hd" not in config:
                    cards.append(Card(name, source, badge, color, (), "No fresh boot disk", icon, path))
                    return
                args.extend(["--boot-hd", str(config["boot_hd"])])
        else:
            args.extend(["--boot-hd" if hd else "--boot", source])
            if disk:
                args.extend(["--hd-image", boot.rel_path(root, disk)])
            args.extend(["--cpu", "686", "--ram", str(ram)])
        if cow and "--cow" not in args and "--cow-persist" not in args:
            args.append("--cow-persist")
        if devices:
            args.extend(["--mouse", "--net"])
        cards.append(Card(name, source, badge, color, tuple(args),
                          "" if engine else "Build PIL first", icon, path, separate_terminal=terminal))

    dos = ("wscript.exe", "tools/PILdos.vbs") if WINDOWS else ("sh", "tools/PILdos.sh")
    cards.append(Card("DOS", "PILdos setup and command shell", "D", "#214d83", dos, icon="PILdos"))
    exe = next((p for p in boot.cpm_executable_candidates(root) if p.is_file()), None)
    disk = boot.resolve_disk_root(None, root=root)
    cards.append(Card("CP/M", "Z80 command shell", "8", "#3b5961",
                      (str(exe), "--disk", str(disk), "--backspace", "del"),
                      "" if exe else "Build pil_cpm first", "PILcpm"))

    kolibri = boot.find_image(root, "PIL_KOLIBRI_IMAGE", ["*kolibri*.img"])
    system("KolibriOS", "K", "#673353", kolibri, "Set PIL_KOLIBRI_IMAGE", 128, icon="PILkolibri")
    linux = boot.find_config(root, "PIL_LINUX_CONFIG", "linux.conf")
    hd = iso = boot_disk = None
    if not linux:
        hd = boot.find_image(root, "PIL_LINUX_HD",
                             ["tinycore*.img", "linux*.img", "tinycore*.vmdk", "linux*.vmdk", "*/*linux*.vmdk"])
        if hd and (hd.suffix.lower() == ".vmdk" or boot.has_mbr_boot_signature(hd)):
            boot_disk = hd
        else:
            iso = boot.find_image(root, "PIL_LINUX_IMAGE", ["*Core*.iso", "*core*.iso", "*linux*.iso"])
    system("Linux", "L", "#365874", linux or iso or boot_disk, "Add linux.conf or a Linux image",
           1024, hd=bool(boot_disk), disk=hd if iso else None, icon="PILlinux", devices=not linux)
    # MCC loads its kernel from a floppy and mounts the installed HD0 as root.
    mcc = root / "images" / "mcc-1.0"
    floppy, drive = mcc / "nocdboot", mcc / "hd40.img"
    missing = next((p for p in (floppy, drive) if not p.is_file()), None)
    if missing:
        cards.append(Card("MCC Linux 1.0", f"Missing {boot.rel_path(root, missing)}",
                          "M", "#38634e", (), "Missing media"))
    else:
        command = (engine, "--dos-console", "--window", "--boot", boot.rel_path(root, floppy),
                   "--hd-image", boot.rel_path(root, drive), "--rtc-year", "1994", "--fpu", "80387")
        cards.append(Card("MCC Linux 1.0", "At boot: ro root=301    Login: root",
                          "M", "#38634e", command, "" if engine else "Build PIL first", source=drive))
    react = boot.find_image(root, "PIL_REACTOS_IMAGE",
                            ["*reactos*.img", "*reactos*.vmdk", "*/*reactos*.vmdk",
                             "*reactos*dev-*.iso", "*reactos*.iso"])
    system("ReactOS", "R", "#155578", react, "Set PIL_REACTOS_IMAGE", 256,
           hd=bool(react and react.suffix.lower() != ".iso"))
    win = boot.find_config(root, "PIL_WIN95_CONFIG", "win95.conf")
    if not win:
        win = boot.find_image(root, "PIL_WIN95_IMAGE",
                              ["win95-install-ready.img", "win95-hd.img", "*win95*.img",
                               "*win95*.vmdk", "*/*95*.vmdk"])
    system("Windows 95", "95", "#51449c", win, "Add win95.conf or a Windows 95 disk", 128, hd=True)
    win98 = boot.find_config(root, "PIL_WIN98_CONFIG", "win98.conf")
    if not win98:
        win98 = boot.find_image(root, "PIL_WIN98_IMAGE",
                                ["*win98*.img", "*98*.img", "*win98*.vmdk", "*98*.vmdk", "*/*98*.vmdk"])
    system("Windows 98", "98", "#3d6b99", win98, "Add win98.conf or a Windows 98 disk", 64, hd=True)
    if WINDOWS:
        shell = "images/FD14LITE.img::COMMAND.COM"
        cards.append(Card("Retro", "Browse the DOS software catalog", "R", "#923659",
                          ("wscript.exe", "tools/PILmedia.vbs"), shell=shell))
        cards.append(Card("Disk images", "Open the DOS media browser", "A:", "#265b52",
                          (engine, "--dos-media", shell),
                          "" if engine else "Build PIL first"))
    return cards


def launch(card, stderr=None):
    if card.problem:
        raise ValueError(card.problem)
    flags = 0
    command = card.command
    if card.name == "CP/M":
        boot.validate_cpm_setup(Path(card.command[2]), ROOT)
        if WINDOWS:
            flags = subprocess.CREATE_NEW_CONSOLE
    elif card.separate_terminal:
        if WINDOWS:
            flags = subprocess.CREATE_NEW_CONSOLE
        else:
            command = ("xterm", "-e", *command)
    elif WINDOWS:
        flags = subprocess.CREATE_NO_WINDOW
    env = None
    if "--dos-console" in card.command:
        env = os.environ.copy()
        env.setdefault("PIL_PERF_LOG", "1")
    return subprocess.Popen(command, cwd=ROOT, creationflags=flags, stderr=stderr, env=env)


def set_window_icon(app, tk):
    """Use the desktop shortcut artwork for the launcher and future dialogs."""
    if WINDOWS:
        try:
            app.iconbitmap(default=str(boot.icon_path(ROOT, "PILlauncher", "ico")))
            return
        except tk.TclError:
            pass
    try:
        photo = tk.PhotoImage(master=app, file=str(boot.icon_path(ROOT, "PILlauncher")))
        app.iconphoto(True, photo)
    except tk.TclError:
        pass  # The launcher can still run without the optional artwork.


def main():
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk

    bg, panel, line = "#101114", "#17191e", "#30333c"
    white, muted, accent = "#f4f6ff", "#adb3c1", "#8596ff"
    app = tk.Tk()
    app.title("PIL Launcher")
    set_window_icon(app, tk)
    app.geometry("1040x780")
    app.minsize(720, 480)
    app.configure(bg=bg)
    app.option_add("*Font", "{Segoe UI} 10" if WINDOWS else "{DejaVu Sans} 10")
    icons = {}
    running = {}
    proxies = {}
    proxy_options = {}
    query = tk.StringVar()
    mode = tk.StringVar(value="All")
    status = tk.StringVar()

    def label(parent, text, color=white, **kw):
        return tk.Label(parent, text=text, fg=color, bg=parent["bg"], anchor="w", **kw)

    def button(parent, text, action):
        return tk.Button(parent, text=text, command=action, bg="#22252e", fg=white,
                         relief="flat", activebackground="#394272", activeforeground=white,
                         disabledforeground=muted, cursor="hand2", padx=14, pady=4,
                         highlightthickness=0, borderwidth=0)

    def append_log(widget, text):
        def _do():
            widget.configure(state="normal")
            widget.insert("end", text + "\n")
            widget.see("end")
            widget.configure(state="disabled")
        app.after(0, _do)

    def open_downloads():
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title("Downloads — Starter software catalog")
        dialog.geometry("820x620")
        dialog.transient(app)
        body = tk.Frame(dialog, bg=bg)
        body.pack(fill="both", expand=True, padx=20, pady=16)
        label(body, "Software Catalog", font=("Arial", 15, "bold")).pack(fill="x")
        label(body, "Downloads are verified by SHA-256 over HTTPS. Existing user files are never overwritten.",
              muted).pack(fill="x", pady=(2, 10))
        try:
            rows, sources = catalog_status(ROOT)
        except Exception as exc:
            label(body, f"Could not load catalog: {exc}", "#ff8b8b").pack(fill="x", pady=12)
            return

        list_frame = tk.Frame(body, bg=panel, highlightbackground=line, highlightthickness=1)
        list_frame.pack(fill="both", expand=True)
        canvas_dl = tk.Canvas(list_frame, bg=panel, highlightthickness=0)
        scroll = ttk.Scrollbar(list_frame, orient="vertical", command=canvas_dl.yview)
        inner = tk.Frame(canvas_dl, bg=panel)
        inner_slot = canvas_dl.create_window((0, 0), window=inner, anchor="nw")
        canvas_dl.configure(yscrollcommand=scroll.set)
        canvas_dl.pack(side="left", fill="both", expand=True)
        scroll.pack(side="right", fill="y")
        canvas_dl.bind("<Configure>", lambda e: canvas_dl.itemconfigure(inner_slot, width=e.width))
        inner.bind("<Configure>", lambda e: canvas_dl.configure(scrollregion=canvas_dl.bbox("all")))

        checks = {}
        for item in rows:
            var = tk.BooleanVar(dialog, value=False)
            checks[item["id"]] = (var, item)
            row = tk.Frame(inner, bg=panel)
            row.pack(fill="x", padx=12, pady=6)
            tk.Checkbutton(row, variable=var, bg=panel, activebackground=panel,
                           selectcolor=panel, fg=white, highlightthickness=0).pack(side="left", anchor="n")
            text_box = tk.Frame(row, bg=panel)
            text_box.pack(side="left", fill="x", expand=True, padx=(4, 8))
            header = f"{item['title']}  ({item['version']})  [{item['group']}]  —  {item['license']}"
            label(text_box, header, font=("Arial", 10, "bold")).pack(fill="x")
            label(text_box, item["description"], muted, wraplength=600, justify="left").pack(fill="x")
            badge_color = "#6be08c" if item["status"] == "Installed" else (accent if item["status"] == "Cached" else muted)
            label(row, item["status"], badge_color, width=10, anchor="e").pack(side="right", anchor="n")

        opts = tk.Frame(body, bg=bg)
        opts.pack(fill="x", pady=(10, 6))
        unpack_var = tk.BooleanVar(dialog, value=True)
        tk.Checkbutton(opts, text="Unpack after download", variable=unpack_var,
                       bg=bg, activebackground=bg, selectcolor=panel, fg=white,
                       highlightthickness=0).pack(side="left")

        log_box = tk.Text(body, height=7, bg=panel, fg=white, relief="flat",
                          highlightthickness=1, highlightbackground=line, state="disabled")
        log_box.pack(fill="x", pady=(4, 8))

        if sources:
            src_text = "Discovery links: " + "  ·  ".join(s["title"] for s in sources[:4])
            label(body, src_text, muted, wraplength=760, justify="left").pack(fill="x", pady=(0, 6))

        def select_starter():
            for pid, (var, _) in checks.items():
                var.set(pid in STARTER_PACK)

        def run_downloads():
            selected = [item for var, item in checks.values() if var.get()]
            if not selected:
                messagebox.showinfo("Downloads", "Select at least one package.", parent=dialog)
                return
            dl_btn.configure(state="disabled")
            do_unpack = unpack_var.get()

            def worker():
                try:
                    dl = _load_downloader()
                    for item in selected:
                        append_log(log_box, f"==> {item['title']} ({item['id']})")
                        dest_dir = ROOT / "images" / "downloads" / item["group"]
                        archive = dl.fetch(item, dest_dir)
                        append_log(log_box, f"  verified: {archive.name}")
                        if do_unpack:
                            if item["install"] == "cpm":
                                cpm_root = boot.resolve_disk_root(None, root=ROOT)
                                target = cpm_root / "A" / "0"
                                dl.unpack(archive, target, disk=cpm_root)
                                append_log(log_box, f"  unpacked CP/M tools into {target}")
                            elif item["install"] == "dos":
                                target = ROOT / "driveD" / "APPS" / item.get("folder", item["id"].upper())
                                dl.unpack(archive, target)
                                append_log(log_box, f"  unpacked DOS app into {target}")
                            else:
                                target = ROOT / "images" / "software" / item["group"] / item["id"]
                                dl.unpack(archive, target)
                                append_log(log_box, f"  unpacked media into {target}")
                    append_log(log_box, "Done.")
                except Exception as exc:
                    append_log(log_box, f"ERROR: {exc}")
                finally:
                    app.after(0, lambda: (dl_btn.configure(state="normal"), refresh()))

            threading.Thread(target=worker, daemon=True).start()

        actions = tk.Frame(body, bg=bg)
        actions.pack(fill="x")
        button(actions, "Select Starter Pack", select_starter).pack(side="left")
        dl_btn = button(actions, "Download Selected", run_downloads)
        dl_btn.pack(side="right")
        button(actions, "Close", dialog.destroy).pack(side="right", padx=8)

    def open_setup():
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title("Setup / Install — PIL prerequisites, updater & builder")
        dialog.geometry("760x600")
        dialog.transient(app)
        body = tk.Frame(dialog, bg=bg)
        body.pack(fill="both", expand=True, padx=20, pady=16)
        label(body, "Setup & Installer", font=("Arial", 15, "bold")).pack(fill="x")
        label(body, "Checks local tools, downloads or updates PIL (main), builds binaries, and creates the desktop shortcut.",
              muted, wraplength=700, justify="left").pack(fill="x", pady=(2, 10))

        status_frame = tk.Frame(body, bg=panel, highlightbackground=line, highlightthickness=1)
        status_frame.pack(fill="x", pady=(0, 10))

        log_box = tk.Text(body, height=10, bg=panel, fg=white, relief="flat",
                          highlightthickness=1, highlightbackground=line, state="disabled")
        log_box.pack(fill="both", expand=True, pady=(4, 10))

        opt_row = tk.Frame(body, bg=bg)
        opt_row.pack(fill="x", pady=(0, 8))
        inc_python = tk.BooleanVar(dialog, value=False)
        build_cpm_var = tk.BooleanVar(dialog, value=False)
        tk.Checkbutton(opt_row, text="Include Python/Tk in prerequisite install", variable=inc_python,
                       bg=bg, activebackground=bg, selectcolor=panel, fg=white,
                       highlightthickness=0).pack(side="left", padx=(0, 16))
        tk.Checkbutton(opt_row, text="Also build CP/M shell (pil_cpm)", variable=build_cpm_var,
                       bg=bg, activebackground=bg, selectcolor=panel, fg=white,
                       highlightthickness=0).pack(side="left")

        current_env = {}

        def recheck():
            nonlocal current_env
            current_env = installer.detect_environment(ROOT)
            for w in status_frame.winfo_children():
                w.destroy()
            for row_idx, item in enumerate(current_env.values()):
                mark = "OK" if item.available else "MISSING"
                color = "#6be08c" if item.available else "#ffae6b"
                label(status_frame, mark, color, width=9, font=("Arial", 9, "bold")).grid(
                    row=row_idx, column=0, sticky="w", padx=(10, 4), pady=2)
                label(status_frame, item.name, white, width=18).grid(row=row_idx, column=1, sticky="w", pady=2)
                label(status_frame, item.detail, muted).grid(row=row_idx, column=2, sticky="w", padx=(4, 10), pady=2)

        def run_bg(title, fn):
            for b in action_buttons:
                b.configure(state="disabled")
            append_log(log_box, f"==> {title}")

            def worker():
                try:
                    result = fn(lambda msg: append_log(log_box, msg))
                    if result:
                        append_log(log_box, str(result))
                except Exception as exc:
                    append_log(log_box, f"ERROR: {exc}")
                finally:
                    app.after(0, lambda: (
                        [b.configure(state="normal") for b in action_buttons],
                        recheck(),
                        refresh(),
                    ))

            threading.Thread(target=worker, daemon=True).start()

        def install_deps():
            steps = installer.prerequisite_install_plan(
                current_env or installer.detect_environment(ROOT),
                include_rust=True,
                include_python=inc_python.get(),
                include_build_tools=True,
            )
            if not steps:
                messagebox.showinfo("Prerequisites", "All selected prerequisites are already installed.", parent=dialog)
                return
            summary = "\n\n".join(f"{s.name}:\n  {' '.join(s.command)}" for s in steps)
            if not messagebox.askyesno(
                "Confirm prerequisite installation",
                f"Run these commands now?\n\n{summary}",
                default="no", parent=dialog,
            ):
                return

            def task(log):
                for s in steps:
                    rc = installer._run_stream(list(s.command), None, log)
                    if rc != 0:
                        raise RuntimeError(f"{s.name} failed with exit code {rc}")
                return "Prerequisite installation finished. Re-check or restart the launcher if PATH changed."

            run_bg("Installing missing prerequisites", task)

        def update_pil():
            dest = filedialog.askdirectory(parent=dialog, initialdir=ROOT, title="Destination folder for PIL (main)")
            if not dest:
                return
            run_bg(f"Updating PIL (main) in {dest}", lambda log: installer.update_pil_main(Path(dest), branch="main", log=log))

        def do_build():
            run_bg("Building PIL", lambda log: installer.build_pil(ROOT, release=True, build_cpm=build_cpm_var.get(), log=log))

        def make_shortcut():
            try:
                msg = shortcut.create_shortcut(ROOT)
                append_log(log_box, msg)
                messagebox.showinfo("Desktop Shortcut", msg, parent=dialog)
            except Exception as exc:
                append_log(log_box, f"ERROR: {exc}")
                messagebox.showerror("Desktop Shortcut", str(exc), parent=dialog)

        btn_row1 = tk.Frame(body, bg=bg)
        btn_row1.pack(fill="x", pady=(0, 6))
        btn_deps = button(btn_row1, "Install Missing Prerequisites…", install_deps)
        btn_deps.pack(side="left", padx=(0, 6))
        btn_upd = button(btn_row1, "Download / Update PIL (main)…", update_pil)
        btn_upd.pack(side="left", padx=(0, 6))
        btn_build = button(btn_row1, "Build PIL", do_build)
        btn_build.pack(side="left")

        btn_row2 = tk.Frame(body, bg=bg)
        btn_row2.pack(fill="x")
        button(btn_row2, "Re-check", recheck).pack(side="left", padx=(0, 6))
        button(btn_row2, "Create Desktop Shortcut", make_shortcut).pack(side="left")
        button(btn_row2, "Close", dialog.destroy).pack(side="right")

        action_buttons = [btn_deps, btn_upd, btn_build]
        recheck()

    def open_docs():
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title("Docs / Features — PIL documentation")
        dialog.geometry("860x640")
        dialog.transient(app)
        body = tk.Frame(dialog, bg=bg)
        body.pack(fill="both", expand=True, padx=20, pady=16)
        label(body, "Usage & Features Documentation", font=("Arial", 15, "bold")).pack(fill="x")
        label(body, "Read documentation locally or open the latest version on GitHub.", muted).pack(
            fill="x", pady=(2, 10))

        entries = documentation_links(ROOT)
        picker_row = tk.Frame(body, bg=bg)
        picker_row.pack(fill="x", pady=(0, 8))
        picker = ttk.Combobox(picker_row, state="readonly", values=[e["title"] for e in entries], width=36)
        picker.pack(side="left")
        summary_var = tk.StringVar()
        label(picker_row, "", muted, textvariable=summary_var).pack(side="left", padx=(12, 0), fill="x", expand=True)

        text_frame = tk.Frame(body, bg=panel, highlightbackground=line, highlightthickness=1)
        text_frame.pack(fill="both", expand=True, pady=(0, 10))
        viewer = tk.Text(text_frame, bg=panel, fg=white, relief="flat", wrap="word",
                         padx=12, pady=10, state="disabled",
                         font=("Consolas", 10) if WINDOWS else ("DejaVu Sans Mono", 10))
        scroll = ttk.Scrollbar(text_frame, orient="vertical", command=viewer.yview)
        viewer.configure(yscrollcommand=scroll.set)
        viewer.pack(side="left", fill="both", expand=True)
        scroll.pack(side="right", fill="y")

        selected = {"entry": entries[0]}

        def show_doc(*_):
            idx = max(0, picker.current())
            entry = entries[idx]
            selected["entry"] = entry
            summary_var.set(entry["summary"])
            local_path = entry["path"]
            if local_path is not None and local_path.is_file():
                if local_path.suffix.lower() in (".html", ".htm"):
                    rel = local_path.relative_to(ROOT).as_posix() if local_path.is_relative_to(ROOT) else local_path.name
                    content = (
                        f"{entry['title']}\n"
                        f"{'=' * len(entry['title'])}\n\n"
                        f"{entry['summary']}\n\n"
                        f"Local file: {rel}\n\n"
                        "Click 'Open Local File' to view this interactive HTML page in your web browser,\n"
                        "or click 'Open on GitHub' to browse it online."
                    )
                else:
                    try:
                        content = local_path.read_text(encoding="utf-8", errors="replace")
                    except OSError as exc:
                        content = f"Could not read {local_path}: {exc}\n\nUse 'Open on GitHub' to view online."
                open_local_btn.configure(state="normal")
            else:
                content = f"This document is not present locally.\n\nClick 'Open on GitHub' to view:\n{entry['url']}"
                open_local_btn.configure(state="disabled")
            viewer.configure(state="normal")
            viewer.delete("1.0", "end")
            viewer.insert("1.0", content)
            viewer.configure(state="disabled")

        def open_github():
            webbrowser.open(selected["entry"]["url"])

        def open_local():
            path = selected["entry"]["path"]
            if not path or not path.is_file():
                return
            try:
                if path.suffix.lower() in (".html", ".htm"):
                    webbrowser.open(path.resolve().as_uri())
                elif WINDOWS:
                    os.startfile(str(path))
                elif sys.platform == "darwin":
                    subprocess.Popen(["open", str(path)])
                else:
                    subprocess.Popen(["xdg-open", str(path)])
            except OSError as exc:
                messagebox.showerror("Open document", str(exc), parent=dialog)

        actions = tk.Frame(body, bg=bg)
        actions.pack(fill="x")
        button(actions, "Open on GitHub", open_github).pack(side="left", padx=(0, 6))
        open_local_btn = button(actions, "Open Local File", open_local)
        open_local_btn.pack(side="left")
        button(actions, "Close", dialog.destroy).pack(side="right")

        picker.bind("<<ComboboxSelected>>", show_doc)
        picker.current(0)
        show_doc()

    def performance_graphs():
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title("Performance graphs")
        dialog.transient(app)
        body = tk.Frame(dialog, bg=bg)
        body.pack(fill="both", expand=True, padx=20, pady=18)
        label(body, "Performance report", font=("Arial", 13, "bold")).pack(anchor="w")
        logs = performance_logs()
        choices = [time.strftime("%Y-%m-%d  %H:%M:%S", time.localtime(ns / 1e9))
                   + "    " + p.name for ns, p in logs]
        picker = ttk.Combobox(body, state="readonly", width=63, values=choices)
        picker.pack(fill="x", pady=(10, 6))
        if logs:
            picker.current(0)
        else:
            picker.set("No reports yet. Start or resume a guest first.")
        label(body, "Fresh start and Resume log automatically. The newest report appears first.",
              muted).pack(anchor="w")
        label(body, "Open again to include new samples from a running guest.", muted).pack(anchor="w")
        actions = tk.Frame(body, bg=bg)
        actions.pack(fill="x", pady=(16, 0))

        def show(path):
            try:
                open_performance_graph(path)
            except Exception as exc:
                messagebox.showerror("Performance graph", str(exc), parent=dialog)

        def browse():
            path = filedialog.askopenfilename(parent=dialog, initialdir=ROOT,
                                               title="Open performance report",
                                               filetypes=[("Performance CSV", "*.csv")])
            if path:
                show(Path(path))

        button(actions, "Browse…", browse).pack(side="left")
        view = button(actions, "Open graph", lambda: show(logs[picker.current()][1]))
        view.pack(side="right")
        if not logs:
            view.configure(state="disabled", cursor="")

    bar = tk.Frame(app, bg=bg)
    bar.pack(fill="x", padx=28, pady=20)
    label(bar, "PIL", accent, font=("Arial", 19, "bold")).pack(side="left")
    label(bar, "  LAUNCHER", font=("Arial", 12, "bold")).pack(side="left", padx=(0, 24))
    label(bar, "Search   Ctrl+K", muted).pack(side="left", padx=8)
    search = tk.Entry(bar, textvariable=query, bg=panel, fg=white, insertbackground=white,
                      relief="flat", highlightthickness=1, highlightbackground=line,
                      highlightcolor=accent)
    search.pack(side="left", fill="x", expand=True, ipady=6)
    button(bar, "Refresh", lambda: refresh()).pack(side="right", padx=(8, 0))
    button(bar, "Setup / Install…", open_setup).pack(side="right", padx=(8, 0))
    button(bar, "Downloads…", open_downloads).pack(side="right", padx=(8, 0))
    button(bar, "Docs / Features…", open_docs).pack(side="right", padx=(12, 0))
    tabs = tk.Frame(app, bg=bg)
    tabs.pack(fill="x", padx=28, pady=(0, 12))
    filters = {}
    button(tabs, "Snapshots", lambda: choose(states)).pack(side="right")
    button(tabs, "Performance graphs…", performance_graphs).pack(side="right", padx=(0, 6))
    for key in ("All", "Ready", "Running"):
        filters[key] = button(tabs, key, lambda k=key: mode.set(k))
        filters[key].pack(side="left", padx=(0, 2))
    label(app, "", muted, textvariable=status).pack(side="bottom", fill="x", padx=28, pady=9)
    canvas = tk.Canvas(app, bg=bg, highlightthickness=0, yscrollincrement=32)
    canvas.pack(fill="both", expand=True, padx=20)
    grid = tk.Frame(canvas, bg=bg)
    slot = canvas.create_window(0, 0, window=grid, anchor="nw")
    canvas.bind("<Configure>", lambda e: canvas.itemconfigure(slot, width=e.width))
    grid.bind("<Configure>", lambda e: canvas.configure(scrollregion=canvas.bbox("all")))
    grid.columnconfigure((0, 1), weight=1, uniform="cards")
    app.bind("<MouseWheel>", lambda e: canvas.yview_scroll(-2 if e.delta > 0 else 2, "units"))
    app.bind("<Control-k>", lambda e: (search.focus_set(), search.selection_range(0, "end")))
    app.bind("<Escape>", lambda e: query.set(""))
    app.bind("<F5>", lambda e: refresh())

    def choose(choices):
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title("Resume snapshot")
        dialog.transient(app)
        dialog.grab_set()
        dialog.resizable(False, False)
        body = tk.Frame(dialog, bg=bg)
        body.pack(padx=22, pady=20)
        label(body, "Saved machines", font=("Arial", 15, "bold")).pack(fill="x", pady=(0, 12))
        picker = ttk.Combobox(body, state="readonly", width=72)
        picker.pack(fill="x")
        rows = tk.Frame(body, bg=bg)
        rows.pack(fill="x", pady=12)
        choices = list(choices)
        paths = {}
        selected = None
        owner = None

        def reconnect(disk):
            select = filedialog.askdirectory if disk.kind == 1 else filedialog.askopenfilename
            value = select(parent=dialog, initialdir=selected.path.parent,
                           title="Choose original media for " + snapshots.SLOTS[disk.slot])
            if value:
                try:
                    snapshots.remember(selected, disk, Path(value))
                    show()
                except (OSError, sqlite3.Error) as exc:
                    messagebox.showerror("Disk assignment", str(exc), parent=dialog)

        def show(*_):
            nonlocal selected, paths, owner
            for widget in rows.winfo_children():
                widget.destroy()
            resume.configure(state="disabled")
            remove_btn.configure(state="disabled")
            if picker.current() < 0:
                label(rows, "No snapshots found. Browse for a trusted .pilstate file.", muted).pack()
                return
            selected = choices[picker.current()]
            remove_btn.configure(state="normal")
            owner = next((c for c in cards if c.source and snapshots.matches(selected, c.source)), None)
            try:
                paths = snapshots.assignments(selected, ROOT, owner.source if owner else None)
            except (OSError, sqlite3.Error, ValueError) as exc:
                messagebox.showerror("Disk assignments", str(exc), parent=dialog)
                return
            network = "Network enabled" if selected.network else "Offline"
            name = owner.name if owner else selected.path.name
            label(rows, f"{name}    /    {selected.ram >> 20} MiB    /    {network}", accent).pack(fill="x")
            saved = snapshots.format_saved_time(selected.mtime)
            if saved:
                label(rows, f"Saved: {saved}", muted).pack(fill="x", pady=(2, 0))
            thumb = snapshots.thumbnail_path(selected.path)
            if thumb is not None:
                try:
                    preview = tk.PhotoImage(file=str(thumb))
                    factor = max(1, (max(preview.width(), preview.height()) + 239) // 240)
                    if factor > 1:
                        preview = preview.subsample(factor)
                    thumb_label = tk.Label(rows, image=preview, bg=panel,
                                           highlightbackground=line, highlightthickness=1)
                    thumb_label.image = preview
                    thumb_label.pack(pady=(8, 4))
                except tk.TclError:
                    pass
            for disk in selected.disks:
                row = tk.Frame(rows, bg=panel)
                row.pack(fill="x", pady=(8, 0))
                label(row, snapshots.SLOTS[disk.slot], width=10).pack(side="left", padx=6)
                if disk.flag:
                    button(row, "Change", lambda d=disk: reconnect(d)).pack(side="right")
                path = paths.get(disk.slot)
                text = "Embedded" if disk.kind == 2 else "Missing — " + (disk.name or "select original media")
                if path:
                    text = boot.rel_path(ROOT, path)
                label(row, text, muted, wraplength=320, justify="left").pack(side="left", pady=7)
            if all(paths.values()):
                resume.configure(state="normal")

        def select(index):
            picker.configure(values=[snapshots.picker_label(s, boot.rel_path(ROOT, s.path)) for s in choices])
            if choices:
                picker.current(index)
            show()

        def browse():
            path = filedialog.askopenfilename(parent=dialog, initialdir=ROOT / "images",
                                               filetypes=[("PIL snapshot", "*.pilstate")])
            if path:
                try:
                    choices.append(snapshots.read(Path(path)))
                    select(len(choices) - 1)
                except (OSError, ValueError) as exc:
                    messagebox.showerror("Snapshot", str(exc), parent=dialog)

        def restore():
            try:
                args = snapshots.command(boot.find_engine(ROOT), selected, paths, force=force_var.get())
                name = owner.name if owner else selected.path.name
                dialog.destroy()
                start(Card(name, "", "", "", args, separate_terminal=terminal_var.get()))
            except (OSError, ValueError, SystemExit) as exc:
                messagebox.showerror("Resume", str(exc), parent=dialog)

        def remove_selected():
            if selected is None:
                return
            idx = picker.current()
            if not messagebox.askyesno(
                "Remove snapshot",
                f"Delete snapshot '{selected.path.name}' (and its thumbnail, if any)?\n\n"
                "This cannot be undone.",
                default="no",
                parent=dialog,
            ):
                return
            try:
                snapshots.remove_snapshot(selected.path)
            except (OSError, sqlite3.Error, ValueError) as exc:
                messagebox.showerror("Remove snapshot", str(exc), parent=dialog)
                return
            choices.pop(idx)
            refresh()
            select(min(idx, len(choices) - 1) if choices else 0)

        terminal_var = tk.BooleanVar(dialog, value=False)
        tk.Checkbutton(body, text="Separate terminal", variable=terminal_var, bg=bg, activebackground=bg,
                       selectcolor=panel, fg=white, highlightthickness=0).pack(anchor="w")
        force_var = tk.BooleanVar(dialog, value=False)
        tk.Checkbutton(body, text="Ignore disk fingerprint mismatch (--force-load-state)",
                       variable=force_var, bg=bg, activebackground=bg, selectcolor=panel,
                       fg=muted, highlightthickness=0).pack(anchor="w", pady=(0, 8))
        label(body, "Only resume trusted snapshots. Disks use copy-on-write.\nSave another snapshot to keep changes.",
              muted, justify="left").pack(fill="x", pady=(0, 12))
        button(body, "Browse…", browse).pack(side="left")
        remove_btn = button(body, "Remove…", remove_selected)
        remove_btn.pack(side="left", padx=(8, 0))
        resume = button(body, "Resume", restore)
        resume.pack(side="right")
        button(body, "Cancel", dialog.destroy).pack(side="right", padx=8)
        picker.bind("<<ComboboxSelected>>", show)
        select(0)

    def configure(card):
        try:
            initial = settings.defaults(card, ROOT)
            if card.source and any(entry[2].name == card.name for entry in running.values()):
                initial.update(disk_mode=settings.DISK_MODE_AUTO, cow_session="", separate_terminal=True)
            if "proxy" in initial:
                initial.update(proxy_options)
        except (OSError, ValueError) as exc:
            messagebox.showerror(card.name, str(exc), parent=app)
            return
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title(f"{card.name} — Launch settings")
        dialog.transient(app)
        dialog.grab_set()
        dialog.bind("<Escape>", lambda e: dialog.destroy())
        body = tk.Frame(dialog, bg=bg)
        body.pack(fill="both", expand=True, padx=20, pady=18)
        label(body, card.name, font=("Arial", 15, "bold")).pack(anchor="w")
        label(body, "These settings apply to this launch only. Disk writes can persist.", muted).pack(
            anchor="w", pady=(4, 14))
        tabs = ttk.Notebook(body)
        tabs.pack(fill="both", expand=True)
        pages = {}
        variables = {}

        def browse(key, folder):
            pick = filedialog.askdirectory if folder else filedialog.askopenfilename
            value = pick(parent=dialog, initialdir=ROOT if folder else ROOT / "images")
            if value:
                # Keep the inner DOS path when swapping a shell image.
                suffix = variables[key].get().partition("::")[2]
                if suffix and Path(value).suffix.lower() in (".img", ".ima"):
                    value += "::" + suffix
                variables[key].set(value)

        for key, title, kind in settings.fields(card.name):
            group = "Drives and media" if kind in ("file", "folder", "drive", "program") or key in (
                "mode", "args", "cow") else "Hardware"
            if key in ("disk_mode", "cow_session", "separate_terminal"):
                group = "Sessions"
            if key.startswith("proxy"):
                group = "Browser proxy"
            if group not in pages:
                page = tk.Frame(tabs, bg=panel, padx=14, pady=12)
                page.columnconfigure(1, weight=1)
                tabs.add(page, text=group)
                pages[group] = page
            page = pages[group]
            row = page.grid_size()[1]
            label(page, title, muted).grid(row=row, column=0, sticky="w", padx=(0, 14), pady=7)
            cls = tk.BooleanVar if kind == "bool" else tk.StringVar
            var = variables[key] = cls(dialog, value=initial.get(key, ""))
            if kind == "bool":
                control = tk.Checkbutton(page, variable=var, bg=panel, activebackground=panel,
                                         selectcolor=panel, fg=white, highlightthickness=0, anchor="w")
            elif isinstance(kind, tuple):
                control = ttk.Combobox(page, values=kind, textvariable=var, state="readonly")
            else:
                control = ttk.Entry(page, textvariable=var, width=38)
            control.grid(row=row, column=1, sticky="ew", pady=5)
            if key == "cow_session":
                session_entry = control
            if kind in ("file", "program", "drive"):
                button(page, "File…", lambda k=key: browse(k, False)).grid(row=row, column=2, padx=4)
            if kind in ("folder", "drive"):
                button(page, "Folder…", lambda k=key: browse(k, True)).grid(row=row, column=3, padx=4)

        if "Sessions" in pages:
            page = pages["Sessions"]
            tabs.select(page)
            help_text = tk.StringVar()

            def explain(*_):
                mode = variables["disk_mode"].get()
                session_entry.configure(state="normal" if mode in settings.NAMED_MODES else "disabled")
                help_text.set({
                    settings.DISK_MODE_AUTO: "Start from the default .pilcow if present. After shutdown, update the default, keep a separate copy or discard it.",
                    settings.DISK_MODE_NORMAL: "Direct writes lock the disk. Use copy-on-write in every session to share it.",
                    settings.DISK_MODE_COW: "Each window starts from the base image. Changes disappear on exit.",
                    settings.DISK_MODE_PERSIST: "Use the default .pilcow journal. Only one window can write to it.",
                    settings.DISK_MODE_PRIVATE: "New names start from the base image. Reuse a name to keep its changes.",
                    settings.DISK_MODE_COPY: "A new name copies the default .pilcow once. Close its writer before copying. Existing names reopen their own changes.",
                }[mode])

            label(page, "", muted, textvariable=help_text, wraplength=410, justify="left").grid(
                row=page.grid_size()[1], column=0, columnspan=3, sticky="w", pady=12)
            label(page, "Use a different name per running guest. Named sessions discard shared folder edits.",
                  muted, wraplength=410, justify="left").grid(
                row=page.grid_size()[1], column=0, columnspan=3, sticky="w")
            variables["disk_mode"].trace_add("write", explain)
            explain()
        if "Browser proxy" in pages:
            page = pages["Browser proxy"]
            label(page, "Enable Networking under Hardware. Start PILBROW.EXE in Windows 95\n"
                  "with the address shown in the proxy console. Close that console to stop it.",
                  muted, justify="left").grid(row=page.grid_size()[1], column=0, columnspan=3, sticky="w", pady=12)

        def reset():
            for key, var in variables.items():
                var.set(initial.get(key, ""))

        def run():
            try:
                values = {**initial, **{k: var.get() for k, var in variables.items()}}
                args, text = settings.command(card, values, ROOT)
                spec = settings.proxy_command(values, ROOT)
                process = settings.start_proxy(spec, proxies) if spec else None
            except (OSError, ValueError, SystemExit) as exc:
                messagebox.showerror("Launch settings", str(exc), parent=dialog)
                return
            if spec:
                proxy_options.update({k: values[k] for k, _, _ in settings.PROXY_FIELDS if k != "proxy"})

            def finish():
                submit.configure(state="normal", text="Start")
                if start(replace(card, command=args, problem="", separate_terminal=values.get("separate_terminal", False)),
                         text, automatic=values.get("disk_mode") == settings.DISK_MODE_AUTO):
                    dialog.destroy()

            def wait_for_proxy():
                if process.poll() is not None:
                    error = f"Browser proxy exited with code {process.returncode} before boot."
                elif settings.listening(spec[1]):
                    finish()
                    return
                elif time.monotonic() < deadline:
                    dialog.after(200, wait_for_proxy)
                    return
                else:
                    error = f"Proxy is not listening on local port {spec[1]} after 15 seconds."
                submit.configure(state="normal", text="Start")
                messagebox.showerror("Browser proxy", error, parent=dialog)

            if process is None:
                finish()
            else:
                deadline = time.monotonic() + 15
                submit.configure(state="disabled", text="Starting proxy…")
                dialog.after(400, wait_for_proxy)

        actions = tk.Frame(body, bg=bg)
        actions.pack(fill="x", pady=(16, 0))
        button(actions, "Reset", reset).pack(side="left")
        submit = button(actions, "Start", run)
        submit.pack(side="right")
        button(actions, "Cancel", dialog.destroy).pack(side="right", padx=8)

    def start(card, profile="", extra_temps=(), *, automatic=True):
        log = None
        temps = list(extra_temps)
        try:
            if profile:
                temp = tempfile.TemporaryDirectory(prefix="pil-launch-")
                path = Path(temp.name) / "session.conf"
                path.write_text(profile, encoding="utf-8")
                card = replace(card, command=card.command + ("--config", str(path)))
                temps.append(temp)
            disks = ()
            if automatic and "--dos-console" in card.command:
                args, disks = settings.automatic_session(card.command, ROOT)
                card = replace(card, command=args)
            if (profile or disks or "--load-state" in card.command) and not card.separate_terminal:
                log = tempfile.TemporaryFile()
            process = launch(card, log)
            running[process.pid] = process, log, card, temps, disks
        except (OSError, SystemExit, ValueError) as exc:
            for t in temps:
                t.cleanup()
            if log:
                log.close()
            messagebox.showerror(card.name, str(exc), parent=app)
            return False
        draw()
        return True

    def resume_failed_dialog(name, detail, card):
        opts = snapshots.classify_resume_failure(card.command, detail)
        snap_path = snapshots.snapshot_path_from_command(card.command)
        dialog = tk.Toplevel(app, bg=bg)
        dialog.title(f"{name} — Snapshot failed to load")
        dialog.transient(app)
        dialog.grab_set()
        dialog.resizable(False, False)
        body = tk.Frame(dialog, bg=bg)
        body.pack(padx=22, pady=20)
        label(body, "Could not resume snapshot", font=("Arial", 14, "bold")).pack(fill="x", pady=(0, 10))
        box = tk.Frame(body, bg=panel, highlightbackground=line, highlightthickness=1)
        box.pack(fill="x", pady=(0, 10))
        label(box, detail or "Snapshot process exited with an error.", muted,
              wraplength=520, justify="left").pack(anchor="w", padx=12, pady=10)
        hints = []
        if opts["can_force"]:
            hints.append("retry once with the changed disk in copy-on-write mode")
        if opts["can_drop_folder"]:
            hints.append("start without the shared folder (uses a temporary empty D: drive)")
        if opts["can_drop_cdrom"]:
            hints.append("start without the CD-ROM image")
        if opts["can_remove_snapshot"]:
            hints.append("remove the broken snapshot image")
        if hints:
            suggestion = "You can " + ", or ".join(hints) + "."
        else:
            suggestion = "Check the disk media and try again, or start fresh from the launcher."
        label(body, suggestion, accent, wraplength=540, justify="left").pack(fill="x", pady=(0, 14))

        def retry_force():
            dialog.destroy()
            start(replace(card, command=card.command + ("--force-load-state",)))

        def start_without_folder():
            empty_dir = tempfile.TemporaryDirectory(prefix="pil-empty-folder-")
            cmd = snapshots.command_without_folder_drive(card.command, Path(empty_dir.name))
            dialog.destroy()
            if cmd is None or not start(replace(card, command=cmd), extra_temps=(empty_dir,)):
                empty_dir.cleanup()

        def start_without_cdrom():
            cmd = snapshots.command_without_cdrom(card.command)
            dialog.destroy()
            if cmd is not None:
                start(replace(card, command=cmd))

        def remove_broken():
            if snap_path is None:
                return
            if not messagebox.askyesno(
                "Remove snapshot",
                f"Delete snapshot '{snap_path.name}' (and its thumbnail, if any)?\n\n"
                "This cannot be undone.",
                default="no",
                parent=dialog,
            ):
                return
            try:
                snapshots.remove_snapshot(snap_path)
            except (OSError, sqlite3.Error, ValueError) as exc:
                messagebox.showerror("Remove snapshot", str(exc), parent=dialog)
                return
            dialog.destroy()
            refresh()

        actions = tk.Frame(body, bg=bg)
        actions.pack(fill="x")
        if opts["can_remove_snapshot"] and snap_path is not None:
            button(actions, "Remove snapshot…", remove_broken).pack(side="left")
        button(actions, "Close", dialog.destroy).pack(side="right")
        if opts["can_force"]:
            button(actions, "Retry with changed disk", retry_force).pack(side="right", padx=(0, 8))
        if opts["can_drop_folder"]:
            button(actions, "Start without shared folder", start_without_folder).pack(side="right", padx=(0, 8))
        if opts["can_drop_cdrom"]:
            button(actions, "Start without CD-ROM", start_without_cdrom).pack(side="right", padx=(0, 8))

    def finish_disk(name, disk):
        if not disk.private.is_file():
            return
        try:
            choice = messagebox.askyesnocancel(
                name + " — Keep session changes?",
                f"Update the default for {disk.image.name}?\n\n"
                "Yes — Use these changes for future launches. Back up the previous .pilcow.\n"
                "No — Discard this session's changes.\n"
                "Cancel — Keep the private copy without updating the default.\n\n"
                f"Session name: {disk.private.stem.removeprefix('session-')}\n"
                "The original disk image stays unchanged.", parent=app)
            if choice is True:
                backup = disk.promote()
                messagebox.showinfo(name, f"Updated {disk.default}" +
                                    (f"\nPrevious journal: {backup}" if backup else ""), parent=app)
            elif choice is False:
                disk.private.unlink()
        except (OSError, ValueError) as exc:
            messagebox.showerror(name, f"{exc}\nSession journal: {disk.private}", parent=app)

    def poll():
        for pid, (process, log, card, temps, disks) in list(running.items()):
            code = process.poll()
            if code is not None:
                del running[pid]
                name = f"{card.name} (PID {pid})"
                for t in temps:
                    t.cleanup()
                refresh()
                detail = ""
                if log:
                    log.seek(max(0, log.seek(0, 2) - 1800))
                    detail = log.read().decode("utf-8", "replace").strip()
                    log.close()
                if code and snapshots.is_load_failure(card.command, detail):
                    resume_failed_dialog(card.name, detail, card)
                elif code:
                    kept = "".join(f"\nPrivate journal: {d.private}" for d in disks if d.private.exists())
                    messagebox.showerror(name, (detail or f"Exited with code {code}. Check the media and configuration.") + kept, parent=app)
                else:
                    for disk in disks:
                        finish_disk(name, disk)
        app.after(800, poll)

    def draw(*_):
        for widget in grid.winfo_children():
            widget.destroy()
        for key, tab in filters.items():
            tab.configure(bg="#343e70" if key == mode.get() else panel)
        shown = 0
        for card in cards:
            count = sum(entry[2].name == card.name for entry in running.values())
            busy = count > 0
            if mode.get() == "Running" and not busy:
                continue
            if mode.get() == "Ready" and (card.problem or (busy and not card.source)):
                continue
            if query.get().strip().casefold() not in (card.name + " " + card.detail).casefold():
                continue
            box = tk.Frame(grid, bg=panel, highlightbackground=line, highlightthickness=1)
            box.grid(row=shown // 2, column=shown % 2, sticky="ew", padx=8, pady=7)
            shown += 1
            top = tk.Frame(box, bg=panel, height=64)
            top.pack(fill="x", padx=16, pady=14)
            top.pack_propagate(False)
            badge = tk.Label(top, text=card.badge, bg=card.color, fg=white, font=("Arial", 18, "bold"))
            badge.place(width=64, height=64)
            if card.icon:
                if card.icon not in icons:
                    try:
                        photo = tk.PhotoImage(file=str(boot.icon_path(ROOT, card.icon, "png")))
                        icons[card.icon] = photo.subsample((max(photo.width(), photo.height()) + 63) // 64)
                    except tk.TclError:
                        icons[card.icon] = None
                if icons[card.icon]:
                    badge.configure(image=icons[card.icon], bg=panel)
            elif card.source:
                matching = sorted(
                    (s for s in states if snapshots.matches(s, card.source)),
                    key=lambda s: s.path.stat().st_mtime_ns if s.path.exists() else 0,
                    reverse=True,
                )
                thumb = next(
                    (t for s in matching if (t := snapshots.thumbnail_path(s.path)) is not None),
                    None,
                )
                if thumb is not None:
                    cache_key = (str(thumb), thumb.stat().st_mtime_ns)
                    if cache_key not in icons:
                        try:
                            photo = tk.PhotoImage(file=str(thumb))
                            factor = max(1, (max(photo.width(), photo.height()) + 63) // 64)
                            icons[cache_key] = photo.subsample(factor) if factor > 1 else photo
                        except tk.TclError:
                            icons[cache_key] = None
                    if icons[cache_key]:
                        badge.configure(image=icons[cache_key], bg=panel)
            label(top, f"{card.name}   ({count} running)" if busy else card.name,
                  font=("Arial", 13, "bold")).place(x=78, y=4)
            detail = card.detail
            if busy and card.source:
                detail = "   ".join(
                    f"PID {pid}" + (f" · {disks[0].private.stem.removeprefix('session-')}" if disks else "")
                    for pid, (_, _, active, _, disks) in running.items() if active.name == card.name)
            label(top, detail, muted).place(x=78, y=35)
            actions = tk.Frame(box, bg=panel)
            actions.pack(fill="x", padx=16, pady=(0, 14))
            edit = button(actions, "Settings…", lambda c=card: configure(c))
            edit.pack(side="right", padx=(6, 0))
            if busy and not card.source:
                edit.configure(state="disabled", cursor="")
            title = "Open"
            if card.source:
                title = "Fresh start"
                matches = [s for s in states if snapshots.matches(s, card.source)]
                if matches:
                    button(actions, f"Resume… ({len(matches)})", lambda m=matches: choose(m)).pack(side="right", padx=(6, 0))
            if busy and card.source:
                action = button(actions, "New session…", lambda c=card: configure(c))
            else:
                action = button(actions, "Running" if busy else card.problem or title, lambda c=card: start(c))
            if (busy and not card.source) or card.problem:
                action.configure(state="disabled", cursor="")
            action.pack(fill="x")
        if not shown:
            label(grid, "No matching entries", muted).grid(padx=12, pady=28)
        status.set(f"{shown} shown     /     {len(running)} running     /     {len(states)} snapshots" +
                   (f"     /     {len(errors)} unreadable" if errors else ""))

    def refresh():
        nonlocal cards, states, errors
        cards = library()
        states, errors = snapshots.discover(ROOT)
        draw()

    cards = []
    states, errors = [], []
    query.trace_add("write", draw)
    mode.trace_add("write", draw)
    refresh()
    poll()
    app.mainloop()


if __name__ == "__main__":
    main()

"""PIL Launcher. Discover local media without booting or modifying it."""
from dataclasses import dataclass, replace
import sqlite3
import tempfile
import os
from pathlib import Path
import subprocess
import sys

import make_os_shortcuts as boot
import makecpmshortcut as cpm
import pil_snapshots as snapshots

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = sys.platform == "win32"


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
        if path.suffix.lower() == ".conf":
            args.extend(["--config", source])
            config = snapshots.profile(path)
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
        if devices:
            args.extend(["--mouse", "--net"])
        cards.append(Card(name, source, badge, color, tuple(args),
                          "" if engine else "Build PIL first", icon, path))

    dos = ("wscript.exe", "tools/PILdos.vbs") if WINDOWS else ("sh", "tools/PILdos.sh")
    cards.append(Card("DOS", "PILdos setup and command shell", "D", "#214d83", dos, icon="PILdos"))
    exe = next((p for p in cpm.executable_candidates() if p.is_file()), None)
    disk = cpm.resolve_disk_root(None)
    cards.append(Card("CP/M", "Z80 command shell", "8", "#3b5961",
                      (str(exe), "--disk", str(disk), "--backspace", "del"),
                      "" if exe else "Build pil_cpm first", "PILcpm"))

    kolibri = boot.find_image(root, "PIL_KOLIBRI_IMAGE", ["*kolibri*.img"])
    system("KolibriOS", "K", "#673353", kolibri, "Set PIL_KOLIBRI_IMAGE", 128, icon="PILkolibri")
    linux = boot.find_config(root, "PIL_LINUX_CONFIG", "linux.conf")
    hd = iso = boot_disk = None
    if not linux:
        hd = boot.find_image(root, "PIL_LINUX_HD", ["tinycore*.img", "linux*.img"])
        if hd and boot.has_mbr_boot_signature(hd):
            boot_disk = hd
        else:
            iso = boot.find_image(root, "PIL_LINUX_IMAGE", ["*Core*.iso", "*core*.iso", "*linux*.iso"])
    system("Linux", "L", "#365874", linux or iso or boot_disk, "Add linux.conf or a Linux image",
           1024, hd=bool(boot_disk), disk=hd if iso else None, icon="PILlinux", devices=not linux)
    react = boot.find_image(root, "PIL_REACTOS_IMAGE", ["*reactos*.img", "*reactos*dev-*.iso", "*reactos*.iso"])
    system("ReactOS", "R", "#155578", react, "Set PIL_REACTOS_IMAGE", 256,
           hd=bool(react and react.suffix.lower() != ".iso"))
    win = boot.find_config(root, "PIL_WIN95_CONFIG", "win95.conf")
    if not win:
        win = boot.find_image(root, "PIL_WIN95_IMAGE", ["win95-install-ready.img", "win95-hd.img", "*win95*.img"])
    system("Windows 95", "95", "#51449c", win, "Add win95.conf or a Windows 95 disk", 128, hd=True)
    if WINDOWS:
        cards.append(Card("Retro", "Browse the DOS software catalog", "R", "#923659",
                          ("wscript.exe", "tools/PILmedia.vbs")))
        cards.append(Card("Disk images", "Open the DOS media browser", "A:", "#265b52",
                          (engine, "--dos-media", "images/FD14LITE.img::COMMAND.COM"),
                          "" if engine else "Build PIL first"))
    return cards


def launch(card, stderr=None):
    if card.problem:
        raise ValueError(card.problem)
    flags = 0
    if card.name == "CP/M":
        cpm.validate_setup(Path(card.command[2]))
        if WINDOWS:
            flags = subprocess.CREATE_NEW_CONSOLE
    elif WINDOWS:
        flags = subprocess.CREATE_NO_WINDOW
    return subprocess.Popen(card.command, cwd=ROOT, creationflags=flags, stderr=stderr)


def main():
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk

    bg, panel, line = "#101114", "#17191e", "#30333c"
    white, muted, accent = "#f4f6ff", "#adb3c1", "#8596ff"
    app = tk.Tk()
    app.title("PIL Launcher")
    app.geometry("1020x780")
    app.minsize(720, 480)
    app.configure(bg=bg)
    app.option_add("*Font", "{Segoe UI} 10" if WINDOWS else "{DejaVu Sans} 10")
    icons = {}
    running = {}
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

    bar = tk.Frame(app, bg=bg)
    bar.pack(fill="x", padx=28, pady=20)
    label(bar, "PIL", accent, font=("Arial", 19, "bold")).pack(side="left")
    label(bar, "  LAUNCHER", font=("Arial", 12, "bold")).pack(side="left", padx=(0, 32))
    label(bar, "Search   Ctrl+K", muted).pack(side="left", padx=8)
    search = tk.Entry(bar, textvariable=query, bg=panel, fg=white, insertbackground=white,
                      relief="flat", highlightthickness=1, highlightbackground=line,
                      highlightcolor=accent)
    search.pack(side="left", fill="x", expand=True, ipady=6)
    button(bar, "Refresh", lambda: refresh()).pack(side="right", padx=(14, 0))
    tabs = tk.Frame(app, bg=bg)
    tabs.pack(fill="x", padx=28, pady=(0, 12))
    filters = {}
    button(tabs, "Snapshots", lambda: choose(states)).pack(side="right")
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
        picker = ttk.Combobox(body, state="readonly", width=64)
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
            if picker.current() < 0:
                label(rows, "No snapshots found. Browse for a trusted .pilstate file.", muted).pack()
                return
            selected = choices[picker.current()]
            owner = next((c for c in cards if c.source and snapshots.matches(selected, c.source)), None)
            try:
                paths = snapshots.assignments(selected, ROOT, owner.source if owner else None)
            except (OSError, sqlite3.Error, ValueError) as exc:
                messagebox.showerror("Disk assignments", str(exc), parent=dialog)
                return
            network = "Network enabled" if selected.network else "Offline"
            name = owner.name if owner else selected.path.name
            label(rows, f"{name}    /    {selected.ram >> 20} MiB    /    {network}", accent).pack(fill="x")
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
            if name in running:
                label(rows, "Already running", accent).pack()
            elif all(paths.values()):
                resume.configure(state="normal")

        def select(index):
            picker.configure(values=[boot.rel_path(ROOT, s.path) for s in choices])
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
                args = snapshots.command(boot.find_engine(ROOT), selected, paths)
                name = owner.name if owner else selected.path.name
                dialog.destroy()
                start(Card(name, "", "", "", args))
            except (OSError, ValueError, SystemExit) as exc:
                messagebox.showerror("Resume", str(exc), parent=dialog)

        label(body, "Only resume trusted snapshots. Disks use copy-on-write.\nSave another snapshot to keep changes.",
              muted, justify="left").pack(fill="x", pady=(0, 12))
        button(body, "Browse…", browse).pack(side="left")
        resume = button(body, "Resume", restore)
        resume.pack(side="right")
        button(body, "Cancel", dialog.destroy).pack(side="right", padx=8)
        picker.bind("<<ComboboxSelected>>", show)
        select(0)

    def start(card):
        log = None
        try:
            if "--load-state" in card.command:
                log = tempfile.TemporaryFile()
            running[card.name] = launch(card, log), log, card
        except (OSError, SystemExit, ValueError) as exc:
            if log:
                log.close()
            messagebox.showerror(card.name, str(exc), parent=app)
        draw()

    def poll():
        for name, (process, log, card) in list(running.items()):
            code = process.poll()
            if code is not None:
                del running[name]
                refresh()
                detail = ""
                if log:
                    log.seek(max(0, log.seek(0, 2) - 1800))
                    detail = log.read().decode("utf-8", "replace").strip()
                    log.close()
                if (code and "contents changed since save" in detail and "--cow" in card.command
                        and "--force-load-state" not in card.command):
                    if messagebox.askyesno(name, detail + "\n\nThe saved machine may have stale filesystem data. "
                                            "Retry once with these changed disks in copy-on-write mode? "
                                            "This may cause guest errors. Keep the original snapshot.",
                                            default="no", parent=app):
                        start(replace(card, command=card.command + ("--force-load-state",)))
                elif code:
                    messagebox.showerror(name, detail or f"Exited with code {code}. Check the media and configuration.", parent=app)
        app.after(800, poll)

    def draw(*_):
        for widget in grid.winfo_children():
            widget.destroy()
        for key, tab in filters.items():
            tab.configure(bg="#343e70" if key == mode.get() else panel)
        shown = 0
        for card in cards:
            busy = card.name in running
            if mode.get() == "Running" and not busy:
                continue
            if mode.get() == "Ready" and (card.problem or busy):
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
                        photo = tk.PhotoImage(file=str(ROOT / "tools" / (card.icon + ".png")))
                        icons[card.icon] = photo.subsample((max(photo.width(), photo.height()) + 63) // 64)
                    except tk.TclError:
                        icons[card.icon] = None
                if icons[card.icon]:
                    badge.configure(image=icons[card.icon], bg=panel)
            label(top, card.name, font=("Arial", 13, "bold")).place(x=78, y=4)
            label(top, card.detail, muted).place(x=78, y=35)
            actions = tk.Frame(box, bg=panel)
            actions.pack(fill="x", padx=16, pady=(0, 14))
            title = "Open"
            if card.source:
                title = "Fresh start"
                matches = [s for s in states if snapshots.matches(s, card.source)]
                if matches and not busy:
                    button(actions, f"Resume… ({len(matches)})", lambda m=matches: choose(m)).pack(side="right", padx=(6, 0))
            action = button(actions, "Running" if busy else card.problem or title, lambda c=card: start(c))
            if busy or card.problem:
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

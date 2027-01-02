//! One native profile picker. Browsing only reads configuration text.
use super::*;
use std::time::Instant;

const TOP: usize = 4;
const PAGE: usize = 16;
const ACTION_ROW: usize = 22;
const ACTIONS: [(usize, &str, Key); 5] = [
    (1, " Enter Start ", Key::Enter),
    (16, " F2 Edit ", Key::F(2)),
    (27, " N New ", Key::Char('n')),
    (36, " F6 Shared settings ", Key::F(6)),
    (58, " F5 Refresh ", Key::F(5)),
];

fn profiles(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let (shared, _) = dos_config::shared_path(&dir.join("pildos.conf"));
    let shared = shared.canonicalize().ok();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.')
            || name.eq_ignore_ascii_case("pil.conf")
            || !name.to_ascii_lowercase().ends_with(".conf")
        {
            continue;
        }
        if shared
            .as_ref()
            .is_some_and(|s| path.canonicalize().as_ref().ok() == Some(s))
        {
            continue;
        }
        files.push(path);
    }
    files.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    Ok(files)
}

fn new_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 40
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
    {
        return Err("Use a short name with letters, digits, spaces, - or _.".into());
    }
    let path = dir.join(format!("{name}.conf"));
    if name.eq_ignore_ascii_case("pil")
        || path == dos_config::shared_path(&path).0
        || path.symlink_metadata().is_ok()
    {
        return Err("That name is reserved or already in use.".into());
    }
    Ok(path)
}

struct Picker {
    files: Vec<PathBuf>,
    selected: usize,
    preview: Result<Setup, String>,
    message: String,
    naming: Option<String>,
}
impl Picker {
    fn new(dir: &Path, preferred: Option<&Path>) -> Result<Self, String> {
        let files = profiles(dir)?;
        let selected = files
            .iter()
            .position(|p| p.file_name() == preferred.and_then(Path::file_name))
            .unwrap_or(0);
        let mut picker = Self {
            files,
            selected,
            preview: Err(String::new()),
            message: String::new(),
            naming: None,
        };
        picker.select(selected);
        Ok(picker)
    }
    fn select(&mut self, index: usize) {
        self.selected = index.min(self.files.len().saturating_sub(1));
        self.message.clear();
        self.preview = match self.files.get(self.selected) {
            Some(path) => Setup::load(path.clone()),
            None => Err("Press N to create your first profile.".into()),
        };
    }
    fn first(&self) -> usize {
        self.selected / PAGE * PAGE
    }
    fn render(&self, dir: &Path) -> Vec<u8> {
        let mut c = vec![0; COLUMNS * ROWS * 2];
        for row in 0..ROWS {
            put(&mut c, row, 0, COLUMNS, "", 0x10);
        }
        put(&mut c, 0, 0, COLUMNS, "  PIL   /   Guest launcher", 0x3f);
        put(&mut c, 0, 68, 12, " Esc Quit", 0x3f);
        put(
            &mut c,
            1,
            2,
            76,
            &tail(&dir.display().to_string(), 76),
            0x17,
        );
        put(
            &mut c,
            3,
            2,
            29,
            &format!("PROFILES  ({})", self.files.len()),
            0x1b,
        );
        put(&mut c, 3, 34, 44, "SELECTED GUEST", 0x1b);
        for (i, p) in self.files.iter().enumerate().skip(self.first()).take(PAGE) {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            let active = i == self.selected;
            let row = TOP + i - self.first();
            put(
                &mut c,
                row,
                2,
                29,
                &format!("{} {}", if active { ">" } else { " " }, tail(&name, 26)),
                if active { 0x70 } else { 0x1f },
            );
        }
        match &self.preview {
            Ok(s) => {
                let (kind, target) = if let Some(v) = s.doc.get("load_state") {
                    ("Saved machine", v)
                } else if let Some(v) = s.doc.get("boot_hd") {
                    ("Hard disk", v)
                } else {
                    (
                        "DOS program",
                        s.doc
                            .get("program")
                            .unwrap_or_else(|| "Set a program or boot disk with F2".into()),
                    )
                };
                put(&mut c, 5, 34, 44, kind, 0x1e);
                put(&mut c, 6, 34, 44, &tail(&target, 44), 0x1f);
                for (i, (key, label, default)) in [
                    ("cpu", "CPU", "default"),
                    ("ram", "RAM (MiB)", "default"),
                    ("mhz", "Speed (MHz)", "max"),
                    ("guest_keymap", "Keyboard", "us"),
                    ("net", "Network", "off"),
                ]
                .iter()
                .enumerate()
                {
                    if kind == "Saved machine" && i < 2 {
                        continue;
                    }
                    put(&mut c, 9 + i, 34, 17, label, 0x17);
                    put(
                        &mut c,
                        9 + i,
                        52,
                        26,
                        &s.effective(key).unwrap_or_else(|| default.to_string()),
                        0x1f,
                    );
                }
                if let Some(d) = s.doc.get("d") {
                    put(&mut c, 15, 34, 44, &tail(&format!("D: {d}"), 44), 0x1f);
                }
                if kind == "Hard disk" {
                    let cow = s
                        .doc
                        .get("cow")
                        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                    if let Some(name) = s.doc.get("cow_session") {
                        put(&mut c, 18, 34, 44, &tail(&name, 44), 0x1f);
                    }
                    put(
                        &mut c,
                        17,
                        34,
                        44,
                        if s.doc.get("cow_session").is_some() {
                            "Private persistent COW"
                        } else if s.doc.get("cow_persist").is_some_and(|v| v=="1" || v.eq_ignore_ascii_case("true")) {
                            "Persistent .pilcow"
                        } else if cow {
                            "Copy-on-write"
                        } else {
                            "Writes persist on the disk image"
                        },
                        0x1e,
                    );
                }
                if s.status.1 {
                    put(&mut c, 20, 1, 78, &tail(&s.status.0, 78), 0x4f);
                }
            }
            Err(msg) => put(&mut c, 20, 1, 78, &tail(msg, 78), 0x1e),
        }
        put(&mut c, 21, 1, 78, &tail(&self.message, 78), 0x1f);
        if let Some(name) = &self.naming {
            put(
                &mut c,
                ACTION_ROW,
                1,
                78,
                &format!(" New profile: {name}_    Enter Create   Esc Cancel"),
                0x70,
            );
        } else {
            for (x, label, _) in ACTIONS {
                put(&mut c, ACTION_ROW, x, label.len(), label, 0x70);
            }
        }
        c
    }
}

pub(crate) fn run(directory: Option<PathBuf>, window: bool, stop_log: &str) -> Result<(), String> {
    let (default, _) = dos_config::selected_path(None);
    let dir = directory.unwrap_or_else(|| {
        default
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_owned()
    });
    let mut picker = Picker::new(&dir, Some(&default))?;
    let (tx, rx) = mpsc::channel();
    let mut front = Front::open(window, tx)?;
    front.reset();
    let mut left = false;
    let mut last = None;
    loop {
        front.present_text(&picker.render(&dir), None)?;
        if front.closed() {
            return Ok(());
        }
        let mut events = Vec::new();
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(30)) {
            events.push(e);
        }
        events.extend(rx.try_iter());
        front.poll(&mut events)?;
        for event in events {
            let key = match event {
                Event::Quit | Event::Break => return Ok(()),
                Event::Key(key, _)
                | Event::NativeKey {
                    down: true,
                    repeat: false,
                    key: Some((key, _)),
                    ..
                } => key,
                Event::KeyRepeat(key @ (Key::Up | Key::Down | Key::Backspace), _) => key,
                Event::Mouse {
                    x,
                    y,
                    width,
                    height,
                    buttons,
                    ..
                } if width > 0 && height > 0 => {
                    let down = buttons & 1 != 0;
                    let click = down && !left;
                    left = down;
                    if !click || picker.naming.is_some() || x < 0 || y < 0 {
                        continue;
                    }
                    let (col, row) = (
                        x as usize * COLUMNS / width as usize,
                        y as usize * ROWS / height as usize,
                    );
                    if row == ACTION_ROW {
                        let Some((_, _, key)) = ACTIONS
                            .iter()
                            .find(|(x, label, _)| (*x..*x + label.len()).contains(&col))
                        else {
                            continue;
                        };
                        *key
                    } else if row == 0 && col >= 68 {
                        Key::Escape
                    } else if (TOP..TOP + PAGE).contains(&row) && col < 32 {
                        let index = picker.first() + row - TOP;
                        if index >= picker.files.len() {
                            continue;
                        }
                        let now = Instant::now();
                        let double = last.is_some_and(|(i, t)| {
                            i == index
                                && now.saturating_duration_since(t) < Duration::from_millis(450)
                        });
                        last = Some((index, now));
                        picker.select(index);
                        if !double {
                            continue;
                        }
                        Key::Enter
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            let mut path = picker.files.get(picker.selected).cloned();
            let mut create = false;
            if let Some(name) = &mut picker.naming {
                match key {
                    Key::Escape => {
                        picker.naming = None;
                        picker.message.clear();
                        continue;
                    }
                    Key::Char(c) if !c.is_control() && name.len() < 40 => {
                        name.push(c);
                        continue;
                    }
                    Key::Backspace => {
                        name.pop();
                        continue;
                    }
                    Key::Enter => match new_path(&dir, name) {
                        Ok(p) => {
                            path = Some(p);
                            create = true;
                            picker.naming = None;
                        }
                        Err(e) => {
                            picker.message = e;
                            continue;
                        }
                    },
                    _ => continue,
                }
            }
            last = None;
            let result = (|| -> Result<String, String> {
                if create {
                    let mut setup = Setup::profile(path.clone().unwrap(), None, None)?;
                    setup.create_only = true;
                    setup.edit_only = true;
                    return manage(setup, window, stop_log, &mut front, &rx);
                }
                match key {
                    Key::F(6) => {
                        let setup = Setup::shared(&dir.join("pildos.conf"))?;
                        manage(setup, window, stop_log, &mut front, &rx)
                    }
                    Key::F(2) => {
                        let mut setup =
                            Setup::load(path.clone().ok_or("Press N to create a profile.")?)?;
                        setup.edit_only = true;
                        manage(setup, window, stop_log, &mut front, &rx)
                    }
                    Key::Enter => {
                        let p = path.as_deref().ok_or("Press N to create a profile.")?;
                        let setup = Setup::load(p.to_owned())?;
                        setup.check()?;
                        if setup.program().is_none() {
                            return Err(
                                "Use F2 to select a program, boot disk or saved machine.".into()
                            );
                        }
                        launch(p, window, stop_log, &mut front, &rx)
                    }
                    Key::F(5) => Ok("Profiles refreshed".into()),
                    _ => Ok(String::new()),
                }
            })();
            let at = picker.selected;
            match key {
                Key::Escape => return Ok(()),
                Key::Up => picker.select(at.saturating_sub(1)),
                Key::Down => picker.select(at + 1),
                Key::Home => picker.select(0),
                Key::End => picker.select(picker.files.len()),
                Key::PageUp => picker.select(at.saturating_sub(PAGE)),
                Key::PageDown => picker.select(at + PAGE),
                Key::Char('n' | 'N') => {
                    picker.naming = Some(String::new());
                    picker.message.clear();
                }
                Key::F(2 | 5 | 6) | Key::Enter => {
                    if front.closed() {
                        return Ok(());
                    }
                    while rx.try_recv().is_ok() {}
                    front.reset();
                    left = false;
                    picker = Picker::new(&dir, path.as_deref())?;
                    picker.message = result.unwrap_or_else(|e| e);
                    break;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
#[path="../../tests/unit/dos_launcher.rs"]
mod tests;

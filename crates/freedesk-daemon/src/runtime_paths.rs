use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct RuntimePaths {
    pub easytier_core: PathBuf,
    pub easytier_cli: PathBuf,
    pub moonlight_exe: PathBuf,
    pub sunshine_exe: PathBuf,
}

impl RuntimePaths {
    pub fn discover() -> Self {
        let root = discover_runtime_root();
        Self {
            easytier_core: root.join("easytier").join("easytier-core.exe"),
            easytier_cli: root.join("easytier").join("easytier-cli.exe"),
            moonlight_exe: root.join("moonlight").join("Moonlight.exe"),
            sunshine_exe: root.join("sunshine").join("sunshine.exe"),
        }
    }

    pub fn easytier_ready(&self) -> bool {
        self.easytier_core.exists() && self.easytier_cli.exists()
    }

    pub fn moonlight_ready(&self) -> bool {
        self.moonlight_exe.exists()
    }
}

fn discover_runtime_root() -> PathBuf {
    if let Ok(custom) = std::env::var("FREEDESK_RUNTIME_DIR") {
        let p = PathBuf::from(custom);
        if p.exists() {
            return p;
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let next_to_exe = dir.join("runtime");
            if next_to_exe.exists() {
                return next_to_exe;
            }
            // In cargo target/debug, climb up to repo root
            for ancestor in dir.ancestors() {
                let candidate = ancestor.join("runtime");
                if candidate.join("easytier").exists() || candidate.join("moonlight").exists() {
                    return candidate;
                }
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor.join("runtime");
            if candidate.exists() {
                return candidate;
            }
        }
        return cwd.join("runtime");
    }

    PathBuf::from("runtime")
}

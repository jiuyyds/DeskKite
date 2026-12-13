use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct RuntimePaths {
    pub easytier_core: PathBuf,
    pub easytier_cli: PathBuf,
}

impl RuntimePaths {
    pub fn discover() -> Self {
        let root = discover_runtime_root();
        Self {
            easytier_core: root.join("easytier").join("easytier-core.exe"),
            easytier_cli: root.join("easytier").join("easytier-cli.exe"),
        }
    }

    pub fn easytier_ready(&self) -> bool {
        self.easytier_core.exists() && self.easytier_cli.exists()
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
            for ancestor in dir.ancestors() {
                let candidate = ancestor.join("runtime");
                if candidate.join("easytier").exists() {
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

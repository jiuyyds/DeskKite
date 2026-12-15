use std::path::{Path, PathBuf};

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

    if let Some(root) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().and_then(find_runtime))
    {
        return root;
    }

    let cwd = std::env::current_dir().unwrap_or_default();
    find_runtime(&cwd).unwrap_or_else(|| cwd.join("runtime"))
}

fn find_runtime(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        let packaged = dir.join("runtime");
        if packaged.join("easytier").is_dir() {
            return Some(packaged);
        }
        // Workspace binaries are in target/, while the download script lives in windows/.
        let windows = dir.join("windows");
        if windows.join("daemon/Cargo.toml").is_file() && windows.join("runtime/easytier").is_dir()
        {
            return Some(windows.join("runtime"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_development_runtime_without_overriding_installed_runtime() {
        let repo = std::env::temp_dir().join(format!("steeddesk-runtime-{}", std::process::id()));
        std::fs::create_dir(&repo).unwrap();
        let executable_dir = repo.join("target/release");
        let windows = repo.join("windows");
        let dev_runtime = windows.join("runtime");
        let installed = executable_dir.join("runtime");
        std::fs::create_dir_all(dev_runtime.join("easytier")).unwrap();
        std::fs::create_dir_all(windows.join("daemon")).unwrap();
        std::fs::write(windows.join("daemon/Cargo.toml"), "").unwrap();
        assert_eq!(find_runtime(&executable_dir), Some(dev_runtime));
        std::fs::create_dir_all(installed.join("easytier")).unwrap();
        assert_eq!(find_runtime(&executable_dir), Some(installed));
        std::fs::remove_dir_all(repo).unwrap();
    }
}

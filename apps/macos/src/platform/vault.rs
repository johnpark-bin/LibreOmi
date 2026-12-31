//! macOS 로컬 파일시스템 기반 `VaultFolder` 구현(경로 탈출 방지 포함).

use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

use weft_core::platform::{PlatformError, PlatformResult, VaultFolder};

pub struct LocalVault {
    root: PathBuf,
}

impl LocalVault {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn resolve(&self, rel: &str) -> PlatformResult<PathBuf> {
        let mut out = self.root.clone();
        for comp in Path::new(rel).components() {
            match comp {
                Component::Normal(part) => out.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(PlatformError::Failed("invalid vault path".into()));
                }
            }
        }
        if out == self.root {
            return Err(PlatformError::Failed("empty vault path".into()));
        }
        Ok(out)
    }
}

impl VaultFolder for LocalVault {
    fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>> {
        let target = self.resolve(path)?;
        match fs::read(&target) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(PlatformError::Failed(format!("vault read: {err}"))),
        }
    }

    fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()> {
        let target = self.resolve(path)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| PlatformError::Failed(format!("vault mkdir: {err}")))?;
        }
        let tmp = target.with_extension("weft-tmp");
        fs::write(&tmp, bytes)
            .map_err(|err| PlatformError::Failed(format!("vault write: {err}")))?;
        fs::rename(&tmp, &target)
            .map_err(|err| PlatformError::Failed(format!("vault rename: {err}")))
    }

    fn delete(&self, path: &str) -> PlatformResult<()> {
        let target = self.resolve(path)?;
        match fs::remove_file(&target) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(PlatformError::Failed(format!("vault delete: {err}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_round_trips_and_blocks_path_traversal() {
        let dir = std::env::temp_dir().join(format!("weft-vault-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let vault = LocalVault::new(dir.clone());

        assert!(vault.write("../escape.md", b"no").is_err());
        assert!(vault.read("/etc/passwd").is_err());

        vault.write("notes/2026-12-31.md", b"hello weft").unwrap();
        assert_eq!(
            vault.read("notes/2026-12-31.md").unwrap().as_deref(),
            Some(&b"hello weft"[..])
        );
        vault.delete("notes/2026-12-31.md").unwrap();
        assert_eq!(vault.read("notes/2026-12-31.md").unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }
}

//! 설정 파일과 토큰. 설정 파일은 0600이고 토큰은 해시만 남긴다.

use std::{
    fs::{self, DirBuilder},
    io::{self, ErrorKind},
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::Mutex,
};

use libreomi_core::model::new_id;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{now_ms, write_atomic};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub listen: SocketAddr,
    pub runtime: Option<String>,
    pub stt_model: Option<String>,
    pub llm_model: Option<String>,
    pub tokens: Vec<Token>,
    /// 받아 줄 Tailscale 로그인. 비어 있으면 토큰만 본다.
    pub users: Vec<String>,
    /// 브라우저 관리 화면을 연다. `users`가 있어야 한다.
    pub web: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub name: String,
    /// 토큰의 SHA-256. 토큰이 244비트 난수라서 느린 해시가 필요 없다.
    pub hash: String,
    pub created_at: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: (Ipv4Addr::LOCALHOST, 7443).into(),
            runtime: None,
            stt_model: None,
            llm_model: None,
            tokens: Vec::new(),
            users: Vec::new(),
            web: false,
        }
    }
}

impl Config {
    /// 로그인은 `tailscale serve`가 붙인 헤더로 안다. 다른 기기가 곧바로 닿으면 헤더를 지어낼 수 있으므로
    /// 이 컴퓨터에만 연 주소에서만 믿는다.
    pub fn admits(&self, login: Option<&str>) -> bool {
        self.users.is_empty()
            || self.listen.ip().is_loopback()
                && login.is_some_and(|l| self.users.iter().any(|u| u.eq_ignore_ascii_case(l)))
    }
}

pub struct Store {
    pub dir: PathBuf,
    config: Mutex<Config>,
}

impl Store {
    /// 읽을 수 없는 설정은 덮어쓰지 않고 오류로 끝낸다. 토큰이 사라지면 폰을 모두 다시 짝지어야 한다.
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let config = match fs::read(dir.join("config.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| io::Error::new(ErrorKind::InvalidData, format!("config.json: {e}")))?,
            Err(e) if e.kind() == ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            dir,
            config: Mutex::new(config),
        })
    }

    pub fn get(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub fn update(&self, change: impl FnOnce(&mut Config)) -> io::Result<()> {
        let mut config = self.config.lock().unwrap();
        let mut next = config.clone();
        change(&mut next);
        write_atomic(
            &self.dir.join("config.json"),
            &serde_json::to_vec_pretty(&next)?,
        )?;
        *config = next;
        Ok(())
    }

    /// 돌려준 토큰은 다시 볼 수 없다.
    pub fn issue_token(&self, name: &str) -> io::Result<String> {
        let token = random_secret();
        self.update(|c| {
            c.tokens.push(Token {
                name: name.to_owned(),
                hash: hash(&token),
                created_at: now_ms(),
            });
        })?;
        log::info!("event=token_issued");
        Ok(token)
    }

    pub fn revoke_token(&self, hash: &str) -> io::Result<()> {
        self.update(|c| c.tokens.retain(|t| t.hash != hash))?;
        log::info!("event=token_revoked");
        Ok(())
    }

    /// 맞는 토큰의 해시. 어느 토큰에서 어긋났는지 시간으로 드러나지 않게 끝까지 비교한다.
    pub fn authorize(&self, token: &str) -> Option<String> {
        let given = hash(token);
        let config = self.config.lock().unwrap();
        config.tokens.iter().fold(None, |found, t| {
            if bool::from(t.hash.as_bytes().ct_eq(given.as_bytes())) {
                Some(t.hash.clone())
            } else {
                found
            }
        })
    }
}

/// UUID v4 두 개(난수 244비트)를 이은 64자.
pub fn random_secret() -> String {
    format!("{}{}", new_id(), new_id()).replace('-', "")
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn token_is_stored_only_as_a_hash_in_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let store = Store::open(home.clone()).unwrap();
        assert!(store.get().listen.ip().is_loopback());
        let token = store.issue_token("폰").unwrap();
        let path = home.join("config.json");
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(&home)), (0o600, 0o700));
        assert!(!fs::read_to_string(&path).unwrap().contains(&token));

        let store = Store::open(home).unwrap();
        let hash = store.authorize(&token).unwrap();
        assert!(store.authorize(&token[1..]).is_none());
        assert!(store.authorize("").is_none());
        store.revoke_token(&hash).unwrap();
        assert!(store.authorize(&token).is_none());
    }

    #[test]
    fn broken_config_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.json"), "{").unwrap();
        assert!(Store::open(dir.path().into()).is_err());
        assert_eq!(fs::read(dir.path().join("config.json")).unwrap(), b"{");
    }
}

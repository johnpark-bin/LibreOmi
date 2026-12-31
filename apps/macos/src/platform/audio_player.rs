#![allow(dead_code)]
//! macOS 로컬 오디오 구간 재생기(DT-34, `afplay` 기반, `unsafe` 0).

use std::{
    path::Path,
    process::{Child, Command},
};

#[derive(Default)]
pub struct AudioPlayer {
    child: Option<Child>,
}

impl AudioPlayer {
    pub fn play(&mut self, path: &Path) -> Result<(), String> {
        self.stop();
        if !path.is_file() {
            return Err("audio file not found".into());
        }
        let child = Command::new("/usr/bin/afplay")
            .arg(path)
            .spawn()
            .map_err(|e| format!("afplay spawn: {e}"))?;
        self.child = Some(child);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn is_playing(&mut self) -> bool {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => return true,
                _ => self.child = None,
            }
        }
        false
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

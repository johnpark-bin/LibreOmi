//! `key=value` 한 줄 로그. 최근 줄은 TUI가 보도록 메모리에 두고, 서비스 모드에서는 stderr에도 쓴다.

use std::{collections::VecDeque, sync::Mutex};

use log::{LevelFilter, Log, Metadata, Record};

const KEEP: usize = 200;

struct Logger {
    lines: Mutex<VecDeque<String>>,
    stderr: Mutex<bool>,
}

static LOGGER: Logger = Logger {
    lines: Mutex::new(VecDeque::new()),
    stderr: Mutex::new(false),
};

impl Log for Logger {
    /// HTTP 라이브러리의 로그에는 헤더나 주소가 들어갈 수 있어 우리 것만 남긴다.
    fn enabled(&self, metadata: &Metadata) -> bool {
        let target = metadata.target();
        target.starts_with("weft") || target.starts_with("libreomi")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let time = jiff::ZonedDateTime::now().strftime("%m-%d %H:%M:%S");
        let line = format!("{time} {} {}", record.level(), record.args());
        if *self.stderr.lock().unwrap() {
            eprintln!("{line}");
        }
        let mut lines = self.lines.lock().unwrap();
        if lines.len() == KEEP {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    fn flush(&self) {}
}

pub fn init(stderr: bool) {
    *LOGGER.stderr.lock().unwrap() = stderr;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
}

pub fn recent() -> Vec<String> {
    LOGGER.lines.lock().unwrap().iter().cloned().collect()
}

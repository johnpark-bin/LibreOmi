//! 아직 전사하지 않은 오디오 파일: `[길이 u32 LE][프레임]`의 반복.
//! 프레임은 Opus 패킷이거나 PCM16 청크다. Flutter 앱의 SD 카드 파일과 같은 형식이다.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use crate::{
    audio::{OpusDecoder, SAMPLE_RATE, WAV_HEADER_LEN, bytes_to_pcm, pcm_to_bytes, wav_header},
    backend::AudioFormat,
};

/// 이보다 긴 프레임은 깨진 파일이다. 길이 필드를 믿고 메모리를 잡지 않는다.
const MAX_FRAME_LEN: u32 = 64 * 1024;

impl AudioFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Pcm16 => "pcm16",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "opus" => Some(Self::Opus),
            "pcm16" => Some(Self::Pcm16),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct RecordingWriter {
    out: BufWriter<File>,
}

impl RecordingWriter {
    pub fn create(path: &Path) -> io::Result<Self> {
        let out = BufWriter::new(File::create_new(path)?);
        Ok(Self { out })
    }

    pub fn write(&mut self, frame: &[u8]) -> io::Result<()> {
        if frame.is_empty() {
            return Ok(());
        }
        self.out.write_all(&(frame.len() as u32).to_le_bytes())?;
        self.out.write_all(frame)
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    /// 여기까지 쓴 것이 디스크에 닿게 한다.
    pub fn sync(&mut self) -> io::Result<()> {
        self.out.flush()?;
        self.out.get_ref().sync_all()
    }

    /// 디스크에 닿은 것을 확인하고 닫는다. 기기의 원본을 지우기 전에 부른다.
    pub fn finish(mut self) -> io::Result<()> {
        self.sync()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingFile {
    pub path: PathBuf,
    pub format: AudioFormat,
    /// 첫 프레임의 유닉스 밀리초.
    pub started_at: i64,
}

impl RecordingFile {
    /// 프레임 머리만 보고 센 길이.
    pub fn duration_ms(&self) -> io::Result<i64> {
        self.frames()?
            .map(|frame| Ok(frame_ms(self.format, &frame?)))
            .sum()
    }

    pub fn frames(&self) -> io::Result<Frames> {
        Ok(Frames(BufReader::new(File::open(&self.path)?)))
    }

    /// 프레임을 차례로 PCM으로 푼다. 깨진 프레임은 앞 프레임 길이만큼 무음으로 채워
    /// 뒤의 시각이 당겨지지 않게 한다.
    pub fn pcm(&self) -> io::Result<PcmFrames> {
        let decoder = match self.format {
            AudioFormat::Opus => Some(OpusDecoder::new().map_err(io::Error::other)?),
            AudioFormat::Pcm16 => None,
        };
        Ok(PcmFrames {
            frames: self.frames()?,
            decoder,
            last_len: SAMPLE_RATE as usize / 100,
        })
    }

    /// WAV로 바꿔 쓴다. 파일 크기만큼 메모리를 쓰지 않는다.
    pub fn write_wav(&self, path: &Path) -> io::Result<u32> {
        let mut out = BufWriter::new(File::create(path)?);
        out.write_all(&[0; WAV_HEADER_LEN])?;
        let mut len: u32 = 0;
        for pcm in self.pcm()? {
            let bytes = pcm_to_bytes(&pcm?);
            len = u32::try_from(bytes.len())
                .ok()
                .and_then(|n| len.checked_add(n))
                .ok_or_else(|| io::Error::other("recording is too long for a WAV file"))?;
            out.write_all(&bytes)?;
        }
        out.seek(SeekFrom::Start(0))?;
        out.write_all(&wav_header(len))?;
        out.flush()?;
        Ok(len)
    }
}

/// 파일 경로와 바이트 길이로 캐시한 오디오 길이(ms). 파일이 커지거나 줄면 다시 센다.
#[derive(Debug, Default)]
pub struct DurationCache {
    entries: HashMap<PathBuf, (u64, i64)>,
}

impl DurationCache {
    /// 파일이 없거나 읽지 못하면 `None`.
    pub fn get(&mut self, path: &Path, format: AudioFormat) -> Option<i64> {
        let len = std::fs::metadata(path).ok()?.len();
        if let Some((cached_len, ms)) = self.entries.get(path)
            && *cached_len == len
        {
            return Some(*ms);
        }
        let ms = RecordingFile {
            path: path.to_path_buf(),
            format,
            started_at: 0,
        }
        .duration_ms()
        .ok()?
        .max(0);
        self.entries.insert(path.to_path_buf(), (len, ms));
        Some(ms)
    }

    /// 사라진 녹음의 캐시 항목을 지운다.
    pub fn retain(&mut self, live: &HashSet<PathBuf>) {
        self.entries.retain(|path, _| live.contains(path));
    }
}

/// 프레임 하나의 길이. 깨진 Opus 패킷은 0이다.
pub fn frame_ms(format: AudioFormat, frame: &[u8]) -> i64 {
    let samples = match format {
        AudioFormat::Pcm16 => frame.len() / 2,
        AudioFormat::Opus => opus::packet::get_nb_samples(frame, SAMPLE_RATE).unwrap_or(0),
    };
    samples as i64 * 1_000 / i64::from(SAMPLE_RATE)
}

/// 끝이 잘린 파일은 온전한 프레임까지만 낸다.
pub struct Frames(BufReader<File>);

impl Iterator for Frames {
    type Item = io::Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut len = [0; 4];
        let mut frame = Vec::new();
        let read = self.0.read_exact(&mut len).and_then(|()| {
            let len = u32::from_le_bytes(len);
            if len == 0 || len > MAX_FRAME_LEN {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            frame.resize(len as usize, 0);
            self.0.read_exact(&mut frame)
        });
        match read {
            Ok(()) => Some(Ok(frame)),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => None,
            Err(e) => Some(Err(e)),
        }
    }
}

pub struct PcmFrames {
    frames: Frames,
    decoder: Option<OpusDecoder>,
    last_len: usize,
}

impl Iterator for PcmFrames {
    type Item = io::Result<Vec<i16>>;

    fn next(&mut self) -> Option<Self::Item> {
        let frame = match self.frames.next()? {
            Ok(frame) => frame,
            Err(e) => return Some(Err(e)),
        };
        let pcm = match &mut self.decoder {
            None => bytes_to_pcm(&frame),
            Some(decoder) => decoder
                .decode(&frame)
                .unwrap_or_else(|_| vec![0; self.last_len]),
        };
        self.last_len = pcm.len();
        Some(Ok(pcm))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::parse_wav;

    fn write(path: &Path, frames: &[&[u8]]) {
        let mut writer = RecordingWriter::create(path).unwrap();
        for frame in frames {
            writer.write(frame).unwrap();
        }
        writer.finish().unwrap();
    }

    fn file(path: PathBuf, format: AudioFormat) -> RecordingFile {
        RecordingFile {
            path,
            format,
            started_at: 0,
        }
    }

    #[test]
    fn round_trip_and_truncated_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.rec");
        write(&path, &[&[1, 0], &[], &[2, 0, 3, 0]]);
        assert!(RecordingWriter::create(&path).is_err(), "덮어쓰지 않는다");
        let all = |f: &RecordingFile| f.frames().unwrap().collect::<io::Result<Vec<_>>>().unwrap();
        let recording = file(path.clone(), AudioFormat::Pcm16);
        assert_eq!(all(&recording), [vec![1, 0], vec![2, 0, 3, 0]]);

        let bytes = std::fs::read(&path).unwrap();
        for (tail, frames) in [
            (&bytes[..bytes.len() - 1], 1),
            (&bytes[..8], 1),
            (&bytes[..3], 0),
        ] {
            std::fs::write(&path, tail).unwrap();
            assert_eq!(all(&recording).len(), frames);
        }
        std::fs::write(&path, [bytes, vec![0xFF; 40]].concat()).unwrap();
        assert_eq!(all(&recording).len(), 2);
    }

    #[test]
    fn wav_from_opus_fills_broken_frames_with_silence() {
        let dir = tempfile::tempdir().unwrap();
        let mut encoder =
            opus::Encoder::new(16_000, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let packet = encoder.encode_vec(&[0; 320], 400).unwrap();
        let path = dir.path().join("a.rec");
        write(&path, &[&packet, &[0xFF], &packet]);
        let wav_path = dir.path().join("a.wav");
        let len = file(path, AudioFormat::Opus).write_wav(&wav_path).unwrap();
        assert_eq!(len, 3 * 640);
        let bytes = std::fs::read(&wav_path).unwrap();
        assert_eq!(parse_wav(&bytes).unwrap().pcm.len(), 3 * 640);
    }

    #[test]
    fn duration_cache_recomputes_when_file_size_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.rec");
        let frame_20ms = vec![0u8; 640]; // 16 kHz PCM16 20ms = 320 samples = 640 bytes
        write(&path, &[&frame_20ms, &frame_20ms]);
        let mut cache = DurationCache::default();
        assert_eq!(cache.get(&path, AudioFormat::Pcm16), Some(40));
        // 같은 크기면 캐시를 그대로 쓴다.
        assert_eq!(cache.get(&path, AudioFormat::Pcm16), Some(40));

        write(&dir.path().join("b.rec"), &[&frame_20ms]);
        std::fs::rename(dir.path().join("b.rec"), &path).unwrap();
        assert_eq!(cache.get(&path, AudioFormat::Pcm16), Some(20));

        cache.retain(&HashSet::new());
        assert!(cache.entries.is_empty());
        assert_eq!(
            cache.get(&dir.path().join("missing.rec"), AudioFormat::Pcm16),
            None
        );
    }
}

//! 발화 분할. earshot의 프레임 점수로 말의 시작과 끝을 정한다.

use earshot::{Detector, FRAME_SIZE};

/// 점수 임계값과 길이. 실제 음성으로 맞출 값이다.
const START_SCORE: f32 = 0.6;
const KEEP_SCORE: f32 = 0.4;
const SMOOTHING: f32 = 0.4;
/// 프레임은 16 ms다.
const FRAME_MS: i64 = 16;
const START_FRAMES: usize = 2;
const PREROLL_FRAMES: usize = 15;
const END_FRAMES: usize = 40;
const TAIL_FRAMES: usize = 10;
const MIN_VOICED_FRAMES: usize = 6;
/// 길어진 발화는 짧은 쉼에서도 자르고, 그래도 안 끊기면 그냥 자른다. 전사 모델의 입력은 35초까지다.
const SOFT_MAX_FRAMES: usize = 1_250;
const SOFT_END_FRAMES: usize = 6;
const MAX_FRAMES: usize = 1_875;
const MAX_GAP_MS: u64 = 1_000;

#[derive(Debug, PartialEq, Eq)]
pub struct Utterance {
    pub start_at: i64,
    pub end_at: i64,
    pub pcm: Vec<i16>,
}

struct Speech {
    voiced: usize,
    silence: usize,
}

/// 받은 오디오를 발화로 자른다. 말이 없는 동안에는 앞에 붙일 만큼만 들고 있는다.
pub struct Splitter {
    detector: Box<Detector>,
    score: f32,
    buf: Vec<i16>,
    /// `buf[0]`의 유닉스 밀리초.
    buf_at: i64,
    /// `buf`에서 점수를 매긴 샘플 수.
    scanned: usize,
    streak: usize,
    speech: Option<Speech>,
}

impl Splitter {
    pub fn new() -> Self {
        Self {
            detector: Detector::default_boxed(),
            score: 0.0,
            buf: Vec::new(),
            buf_at: 0,
            scanned: 0,
            streak: 0,
            speech: None,
        }
    }

    /// `at`은 `pcm`이 시작한 유닉스 밀리초.
    pub fn push(&mut self, at: i64, pcm: &[i16]) -> Vec<Utterance> {
        let mut out = Vec::new();
        let held = samples_ms(self.buf.len());
        if at.abs_diff(self.buf_at + held) > MAX_GAP_MS {
            out.extend(self.flush());
            self.buf_at = at;
        } else if self.speech.is_none() {
            // 폰 시계와 샘플 수의 어긋남이 쌓이지 않게 쉴 때마다 맞춘다.
            self.buf_at = at - held;
        }
        self.buf.extend_from_slice(pcm);
        while self.scanned + FRAME_SIZE <= self.buf.len() {
            let frame = &self.buf[self.scanned..self.scanned + FRAME_SIZE];
            let raw = self.detector.predict(frame).as_f32();
            self.score = SMOOTHING * self.score + (1.0 - SMOOTHING) * raw;
            self.scanned += FRAME_SIZE;
            out.extend(self.step());
        }
        out
    }

    fn step(&mut self) -> Option<Utterance> {
        let Some(speech) = &mut self.speech else {
            self.streak = if self.score >= START_SCORE {
                self.streak + 1
            } else {
                0
            };
            if self.streak >= START_FRAMES {
                self.speech = Some(Speech {
                    voiced: self.streak,
                    silence: 0,
                });
            } else {
                let keep = PREROLL_FRAMES * FRAME_SIZE;
                self.drop_front(self.scanned.saturating_sub(keep));
            }
            return None;
        };
        if self.score >= KEEP_SCORE {
            speech.voiced += 1;
            speech.silence = 0;
        } else {
            speech.silence += 1;
        }
        let frames = self.scanned / FRAME_SIZE;
        let end = if frames >= SOFT_MAX_FRAMES {
            SOFT_END_FRAMES
        } else {
            END_FRAMES
        };
        if speech.silence < end && frames < MAX_FRAMES {
            return None;
        }
        self.cut()
    }

    fn cut(&mut self) -> Option<Utterance> {
        let speech = self.speech.take()?;
        self.streak = 0;
        let end = self.scanned - speech.silence.saturating_sub(TAIL_FRAMES) * FRAME_SIZE;
        let utterance = (speech.voiced >= MIN_VOICED_FRAMES).then(|| Utterance {
            start_at: self.buf_at,
            end_at: self.buf_at + samples_ms(end),
            pcm: self.buf[..end].to_vec(),
        });
        self.drop_front(end);
        utterance
    }

    /// 오디오가 끝났거나 끊겼다. 하던 말을 내보내고 처음 상태로 돌아간다.
    pub fn flush(&mut self) -> Option<Utterance> {
        let utterance = self.cut();
        self.buf_at += samples_ms(self.buf.len());
        self.buf.clear();
        self.scanned = 0;
        self.streak = 0;
        self.score = 0.0;
        self.detector.reset();
        utterance
    }

    /// `samples`는 프레임의 배수라 시각이 어긋나지 않는다.
    fn drop_front(&mut self, samples: usize) {
        self.buf.drain(..samples);
        self.scanned -= samples;
        self.buf_at += samples_ms(samples);
    }
}

fn samples_ms(samples: usize) -> i64 {
    samples as i64 * FRAME_MS / FRAME_SIZE as i64
}

#[cfg(test)]
#[path = "../tests/speech/mod.rs"]
mod speech;

#[cfg(test)]
mod tests {
    use super::{speech::fake_speech, *};

    fn feed(s: &mut Splitter, at: i64, pcm: &[i16]) -> Vec<Utterance> {
        // 폰은 20 ms 프레임으로 보낸다.
        pcm.chunks(320)
            .enumerate()
            .flat_map(|(i, c)| s.push(at + i as i64 * 20, c))
            .collect()
    }

    fn silence(ms: usize) -> Vec<i16> {
        vec![0; ms * 16]
    }

    #[test]
    fn splits_on_pauses_and_keeps_the_phone_time() {
        let audio = [
            silence(1_000),
            fake_speech(2_000),
            silence(1_500),
            fake_speech(1_000),
        ]
        .concat();
        let mut s = Splitter::new();
        let mut got = feed(&mut s, 1_000_000, &audio);
        assert_eq!(got.len(), 1);
        got.extend(s.flush());
        assert_eq!(got.len(), 2);
        for (u, (start, end)) in got.iter().zip([(1_000, 3_000), (4_500, 5_500)]) {
            let (from, to) = (u.start_at - 1_000_000, u.end_at - 1_000_000);
            assert!((start - 400..=start + 200).contains(&from), "{from}");
            assert!((end - 200..=end + 400).contains(&to), "{to}");
            assert_eq!(u.pcm.len() as i64, (to - from) * 16);
        }
        assert_eq!(s.flush(), None);
    }

    #[test]
    fn silence_and_noise_make_nothing_and_hold_no_memory() {
        let mut s = Splitter::new();
        let mut seed = 1u32;
        let noise: Vec<i16> = (0..30_000 * 16)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as i16 / 64
            })
            .collect();
        assert!(feed(&mut s, 0, &[silence(30_000), noise].concat()).is_empty());
        assert!(s.buf.len() <= (PREROLL_FRAMES + 1) * FRAME_SIZE);
        assert_eq!(s.flush(), None);
    }

    #[test]
    fn a_jump_in_time_ends_the_utterance() {
        let speech = fake_speech(2_000);
        let mut s = Splitter::new();
        assert!(feed(&mut s, 0, &speech).is_empty());
        // 0.9초는 이어진 것으로 본다.
        assert!(feed(&mut s, 2_900, &speech).is_empty());
        let cut = feed(&mut s, 60_000, &speech);
        assert_eq!(cut.len(), 1);
        assert!(cut[0].end_at <= 4_000);
        assert!(s.flush().unwrap().start_at >= 60_000);
    }

    #[test]
    fn endless_speech_is_cut_without_losing_samples() {
        let mut s = Splitter::new();
        let mut got = feed(&mut s, 0, &fake_speech(70_000));
        got.extend(s.flush());
        assert!(got.len() >= 3);
        for pair in got.windows(2) {
            assert_eq!(pair[0].end_at, pair[1].start_at);
        }
        assert!(got.iter().all(|u| u.pcm.len() <= 30 * 16_000));
    }
}

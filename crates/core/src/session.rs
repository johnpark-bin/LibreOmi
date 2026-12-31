//! 녹음 세션 상태 머신. 시계와 입출력이 없다: 엔진이 시각과 사건을 넣고 [`Effect`]를 실행한다.
//! 상태 그림은 docs/03-architecture.md §4에 있다.

use std::mem;

use crate::{
    model::{Segment, Source, new_id},
    protocol::ButtonEvent,
    settings::ButtonAction,
};

pub const SILENCE_MS: i64 = 120_000;
/// 질문을 끝낸 뒤 꼬리 조각을 기다리는 시간.
pub const ASK_TAIL_MS: i64 = 1_500;
/// 그때까지 들은 것이 없거나 아직 전사 중인 말이 있으면 더 기다리는 상한. 전사기는 말이 끝나고 잠잠해져야
/// 조각을 내므로, 누른 뒤에도 소리가 이어지면 꼬리 시간보다 늦는다.
pub const ASK_WAIT_MS: i64 = 10_000;
/// 정지한 뒤 전사기의 남은 조각을 기다리는 시간.
pub const STOP_WAIT_MS: i64 = 10_000;
/// 쉬는 중의 싱글탭은 플랫폼에 시작을 부탁한다. 이보다 늦게 시작된 세션은 그 탭과 무관하다.
const ASK_ON_START_MS: i64 = 30_000;

/// 기본 장시간 무음 알림 시간(15분, 수동 세션 전용).
pub const DEFAULT_IDLE_REMINDER_MS: i64 = 15 * 60_000;

/// 세션 분할 모드. Omi 기본값은 `AutoSilence`, macOS 회의 기본값은 `Manual`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionMode {
    #[default]
    AutoSilence,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Starting,
    Listening,
    Asking,
    Answering,
    Stopping,
}

/// 전사기의 상태. 화면이 "듣는 중"과 "듣지만 전사는 밀림"을 구분하게 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Ready,
    /// 끊겨서 다시 잇는 중이거나 포기했다. 오디오는 녹음 파일에 쌓인다.
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Haptic {
    Short,
    Medium,
    Long,
}

/// 버튼 조작의 결과로 알릴 것. 문구는 플랫폼이 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Saving,
    NothingToSave,
    QuestionUnheard,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// 전사기를 연다. 결과는 `opened`나 `open_failed`로 알린다.
    OpenTranscriber,
    /// 더 보낼 오디오가 없다고 알린다. 끝나면 `transcriber_closed`.
    FinishTranscriber,
    /// 전사기를 버린다. 이 대화에서 전사하지 못한 오디오는 녹음 파일로 남긴다.
    CloseTranscriber(String),
    /// 조각을 바로 저장한다.
    KeepSegment(String, Segment),
    /// 대화를 저장하고 마무리 작업을 등록한다.
    SaveConversation(String, Vec<Segment>),
    /// 이 대화에 쌓던 오디오가 있으면 닫고 전사 작업을 등록한다.
    CloseSpool,
    Ask(String),
    Haptic(Haptic),
    Notice(Notice),
    /// 녹음을 시작해 달라고 플랫폼에 부탁한다.
    RequestStart,
    /// 녹음 시작/중단(일시 중지 토글)을 플랫폼에 부탁한다.
    ToggleRecording,
    /// 수동 세션에서 장시간 무음이 이어졌다(세션은 자르지 않는다).
    IdleRecordingReminder {
        elapsed_ms: i64,
    },
    /// 상태나 조각이 바뀌었다.
    Changed,
}

#[derive(Debug)]
pub struct Session {
    state: State,
    link: Link,
    source: Source,
    mode: SessionMode,
    paused: bool,
    idle_reminder_ms: i64,
    idle_reminder_at: Option<i64>,
    last_activity_at: Option<i64>,
    conversation_id: String,
    segments: Vec<Segment>,
    question: String,
    /// 전사기가 아직 조각으로 내지 않은 말이 있다.
    speaking: bool,
    silence_at: Option<i64>,
    ask_until: Option<i64>,
    /// 질문을 끝내려고 누른 때.
    asked_at: Option<i64>,
    stop_at: Option<i64>,
    ask_on_start: Option<i64>,
    recording_paused: bool,
    out: Vec<Effect>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            state: State::Idle,
            link: Link::Connecting,
            source: Source::Omi,
            mode: SessionMode::AutoSilence,
            paused: false,
            idle_reminder_ms: DEFAULT_IDLE_REMINDER_MS,
            idle_reminder_at: None,
            last_activity_at: None,
            conversation_id: new_id(),
            segments: Vec::new(),
            question: String::new(),
            speaking: false,
            silence_at: None,
            ask_until: None,
            asked_at: None,
            stop_at: None,
            ask_on_start: None,
            recording_paused: false,
            out: Vec::new(),
        }
    }
}

impl Session {
    pub fn state(&self) -> State {
        self.state
    }

    pub fn link(&self) -> Link {
        self.link
    }

    pub fn source(&self) -> Source {
        self.source
    }

    pub fn mode(&self) -> SessionMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: SessionMode) {
        self.mode = mode;
        if mode == SessionMode::Manual {
            self.silence_at = None;
        } else {
            self.paused = false;
            self.idle_reminder_at = None;
        }
    }

    pub fn set_idle_reminder_ms(&mut self, ms: i64) {
        self.idle_reminder_ms = ms.max(0);
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// 수동 세션에서 같은 대화 ID를 유지한 채 녹음 입력만 일시 중지한다.
    pub fn pause(&mut self, _now: i64) -> bool {
        if self.mode != SessionMode::Manual || self.state != State::Listening || self.paused {
            return false;
        }
        self.paused = true;
        self.idle_reminder_at = None;
        self.out.push(Effect::Changed);
        true
    }

    /// 일시 중지된 수동 세션을 같은 대화 ID로 재개한다.
    pub fn resume(&mut self, now: i64) -> bool {
        if !self.paused || self.state != State::Listening {
            return false;
        }
        self.paused = false;
        self.schedule_idle_reminder(now);
        self.out.push(Effect::Changed);
        true
    }

    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// 지금 들어온 오디오를 전사할 것인가. 답변 중이거나 수동 일시 중지 중이면 전사하지 않는다.
    pub fn wants_audio(&self) -> bool {
        !self.paused
            && matches!(
                self.state,
                State::Starting | State::Listening | State::Asking
            )
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        mem::take(&mut self.out)
    }

    /// 가장 이른 시간 제한. 이때 `tick`을 부른다.
    pub fn deadline(&self) -> Option<i64> {
        [
            self.silence_at,
            self.idle_reminder_at,
            self.ask_until,
            self.stop_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// 쉬는 중이 아니면 `false`이고 아무 일도 하지 않는다.
    pub fn start(&mut self, source: Source) -> bool {
        if self.state != State::Idle {
            return false;
        }
        self.source = source;
        self.link = Link::Connecting;
        self.speaking = false;
        self.new_conversation();
        self.out.push(Effect::OpenTranscriber);
        self.enter(State::Starting);
        true
    }

    pub fn opened(&mut self, now: i64) {
        if self.state != State::Starting {
            return;
        }
        self.paused = false;
        self.last_activity_at = Some(now);
        if self.mode == SessionMode::Manual {
            self.schedule_idle_reminder(now);
        }
        self.enter(State::Listening);
        if self
            .ask_on_start
            .take()
            .is_some_and(|at| now - at < ASK_ON_START_MS)
        {
            self.begin_question();
        }
    }

    pub fn open_failed(&mut self) {
        if matches!(self.state, State::Starting | State::Stopping) {
            self.end();
        }
    }

    pub fn set_link(&mut self, link: Link) {
        if self.state != State::Idle && self.link != link {
            self.link = link;
            self.out.push(Effect::Changed);
        }
    }

    pub fn set_recording_paused(&mut self, paused: bool) {
        self.recording_paused = paused;
        if paused {
            self.ask_on_start = None;
        }
    }

    pub fn stop(&mut self, now: i64) {
        self.ask_on_start = None;
        self.paused = false;
        self.idle_reminder_at = None;
        match self.state {
            State::Idle | State::Stopping => {}
            // 아직 전사기가 없다. 늦게 열리면 엔진이 버린다.
            State::Starting => self.end(),
            _ => {
                self.silence_at = None;
                self.clear_question();
                if self.link == Link::Ready {
                    self.stop_at = Some(now + STOP_WAIT_MS);
                    self.out.push(Effect::FinishTranscriber);
                    self.enter(State::Stopping);
                } else {
                    // 기다려도 올 조각이 없다. 오디오는 녹음 파일에 있다.
                    self.end();
                }
            }
        }
    }

    /// 전사기가 끝났다. 정지 중이 아니면 더 전사할 수 없으니 오디오만 쌓는다.
    pub fn transcriber_closed(&mut self) {
        match self.state {
            State::Stopping => self.end(),
            _ => self.set_link(Link::Down),
        }
    }

    /// 전사 중인 말의 자막. 비어 있으면 그 말이 끝났다.
    pub fn partial(&mut self, text: &str) {
        self.speaking = !text.trim().is_empty();
    }

    pub fn segment(&mut self, segment: Segment, now: i64) {
        self.speaking = false;
        if matches!(self.state, State::Idle | State::Starting) || segment.text.trim().is_empty() {
            return;
        }
        // 질문도 방에서 한 말이므로 대화에 함께 남긴다.
        if self.state == State::Asking {
            let tail = self.asked_at.map(|at| at + ASK_TAIL_MS);
            // 누르고 한참 뒤에 시작한 말은 질문이 아니다.
            if tail.is_none_or(|end| segment.start_at.is_none_or(|at| at <= end)) {
                self.question.push(' ');
                self.question.push_str(&segment.text);
            }
            // 기다리던 말이 왔다. 질문이 아닌 말이어도 그 앞의 말은 다 들었다.
            if tail.is_some_and(|end| end < now) && !self.question.is_empty() {
                self.ask_until = Some(now);
            }
        }
        if self.state != State::Stopping {
            if self.mode == SessionMode::AutoSilence {
                self.silence_at = Some(now + SILENCE_MS);
            } else {
                self.last_activity_at = Some(now);
                self.schedule_idle_reminder(now);
            }
        }
        self.out.push(Effect::KeepSegment(
            self.conversation_id.clone(),
            segment.clone(),
        ));
        self.keep(segment);
    }

    /// 나중에 전사된 녹음의 조각을 진행 중인 대화에 넣는다. 저장은 부르는 쪽이 이미 했다. 침묵 시간은
    /// 바꾸지 않는다.
    pub fn late_segments(&mut self, segments: Vec<Segment>, now: i64) {
        for segment in segments {
            self.keep(segment);
        }
        if !self.segments.is_empty() && self.state != State::Stopping {
            self.silence_at.get_or_insert(now + SILENCE_MS);
        }
    }

    fn keep(&mut self, segment: Segment) {
        if segment.start_at.is_some()
            && self.segments.iter().any(|s| {
                s.start_at == segment.start_at
                    && s.end_at == segment.end_at
                    && s.text == segment.text
            })
        {
            return;
        }
        let at = self
            .segments
            .partition_point(|s| s.start_at <= segment.start_at);
        self.segments.insert(at, segment);
        self.out.push(Effect::Changed);
    }

    /// 침묵을 기다리지 않고 저장한다. 질문 중이면 질문은 이어진다.
    pub fn save_now(&mut self) -> bool {
        if self.segments.is_empty()
            || !matches!(
                self.state,
                State::Listening | State::Asking | State::Answering
            )
        {
            return false;
        }
        self.finish_conversation();
        self.new_conversation();
        self.out.push(Effect::Changed);
        true
    }

    pub fn button(&mut self, event: ButtonEvent, now: i64) {
        let action = match event {
            ButtonEvent::SingleTap => ButtonAction::Ask,
            ButtonEvent::DoubleTap => ButtonAction::SaveConversation,
            ButtonEvent::LongPressStart
            | ButtonEvent::SingleTapRelease
            | ButtonEvent::LongPressEnd
            | ButtonEvent::Unknown => return,
        };
        self.button_action(action, now);
    }

    pub fn button_action(&mut self, action: ButtonAction, now: i64) {
        match (action, self.state) {
            (ButtonAction::None, _) => {}
            (
                ButtonAction::SaveConversation,
                State::Listening | State::Asking | State::Answering,
            ) => {
                self.out.push(Effect::Haptic(Haptic::Long));
                let notice = if self.save_now() {
                    Notice::Saving
                } else {
                    Notice::NothingToSave
                };
                self.out.push(Effect::Notice(notice));
            }
            (ButtonAction::SaveConversation, State::Idle) => {
                self.out.push(Effect::Haptic(Haptic::Long));
                self.out.push(Effect::Notice(Notice::NothingToSave));
            }
            (ButtonAction::Ask, State::Idle) => {
                self.ask_on_start = (!self.recording_paused).then_some(now);
                self.out.push(Effect::RequestStart);
            }
            (ButtonAction::Ask, State::Starting) => {
                if !self.recording_paused {
                    self.ask_on_start = Some(now);
                }
            }
            (ButtonAction::Ask, State::Listening) => self.begin_question(),
            (ButtonAction::Ask, State::Asking) if self.asked_at.is_none() => {
                self.out.push(Effect::Haptic(Haptic::Short));
                self.ask_until = Some(now + ASK_TAIL_MS);
                self.asked_at = Some(now);
            }
            (ButtonAction::ToggleRecording, State::Stopping) => {}
            (ButtonAction::ToggleRecording, _) => {
                self.clear_question();
                self.out.push(Effect::ToggleRecording);
            }
            _ => {}
        }
    }

    /// 답변이 왔거나 실패했다.
    pub fn answered(&mut self) {
        if self.state == State::Answering {
            self.enter(State::Listening);
        }
    }

    pub fn tick(&mut self, now: i64) {
        let due = |at: &mut Option<i64>| at.take_if(|at| *at <= now).is_some();
        if due(&mut self.ask_until) {
            let give_up = self.asked_at.map_or(now, |at| at + ASK_WAIT_MS);
            if now < give_up && (self.speaking || self.question.is_empty()) {
                self.ask_until = Some(give_up);
            } else if !self.question.is_empty() {
                let question = mem::take(&mut self.question).trim().to_owned();
                self.asked_at = None;
                self.out.push(Effect::Ask(question));
                self.enter(State::Answering);
            } else {
                self.asked_at = None;
                self.out.push(Effect::Notice(Notice::QuestionUnheard));
                self.enter(State::Listening);
            }
        }
        if due(&mut self.silence_at) && self.mode == SessionMode::AutoSilence {
            self.save_now();
        }
        if due(&mut self.idle_reminder_at) && self.mode == SessionMode::Manual && !self.paused {
            let elapsed_ms = now.saturating_sub(self.last_activity_at.unwrap_or(now));
            self.out.push(Effect::IdleRecordingReminder { elapsed_ms });
        }
        if due(&mut self.stop_at) {
            self.end();
        }
    }

    fn schedule_idle_reminder(&mut self, now: i64) {
        self.idle_reminder_at = (self.mode == SessionMode::Manual && self.idle_reminder_ms > 0)
            .then_some(now + self.idle_reminder_ms);
    }

    fn begin_question(&mut self) {
        self.question.clear();
        self.asked_at = None;
        self.out.push(Effect::Haptic(Haptic::Medium));
        self.enter(State::Asking);
    }

    fn finish_conversation(&mut self) {
        self.out.push(Effect::CloseSpool);
        if !self.segments.is_empty() {
            self.out.push(Effect::SaveConversation(
                self.conversation_id.clone(),
                mem::take(&mut self.segments),
            ));
        }
        self.silence_at = None;
    }

    fn new_conversation(&mut self) {
        self.conversation_id = new_id();
        self.segments.clear();
        self.silence_at = None;
        self.idle_reminder_at = None;
        self.paused = false;
    }

    fn clear_question(&mut self) {
        self.ask_on_start = None;
        self.ask_until = None;
        self.asked_at = None;
        self.question.clear();
    }

    fn end(&mut self) {
        self.out
            .push(Effect::CloseTranscriber(self.conversation_id.clone()));
        self.finish_conversation();
        self.new_conversation();
        self.clear_question();
        self.stop_at = None;
        self.enter(State::Idle);
    }

    fn enter(&mut self, state: State) {
        self.state = state;
        self.out.push(Effect::Changed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(text: &str, at: i64) -> Segment {
        Segment {
            text: text.into(),
            speaker_id: 0,
            start: 0.0,
            end: 0.0,
            is_user: false,
            start_at: Some(at),
            end_at: Some(at + 1_000),
            raw_text: None,
            user_edited: false,
        }
    }

    fn listening() -> Session {
        let mut s = Session::default();
        assert!(s.start(Source::Omi));
        s.opened(0);
        s.set_link(Link::Ready);
        s.take_effects();
        s
    }

    fn saved(effects: &[Effect]) -> Vec<Vec<&str>> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::SaveConversation(_, segments) => {
                    Some(segments.iter().map(|s| s.text.as_str()).collect())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn stopping_waits_for_the_last_segment() {
        let mut s = listening();
        s.segment(segment("앞", 0), 0);
        s.stop(5_000);
        assert_eq!(s.state(), State::Stopping);
        assert!(!s.wants_audio());
        assert!(s.take_effects().contains(&Effect::FinishTranscriber));
        s.segment(segment("꼬리", 4_000), 5_500);
        s.transcriber_closed();
        assert_eq!(s.state(), State::Idle);
        assert_eq!(saved(&s.take_effects()), [["앞", "꼬리"]]);
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn a_transcriber_that_never_finishes_does_not_block_stopping() {
        let mut s = listening();
        s.segment(segment("앞", 0), 0);
        s.stop(5_000);
        assert_eq!(s.deadline(), Some(5_000 + STOP_WAIT_MS));
        s.tick(5_000 + STOP_WAIT_MS);
        assert_eq!(s.state(), State::Idle);
        assert_eq!(saved(&s.take_effects()), [["앞"]]);

        // 끊겨 있으면 기다리지 않는다.
        let mut s = listening();
        s.set_link(Link::Down);
        s.stop(0);
        assert_eq!(s.state(), State::Idle);
        assert!(s.take_effects().contains(&Effect::CloseSpool));
    }

    #[test]
    fn stop_while_starting_and_a_failed_start_return_to_idle() {
        let mut s = Session::default();
        s.start(Source::PhoneMic);
        assert!(!s.start(Source::Omi), "두 번 시작하지 않는다");
        s.stop(0);
        assert_eq!(s.state(), State::Idle);
        s.opened(1);
        assert_eq!(s.state(), State::Idle, "늦게 열린 전사기가 되살리지 않는다");

        s.start(Source::Omi);
        s.open_failed();
        assert_eq!(s.state(), State::Idle);
        assert!(saved(&s.take_effects()).is_empty());
    }

    #[test]
    fn silence_saves_and_keeps_listening() {
        let mut s = listening();
        assert_eq!(s.deadline(), None, "조각이 없으면 침묵도 재지 않는다");
        s.segment(segment("하나", 0), 1_000);
        s.segment(segment("둘", 50_000), 60_000);
        let first = s.conversation_id().to_owned();
        s.tick(60_000 + SILENCE_MS - 1);
        assert!(saved(&s.take_effects()).is_empty());
        s.tick(60_000 + SILENCE_MS);
        assert_eq!(saved(&s.take_effects()), [["하나", "둘"]]);
        assert_eq!(s.state(), State::Listening);
        assert_ne!(s.conversation_id(), first);
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn a_question_goes_to_the_assistant_and_the_conversation() {
        let mut s = listening();
        s.button(ButtonEvent::SingleTap, 0);
        assert_eq!(s.state(), State::Asking);
        s.segment(segment("지금", 0), 500);
        s.button(ButtonEvent::SingleTap, 1_000);
        s.button(ButtonEvent::SingleTap, 1_100);
        s.segment(segment("몇 시야", 600), 2_000);
        assert_eq!(s.deadline(), Some(1_000 + ASK_TAIL_MS));
        s.tick(2_500);
        assert_eq!(s.state(), State::Answering);
        assert!(!s.wants_audio());
        let effects = s.take_effects();
        assert!(effects.contains(&Effect::Ask("지금 몇 시야".into())));
        assert_eq!(
            effects
                .iter()
                .filter(|e| **e == Effect::Haptic(Haptic::Short))
                .count(),
            1
        );
        s.button(ButtonEvent::SingleTap, 2_600);
        assert_eq!(s.state(), State::Answering);
        s.answered();
        assert_eq!(s.state(), State::Listening);
        assert_eq!(s.segments().len(), 2);
    }

    #[test]
    fn an_unheard_question_is_reported_and_a_late_answer_does_not_revive() {
        let mut s = listening();
        s.button(ButtonEvent::SingleTap, 0);
        s.button(ButtonEvent::SingleTap, 100);
        s.tick(100 + ASK_TAIL_MS);
        assert_eq!(s.state(), State::Asking);
        assert_eq!(s.deadline(), Some(100 + ASK_WAIT_MS));
        s.tick(100 + ASK_WAIT_MS);
        assert_eq!(s.state(), State::Listening);
        assert!(
            s.take_effects()
                .contains(&Effect::Notice(Notice::QuestionUnheard))
        );

        s.button(ButtonEvent::SingleTap, 0);
        s.segment(segment("질문", 0), 0);
        s.button(ButtonEvent::SingleTap, 0);
        s.tick(ASK_TAIL_MS);
        s.stop(2_000);
        s.transcriber_closed();
        s.answered();
        assert_eq!(s.state(), State::Idle);
    }

    /// 실기기에서 잰 시각. 누르고 1.1초 뒤에야 발화가 끝나 조각이 꼬리 시간을 넘겨 왔다.
    #[test]
    fn a_question_transcribed_after_the_tail_is_still_asked() {
        let mut s = listening();
        s.button(ButtonEvent::SingleTap, 0);
        s.button(ButtonEvent::SingleTap, 5_400);
        s.tick(5_400 + ASK_TAIL_MS);
        // 기다리는 동안 또 눌러도 처음부터 다시 듣지 않는다.
        s.button(ButtonEvent::SingleTap, 7_000);
        s.segment(segment("오늘 뭐 했어", 0), 7_400);
        s.tick(s.deadline().unwrap());
        assert_eq!(s.state(), State::Answering);
        let effects = s.take_effects();
        assert!(effects.contains(&Effect::Ask("오늘 뭐 했어".into())));
        assert!(!effects.contains(&Effect::Notice(Notice::QuestionUnheard)));
    }

    /// 말 중간에 쉬면 앞부분만 먼저 조각이 된다. 나머지가 전사되는 동안은 묻지 않는다.
    #[test]
    fn a_question_still_being_transcribed_is_not_cut_short() {
        let asked = |s: &mut Session| {
            s.take_effects().into_iter().find_map(|e| match e {
                Effect::Ask(question) => Some(question),
                _ => None,
            })
        };
        let half_heard = || {
            let mut s = listening();
            s.button(ButtonEvent::SingleTap, 0);
            s.segment(segment("오늘 회의에서", 100), 1_000);
            s.partial("정한");
            s.button(ButtonEvent::SingleTap, 2_000);
            s.tick(2_000 + ASK_TAIL_MS);
            assert_eq!(s.state(), State::Asking);
            s
        };
        let mut s = half_heard();
        s.segment(segment("정한 게 뭐야", 1_500), 4_000);
        s.tick(s.deadline().unwrap());
        assert_eq!(asked(&mut s).unwrap(), "오늘 회의에서 정한 게 뭐야");

        // 이어진 말이 질문 뒤에 시작한 것이면 들은 것까지만 바로 묻는다.
        let mut s = half_heard();
        s.segment(segment("다른 말", 4_000), 5_000);
        s.tick(5_000);
        assert_eq!(asked(&mut s).unwrap(), "오늘 회의에서");

        // 말이 끝나지 않아도 상한에서는 묻는다.
        let mut s = half_heard();
        s.tick(2_000 + ASK_WAIT_MS);
        assert_eq!(asked(&mut s).unwrap(), "오늘 회의에서");
    }

    #[test]
    fn talk_that_starts_after_the_question_is_not_part_of_it() {
        let mut s = listening();
        s.button(ButtonEvent::SingleTap, 0);
        s.button(ButtonEvent::SingleTap, 1_000);
        s.tick(1_000 + ASK_TAIL_MS);
        s.segment(segment("다른 말", 4_000), 6_000);
        assert_eq!(s.state(), State::Asking);
        s.tick(1_000 + ASK_WAIT_MS);
        assert_eq!(s.state(), State::Listening);
        assert_eq!(s.segments().len(), 1);
        assert!(
            s.take_effects()
                .contains(&Effect::Notice(Notice::QuestionUnheard))
        );
    }

    #[test]
    fn a_tap_while_idle_starts_and_asks() {
        let mut s = Session::default();
        s.button(ButtonEvent::SingleTap, 0);
        assert_eq!(s.take_effects(), [Effect::RequestStart]);
        s.start(Source::Omi);
        s.opened(3_000);
        assert_eq!(s.state(), State::Asking);

        let mut s = Session::default();
        s.button(ButtonEvent::SingleTap, 0);
        s.start(Source::Omi);
        s.opened(ASK_ON_START_MS);
        assert_eq!(s.state(), State::Listening, "오래된 탭은 잊는다");
    }

    #[test]
    fn double_tap_saves_without_dropping_the_question() {
        let mut s = listening();
        s.button(ButtonEvent::DoubleTap, 0);
        assert!(
            s.take_effects()
                .contains(&Effect::Notice(Notice::NothingToSave))
        );
        s.button(ButtonEvent::SingleTap, 0);
        s.segment(segment("질문", 0), 0);
        s.button(ButtonEvent::DoubleTap, 100);
        assert_eq!(s.state(), State::Asking);
        assert_eq!(saved(&s.take_effects()), [["질문"]]);
        s.button(ButtonEvent::SingleTap, 200);
        s.tick(200 + ASK_TAIL_MS);
        assert!(s.take_effects().contains(&Effect::Ask("질문".into())));
        for event in [
            ButtonEvent::LongPressStart,
            ButtonEvent::SingleTapRelease,
            ButtonEvent::LongPressEnd,
            ButtonEvent::Unknown,
        ] {
            s.button(event, 0);
            assert!(s.take_effects().is_empty());
        }
    }

    #[test]
    fn button_actions_cover_every_state_and_action() {
        let make = |state: State, paused: bool| {
            let mut s = Session::default();
            match state {
                State::Idle => {}
                State::Starting => {
                    s.start(Source::Omi);
                }
                State::Listening => {
                    s.start(Source::Omi);
                    s.opened(0);
                    s.set_link(Link::Ready);
                }
                State::Asking => {
                    s.start(Source::Omi);
                    s.opened(0);
                    s.set_link(Link::Ready);
                    s.button_action(ButtonAction::Ask, 0);
                }
                State::Answering => {
                    s.start(Source::Omi);
                    s.opened(0);
                    s.set_link(Link::Ready);
                    s.button_action(ButtonAction::Ask, 0);
                    s.segment(segment("질문", 0), 0);
                    s.button_action(ButtonAction::Ask, 100);
                    s.tick(100 + ASK_TAIL_MS);
                }
                State::Stopping => {
                    s.start(Source::Omi);
                    s.opened(0);
                    s.set_link(Link::Ready);
                    s.stop(0);
                }
            }
            s.set_recording_paused(paused);
            s.take_effects();
            assert_eq!(s.state(), state);
            s
        };

        for state in [
            State::Idle,
            State::Starting,
            State::Listening,
            State::Asking,
            State::Answering,
            State::Stopping,
        ] {
            for paused in [false, true] {
                // None: 아무 반응 없음.
                let mut s = make(state, paused);
                s.button_action(ButtonAction::None, 500);
                assert!(s.take_effects().is_empty(), "{state:?} paused={paused}");

                // ToggleRecording: Stopping 외에는 효과 방출(중복 햅틱 없음).
                let mut s = make(state, paused);
                s.button_action(ButtonAction::ToggleRecording, 500);
                let expected = if state == State::Stopping {
                    vec![]
                } else {
                    vec![Effect::ToggleRecording]
                };
                assert_eq!(s.take_effects(), expected, "{state:?} paused={paused}");

                // SaveConversation: Starting/Stopping은 무시, 나머지는 Haptic::Long + Notice.
                let mut s = make(state, paused);
                s.button_action(ButtonAction::SaveConversation, 500);
                let effects = s.take_effects();
                match state {
                    State::Starting | State::Stopping => {
                        assert!(effects.is_empty(), "{state:?} paused={paused}");
                    }
                    State::Idle => {
                        assert_eq!(
                            effects,
                            [
                                Effect::Haptic(Haptic::Long),
                                Effect::Notice(Notice::NothingToSave),
                            ],
                            "{state:?} paused={paused}"
                        );
                    }
                    State::Listening | State::Asking | State::Answering => {
                        assert!(effects.contains(&Effect::Haptic(Haptic::Long)));
                        assert!(
                            effects.iter().any(|e| matches!(e, Effect::Notice(_))),
                            "{state:?} paused={paused}: {effects:?}"
                        );
                        assert_eq!(s.state(), state, "저장해도 상태는 유지");
                    }
                }

                // Ask: 상태와 일시 중지 여부에 따른 전이.
                let mut s = make(state, paused);
                s.button_action(ButtonAction::Ask, 500);
                let effects = s.take_effects();
                match state {
                    State::Idle => {
                        assert_eq!(effects, [Effect::RequestStart], "paused={paused}");
                        s.start(Source::Omi);
                        s.opened(600);
                        assert_eq!(
                            s.state(),
                            if paused {
                                State::Listening
                            } else {
                                State::Asking
                            },
                            "paused={paused}"
                        );
                    }
                    State::Starting => {
                        assert!(effects.is_empty());
                        s.opened(600);
                        assert_eq!(
                            s.state(),
                            if paused {
                                State::Listening
                            } else {
                                State::Asking
                            },
                            "paused={paused}"
                        );
                    }
                    State::Listening => {
                        assert_eq!(s.state(), State::Asking);
                        assert_eq!(effects, [Effect::Haptic(Haptic::Medium), Effect::Changed]);
                    }
                    State::Asking => {
                        assert_eq!(effects, [Effect::Haptic(Haptic::Short)]);
                        assert_eq!(s.deadline(), Some(500 + ASK_TAIL_MS));
                    }
                    State::Answering | State::Stopping => {
                        assert!(effects.is_empty(), "{state:?} paused={paused}");
                    }
                }
            }
        }
    }

    #[test]
    fn toggle_recording_while_asking_clears_pending_question() {
        let mut s = listening();
        s.button_action(ButtonAction::Ask, 0);
        s.segment(segment("오늘 일정", 0), 100);
        s.button_action(ButtonAction::Ask, 200);
        assert_eq!(s.deadline(), Some(200 + ASK_TAIL_MS));
        s.take_effects();

        s.button_action(ButtonAction::ToggleRecording, 300);
        assert_eq!(s.take_effects(), [Effect::ToggleRecording]);
        assert_eq!(
            s.deadline(),
            Some(100 + SILENCE_MS),
            "질문 종료 타이머가 비워지고 침묵 타이머만 남아야 한다"
        );

        s.tick(200 + ASK_WAIT_MS);
        let after_tick = s.take_effects();
        assert!(!after_tick.iter().any(|e| matches!(e, Effect::Ask(_))));
        assert!(
            !after_tick
                .iter()
                .any(|e| matches!(e, Effect::Notice(Notice::QuestionUnheard)))
        );

        s.stop(400);
        s.transcriber_closed();
        assert_eq!(s.state(), State::Idle);
        let end_effects = s.take_effects();
        assert_eq!(saved(&end_effects), [["오늘 일정"]]);
        assert!(!end_effects.iter().any(|e| matches!(e, Effect::Ask(_))));
    }

    #[test]
    fn toggle_recording_from_starting_clears_ask_on_start() {
        let mut s = Session::default();
        s.button_action(ButtonAction::Ask, 0);
        s.start(Source::Omi);
        s.take_effects();

        s.button_action(ButtonAction::ToggleRecording, 100);
        assert_eq!(s.take_effects(), [Effect::ToggleRecording]);
        s.opened(200);
        assert_eq!(s.state(), State::Listening, "질문 대기가 남지 않아야 한다");
    }

    #[test]
    fn paused_ask_clears_prior_ask_on_start() {
        let mut s = Session::default();
        s.button_action(ButtonAction::Ask, 0);
        assert_eq!(s.take_effects(), [Effect::RequestStart]);
        s.set_recording_paused(true);
        s.button_action(ButtonAction::Ask, 100);
        assert_eq!(s.take_effects(), [Effect::RequestStart]);

        s.start(Source::Omi);
        s.opened(200);
        assert_eq!(s.state(), State::Listening);
    }

    #[test]
    fn a_failed_transcriber_keeps_the_session_and_late_segments_sort_in() {
        let mut s = listening();
        s.segment(segment("셋", 30_000), 30_000);
        s.transcriber_closed();
        assert_eq!((s.state(), s.link()), (State::Listening, Link::Down));
        assert!(s.wants_audio());
        s.late_segments(vec![segment("하나", 0), segment("넷", 40_000)], 90_000);
        let texts: Vec<_> = s.segments().iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["하나", "셋", "넷"]);
        assert_eq!(s.deadline(), Some(30_000 + SILENCE_MS));
    }

    #[test]
    fn manual_mode_does_not_split_on_silence_supports_pause_and_reminds_once() {
        let mut s = Session::default();
        s.set_mode(SessionMode::Manual);
        s.set_idle_reminder_ms(15 * 60_000);
        assert!(s.start(Source::PhoneMic));
        s.opened(0);
        let conv_id = s.conversation_id().to_owned();
        s.take_effects();

        s.segment(segment("첫 발화", 1_000), 1_000);
        assert_eq!(s.deadline(), Some(1_000 + 15 * 60_000));
        // 2분 침묵이 지나도 절대 대화를 분할하지 않는다.
        s.tick(1_000 + SILENCE_MS + 10_000);
        assert_eq!(s.conversation_id(), conv_id);
        assert_eq!(s.segments().len(), 1);
        assert!(
            !s.take_effects()
                .iter()
                .any(|e| matches!(e, Effect::SaveConversation(..)))
        );

        // 일시 중지/재개 시 같은 대화 ID 유지 및 wants_audio 토글.
        assert!(s.pause(200_000));
        assert!(s.is_paused());
        assert!(!s.wants_audio());
        assert_eq!(s.conversation_id(), conv_id);
        assert!(s.resume(300_000));
        assert!(!s.is_paused());
        assert!(s.wants_audio());

        // 무음 알림은 1회만 방출되며 대화를 자르지 않는다.
        s.tick(300_000 + 15 * 60_000);
        let effects = s.take_effects();
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::IdleRecordingReminder { .. }))
        );
        assert_eq!(s.conversation_id(), conv_id);
        s.tick(300_000 + 30 * 60_000);
        assert!(s.take_effects().is_empty());

        // 일시 중지 상태에서 Stop 호출 시 정상 마무리.
        assert!(s.pause(400_000));
        s.stop(401_000);
        assert!(!s.is_paused());
    }
}

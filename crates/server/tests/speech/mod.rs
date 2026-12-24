/// VAD가 말로 듣는 합성음. 0.22초마다 마찰음 하나와 모음 하나를 내고, 모음은 성대 펄스를 포먼트
/// 공진기에 통과시켜 만든다. 실제 음성은 저장소에 넣지 않는다.
pub fn fake_speech(ms: usize) -> Vec<i16> {
    const VOWELS: [[f32; 3]; 5] = [
        [800.0, 1_300.0, 2_700.0],
        [300.0, 2_300.0, 3_000.0],
        [500.0, 900.0, 2_500.0],
        [500.0, 1_900.0, 2_600.0],
        [350.0, 800.0, 2_400.0],
    ];
    const SYLLABLE: usize = 3_520;
    let mut state = [[0.0f32; 2]; 3];
    let (mut phase, mut noise) = (0.0f32, 1u32);
    (0..ms * 16)
        .map(|i| {
            let (syllable, at) = (i / SYLLABLE, (i % SYLLABLE) as f32 / SYLLABLE as f32);
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = (noise >> 16) as f32 / 32_768.0 - 1.0;
            let voiced = (0.2..0.9).contains(&at);
            phase += (150.0 - 40.0 * at + 10.0 * (syllable % 4) as f32) / 16_000.0;
            let pulse = if phase >= 1.0 { 1.0 } else { 0.0 };
            phase %= 1.0;
            let source = if voiced { pulse } else { 0.0 };
            let mut out = 0.0;
            for (s, f) in state.iter_mut().zip(VOWELS[syllable % VOWELS.len()]) {
                let r = (-std::f32::consts::PI * 80.0 / 16_000.0).exp();
                let turn = (std::f32::consts::TAU * f / 16_000.0).cos();
                *s = [source + 2.0 * r * turn * s[0] - r * r * s[1], s[0]];
                out += s[0];
            }
            let fricative = if at < 0.2 { hiss * 0.3 } else { hiss * 0.01 };
            ((out + fricative) * 3_000.0).clamp(-30_000.0, 30_000.0) as i16
        })
        .collect()
}

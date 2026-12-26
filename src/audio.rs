// Offline synthesized wooden chess audio stored as in-memory PCM WAV buffers.
// On Windows, plays via winmm.dll PlaySoundW with zero external DLL dependencies.

#[derive(Copy, Clone)]
pub enum SoundKind {
    Move,
    Capture,
    Castle,
    Check,
    Promote,
    GameOver,
}

pub struct SoundEngine {
    move_wav: Vec<u8>,
    capture_wav: Vec<u8>,
    castle_wav: Vec<u8>,
    check_wav: Vec<u8>,
    promote_wav: Vec<u8>,
    gameover_wav: Vec<u8>,
}

const SAMPLE_RATE: u32 = 22_050;

fn encode_wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn add_wood_tap(buf: &mut [f32], start_s: f32, freq: f32, pitch_end: f32, vol: f32, dur_s: f32) {
    let start = (start_s * SAMPLE_RATE as f32) as usize;
    let len = (dur_s * SAMPLE_RATE as f32) as usize;
    let mut phase = 0.0f32;
    let mut rng = 0x1234_5678u32;

    for i in 0..len {
        let idx = start + i;
        if idx >= buf.len() {
            break;
        }
        let t = i as f32 / SAMPLE_RATE as f32;
        let frac = t / dur_s;
        let f = freq * (pitch_end / freq).powf(frac.min(1.0));
        phase += f / SAMPLE_RATE as f32;
        let tri = 4.0 * (phase.fract() - 0.5).abs() - 1.0;
        let env = (t / 0.003).min(1.0) * (-t * 42.0).exp();

        // Crisp wooden click transient
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let click_env = (-t * 140.0).exp();

        buf[idx] += (tri * env + noise * click_env * 0.28) * vol;
    }
}

fn add_tone(buf: &mut [f32], start_s: f32, freq: f32, vol: f32, dur_s: f32, decay: f32) {
    let start = (start_s * SAMPLE_RATE as f32) as usize;
    let len = (dur_s * SAMPLE_RATE as f32) as usize;
    for i in 0..len {
        let idx = start + i;
        if idx >= buf.len() {
            break;
        }
        let t = i as f32 / SAMPLE_RATE as f32;
        let env = (t / 0.012).min(1.0) * (-t * decay).exp();
        let s = (2.0 * std::f32::consts::PI * freq * t).sin();
        buf[idx] += s * env * vol;
    }
}

impl Default for SoundEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundEngine {
    pub fn new() -> Self {
        let mut mv = vec![0.0f32; (SAMPLE_RATE as f32 * 0.14) as usize];
        add_wood_tap(&mut mv, 0.0, 210.0, 88.0, 0.42, 0.09);

        let mut cap = vec![0.0f32; (SAMPLE_RATE as f32 * 0.18) as usize];
        add_wood_tap(&mut cap, 0.0, 265.0, 74.0, 0.52, 0.11);
        add_wood_tap(&mut cap, 0.028, 150.0, 62.0, 0.30, 0.09);

        let mut castle = vec![0.0f32; (SAMPLE_RATE as f32 * 0.25) as usize];
        add_wood_tap(&mut castle, 0.0, 195.0, 86.0, 0.40, 0.08);
        add_wood_tap(&mut castle, 0.11, 225.0, 92.0, 0.40, 0.09);

        let mut check = vec![0.0f32; (SAMPLE_RATE as f32 * 0.30) as usize];
        add_wood_tap(&mut check, 0.0, 230.0, 86.0, 0.40, 0.09);
        add_tone(&mut check, 0.01, 660.0, 0.18, 0.26, 12.0);

        let mut promote = vec![0.0f32; (SAMPLE_RATE as f32 * 0.35) as usize];
        add_tone(&mut promote, 0.0, 440.0, 0.18, 0.22, 12.0);
        add_tone(&mut promote, 0.045, 554.37, 0.18, 0.22, 12.0);
        add_tone(&mut promote, 0.09, 659.25, 0.20, 0.25, 10.0);

        let mut gameover = vec![0.0f32; (SAMPLE_RATE as f32 * 0.72) as usize];
        add_tone(&mut gameover, 0.0, 392.0, 0.15, 0.55, 5.5);
        add_tone(&mut gameover, 0.06, 493.88, 0.15, 0.55, 5.5);
        add_tone(&mut gameover, 0.12, 587.33, 0.17, 0.58, 5.0);

        Self {
            move_wav: encode_wav(&mv),
            capture_wav: encode_wav(&cap),
            castle_wav: encode_wav(&castle),
            check_wav: encode_wav(&check),
            promote_wav: encode_wav(&promote),
            gameover_wav: encode_wav(&gameover),
        }
    }

    pub fn play(&self, kind: SoundKind, enabled: bool) {
        if !enabled {
            return;
        }
        let wav = match kind {
            SoundKind::Move => &self.move_wav,
            SoundKind::Capture => &self.capture_wav,
            SoundKind::Castle => &self.castle_wav,
            SoundKind::Check => &self.check_wav,
            SoundKind::Promote => &self.promote_wav,
            SoundKind::GameOver => &self.gameover_wav,
        };
        play_wav_bytes(wav);
    }
}

#[cfg(target_os = "windows")]
fn play_wav_bytes(bytes: &[u8]) {
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundA(psz_sound: *const u8, hmod: isize, fdw_sound: u32) -> i32;
    }

    unsafe {
        PlaySoundA(bytes.as_ptr(), 0, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(not(target_os = "windows"))]
fn play_wav_bytes(_bytes: &[u8]) {
    // Graceful silent no-op on non-Windows hosts
}

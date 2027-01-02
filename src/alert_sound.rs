use crate::config::CitizenLinkSyncConfig;
use std::f32::consts::PI;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

const SAMPLE_RATE: u32 = 22_050;
static SOUND_PLAYING: AtomicBool = AtomicBool::new(false);

pub fn preset_index_from_id(id: &str) -> i32 {
    match id.trim().to_ascii_lowercase().as_str() {
        "medical" => 0,
        "siren" => 1,
        "chime" => 2,
        "beep" => 3,
        "custom" => 4,
        "off" => 5,
        _ => 0,
    }
}

pub fn preset_id_from_index(idx: i32) -> &'static str {
    match idx {
        1 => "siren",
        2 => "chime",
        3 => "beep",
        4 => "custom",
        5 => "off",
        _ => "medical",
    }
}

/// Plays the configured alert sound non-blockingly using the configured preset, volume, and optional custom WAV.
pub fn play_alert(cfg: &CitizenLinkSyncConfig, urgent: bool) {
    if !cfg.overlay_sound_alerts {
        return;
    }
    play_sound_direct(
        &cfg.alert_sound_preset,
        cfg.alert_sound_volume,
        &cfg.alert_sound_custom_path,
        urgent,
    );
}

/// Plays a specific preset/volume/custom file immediately (used for settings preview button as well).
pub fn play_sound_direct(preset: &str, volume: f32, custom_path: &str, urgent: bool) {
    let preset_clean = preset.trim().to_ascii_lowercase();
    let vol = volume.clamp(0.0, 1.0);
    if preset_clean == "off" || vol <= 0.001 {
        return;
    }

    let wav_bytes = if preset_clean == "custom" && !custom_path.trim().is_empty() {
        load_and_scale_wav(custom_path.trim(), vol)
            .unwrap_or_else(|| synthesize_preset_wav("medical", vol, urgent))
    } else {
        synthesize_preset_wav(&preset_clean, vol, urgent)
    };

    if wav_bytes.is_empty() {
        return;
    }

    if SOUND_PLAYING.swap(true, Ordering::SeqCst) {
        return;
    }

    thread::spawn(move || {
        play_wav_bytes_sync(&wav_bytes);
        SOUND_PLAYING.store(false, Ordering::SeqCst);
    });
}

#[cfg(windows)]
fn play_wav_bytes_sync(wav: &[u8]) {
    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(
            psz_sound: *const u16,
            hmod: *mut core::ffi::c_void,
            fdw_sound: u32,
        ) -> i32;
    }

    const SND_SYNC: u32 = 0x0000;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;

    unsafe {
        let _ = PlaySoundW(
            wav.as_ptr() as *const u16,
            std::ptr::null_mut(),
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(not(windows))]
fn play_wav_bytes_sync(_wav: &[u8]) {}

/// Generates a 16-bit mono PCM WAV buffer for one of the built-in alert presets.
pub fn synthesize_preset_wav(preset: &str, volume: f32, urgent: bool) -> Vec<u8> {
    let gain = volume.clamp(0.0, 1.0).powf(1.6) * 0.85;
    let mut samples: Vec<i16> = Vec::new();

    match preset {
        "siren" => {
            let cycles = if urgent { 2 } else { 1 };
            for _ in 0..cycles {
                push_sweep(&mut samples, 740.0, 988.0, 0.19, gain);
                push_sweep(&mut samples, 988.0, 740.0, 0.19, gain);
                push_silence(&mut samples, 0.05);
            }
        }
        "chime" => {
            push_chime(&mut samples, 587.33, 0.22, gain);
            push_silence(&mut samples, 0.04);
            push_chime(&mut samples, 880.0, if urgent { 0.34 } else { 0.22 }, gain);
        }
        "beep" => {
            let count = if urgent { 3 } else { 2 };
            for i in 0..count {
                push_tone(&mut samples, 780.0, 0.11, gain);
                if i + 1 < count {
                    push_silence(&mut samples, 0.08);
                }
            }
        }
        _ => {
            // "medical" default: urgent attention-seeking triple tone
            if urgent {
                push_tone(&mut samples, 880.0, 0.11, gain);
                push_silence(&mut samples, 0.05);
                push_tone(&mut samples, 660.0, 0.11, gain);
                push_silence(&mut samples, 0.05);
                push_tone(&mut samples, 880.0, 0.18, gain);
            } else {
                push_tone(&mut samples, 660.0, 0.11, gain * 0.85);
                push_silence(&mut samples, 0.05);
                push_tone(&mut samples, 880.0, 0.13, gain * 0.85);
            }
        }
    }

    encode_pcm16_wav(&samples, SAMPLE_RATE)
}

fn push_silence(out: &mut Vec<i16>, secs: f32) {
    let n = (SAMPLE_RATE as f32 * secs).round() as usize;
    out.extend(std::iter::repeat_n(0i16, n));
}

fn push_tone(out: &mut Vec<i16>, freq: f32, secs: f32, gain: f32) {
    let n = (SAMPLE_RATE as f32 * secs).round() as usize;
    let fade = (SAMPLE_RATE as f32 * 0.008).round().max(1.0) as usize;
    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE as f32;
        let env = envelope(i, n, fade);
        let sig = (2.0 * PI * freq * t).sin() + 0.18 * (4.0 * PI * freq * t).sin();
        let val = (sig / 1.18) * env * gain;
        out.push((val.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
    }
}

fn push_sweep(out: &mut Vec<i16>, start_hz: f32, end_hz: f32, secs: f32, gain: f32) {
    let n = (SAMPLE_RATE as f32 * secs).round() as usize;
    let fade = (SAMPLE_RATE as f32 * 0.008).round().max(1.0) as usize;
    let mut phase = 0.0f32;
    for i in 0..n {
        let p = i as f32 / n.max(1) as f32;
        let freq = start_hz + (end_hz - start_hz) * p;
        phase += 2.0 * PI * freq / SAMPLE_RATE as f32;
        let env = envelope(i, n, fade);
        let val = phase.sin() * env * gain;
        out.push((val.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
    }
}

fn push_chime(out: &mut Vec<i16>, freq: f32, secs: f32, gain: f32) {
    let n = (SAMPLE_RATE as f32 * secs).round() as usize;
    let attack = (SAMPLE_RATE as f32 * 0.006).round().max(1.0) as usize;
    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE as f32;
        let atk = if i < attack {
            i as f32 / attack as f32
        } else {
            1.0
        };
        let decay = (-t * 6.5).exp();
        let sig = (2.0 * PI * freq * t).sin() + 0.25 * (4.0 * PI * freq * t).sin();
        let val = (sig / 1.25) * atk * decay * gain;
        out.push((val.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
    }
}

#[inline]
fn envelope(i: usize, total: usize, fade: usize) -> f32 {
    if i < fade {
        i as f32 / fade as f32
    } else if i + fade >= total {
        total.saturating_sub(i) as f32 / fade as f32
    } else {
        1.0
    }
}

fn encode_pcm16_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // audio format = PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

fn load_and_scale_wav(path: &str, volume: f32) -> Option<Vec<u8>> {
    let mut bytes = fs::read(path).ok()?;
    scale_pcm_wav_in_place(&mut bytes, volume)?;
    Some(bytes)
}

/// Validates a RIFF/WAVE buffer and scales 16-bit signed or 8-bit unsigned PCM samples
/// perceptually by `volume.powf(1.6)`. Non-PCM WAVs pass through unchanged.
pub fn scale_pcm_wav_in_place(bytes: &mut [u8], volume: f32) -> Option<()> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let scale = volume.clamp(0.0, 1.0).powf(1.6);
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut bits_per_sample = 0u16;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start.saturating_add(chunk_size).min(bytes.len());

        if chunk_id == b"fmt " && payload_end - payload_start >= 16 {
            audio_format = u16::from_le_bytes([bytes[payload_start], bytes[payload_start + 1]]);
            bits_per_sample =
                u16::from_le_bytes([bytes[payload_start + 14], bytes[payload_start + 15]]);
        } else if chunk_id == b"data" && audio_format == 1 {
            if bits_per_sample == 16 {
                let mut i = payload_start;
                while i + 1 < payload_end {
                    let s = i16::from_le_bytes([bytes[i], bytes[i + 1]]) as f32;
                    let scaled = (s * scale).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                    let le = scaled.to_le_bytes();
                    bytes[i] = le[0];
                    bytes[i + 1] = le[1];
                    i += 2;
                }
            } else if bits_per_sample == 8 {
                for b in &mut bytes[payload_start..payload_end] {
                    let centered = *b as f32 - 128.0;
                    *b = (128.0 + centered * scale).clamp(0.0, 255.0).round() as u8;
                }
            }
            break;
        }

        // RIFF chunks are word-aligned
        pos = payload_start
            .saturating_add(chunk_size)
            .saturating_add(chunk_size & 1);
    }

    Some(())
}

/// Opens a native Windows file picker for choosing a custom `.wav` alert sound.
#[cfg(windows)]
pub fn pick_wav_file() -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: isize,
        h_instance: isize,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: isize,
        lp_template_name: *const u16,
        pv_reserved: *mut core::ffi::c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    }

    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;

    let filter: Vec<u16> = OsStr::new("WAV Audio (*.wav)\0*.wav\0Alle Dateien (*.*)\0*.*\0\0")
        .encode_wide()
        .collect();
    let title: Vec<u16> = OsStr::new("Alarm-Sound auswählen")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_buf = vec![0u16; 1024];

    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: 0,
        h_instance: 0,
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: 0,
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return None;
    }
    let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let s = String::from_utf16_lossy(&file_buf[..len]);
    (!s.trim().is_empty()).then_some(s)
}

#[cfg(not(windows))]
pub fn pick_wav_file() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_valid_wav_headers_for_all_presets() {
        for preset in ["medical", "siren", "chime", "beep"] {
            let wav = synthesize_preset_wav(preset, 0.8, true);
            assert!(wav.len() > 44);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(&wav[36..40], b"data");
            let riff_len = u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]) as usize;
            let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
            assert_eq!(riff_len + 8, wav.len());
            assert_eq!(data_len + 44, wav.len());
        }
    }

    #[test]
    fn volume_scales_pcm_samples_accurately() {
        let silent = synthesize_preset_wav("beep", 0.0, false);
        assert!(silent[44..].iter().all(|&b| b == 0));

        let quiet = synthesize_preset_wav("beep", 0.5, false);
        let loud = synthesize_preset_wav("beep", 1.0, false);
        let max_amp = |buf: &[u8]| -> i16 {
            buf[44..]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]).abs())
                .max()
                .unwrap_or(0)
        };
        assert!(max_amp(&quiet) > 0);
        assert!(max_amp(&quiet) < max_amp(&loud));

        let mut scaled = loud.clone();
        scale_pcm_wav_in_place(&mut scaled, 0.5).expect("valid wav");
        assert!(max_amp(&scaled) < max_amp(&loud));
        assert_eq!(&scaled[0..4], b"RIFF");
    }
}

use crate::ast::*;
use crate::domains::{get_arg_num, get_arg_str, get_prop_num, html_escape, parse_hex_color};
use crate::types::VerificationReport;

#[derive(Debug, Clone)]
pub struct ClipSpec {
    pub label: String,
    pub start: f64,
    pub end: f64,
    pub bg1: [u8; 3],
    pub bg2: [u8; 3],
    pub bg1_hex: String,
    pub bg2_hex: String,
    pub shape: String,
    pub color: [u8; 3],
    pub color_hex: String,
    pub text: String,
    pub transition: String,
    pub trans_dur: f64,
    pub speed: f64,
}

#[derive(Debug, Clone)]
pub struct AudioTone {
    pub freq: f64,
    pub start: f64,
    pub dur: f64,
    pub wave: String,
    pub gain: f64,
}

pub struct VideoSpec {
    pub title: String,
    pub width: usize,
    pub height: usize,
    pub fps: usize,
    pub duration: f64,
    pub clips: Vec<ClipSpec>,
    pub tones: Vec<AudioTone>,
}

pub fn parse_video(d: &DomainDecl) -> VideoSpec {
    let width = get_prop_num(&d.entries, "width").unwrap_or(240.0).clamp(64.0, 480.0) as usize;
    let height = get_prop_num(&d.entries, "height").unwrap_or(135.0).clamp(48.0, 320.0) as usize;
    let fps = get_prop_num(&d.entries, "fps").unwrap_or(10.0).clamp(2.0, 24.0) as usize;
    let duration = get_prop_num(&d.entries, "duration").unwrap_or(4.0).clamp(0.5, 20.0);
    let mut clips = Vec::new();
    let mut tones = Vec::new();

    for e in &d.entries {
        if let DomainEntry::Node { name, children, .. } = e {
            if name == "track" {
                for c in children {
                    if let DomainEntry::Node { name: cn, label, args, children: props, .. } = c {
                        if cn == "clip" {
                            let start = get_arg_num(args, "from", 0).unwrap_or(0.0);
                            let end = get_arg_num(args, "to", 1).unwrap_or(duration);
                            let mut bg1_hex = "#0b1026".to_string();
                            let mut bg2_hex = "#1e3a8a".to_string();
                            let mut shape = "orbit_rings".to_string();
                            let mut color_hex = "#38bdf8".to_string();
                            let mut text = label.clone().unwrap_or_default().to_uppercase();
                            let mut transition = "crossfade".to_string();
                            let mut trans_dur = 0.4;
                            let mut speed = 1.4;

                            for p in props {
                                if let DomainEntry::Prop { key, value, .. } = p {
                                    match key.as_str() {
                                        "bg" => {
                                            if let ExprKind::NamedCall { name: bn, args: ba } = &value.kind {
                                                if bn == "gradient" {
                                                    bg1_hex = get_arg_str(ba, "from", 0).unwrap_or(bg1_hex);
                                                    bg2_hex = get_arg_str(ba, "to", 1).unwrap_or(bg2_hex);
                                                }
                                            }
                                        }
                                        "shape" => {
                                            if let ExprKind::NamedCall { name: sn, args: sa } = &value.kind {
                                                shape = sn.clone();
                                                color_hex = get_arg_str(sa, "color", 0).unwrap_or(color_hex);
                                                speed = get_arg_num(sa, "speed", 1)
                                                    .or_else(|| get_arg_num(sa, "freq", 1))
                                                    .unwrap_or(speed);
                                            }
                                        }
                                        "text" => {
                                            if let ExprKind::Str(s) = &value.kind {
                                                text = s.clone();
                                            }
                                        }
                                        "transition" => {
                                            if let ExprKind::NamedCall { name: tn, args: ta } = &value.kind {
                                                transition = tn.clone();
                                                trans_dur = get_arg_num(ta, "dur", 0).unwrap_or(0.4);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            clips.push(ClipSpec {
                                label: label.clone().unwrap_or_else(|| "clip".into()),
                                start,
                                end,
                                bg1: parse_hex_color(&bg1_hex),
                                bg2: parse_hex_color(&bg2_hex),
                                bg1_hex,
                                bg2_hex,
                                shape,
                                color: parse_hex_color(&color_hex),
                                color_hex,
                                text,
                                transition,
                                trans_dur,
                                speed,
                            });
                        }
                    }
                }
            } else if name == "audio" {
                for c in children {
                    if let DomainEntry::Node { name: tn, args, .. } = c {
                        if tn == "tone" {
                            tones.push(AudioTone {
                                freq: get_arg_num(args, "freq", 0).unwrap_or(440.0),
                                start: get_arg_num(args, "start", 1).unwrap_or(0.0),
                                dur: get_arg_num(args, "dur", 2).unwrap_or(1.0),
                                wave: get_arg_str(args, "wave", 3).unwrap_or_else(|| "sine".into()),
                                gain: get_arg_num(args, "gain", 4).unwrap_or(0.2).clamp(0.0, 0.8),
                            });
                        }
                    }
                }
            }
        }
    }

    if clips.is_empty() {
        clips.push(ClipSpec {
            label: "intro".into(),
            start: 0.0,
            end: duration,
            bg1: [11, 16, 38],
            bg2: [30, 58, 138],
            bg1_hex: "#0b1026".into(),
            bg2_hex: "#1e3a8a".into(),
            shape: "orbit_rings".into(),
            color: [56, 189, 248],
            color_hex: "#38bdf8".into(),
            text: d.name.to_uppercase(),
            transition: "crossfade".into(),
            trans_dur: 0.4,
            speed: 1.4,
        });
    }

    VideoSpec { title: d.name.clone(), width, height, fps, duration, clips, tones }
}

/// Pure-Rust PCM 16-bit mono WAV synthesizer (zero ffmpeg/deps).
pub fn render_wav(spec: &VideoSpec) -> Vec<u8> {
    let sr = 22050u32;
    let total = (spec.duration * sr as f64) as usize;
    let mut pcm = vec![0i16; total];
    for t_idx in 0..total {
        let t = t_idx as f64 / sr as f64;
        let mut mix = 0.0f64;
        for tone in &spec.tones {
            if t >= tone.start && t <= tone.start + tone.dur {
                let lt = t - tone.start;
                let env = (lt / 0.06).min(1.0) * ((tone.dur - lt) / 0.12).clamp(0.0, 1.0);
                let phase = (lt * tone.freq * std::f64::consts::TAU).rem_euclid(std::f64::consts::TAU);
                let s = match tone.wave.as_str() {
                    "triangle" => 2.0 / std::f64::consts::PI * phase.sin().asin(),
                    "square" => if phase < std::f64::consts::PI { 1.0 } else { -1.0 },
                    "saw" => phase / std::f64::consts::PI - 1.0,
                    _ => phase.sin(),
                };
                mix += s * tone.gain * env;
            }
        }
        pcm[t_idx] = (mix.clamp(-1.0, 1.0) * 32767.0) as i16;
    }

    let data_bytes = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Pure-Rust animated GIF89a encoder with 6x6x6 + grayscale palette, ordered dithering, and LZW.
pub fn render_gif(spec: &VideoSpec) -> Vec<u8> {
    let w = spec.width as u16;
    let h = spec.height as u16;
    let frames = ((spec.duration * spec.fps as f64).round() as usize).max(2).min(96);
    let delay_cs = ((100.0 / spec.fps as f64).round() as u16).max(3);

    // Build 256-color global palette: 216-color RGB cube + 40 blue/purple/gray ramp
    let mut palette = vec![0u8; 256 * 3];
    for r in 0..6 {
        for g in 0..6 {
            for b in 0..6 {
                let idx = (r * 36 + g * 6 + b) * 3;
                palette[idx] = (r * 51) as u8;
                palette[idx + 1] = (g * 51) as u8;
                palette[idx + 2] = (b * 51) as u8;
            }
        }
    }
    for i in 0..40 {
        let idx = (216 + i) * 3;
        let v = (i * 255 / 39) as u8;
        palette[idx] = v;
        palette[idx + 1] = v;
        palette[idx + 2] = v;
    }

    let mut gif = Vec::new();
    // Header + Logical Screen Descriptor
    gif.extend_from_slice(b"GIF89a");
    gif.extend_from_slice(&w.to_le_bytes());
    gif.extend_from_slice(&h.to_le_bytes());
    gif.push(0xF7); // Global color table flag, 8-bit color, 256 entries (2^(7+1))
    gif.push(0);    // bg index
    gif.push(0);    // pixel aspect ratio
    gif.extend_from_slice(&palette);

    // NETSCAPE 2.0 loop forever extension
    gif.extend_from_slice(&[0x21, 0xFF, 0x0B]);
    gif.extend_from_slice(b"NETSCAPE2.0");
    gif.extend_from_slice(&[0x03, 0x01, 0x00, 0x00, 0x00]);

    let bayer: [[i16; 4]; 4] = [
        [-8, 0, -6, 2],
        [4, -4, 6, -2],
        [-5, 3, -7, 1],
        [7, -1, 5, -3],
    ];

    for f in 0..frames {
        let t = f as f64 / spec.fps as f64;
        let rgb = render_frame(spec, t);
        let mut indices = vec![0u8; spec.width * spec.height];
        for y in 0..spec.height {
            for x in 0..spec.width {
                let pi = (y * spec.width + x) * 3;
                let d = bayer[y & 3][x & 3] * 2;
                let r = (rgb[pi] as i16 + d).clamp(0, 255) as usize;
                let g = (rgb[pi + 1] as i16 + d).clamp(0, 255) as usize;
                let b = (rgb[pi + 2] as i16 + d).clamp(0, 255) as usize;
                let qr = (r * 5 + 127) / 255;
                let qg = (g * 5 + 127) / 255;
                let qb = (b * 5 + 127) / 255;
                indices[y * spec.width + x] = (qr * 36 + qg * 6 + qb) as u8;
            }
        }

        // Graphic Control Extension
        gif.extend_from_slice(&[0x21, 0xF9, 0x04, 0x04]);
        gif.extend_from_slice(&delay_cs.to_le_bytes());
        gif.extend_from_slice(&[0x00, 0x00]);

        // Image Descriptor
        gif.push(0x2C);
        gif.extend_from_slice(&0u16.to_le_bytes());
        gif.extend_from_slice(&0u16.to_le_bytes());
        gif.extend_from_slice(&w.to_le_bytes());
        gif.extend_from_slice(&h.to_le_bytes());
        gif.push(0x00);

        // LZW compressed pixel stream (min code size = 8)
        let lzw = lzw_encode_gif(&indices, 8);
        gif.push(8);
        for chunk in lzw.chunks(255) {
            gif.push(chunk.len() as u8);
            gif.extend_from_slice(chunk);
        }
        gif.push(0x00); // block terminator
    }

    gif.push(0x3B); // GIF trailer
    gif
}

/// Pure-Rust GIF LZW encoder (variable 9..12 bit codes with clear codes).
fn lzw_encode_gif(data: &[u8], min_code_size: u8) -> Vec<u8> {
    let clear_code = 1u16 << min_code_size;
    let eoi_code = clear_code + 1;
    let mut code_size = min_code_size as u32 + 1;
    let mut next_code = eoi_code + 1;

    let mut out = Vec::new();
    let mut bit_buf = 0u32;
    let mut bit_count = 0u32;
    let mut emit = |code: u16, bits: u32, buf: &mut Vec<u8>| {
        bit_buf |= (code as u32) << bit_count;
        bit_count += bits;
        while bit_count >= 8 {
            buf.push((bit_buf & 0xFF) as u8);
            bit_buf >>= 8;
            bit_count -= 8;
        }
    };

    // Hash table mapping (prefix_code, byte) -> code
    let mut dict: std::collections::HashMap<(u16, u8), u16> = std::collections::HashMap::with_capacity(4096);
    emit(clear_code, code_size, &mut out);

    if data.is_empty() {
        emit(eoi_code, code_size, &mut out);
        if bit_count > 0 { out.push((bit_buf & 0xFF) as u8); }
        return out;
    }

    let mut prefix = data[0] as u16;
    for &b in &data[1..] {
        if let Some(&code) = dict.get(&(prefix, b)) {
            prefix = code;
        } else {
            emit(prefix, code_size, &mut out);
            if next_code < 4096 {
                dict.insert((prefix, b), next_code);
                next_code += 1;
                if next_code > (1u16 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            } else {
                emit(clear_code, code_size, &mut out);
                dict.clear();
                code_size = min_code_size as u32 + 1;
                next_code = eoi_code + 1;
            }
            prefix = b as u16;
        }
    }
    emit(prefix, code_size, &mut out);
    emit(eoi_code, code_size, &mut out);
    if bit_count > 0 {
        out.push((bit_buf & 0xFF) as u8);
    }
    out
}

fn render_frame(spec: &VideoSpec, t: f64) -> Vec<u8> {
    let w = spec.width;
    let h = spec.height;
    let mut buf = vec![0u8; w * h * 3];

    let active_idx = spec
        .clips
        .iter()
        .position(|c| t >= c.start && t < c.end)
        .unwrap_or(spec.clips.len() - 1);
    let clip = &spec.clips[active_idx];
    let local_t = (t - clip.start).max(0.0);

    // Draw base clip
    draw_clip(&mut buf, w, h, clip, t, local_t);

    // Apply incoming transition blend with previous clip
    if active_idx > 0 && local_t < clip.trans_dur && clip.trans_dur > 1e-4 {
        let prev = &spec.clips[active_idx - 1];
        let mut pbuf = vec![0u8; w * h * 3];
        draw_clip(&mut pbuf, w, h, prev, t, (t - prev.start).max(0.0));
        let alpha = (local_t / clip.trans_dur).clamp(0.0, 1.0);
        for y in 0..h {
            for x in 0..w {
                let pi = (y * w + x) * 3;
                let mix = if clip.transition.contains("wipe") {
                    if (x as f64) / (w as f64) < alpha { 1.0 } else { 0.0 }
                } else {
                    alpha
                };
                buf[pi] = (pbuf[pi] as f64 * (1.0 - mix) + buf[pi] as f64 * mix) as u8;
                buf[pi + 1] = (pbuf[pi + 1] as f64 * (1.0 - mix) + buf[pi + 1] as f64 * mix) as u8;
                buf[pi + 2] = (pbuf[pi + 2] as f64 * (1.0 - mix) + buf[pi + 2] as f64 * mix) as u8;
            }
        }
    }

    // Subtle filmic vignette grade
    for y in 0..h {
        let ny = (y as f64 / h as f64) * 2.0 - 1.0;
        for x in 0..w {
            let nx = (x as f64 / w as f64) * 2.0 - 1.0;
            let vig = (1.0 - (nx * nx + ny * ny) * 0.28).clamp(0.45, 1.0);
            let pi = (y * w + x) * 3;
            buf[pi] = (buf[pi] as f64 * vig) as u8;
            buf[pi + 1] = (buf[pi + 1] as f64 * vig) as u8;
            buf[pi + 2] = (buf[pi + 2] as f64 * vig) as u8;
        }
    }
    buf
}

fn draw_clip(buf: &mut [u8], w: usize, h: usize, clip: &ClipSpec, t: f64, _lt: f64) {
    let wf = w as f64;
    let hf = h as f64;
    let cx = wf * 0.5;
    let cy = hf * 0.48;
    let min_dim = wf.min(hf);

    for y in 0..h {
        let fy = y as f64 / hf;
        for x in 0..w {
            let fx = x as f64 / wf;
            let g = (fx * 0.45 + fy * 0.55).clamp(0.0, 1.0);
            let mut r = clip.bg1[0] as f64 * (1.0 - g) + clip.bg2[0] as f64 * g;
            let mut gr = clip.bg1[1] as f64 * (1.0 - g) + clip.bg2[1] as f64 * g;
            let mut b = clip.bg1[2] as f64 * (1.0 - g) + clip.bg2[2] as f64 * g;

            let dx = x as f64 - cx;
            let dy = y as f64 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let ang = dy.atan2(dx);

            let glow = match clip.shape.as_str() {
                "wave_grid" => {
                    let w1 = ((fx * 6.0 * std::f64::consts::PI + t * clip.speed * 2.0).sin() * 0.14 + 0.5 - fy).abs();
                    let w2 = ((fx * 4.0 * std::f64::consts::PI - t * clip.speed * 1.4).cos() * 0.18 + 0.5 - fy).abs();
                    ((-w1 * 38.0).exp() * 0.8 + (-w2 * 30.0).exp() * 0.55).min(1.0)
                }
                "pulse_core" => {
                    let rad = min_dim * (0.24 + 0.06 * (t * clip.speed * 3.0).sin());
                    let ring = ((dist - rad).abs()).min((dist - rad * 1.45).abs());
                    ((-ring * 0.25).exp() + (1.0 - (dist / (rad * 0.9))).max(0.0) * 0.5).min(1.0)
                }
                _ => {
                    // orbit_rings
                    let r1 = min_dim * 0.28;
                    let r2 = min_dim * 0.39;
                    let arc1 = (((dist - r1).abs() < 3.0) as u8) as f64 * (0.5 + 0.5 * (ang * 2.0 + t * clip.speed * 2.5).sin());
                    let arc2 = (-(dist - r2).abs() * 0.35).exp() * (0.5 + 0.5 * (ang * 3.0 - t * clip.speed * 1.8).cos());
                    let ox = cx + (t * clip.speed * 2.1).cos() * r1;
                    let oy = cy + (t * clip.speed * 2.1).sin() * r1;
                    let orb = (-(((x as f64 - ox).powi(2) + (y as f64 - oy).powi(2)).sqrt()) * 0.12).exp();
                    (arc1 + arc2 * 0.9 + orb).min(1.0)
                }
            };

            r = (r + clip.color[0] as f64 * glow).min(255.0);
            gr = (gr + clip.color[1] as f64 * glow).min(255.0);
            b = (b + clip.color[2] as f64 * glow).min(255.0);

            let pi = (y * w + x) * 3;
            buf[pi] = r as u8;
            buf[pi + 1] = gr as u8;
            buf[pi + 2] = b as u8;
        }
    }

    // Burned-in crisp bitmap title text
    let scale = if w >= 240 { 2 } else { 1 };
    let msg = clip.text.to_uppercase();
    let tw = msg.chars().count() * 6 * scale;
    let sx = w.saturating_sub(tw) / 2;
    let sy = h.saturating_sub(7 * scale) / 2;
    draw_text(buf, w, h, &msg, sx, sy, scale, [248, 250, 252]);
}

fn draw_text(buf: &mut [u8], w: usize, h: usize, text: &str, sx: usize, sy: usize, scale: usize, color: [u8; 3]) {
    let mut x = sx;
    for ch in text.chars() {
        let g = glyph5x7(ch);
        for row in 0..7 {
            let bits = g[row];
            for col in 0..5 {
                if (bits >> (4 - col)) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = x + col * scale + dx;
                            let py = sy + row * scale + dy;
                            if px < w && py < h {
                                // Drop shadow
                                if px + 1 < w && py + 1 < h {
                                    let si = ((py + 1) * w + (px + 1)) * 3;
                                    buf[si] /= 3; buf[si + 1] /= 3; buf[si + 2] /= 3;
                                }
                                let pi = (py * w + px) * 3;
                                buf[pi] = color[0];
                                buf[pi + 1] = color[1];
                                buf[pi + 2] = color[2];
                            }
                        }
                    }
                }
            }
        }
        x += 6 * scale;
    }
}

fn glyph5x7(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b11100],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        _ => [0; 7],
    }
}

/// Interactive self-contained HTML5 Non-Linear Video Editor & Player.
pub fn build_video_editor_html(spec: &VideoSpec, report: &VerificationReport) -> String {
    let mut clips_json = String::from("[");
    for (i, c) in spec.clips.iter().enumerate() {
        if i > 0 { clips_json.push(','); }
        let bg1 = crate::domains::sanitize_css_color(&c.bg1_hex, "#0b1026");
        let bg2 = crate::domains::sanitize_css_color(&c.bg2_hex, "#1e3a8a");
        let col = crate::domains::sanitize_css_color(&c.color_hex, "#38bdf8");
        clips_json.push_str(&format!(
            "{{label:{},start:{},end:{},bg1:{},bg2:{},shape:{},color:{},text:{},trans:{},tdur:{},speed:{}}}",
            crate::domains::js_str(&c.label), c.start, c.end,
            crate::domains::js_str(&bg1), crate::domains::js_str(&bg2),
            crate::domains::js_str(&c.shape), crate::domains::js_str(&col),
            crate::domains::js_str(&c.text), crate::domains::js_str(&c.transition),
            c.trans_dur, c.speed
        ));
    }
    clips_json.push(']');

    let mut tones_json = String::from("[");
    for (i, t) in spec.tones.iter().enumerate() {
        if i > 0 { tones_json.push(','); }
        tones_json.push_str(&format!(
            "{{freq:{},start:{},dur:{},wave:{},gain:{}}}",
            t.freq, t.start, t.dur, crate::domains::js_str(&t.wave), t.gain
        ));
    }
    tones_json.push(']');

    format!(
r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title} · Aleph Video Studio</title>
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    background: #070b14; color: #e2e8f0; min-height: 100vh;
    font-family: ui-sans-serif, system-ui, sans-serif; padding: 1.5rem;
    display: flex; flex-direction: column; align-items: center; gap: 1rem;
  }}
  .studio {{ width: 820px; max-width: 100%; display: flex; flex-direction: column; gap: .9rem; }}
  .head {{
    display: flex; justify-content: space-between; align-items: center; padding: .7rem 1rem;
    background: #111827; border: 1px solid rgba(148,163,184,.2); border-radius: 12px;
  }}
  .head strong {{ color: #38bdf8; }}
  canvas {{
    width: 100%; height: auto; border-radius: 14px; border: 1px solid rgba(148,163,184,.24);
    background: #000; box-shadow: 0 22px 50px -24px #000;
  }}
  .transport {{ display: flex; gap: .6rem; align-items: center; background: #111827; padding: .7rem 1rem; border-radius: 12px; border: 1px solid rgba(148,163,184,.18); }}
  button {{
    background: linear-gradient(135deg,#38bdf8,#818cf8); color: #06101f; border: none;
    padding: .45rem .9rem; border-radius: 8px; font-weight: 700; cursor: pointer; font-size: .85rem;
  }}
  button.sec {{ background: #1e293b; color: #e2e8f0; border: 1px solid rgba(148,163,184,.25); }}
  input[type=range] {{ flex: 1; accent-color: #38bdf8; }}
  .tc {{ font-variant-numeric: tabular-nums; font-size: .85rem; color: #94a3b8; min-width: 90px; text-align: right; }}
  .timeline {{
    background: #0f172a; border: 1px solid rgba(148,163,184,.2); border-radius: 12px; padding: .85rem;
    display: flex; flex-direction: column; gap: .55rem;
  }}
  .lane {{ position: relative; height: 34px; background: #1e293b; border-radius: 8px; overflow: hidden; }}
  .clip-bar {{
    position: absolute; top: 3px; bottom: 3px; border-radius: 6px; padding: 0 .5rem;
    display: flex; align-items: center; font-size: .74rem; font-weight: 700; color: #fff;
    border: 1px solid rgba(255,255,255,.25); overflow: hidden; white-space: nowrap;
  }}
  .playhead {{ position: absolute; top: 0; bottom: 0; width: 2px; background: #fb7185; pointer-events: none; }}
  .note {{ color: #94a3b8; font-size: .76rem; text-align: center; }}
</style>
</head>
<body>
<div class="studio">
  <div class="head">
    <div><strong>{title}</strong> · {fps} FPS · {dur:.1}s · PROVED ({proved})</div>
    <span id="clipName" style="color:#a78bfa;font-size:.82rem;">—</span>
  </div>
  <canvas id="c" width="640" height="360"></canvas>
  <div class="transport">
    <button id="playBtn" onclick="togglePlay()">Play</button>
    <button class="sec" onclick="seek(0)">Reset</button>
    <input id="scrub" type="range" min="0" max="{dur}" step="0.02" value="0" oninput="seek(Number(this.value))">
    <div class="tc" id="tc">0.00 / {dur:.2}s</div>
    <button class="sec" onclick="exportWebM()">Export WebM</button>
  </div>
  <div class="timeline" id="tl"></div>
  <div class="note">Compiled by Aleph Video Kernel · Real animated .gif and .wav synthesized alongside with zero ffmpeg</div>
</div>
<script>
const DUR = {dur}, CLIPS = {clips_json}, TONES = {tones_json};
const c = document.getElementById('c'), ctx = c.getContext('2d');
let t = 0, playing = false, last = 0, audioCtx = null;

function buildTimeline() {{
  const tl = document.getElementById('tl');
  const vLane = document.createElement('div'); vLane.className = 'lane';
  CLIPS.forEach(cl => {{
    const el = document.createElement('div'); el.className = 'clip-bar';
    el.style.left = (cl.start/DUR*100)+'%'; el.style.width = ((cl.end-cl.start)/DUR*100)+'%';
    el.style.background = `linear-gradient(90deg, ${{cl.bg1}}, ${{cl.bg2}})`;
    el.textContent = `${{cl.label}} (${{cl.trans}})`;
    el.onclick = () => seek(cl.start);
    vLane.appendChild(el);
  }});
  const ph1 = document.createElement('div'); ph1.className = 'playhead'; ph1.id = 'ph1'; vLane.appendChild(ph1);
  tl.appendChild(vLane);

  const aLane = document.createElement('div'); aLane.className = 'lane';
  TONES.forEach(tn => {{
    const el = document.createElement('div'); el.className = 'clip-bar';
    el.style.left = (tn.start/DUR*100)+'%'; el.style.width = (tn.dur/DUR*100)+'%';
    el.style.background = 'linear-gradient(90deg, #0ea5e9, #6366f1)';
    el.textContent = `${{tn.freq}}Hz ${{tn.wave}}`;
    aLane.appendChild(el);
  }});
  const ph2 = document.createElement('div'); ph2.className = 'playhead'; ph2.id = 'ph2'; aLane.appendChild(ph2);
  tl.appendChild(aLane);
}}

function playAudio() {{
  if (!TONES.length) return;
  audioCtx = audioCtx || new (window.AudioContext || window.webkitAudioContext)();
  const now = audioCtx.currentTime;
  TONES.forEach(tn => {{
    if (tn.start + tn.dur < t) return;
    const osc = audioCtx.createOscillator(), g = audioCtx.createGain();
    osc.type = tn.wave === 'saw' ? 'sawtooth' : tn.wave;
    osc.frequency.value = tn.freq;
    const delay = Math.max(0, tn.start - t);
    g.gain.setValueAtTime(0.001, now + delay);
    g.gain.linearRampToValueAtTime(tn.gain, now + delay + 0.05);
    g.gain.exponentialRampToValueAtTime(0.001, now + delay + tn.dur);
    osc.connect(g); g.connect(audioCtx.destination);
    osc.start(now + delay); osc.stop(now + delay + tn.dur + 0.05);
  }});
}}

function drawClip(cl, time) {{
  const W = c.width, H = c.height;
  const g = ctx.createLinearGradient(0, 0, W, H);
  g.addColorStop(0, cl.bg1); g.addColorStop(1, cl.bg2);
  ctx.fillStyle = g; ctx.fillRect(0, 0, W, H);
  ctx.strokeStyle = cl.color; ctx.fillStyle = cl.color;
  if (cl.shape === 'wave_grid') {{
    for (let k = 0; k < 3; k++) {{
      ctx.beginPath(); ctx.lineWidth = 3 - k * 0.6; ctx.globalAlpha = 0.85 - k * 0.25;
      for (let x = 0; x <= W; x += 6) {{
        const y = H/2 + Math.sin(x*0.025 + time*cl.speed*2.2 + k*1.1) * (42 + k*14);
        x ? ctx.lineTo(x, y) : ctx.moveTo(x, y);
      }}
      ctx.stroke();
    }}
  }} else if (cl.shape === 'pulse_core') {{
    const r = 68 + Math.sin(time*cl.speed*3)*18;
    ctx.globalAlpha = 0.25; ctx.beginPath(); ctx.arc(W/2, H/2, r*1.45, 0, 6.283); ctx.fill();
    ctx.globalAlpha = 0.9; ctx.lineWidth = 4; ctx.beginPath(); ctx.arc(W/2, H/2, r, 0, 6.283); ctx.stroke();
  }} else {{
    for (let k = 0; k < 2; k++) {{
      const r = 74 + k * 34;
      ctx.globalAlpha = 0.7 - k * 0.25; ctx.lineWidth = 3;
      ctx.beginPath(); ctx.arc(W/2, H/2, r, time*cl.speed*(k?-1.4:2), time*cl.speed*(k?-1.4:2) + 4.3); ctx.stroke();
    }}
    ctx.globalAlpha = 1;
    const ox = W/2 + Math.cos(time*cl.speed*2)*74, oy = H/2 + Math.sin(time*cl.speed*2)*74;
    ctx.beginPath(); ctx.arc(ox, oy, 8, 0, 6.283); ctx.fill();
  }}
  ctx.globalAlpha = 1;
  ctx.font = '800 36px ui-sans-serif, system-ui'; ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
  ctx.fillStyle = 'rgba(0,0,0,0.45)'; ctx.fillText(cl.text, W/2 + 2, H/2 + 3);
  ctx.fillStyle = '#f8fafc'; ctx.fillText(cl.text, W/2, H/2);
}}

function renderFrame() {{
  let idx = CLIPS.findIndex(cl => t >= cl.start && t < cl.end);
  if (idx < 0) idx = CLIPS.length - 1;
  const cl = CLIPS[idx];
  drawClip(cl, t);
  const lt = t - cl.start;
  if (idx > 0 && lt < cl.tdur) {{
    ctx.save(); ctx.globalAlpha = 1 - (lt / cl.tdur); drawClip(CLIPS[idx-1], t); ctx.restore();
  }}
  document.getElementById('clipName').textContent = `Clip: ${{cl.label}} (${{cl.shape}})`;
  document.getElementById('tc').textContent = `${{t.toFixed(2)}} / ${{DUR.toFixed(2)}}s`;
  document.getElementById('scrub').value = t;
  const pct = (t / DUR * 100) + '%';
  document.getElementById('ph1').style.left = pct;
  document.getElementById('ph2').style.left = pct;
}}

function seek(nt) {{ t = Math.max(0, Math.min(DUR, nt)); renderFrame(); }}
function togglePlay() {{
  playing = !playing;
  document.getElementById('playBtn').textContent = playing ? 'Pause' : 'Play';
  if (playing) {{ if (t >= DUR) t = 0; last = performance.now(); playAudio(); }}
}}
function exportWebM() {{
  if (!c.captureStream || !window.MediaRecorder) {{ alert('MediaRecorder unavailable; use the compiled .gif!'); return; }}
  const rec = new MediaRecorder(c.captureStream(24), {{ mimeType: 'video/webm' }});
  const chunks = [];
  rec.ondataavailable = e => chunks.push(e.data);
  rec.onstop = () => {{
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob(chunks, {{ type: 'video/webm' }}));
    a.download = '{title}.webm'; a.click();
  }};
  seek(0); playing = true; last = performance.now(); rec.start();
  setTimeout(() => {{ rec.stop(); playing = false; document.getElementById('playBtn').textContent = 'Play'; }}, DUR * 1000);
}}

function loop(now) {{
  if (playing) {{
    const dt = (now - last) / 1000; last = now;
    t += dt; if (t >= DUR) {{ t = 0; playAudio(); }}
    renderFrame();
  }}
  requestAnimationFrame(loop);
}}
buildTimeline();
renderFrame();
requestAnimationFrame(loop);
</script>
</body>
</html>
"#,
        title = html_escape(&spec.title),
        fps = spec.fps,
        dur = spec.duration,
        proved = report.proved_count(),
        clips_json = clips_json,
        tones_json = tones_json,
    )
}

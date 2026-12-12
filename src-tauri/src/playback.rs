use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::Serialize;

const FRAGMENT_MS: u64 = 500;
const MAX_FRAGMENT_BYTES: u64 = 900_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackOpen {
    pub id: u64,
    pub mode: String,
    pub mime: String,
    pub video_mime: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
}

pub struct Hub {
    next: u64,
    sessions: HashMap<u64, Session>,
}

impl Hub {
    pub fn new() -> Self {
        Self { next: 1, sessions: HashMap::new() }
    }
}

pub fn open(hub: &mut Hub, path: &str) -> Result<PlaybackOpen, String> {
    let ext = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "mkv" | "avi" | "mov") {
        return Err("Ce format se lit déjà directement.".into());
    }
    let file = File::open(path).map_err(|_| "Impossible d'ouvrir la vidéo.".to_string())?;
    let session = match ext.as_str() {
        "mov" => open_mov(file)?,
        "avi" => open_avi(file)?,
        _ => open_mkv(file)?,
    };
    let dto = PlaybackOpen {
        id: hub.next,
        mode: session.mode_name().into(),
        mime: session.mime.clone(),
        video_mime: session.video_mime.clone(),
        duration: session.duration,
        width: session.width,
        height: session.height,
    };
    hub.sessions.insert(hub.next, session);
    hub.next += 1;
    if hub.sessions.len() > 3 {
        let stale: Vec<u64> = hub.sessions.keys().copied().filter(|id| *id + 3 < hub.next).collect();
        for id in stale {
            hub.sessions.remove(&id);
        }
    }
    Ok(dto)
}

pub fn configure(hub: &mut Hub, id: u64, audio: bool) -> Result<(), String> {
    let session = hub.sessions.get_mut(&id).ok_or("Lecture arrêtée.")?;
    if !session.sent_init {
        session.use_audio = audio && session.asc.is_some();
    }
    Ok(())
}

pub fn seek(hub: &mut Hub, id: u64, ms: u64) -> Result<(), String> {
    let session = hub.sessions.get_mut(&id).ok_or("Lecture arrêtée.")?;
    session.seek(ms)
}

pub fn pull(hub: &mut Hub, id: u64) -> Result<Vec<u8>, String> {
    let session = hub.sessions.get_mut(&id).ok_or("Lecture arrêtée.")?;
    session.pull()
}

pub fn close(hub: &mut Hub, id: u64) {
    hub.sessions.remove(&id);
}

struct Session {
    mode: PlayMode,
    duration: f64,
    width: u32,
    height: u32,
    mime: String,
    video_mime: String,
    use_audio: bool,
    sent_init: bool,
    seq: u32,
    origin_ticks: u64,
    video_scale: u32,
    audio_rate: u32,
    channels: u16,
    avcc: Vec<u8>,
    hevc: bool,
    asc: Option<Vec<u8>>,
    source: Source,
}

enum PlayMode {
    Mse,
    Jpeg,
}

enum Source {
    Indexed {
        file: File,
        video: Vec<SampleRef>,
        audio: Vec<SampleRef>,
        video_i: usize,
        audio_i: usize,
    },
    Mkv(MkvPlay),
    Jpeg {
        file: File,
        frames: Vec<SampleRef>,
        index: usize,
    },
}

#[derive(Clone)]
struct SampleRef {
    offset: u64,
    size: u32,
    dts: u64,
    pts: u64,
    duration: u32,
    key: bool,
}

struct Owned {
    dts: u64,
    pts: u64,
    duration: u32,
    key: bool,
    data: Vec<u8>,
    at: Option<(u64, u32)>,
}

impl Session {
    fn mode_name(&self) -> &'static str {
        match self.mode {
            PlayMode::Mse => "mse",
            PlayMode::Jpeg => "mjpeg",
        }
    }

    fn seek(&mut self, ms: u64) -> Result<(), String> {
        match &mut self.source {
            Source::Indexed { video, audio, video_i, audio_i, .. } => {
                let scale = self.video_scale.max(1) as u64;
                let ticks = self.origin_ticks.saturating_add(ms.saturating_mul(scale) / 1000);
                let mut idx = 0usize;
                for (i, sample) in video.iter().enumerate() {
                    if sample.key && sample.pts <= ticks {
                        idx = i;
                    }
                }
                *video_i = idx;
                let mut aidx = audio.len();
                for (i, sample) in audio.iter().enumerate() {
                    if ticks_to_ms(sample.pts, self.audio_rate.max(1)) + 40 >= ms {
                        aidx = i;
                        break;
                    }
                }
                *audio_i = aidx;
            }
            Source::Mkv(mkv) => mkv.seek(ms)?,
            Source::Jpeg { frames, index, .. } => {
                *index = frames.iter().position(|frame| frame.pts >= ms).unwrap_or(frames.len());
            }
        }
        Ok(())
    }

    fn pull(&mut self) -> Result<Vec<u8>, String> {
        match self.mode {
            PlayMode::Jpeg => self.pull_jpeg(),
            PlayMode::Mse => self.pull_mse(),
        }
    }

    fn pull_jpeg(&mut self) -> Result<Vec<u8>, String> {
        let Source::Jpeg { file, frames, index } = &mut self.source else {
            return Err("Lecture image impossible.".into());
        };
        if *index >= frames.len() {
            return Ok(vec![2]);
        }
        let mut body = Vec::new();
        body.extend_from_slice(&0u32.to_le_bytes());
        let mut count = 0u32;
        let mut bytes = 0usize;
        while *index < frames.len() && count < 8 && bytes < 700_000 {
            let frame = &frames[*index];
            let jpeg = read_file(file, frame.offset, frame.size)?;
            body.extend_from_slice(&(frame.pts.min(u32::MAX as u64) as u32).to_le_bytes());
            body.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
            body.extend_from_slice(&jpeg);
            bytes += jpeg.len();
            count += 1;
            *index += 1;
        }
        body[0..4].copy_from_slice(&count.to_le_bytes());
        let mut out = Vec::with_capacity(1 + body.len());
        out.push(1);
        out.extend(body);
        Ok(out)
    }

    fn pull_mse(&mut self) -> Result<Vec<u8>, String> {
        if !self.sent_init {
            self.sent_init = true;
            let init = build_init(self);
            let mut out = Vec::with_capacity(1 + init.len());
            out.push(0);
            out.extend(init);
            return Ok(out);
        }
        let (video, audio) = self.next_window()?;
        if video.is_empty() {
            return Ok(vec![2]);
        }
        self.seq = self.seq.wrapping_add(1);
        let media = build_fragment(self, &video, &audio);
        let mut out = Vec::with_capacity(1 + media.len());
        out.push(0);
        out.extend(media);
        Ok(out)
    }

    fn next_window(&mut self) -> Result<(Vec<Owned>, Vec<Owned>), String> {
        match &mut self.source {
            Source::Indexed { file, video, audio, video_i, audio_i } => {
                if *video_i >= video.len() {
                    return Ok((Vec::new(), Vec::new()));
                }
                let scale = self.video_scale.max(1);
                let start_ms = ticks_to_ms(video[*video_i].pts, scale);
                let mut end = *video_i + 1;
                let mut total = video[*video_i].size as u64;
                while end < video.len() && total < MAX_FRAGMENT_BYTES {
                    let span = ticks_to_ms(video[end].pts, scale).saturating_sub(start_ms);
                    if span >= FRAGMENT_MS {
                        break;
                    }
                    total += video[end].size as u64;
                    end += 1;
                }
                let mut pictures = Vec::new();
                for sample in &video[*video_i..end] {
                    let raw = read_file(file, sample.offset, sample.size)?;
                    let data = normalize_nals(&raw, &self.avcc);
                    pictures.push(Owned {
                        dts: sample.dts,
                        pts: sample.pts,
                        duration: sample.duration.max(1),
                        key: sample.key,
                        data,
                        at: None,
                    });
                }
                *video_i = end;
                let end_ms = start_ms + FRAGMENT_MS + 40;
                let mut sound = Vec::new();
                if self.use_audio {
                    while *audio_i < audio.len() {
                        let sample = &audio[*audio_i];
                        let ms = ticks_to_ms(sample.pts, self.audio_rate.max(1));
                        if ms + 20 < start_ms {
                            *audio_i += 1;
                            continue;
                        }
                        if ms > end_ms {
                            break;
                        }
                        let data = read_file(file, sample.offset, sample.size)?;
                        sound.push(Owned {
                            dts: sample.dts,
                            pts: sample.pts,
                            duration: sample.duration.max(1),
                            key: true,
                            data,
                            at: None,
                        });
                        *audio_i += 1;
                    }
                }
                Ok((pictures, sound))
            }
            Source::Mkv(mkv) => mkv.next_window(self.use_audio, &self.avcc),
            Source::Jpeg { .. } => Ok((Vec::new(), Vec::new())),
        }
    }
}

fn ticks_to_ms(ticks: u64, scale: u32) -> u64 {
    if scale == 0 {
        return 0;
    }
    ticks.saturating_mul(1000) / scale as u64
}

fn read_file(file: &mut File, offset: u64, size: u32) -> Result<Vec<u8>, String> {
    if size == 0 || size > 32 * 1024 * 1024 {
        return Err("Échantillon vidéo illisible.".into());
    }
    file.seek(SeekFrom::Start(offset)).map_err(|_| "Lecture vidéo interrompue.".to_string())?;
    let mut buf = vec![0u8; size as usize];
    file.read_exact(&mut buf).map_err(|_| "Lecture vidéo interrompue.".to_string())?;
    Ok(buf)
}

fn normalize_nals(raw: &[u8], config: &[u8]) -> Vec<u8> {
    if is_annexb(raw) {
        annexb_to_length(raw, nal_length_size(config))
    } else {
        raw.to_vec()
    }
}

fn nal_length_size(config: &[u8]) -> usize {
    if config.len() > 21 && config[0] == 1 && config.len() > 4 && config.get(4).is_some() {
        if looks_like_hevc(config) {
            return ((config[21] & 3) + 1) as usize;
        }
    }
    if config.len() >= 5 {
        return ((config[4] & 3) + 1) as usize;
    }
    4
}

fn looks_like_hevc(config: &[u8]) -> bool {
    config.len() > 22 && config[0] == 1 && config.len() > 21
}

fn is_annexb(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])
}

fn annexb_ranges(data: &[u8]) -> Vec<(usize, usize)> {
    let mut codes = Vec::new();
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            codes.push((i, i + 3));
            i += 3;
            continue;
        }
        if i + 4 <= data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            codes.push((i, i + 4));
            i += 4;
            continue;
        }
        i += 1;
    }
    let mut ranges = Vec::new();
    for (index, &(_, nal_at)) in codes.iter().enumerate() {
        let end = codes.get(index + 1).map(|(at, _)| *at).unwrap_or(data.len());
        if nal_at < end {
            ranges.push((nal_at, end));
        }
    }
    ranges
}

fn annexb_to_length(data: &[u8], len_size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (start, end) in annexb_ranges(data) {
        let nal = &data[start..end];
        if nal.is_empty() {
            continue;
        }
        let n = nal.len();
        match len_size {
            4 => out.extend_from_slice(&(n as u32).to_be_bytes()),
            2 => out.extend_from_slice(&((n.min(u16::MAX as usize)) as u16).to_be_bytes()),
            _ => out.push(n.min(255) as u8),
        }
        out.extend_from_slice(nal);
    }
    out
}

fn avcc_from_annexb(data: &[u8]) -> Option<Vec<u8>> {
    let nals: Vec<&[u8]> = annexb_ranges(data).into_iter().map(|(a, b)| &data[a..b]).collect();
    let sps: Vec<&[u8]> = nals.iter().copied().filter(|nal| nal.first().map(|b| b & 0x1F) == Some(7)).collect();
    let pps: Vec<&[u8]> = nals.iter().copied().filter(|nal| nal.first().map(|b| b & 0x1F) == Some(8)).collect();
    if sps.is_empty() || pps.is_empty() || sps[0].len() < 4 {
        return None;
    }
    let mut out = vec![1, sps[0][1], sps[0][2], sps[0][3], 0xFF, 0xE0 | (sps.len().min(31) as u8)];
    for nal in sps.iter().take(31) {
        out.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out.push(pps.len().min(255) as u8);
    for nal in pps.iter().take(255) {
        out.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        out.extend_from_slice(nal);
    }
    Some(out)
}

fn codec_avc(avcc: &[u8]) -> String {
    if avcc.len() < 4 {
        return "avc1.42E01E".into();
    }
    format!("avc1.{:02X}{:02X}{:02X}", avcc[1], avcc[2], avcc[3])
}

fn codec_hevc(hvc: &[u8]) -> String {
    if hvc.len() < 13 {
        return "hvc1.1.6.L93.B0".into();
    }
    let profile_space = (hvc[1] >> 6) & 3;
    let tier = if hvc[1] & 0x20 == 0 { 'L' } else { 'H' };
    let profile_idc = hvc[1] & 0x1F;
    let profile = if profile_space == 0 {
        profile_idc.to_string()
    } else {
        format!("{}{profile_idc}", ['A', 'B', 'C'][(profile_space - 1) as usize])
    };
    let compat = format!("{:02X}{:02X}{:02X}{:02X}", hvc[5], hvc[4], hvc[3], hvc[2]);
    let compat = compat.trim_start_matches('0');
    let compat = if compat.is_empty() { "0" } else { compat };
    let mut end = 12;
    while end > 6 && hvc[end - 1] == 0 {
        end -= 1;
    }
    let mut constraints = String::new();
    for byte in &hvc[6..end] {
        constraints.push_str(&format!("{byte:02X}"));
    }
    if constraints.is_empty() {
        constraints.push('0');
    }
    format!("hvc1.{profile}.{compat}.{tier}{}.{constraints}", hvc[12])
}

fn codec_aac(asc: &[u8]) -> String {
    let object = if asc.is_empty() { 2 } else { (asc[0] >> 3) & 0x1F };
    let object = if object == 0 { 2 } else { object };
    format!("mp4a.40.{object}")
}

fn aac_rate(asc: &[u8], fallback: u32) -> u32 {
    if asc.len() < 2 {
        return fallback.max(1);
    }
    let index = ((asc[0] & 0x07) << 1) | (asc[1] >> 7);
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    RATES.get(index as usize).copied().filter(|rate| *rate > 0).unwrap_or(fallback.max(1))
}

fn box_of(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + body.len());
    let head = ((version as u32) << 24) | (flags & 0x00FF_FFFF);
    payload.extend_from_slice(&head.to_be_bytes());
    payload.extend_from_slice(body);
    box_of(kind, &payload)
}

fn concat(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

fn ftyp() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"iso5");
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(b"iso5iso6mp41");
    box_of(b"ftyp", &body)
}

fn build_init(session: &Session) -> Vec<u8> {
    let duration_ms = (session.duration.max(0.0) * 1000.0) as u64;
    let video_ticks = duration_ms.saturating_mul(session.video_scale.max(1) as u64) / 1000;
    let with_audio = session.use_audio && session.asc.is_some();
    let mut children = vec![
        mvhd(duration_ms),
        trak_video(session, video_ticks),
    ];
    if with_audio {
        let rate = session.audio_rate.max(1) as u64;
        let audio_ticks = duration_ms.saturating_mul(rate) / 1000;
        children.push(trak_audio(session, audio_ticks));
    }
    let mut extensions = vec![trex(1)];
    if with_audio {
        extensions.push(trex(2));
    }
    children.push(box_of(b"mvex", &concat(&extensions)));
    concat(&[ftyp(), box_of(b"moov", &concat(&children))])
}

fn mvhd(duration_ms: u64) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&1000u32.to_be_bytes());
    body.extend_from_slice(&(duration_ms.min(u32::MAX as u64) as u32).to_be_bytes());
    body.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    body.extend_from_slice(&0x0100u16.to_be_bytes());
    body.extend_from_slice(&[0u8; 10]);
    body.extend_from_slice(&identity_matrix());
    body.extend_from_slice(&[0u8; 24]);
    body.extend_from_slice(&3u32.to_be_bytes());
    full_box(b"mvhd", 0, 0, &body)
}

fn identity_matrix() -> Vec<u8> {
    let mut m = Vec::new();
    for value in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        m.extend_from_slice(&value.to_be_bytes());
    }
    m
}

fn trak_video(session: &Session, duration_ticks: u64) -> Vec<u8> {
    let tkhd = tkhd(1, (session.duration.max(0.0) * 1000.0) as u64, session.width, session.height, false);
    let mdhd = mdhd(session.video_scale.max(1), duration_ticks);
    let hdlr = hdlr(b"vide", "VideoHandler");
    let stbl = box_of(b"stbl", &concat(&[
        stsd_video(session),
        empty_full(b"stts"),
        empty_full(b"stsc"),
        empty_stsz(),
        empty_full(b"stco"),
    ]));
    let minf = box_of(b"minf", &concat(&[vmhd(), dinf(), stbl]));
    let mdia = box_of(b"mdia", &concat(&[mdhd, hdlr, minf]));
    box_of(b"trak", &concat(&[tkhd, mdia]))
}

fn trak_audio(session: &Session, duration_ticks: u64) -> Vec<u8> {
    let tkhd = tkhd(2, (session.duration.max(0.0) * 1000.0) as u64, 0, 0, true);
    let mdhd = mdhd(session.audio_rate.max(1), duration_ticks);
    let hdlr = hdlr(b"soun", "SoundHandler");
    let stbl = box_of(b"stbl", &concat(&[
        stsd_audio(session),
        empty_full(b"stts"),
        empty_full(b"stsc"),
        empty_stsz(),
        empty_full(b"stco"),
    ]));
    let minf = box_of(b"minf", &concat(&[smhd(), dinf(), stbl]));
    let mdia = box_of(b"mdia", &concat(&[mdhd, hdlr, minf]));
    box_of(b"trak", &concat(&[tkhd, mdia]))
}

fn tkhd(track_id: u32, duration_ms: u64, width: u32, height: u32, audio: bool) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&track_id.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&(duration_ms.min(u32::MAX as u64) as u32).to_be_bytes());
    body.extend_from_slice(&[0u8; 8]);
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&(if audio { 0x0100u16 } else { 0 }).to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&identity_matrix());
    body.extend_from_slice(&(width << 16).to_be_bytes());
    body.extend_from_slice(&(height << 16).to_be_bytes());
    full_box(b"tkhd", 0, 0x7, &body)
}

fn mdhd(timescale: u32, duration: u64) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&timescale.to_be_bytes());
    body.extend_from_slice(&(duration.min(u32::MAX as u64) as u32).to_be_bytes());
    body.extend_from_slice(&0x55C4u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    full_box(b"mdhd", 0, 0, &body)
}

fn hdlr(kind: &[u8; 4], name: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(kind);
    body.extend_from_slice(&[0u8; 12]);
    body.extend_from_slice(name.as_bytes());
    body.push(0);
    full_box(b"hdlr", 0, 0, &body)
}

fn vmhd() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    full_box(b"vmhd", 0, 1, &body)
}

fn smhd() -> Vec<u8> {
    full_box(b"smhd", 0, 0, &[0, 0, 0, 0])
}

fn dinf() -> Vec<u8> {
    let url = full_box(b"url ", 0, 1, &[]);
    let mut dref_body = Vec::new();
    dref_body.extend_from_slice(&1u32.to_be_bytes());
    dref_body.extend_from_slice(&url);
    box_of(b"dinf", &full_box(b"dref", 0, 0, &dref_body))
}

fn empty_full(kind: &[u8; 4]) -> Vec<u8> {
    full_box(kind, 0, 0, &0u32.to_be_bytes())
}

fn empty_stsz() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    full_box(b"stsz", 0, 0, &body)
}

fn stsd_video(session: &Session) -> Vec<u8> {
    let kind = if session.hevc { *b"hvc1" } else { *b"avc1" };
    let config_kind = if session.hevc { *b"hvcC" } else { *b"avcC" };
    let mut entry = vec![0u8; 78];
    entry[6] = 0;
    entry[7] = 1;
    entry[24..26].copy_from_slice(&(session.width.min(u16::MAX as u32) as u16).to_be_bytes());
    entry[26..28].copy_from_slice(&(session.height.min(u16::MAX as u32) as u16).to_be_bytes());
    entry[28..32].copy_from_slice(&0x0048_0000u32.to_be_bytes());
    entry[32..36].copy_from_slice(&0x0048_0000u32.to_be_bytes());
    entry[40] = 0;
    entry[41] = 1;
    entry[74] = 0;
    entry[75] = 0x18;
    entry[76] = 0xFF;
    entry[77] = 0xFF;
    entry.extend(box_of(&config_kind, &session.avcc));
    let sample = box_of(&kind, &entry);
    let mut body = Vec::new();
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend(sample);
    full_box(b"stsd", 0, 0, &body)
}

fn stsd_audio(session: &Session) -> Vec<u8> {
    let rate = session.audio_rate.max(1);
    let channels = session.channels.max(1).min(8);
    let mut entry = vec![0u8; 28];
    entry[7] = 1;
    entry[16..18].copy_from_slice(&channels.to_be_bytes());
    entry[18..20].copy_from_slice(&16u16.to_be_bytes());
    entry[24..28].copy_from_slice(&(rate << 16).to_be_bytes());
    entry.extend(esds(session.asc.as_deref().unwrap_or(&[0x12, 0x10])));
    let sample = box_of(b"mp4a", &entry);
    let mut body = Vec::new();
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend(sample);
    full_box(b"stsd", 0, 0, &body)
}

fn esds(asc: &[u8]) -> Vec<u8> {
    let dsi = descriptor(0x05, asc);
    let mut dec = Vec::new();
    dec.push(0x40);
    dec.push(0x15);
    dec.extend_from_slice(&[0, 0, 0]);
    dec.extend_from_slice(&0u32.to_be_bytes());
    dec.extend_from_slice(&0u32.to_be_bytes());
    dec.extend(dsi);
    let mut es = Vec::new();
    es.extend_from_slice(&1u16.to_be_bytes());
    es.push(0);
    es.extend(descriptor(0x04, &dec));
    es.extend(descriptor(0x06, &[0x02]));
    full_box(b"esds", 0, 0, &descriptor(0x03, &es))
}

fn descriptor(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let mut rest = payload.len();
    let mut parts = Vec::new();
    loop {
        parts.push((rest & 0x7F) as u8);
        rest >>= 7;
        if rest == 0 {
            break;
        }
    }
    parts.reverse();
    for (index, byte) in parts.iter().enumerate() {
        let marker = if index + 1 == parts.len() { 0 } else { 0x80 };
        out.push(byte | marker);
    }
    out.extend_from_slice(payload);
    out
}

fn trex(track: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&track.to_be_bytes());
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    full_box(b"trex", 0, 0, &body)
}

fn build_fragment(session: &Session, video: &[Owned], audio: &[Owned]) -> Vec<u8> {
    let seq = session.seq.max(1);
    let mut video_bytes = Vec::new();
    for sample in video {
        video_bytes.extend_from_slice(&sample.data);
    }
    let mut audio_bytes = Vec::new();
    if session.use_audio {
        for sample in audio {
            audio_bytes.extend_from_slice(&sample.data);
        }
    }
    let audio = if session.use_audio { audio } else { &[] };
    let (mut video_traf, video_patch) = traf_video(video, session.origin_ticks);
    let (mut audio_traf, audio_patch) = if audio.is_empty() {
        (Vec::new(), 0)
    } else {
        traf_audio(audio, session)
    };
    let mfhd = full_box(b"mfhd", 0, 0, &seq.to_be_bytes());
    let moof_size = 8 + mfhd.len() + video_traf.len() + audio_traf.len();
    patch_offset(&mut video_traf, video_patch, (moof_size + 8) as i32);
    if !audio_traf.is_empty() {
        patch_offset(&mut audio_traf, audio_patch, (moof_size + 8 + video_bytes.len()) as i32);
    }
    let moof = box_of(b"moof", &concat(&[mfhd, video_traf, audio_traf]));
    let mut mdat = Vec::new();
    let payload = video_bytes.len() + audio_bytes.len();
    mdat.extend_from_slice(&((8 + payload) as u32).to_be_bytes());
    mdat.extend_from_slice(b"mdat");
    mdat.extend(video_bytes);
    mdat.extend(audio_bytes);
    let mut out = moof;
    out.extend(mdat);
    out
}

fn patch_offset(traf: &mut [u8], at: usize, offset: i32) {
    if at + 4 <= traf.len() {
        traf[at..at + 4].copy_from_slice(&offset.to_be_bytes());
    }
}

fn traf_video(video: &[Owned], origin: u64) -> (Vec<u8>, usize) {
    let base = video.first().map(|sample| sample.dts.saturating_sub(origin)).unwrap_or(0);
    let mut rows = Vec::new();
    for sample in video {
        let flags = if sample.key { 0x0200_0000u32 } else { 0x0101_0000 };
        let cts = sample.pts as i64 - sample.dts as i64;
        rows.push((sample.duration.max(1), sample.data.len() as u32, flags, cts as i32));
    }
    traf(1, base, &rows)
}

fn traf_audio(audio: &[Owned], session: &Session) -> (Vec<u8>, usize) {
    let rate = session.audio_rate.max(1) as u64;
    let origin_ms = ticks_to_ms(session.origin_ticks, session.video_scale.max(1));
    let origin_samples = origin_ms.saturating_mul(rate) / 1000;
    let mut rows = Vec::new();
    for sample in audio {
        rows.push((sample.duration.max(1), sample.data.len() as u32, 0x0200_0000u32, 0));
    }
    let base = audio.first().map(|sample| sample.dts.saturating_sub(origin_samples)).unwrap_or(0);
    traf(2, base, &rows)
}

fn traf(track: u32, base: u64, rows: &[(u32, u32, u32, i32)]) -> (Vec<u8>, usize) {
    let tfhd = full_box(b"tfhd", 0, 0x020000, &track.to_be_bytes());
    let mut tfdt_body = Vec::new();
    tfdt_body.extend_from_slice(&base.to_be_bytes());
    let tfdt = full_box(b"tfdt", 1, 0, &tfdt_body);
    let mut trun_body = Vec::new();
    trun_body.extend_from_slice(&(rows.len() as u32).to_be_bytes());
    trun_body.extend_from_slice(&0i32.to_be_bytes());
    for (duration, size, flags, cts) in rows {
        trun_body.extend_from_slice(&duration.to_be_bytes());
        trun_body.extend_from_slice(&size.to_be_bytes());
        trun_body.extend_from_slice(&flags.to_be_bytes());
        trun_body.extend_from_slice(&cts.to_be_bytes());
    }
    let trun = full_box(b"trun", 1, 0x0F01, &trun_body);
    let offset_at = 8 + tfhd.len() + tfdt.len() + 16;
    let traf = box_of(b"traf", &concat(&[tfhd, tfdt, trun]));
    (traf, offset_at)
}

fn assign_decode(frames: &[(u64, bool, u64, u32)]) -> Vec<(u64, u64, u32, bool, u64, u32)> {
    if frames.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<u64> = frames.iter().map(|(pts, _, _, _)| *pts).collect();
    sorted.sort_unstable();
    let mut out = Vec::with_capacity(frames.len());
    for (index, (pts, key, offset, size)) in frames.iter().enumerate() {
        let dts = sorted[index];
        let next = sorted.get(index + 1).copied().unwrap_or(dts.saturating_add(1));
        let duration = next.saturating_sub(dts).max(1) as u32;
        out.push((dts, *pts, duration, *key, *offset, *size));
    }
    out
}

struct MkvPlay {
    file: File,
    len: u64,
    segment_start: u64,
    pos: u64,
    cluster_end: u64,
    cluster_time: u64,
    scale: u64,
    video_track: u64,
    audio_track: Option<u64>,
    cues: Vec<(u64, u64)>,
    first_cluster: u64,
    audio_rate: u32,
    staging_v: Vec<(u64, bool, u64, u32)>,
    staging_a: VecDeque<Owned>,
    ready_v: VecDeque<Owned>,
    ready_a: VecDeque<Owned>,
    eof: bool,
    seek_ms: Option<u64>,
}

impl MkvPlay {
    fn seek(&mut self, ms: u64) -> Result<(), String> {
        self.staging_v.clear();
        self.staging_a.clear();
        self.ready_v.clear();
        self.ready_a.clear();
        self.seek_ms = Some(ms);
        self.eof = false;
        let units = ms.saturating_mul(1_000_000) / self.scale.max(1);
        let mut at = self.first_cluster;
        for &(time, pos) in &self.cues {
            if time <= units {
                at = self.segment_start + pos;
            } else {
                break;
            }
        }
        if self.cues.is_empty() && ms > 0 {
            at = self.find_cluster(units)?;
        }
        self.pos = at;
        self.cluster_end = at;
        Ok(())
    }

    fn find_cluster(&mut self, units: u64) -> Result<u64, String> {
        let mut pos = self.first_cluster;
        let mut previous = pos;
        while pos + 8 < self.len {
            let (id, size, unknown, data_pos) = read_header(&mut self.file, pos, self.len)?;
            if id != 0x1F43B675 {
                break;
            }
            let end = if unknown { self.len } else { data_pos + size };
            let time = cluster_time_at(&mut self.file, data_pos, end)?;
            if time > units {
                return Ok(previous);
            }
            previous = pos;
            if unknown {
                return Ok(pos);
            }
            pos = end;
        }
        Ok(previous)
    }

    fn next_window(&mut self, use_audio: bool, avcc: &[u8]) -> Result<(Vec<Owned>, Vec<Owned>), String> {
        while self.ready_v.is_empty() && !self.eof {
            self.pump()?;
        }
        if self.ready_v.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let start_ms = self.ready_v.front().map(|sample| sample.pts).unwrap_or(0);
        let mut video = Vec::new();
        let mut bytes = 0u64;
        while let Some(front) = self.ready_v.front() {
            if !video.is_empty() && (front.pts.saturating_sub(start_ms) >= FRAGMENT_MS || bytes >= MAX_FRAGMENT_BYTES) {
                break;
            }
            if let Some(sample) = self.ready_v.pop_front() {
                bytes += sample.size_hint();
                video.push(load_owned(&mut self.file, sample, avcc, true)?);
            }
        }
        let end_ms = start_ms + FRAGMENT_MS + 40;
        let mut audio = Vec::new();
        if use_audio {
            while let Some(front) = self.ready_a.front() {
                if front.pts > end_ms && !audio.is_empty() {
                    break;
                }
                if front.pts + 20 < start_ms {
                    self.ready_a.pop_front();
                    continue;
                }
                if front.pts > end_ms {
                    break;
                }
                if let Some(sample) = self.ready_a.pop_front() {
                    audio.push(load_owned(&mut self.file, sample, avcc, false)?);
                }
            }
        }
        Ok((video, audio))
    }

    fn pump(&mut self) -> Result<(), String> {
        if self.eof {
            self.flush_staging(true);
            return Ok(());
        }
        let before = self.staging_v.len();
        self.read_some()?;
        if self.staging_v.len() == before && self.ready_v.is_empty() {
            self.flush_staging(true);
        }
        Ok(())
    }

    fn read_some(&mut self) -> Result<(), String> {
        if self.pos + 4 >= self.len {
            self.eof = true;
            self.flush_staging(true);
            return Ok(());
        }
        if self.pos >= self.cluster_end {
            let (id, size, unknown, data_pos) = read_header(&mut self.file, self.pos, self.len)?;
            if id != 0x1F43B675 {
                self.eof = true;
                self.flush_staging(true);
                return Ok(());
            }
            self.cluster_time = cluster_time_at(&mut self.file, data_pos, if unknown { self.len } else { data_pos + size })?;
            self.cluster_end = if unknown { self.len } else { data_pos + size };
            self.pos = data_pos;
            return Ok(());
        }
        let (id, size, unknown, data_pos) = read_header(&mut self.file, self.pos, self.cluster_end)?;
        let next = if unknown { self.cluster_end } else { data_pos + size };
        if id == 0xE7 {
            self.cluster_time = read_uint(&mut self.file, data_pos, size.min(8))?;
        } else if id == 0xA3 {
            self.take_block(data_pos, size, true)?;
        } else if id == 0xA0 {
            self.take_group(data_pos, size)?;
        }
        self.pos = next.min(self.cluster_end);
        Ok(())
    }

    fn take_group(&mut self, pos: u64, size: u64) -> Result<(), String> {
        let end = pos + size;
        let mut cursor = pos;
        let mut block_at = None;
        let mut block_size = 0u64;
        let mut referenced = false;
        while cursor + 2 < end {
            let (id, size, _, data_pos) = read_header(&mut self.file, cursor, end)?;
            if id == 0xA1 {
                block_at = Some(data_pos);
                block_size = size;
            } else if id == 0xFB {
                referenced = true;
            }
            cursor = data_pos + size;
        }
        if let Some(at) = block_at {
            let key_override = Some(!referenced);
            self.take_block_inner(at, block_size, false, key_override)?;
        }
        Ok(())
    }

    fn take_block(&mut self, pos: u64, size: u64, simple: bool) -> Result<(), String> {
        self.take_block_inner(pos, size, simple, None)
    }

    fn take_block_inner(&mut self, pos: u64, size: u64, simple: bool, key_override: Option<bool>) -> Result<(), String> {
        if size < 4 || size > 32 * 1024 * 1024 {
            return Ok(());
        }
        let header_len = size.min(8192) as usize;
        let bytes = read_file(&mut self.file, pos, header_len as u32).unwrap_or_default();
        if bytes.len() < 4 {
            return Ok(());
        }
        let (track, track_len) = match read_vint(&bytes, 0, false) {
            Some(v) => v,
            None => return Ok(()),
        };
        if track_len + 3 > bytes.len() {
            return Ok(());
        }
        let rel = i16::from_be_bytes([bytes[track_len], bytes[track_len + 1]]) as i64;
        let flags = bytes[track_len + 2];
        let mut key = if simple { flags & 0x80 != 0 } else { key_override.unwrap_or(true) };
        if let Some(forced) = key_override {
            key = forced;
        }
        let lace = (flags >> 1) & 3;
        let payload_off = track_len + 3;
        let frames = laced_sizes(&bytes[payload_off..], lace, size as usize - payload_off);
        let scale = self.scale.max(1);
        let base_units = self.cluster_time as i64 + rel;
        let base_units = base_units.max(0) as u64;
        let pts_ms = base_units.saturating_mul(scale) / 1_000_000;
        if let Some(target) = self.seek_ms {
            if track == self.video_track && pts_ms + 1500 < target {
                return Ok(());
            }
            if track == self.video_track && key && pts_ms <= target + 1 {
                self.seek_ms = None;
            } else if track == self.video_track && pts_ms > target && key {
                self.seek_ms = None;
            } else if track == self.video_track && self.seek_ms.is_some() && !key {
                return Ok(());
            } else if self.seek_ms.is_some() && track != self.video_track {
                return Ok(());
            }
        }
        let mut cursor = pos + payload_off as u64;
        if frames.is_empty() {
            return Ok(());
        }
        let lace_header = frames.iter().map(|(extra, _)| *extra).max().unwrap_or(0);
        cursor += lace_header as u64;
        for (index, (_, frame_size)) in frames.iter().enumerate() {
            let this_key = key && index == 0;
            let pts = pts_ms.saturating_add(index as u64);
            if track == self.video_track {
                self.push_video(pts, this_key, cursor, *frame_size as u32);
            } else if self.audio_track == Some(track) {
                self.push_audio(pts, cursor, *frame_size as u32);
            }
            cursor += *frame_size as u64;
        }
        Ok(())
    }

    fn push_video(&mut self, pts: u64, key: bool, offset: u64, size: u32) {
        if key && !self.staging_v.is_empty() {
            let start = self.staging_v[0].0;
            if pts.saturating_sub(start) >= 400 || self.staging_v.len() >= 48 {
                self.flush_staging(false);
            }
        }
        self.staging_v.push((pts, key, offset, size));
        if let (Some(&first), Some(&last)) = (self.staging_v.first(), self.staging_v.last()) {
            if last.0.saturating_sub(first.0) >= 2000 {
                self.flush_staging(false);
            }
        }
    }

    fn push_audio(&mut self, pts: u64, offset: u64, size: u32) {
        self.staging_a.push_back(Owned {
            dts: 0,
            pts,
            duration: 1024,
            key: true,
            data: Vec::new(),
            at: Some((offset, size)),
        });
    }

    fn flush_staging(&mut self, all: bool) {
        if self.staging_v.is_empty() {
            return;
        }
        let frames = if all {
            std::mem::take(&mut self.staging_v)
        } else {
            std::mem::take(&mut self.staging_v)
        };
        let timed = assign_decode(&frames);
        let rate = self.audio_rate.max(1) as u64;
        for (dts, pts, duration, key, offset, size) in timed {
            self.ready_v.push_back(Owned {
                dts,
                pts,
                duration,
                key,
                data: Vec::new(),
                at: Some((offset, size)),
            });
        }
        while let Some(sample) = self.staging_a.pop_front() {
            self.ready_a.push_back(Owned {
                dts: sample.pts.saturating_mul(rate) / 1000,
                pts: sample.pts,
                duration: 1024,
                key: true,
                data: Vec::new(),
                at: sample.at,
            });
        }
    }
}

impl Owned {
    fn size_hint(&self) -> u64 {
        self.at.map(|(_, size)| size as u64).unwrap_or(self.data.len() as u64)
    }
}

fn load_owned(file: &mut File, mut sample: Owned, avcc: &[u8], video: bool) -> Result<Owned, String> {
    if let Some((offset, size)) = sample.at.take() {
        let raw = read_file(file, offset, size)?;
        sample.data = if video { normalize_nals(&raw, avcc) } else { raw };
    }
    Ok(sample)
}

fn laced_sizes(header_and_rest: &[u8], lace: u8, payload_len: usize) -> Vec<(usize, usize)> {
    if lace == 0 {
        return vec![(0, payload_len)];
    }
    if header_and_rest.is_empty() {
        return Vec::new();
    }
    let count = header_and_rest[0] as usize + 1;
    if count == 0 || count > 64 {
        return vec![(0, payload_len)];
    }
    let mut cursor = 1usize;
    let mut sizes = Vec::new();
    if lace == 2 {
        let remain = payload_len.saturating_sub(1);
        let size = remain / count;
        return (0..count).map(|_| (1, size)).collect();
    }
    if lace == 1 {
        for _ in 0..count - 1 {
            let mut size = 0usize;
            loop {
                if cursor >= header_and_rest.len() {
                    return vec![(0, payload_len)];
                }
                let value = header_and_rest[cursor] as usize;
                cursor += 1;
                size += value;
                if value != 255 {
                    break;
                }
            }
            sizes.push(size);
        }
    } else if lace == 3 {
        let Some((first, len)) = read_vint(header_and_rest, cursor, false) else {
            return vec![(0, payload_len)];
        };
        cursor += len;
        sizes.push(first as usize);
        let mut previous = first as i64;
        for _ in 1..count - 1 {
            let Some((delta, len)) = read_signed_vint(header_and_rest, cursor) else {
                return vec![(0, payload_len)];
            };
            cursor += len;
            previous += delta;
            sizes.push(previous.max(0) as usize);
        }
    }
    let used: usize = sizes.iter().sum();
    let header = cursor;
    let last = payload_len.saturating_sub(header).saturating_sub(used);
    sizes.push(last);
    sizes.into_iter().map(|size| (header, size)).collect()
}

fn read_signed_vint(data: &[u8], index: usize) -> Option<(i64, usize)> {
    let (value, len) = read_vint(data, index, false)?;
    let bias = (1i64 << (7 * len as i64 - 1)) - 1;
    Some((value as i64 - bias, len))
}

fn read_vint(data: &[u8], index: usize, keep_marker: bool) -> Option<(u64, usize)> {
    if index >= data.len() {
        return None;
    }
    let first = data[index];
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || index + len > data.len() {
        return None;
    }
    let mut value = if keep_marker { first as u64 } else { (first as u64) & ((1u64 << (8 - len)) - 1) };
    for byte in &data[index + 1..index + len] {
        value = (value << 8) | *byte as u64;
    }
    Some((value, len))
}

fn read_header(file: &mut File, pos: u64, limit: u64) -> Result<(u64, u64, bool, u64), String> {
    let (id, after_id) = read_id(file, pos, limit)?;
    let (size, unknown, data_pos) = read_size(file, after_id, limit)?;
    Ok((id, size, unknown, data_pos))
}

fn read_id(file: &mut File, pos: u64, limit: u64) -> Result<(u64, u64), String> {
    let available = limit.saturating_sub(pos).min(8) as usize;
    if available == 0 {
        return Err("MKV tronqué.".into());
    }
    let bytes = read_file(file, pos, available as u32)?;
    let (value, len) = read_vint(&bytes, 0, true).ok_or("MKV illisible.")?;
    Ok((value, pos + len as u64))
}

fn read_size(file: &mut File, pos: u64, limit: u64) -> Result<(u64, bool, u64), String> {
    let available = limit.saturating_sub(pos).min(8) as usize;
    if available == 0 {
        return Err("MKV tronqué.".into());
    }
    let bytes = read_file(file, pos, available as u32)?;
    let (value, len) = read_vint(&bytes, 0, false).ok_or("MKV illisible.")?;
    let max = (1u64 << (7 * len)) - 1;
    Ok((value, value == max, pos + len as u64))
}

fn read_uint(file: &mut File, pos: u64, size: u64) -> Result<u64, String> {
    let n = size.min(8) as usize;
    if n == 0 {
        return Ok(0);
    }
    let bytes = read_file(file, pos, n as u32)?;
    let mut value = 0u64;
    for byte in bytes {
        value = (value << 8) | byte as u64;
    }
    Ok(value)
}

fn cluster_time_at(file: &mut File, pos: u64, end: u64) -> Result<u64, String> {
    if pos + 4 >= end {
        return Ok(0);
    }
    let (id, size, _, data_pos) = read_header(file, pos, end)?;
    if id == 0xE7 {
        return read_uint(file, data_pos, size.min(8));
    }
    Ok(0)
}

fn open_mkv(mut file: File) -> Result<Session, String> {
    let len = file.seek(SeekFrom::End(0)).map_err(|_| "Vidéo illisible.".to_string())?;
    let (segment_start, segment_end) = find_segment(&mut file, len)?;
    let mut info_scale = 1_000_000u64;
    let mut info_duration = 0f64;
    let mut tracks = Vec::new();
    let mut cues = Vec::new();
    let mut first_cluster = None;
    let mut seeks = Vec::new();
    let mut pos = segment_start;
    while pos + 4 < segment_end {
        let (id, size, unknown, data_pos) = read_header(&mut file, pos, segment_end)?;
        let next = if unknown { segment_end } else { (data_pos + size).min(segment_end) };
        if id == 0x1549A966 {
            parse_info(&mut file, data_pos, next, &mut info_scale, &mut info_duration)?;
        } else if id == 0x1654AE6B {
            tracks = parse_tracks(&mut file, data_pos, next)?;
        } else if id == 0x1C53BB6B && size < 16 * 1024 * 1024 {
            cues = parse_cues(&mut file, data_pos, next)?;
        } else if id == 0x114D9B74 {
            seeks = parse_seek_head(&mut file, data_pos, next)?;
        } else if id == 0x1F43B675 {
            first_cluster = Some(pos);
            break;
        }
        if unknown {
            break;
        }
        pos = next;
    }
    if tracks.iter().all(|track| track.kind != TrackKind::Video) {
        for (id, at) in seeks {
            if id == 0x1654AE6B {
                let pos = segment_start + at;
                if pos < len {
                    let (_, size, _, data_pos) = read_header(&mut file, pos, len)?;
                    tracks = parse_tracks(&mut file, data_pos, data_pos + size)?;
                }
            }
            if id == 0x1C53BB6B && cues.is_empty() {
                let pos = segment_start + at;
                if pos < len {
                    let (_, size, _, data_pos) = read_header(&mut file, pos, len)?;
                    if size < 16 * 1024 * 1024 {
                        cues = parse_cues(&mut file, data_pos, data_pos + size)?;
                    }
                }
            }
        }
    }
    let video = tracks.iter().find(|track| track.kind == TrackKind::Video).ok_or("Cette vidéo n'a pas de piste lisible.")?;
    let audio = tracks.iter().find(|track| track.kind == TrackKind::Audio);
    let hevc = video.hevc;
    let avcc = if video.private.is_empty() {
        Vec::new()
    } else {
        video.private.clone()
    };
    if avcc.is_empty() && !hevc {
        return Err("Cette vidéo n'a pas de description d'image.".into());
    }
    let asc = audio.and_then(|track| if track.private.is_empty() { None } else { Some(track.private.clone()) });
    let rate = audio.map(|track| track.rate.max(1)).unwrap_or(48_000);
    let rate = if let Some(asc) = &asc { aac_rate(asc, rate) } else { rate };
    let video_codec = if hevc { codec_hevc(&avcc) } else { codec_avc(&avcc) };
    let video_mime = format!("video/mp4; codecs=\"{video_codec}\"");
    let mime = if let Some(asc) = &asc {
        format!("video/mp4; codecs=\"{video_codec},{}\"", codec_aac(asc))
    } else {
        video_mime.clone()
    };
    let duration = if info_duration > 0.0 {
        info_duration * info_scale as f64 / 1_000_000_000.0
    } else {
        0.0
    };
    let first = first_cluster.unwrap_or(segment_start);
    Ok(Session {
        mode: PlayMode::Mse,
        duration,
        width: video.width.max(1),
        height: video.height.max(1),
        mime,
        video_mime,
        use_audio: asc.is_some(),
        sent_init: false,
        seq: 0,
        origin_ticks: 0,
        video_scale: 1000,
        audio_rate: rate,
        channels: audio.map(|track| track.channels.max(1)).unwrap_or(2),
        avcc,
        hevc,
        asc,
        source: Source::Mkv(MkvPlay {
            file,
            len,
            segment_start,
            pos: first,
            cluster_end: first,
            cluster_time: 0,
            scale: info_scale.max(1),
            video_track: video.number,
            audio_track: audio.filter(|track| !track.private.is_empty()).map(|track| track.number),
            cues,
            first_cluster: first,
            audio_rate: rate,
            staging_v: Vec::new(),
            staging_a: VecDeque::new(),
            ready_v: VecDeque::new(),
            ready_a: VecDeque::new(),
            eof: false,
            seek_ms: None,
        }),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrackKind {
    Video,
    Audio,
    Other,
}

struct MkvTrack {
    number: u64,
    kind: TrackKind,
    hevc: bool,
    width: u32,
    height: u32,
    rate: u32,
    channels: u16,
    private: Vec<u8>,
}

fn find_segment(file: &mut File, len: u64) -> Result<(u64, u64), String> {
    let mut pos = 0u64;
    while pos + 8 < len {
        let (id, size, unknown, data_pos) = read_header(file, pos, len)?;
        if id == 0x18538067 {
            let end = if unknown { len } else { (data_pos + size).min(len) };
            return Ok((data_pos, end));
        }
        if unknown {
            break;
        }
        pos = data_pos + size;
    }
    Err("Ce MKV est illisible.".into())
}

fn parse_info(file: &mut File, mut pos: u64, end: u64, scale: &mut u64, duration: &mut f64) -> Result<(), String> {
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0x2AD7B1 {
            *scale = read_uint(file, data_pos, size)?.max(1);
        } else if id == 0x4489 && (size == 4 || size == 8) {
            let bytes = read_file(file, data_pos, size as u32)?;
            *duration = if size == 8 {
                f64::from_be_bytes(bytes.try_into().unwrap_or([0; 8]))
            } else {
                f32::from_be_bytes(bytes.try_into().unwrap_or([0; 4])) as f64
            };
        }
        pos = data_pos + size;
    }
    Ok(())
}

fn parse_tracks(file: &mut File, mut pos: u64, end: u64) -> Result<Vec<MkvTrack>, String> {
    let mut tracks = Vec::new();
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0xAE {
            if let Some(track) = parse_track_entry(file, data_pos, data_pos + size)? {
                tracks.push(track);
            }
        }
        pos = data_pos + size;
    }
    Ok(tracks)
}

fn parse_track_entry(file: &mut File, mut pos: u64, end: u64) -> Result<Option<MkvTrack>, String> {
    let mut number = 0u64;
    let mut kind = TrackKind::Other;
    let mut codec = String::new();
    let mut private = Vec::new();
    let mut width = 0u32;
    let mut height = 0u32;
    let mut rate = 48_000u32;
    let mut channels = 2u16;
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0xD7 {
            number = read_uint(file, data_pos, size)?;
        } else if id == 0x83 {
            kind = match read_uint(file, data_pos, size)? {
                1 => TrackKind::Video,
                2 => TrackKind::Audio,
                _ => TrackKind::Other,
            };
        } else if id == 0x86 && size < 128 {
            let bytes = read_file(file, data_pos, size as u32)?;
            codec = String::from_utf8_lossy(&bytes).trim_matches(char::from(0)).to_string();
        } else if id == 0x63A2 && size < 2 * 1024 * 1024 {
            private = read_file(file, data_pos, size as u32)?;
        } else if id == 0xE0 {
            parse_video_size(file, data_pos, data_pos + size, &mut width, &mut height)?;
        } else if id == 0xE1 {
            parse_audio_info(file, data_pos, data_pos + size, &mut rate, &mut channels)?;
        }
        pos = data_pos + size;
    }
    let hevc = codec == "V_MPEGH/ISO/HEVC";
    let avc = codec == "V_MPEG4/ISO/AVC";
    let aac = codec == "A_AAC";
    if kind == TrackKind::Video && !avc && !hevc {
        return Ok(None);
    }
    if kind == TrackKind::Audio && !aac {
        return Ok(None);
    }
    if kind == TrackKind::Other {
        return Ok(None);
    }
    Ok(Some(MkvTrack { number, kind, hevc, width, height, rate, channels, private }))
}

fn parse_video_size(file: &mut File, mut pos: u64, end: u64, width: &mut u32, height: &mut u32) -> Result<(), String> {
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0xB0 {
            *width = read_uint(file, data_pos, size)?.min(u32::MAX as u64) as u32;
        } else if id == 0xBA {
            *height = read_uint(file, data_pos, size)?.min(u32::MAX as u64) as u32;
        }
        pos = data_pos + size;
    }
    Ok(())
}

fn parse_audio_info(file: &mut File, mut pos: u64, end: u64, rate: &mut u32, channels: &mut u16) -> Result<(), String> {
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0xB5 && (size == 4 || size == 8) {
            let bytes = read_file(file, data_pos, size as u32)?;
            let freq = if size == 8 {
                f64::from_be_bytes(bytes.try_into().unwrap_or([0; 8]))
            } else {
                f32::from_be_bytes(bytes.try_into().unwrap_or([0; 4])) as f64
            };
            if freq > 0.0 {
                *rate = freq.round() as u32;
            }
        } else if id == 0x9F {
            *channels = read_uint(file, data_pos, size)?.min(8) as u16;
        }
        pos = data_pos + size;
    }
    Ok(())
}

fn parse_cues(file: &mut File, mut pos: u64, end: u64) -> Result<Vec<(u64, u64)>, String> {
    let mut cues = Vec::new();
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0xBB {
            if let Some(cue) = parse_cue_point(file, data_pos, data_pos + size)? {
                cues.push(cue);
            }
        }
        pos = data_pos + size;
    }
    Ok(cues)
}

fn parse_cue_point(file: &mut File, mut pos: u64, end: u64) -> Result<Option<(u64, u64)>, String> {
    let mut time = None;
    let mut cluster = None;
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0xB3 {
            time = Some(read_uint(file, data_pos, size)?);
        } else if id == 0xB7 {
            let mut cursor = data_pos;
            let limit = data_pos + size;
            while cursor + 2 < limit {
                let (id, size, unknown, at) = read_header(file, cursor, limit)?;
                if unknown {
                    break;
                }
                if id == 0xF1 {
                    cluster = Some(read_uint(file, at, size)?);
                }
                cursor = at + size;
            }
        }
        pos = data_pos + size;
    }
    Ok(match (time, cluster) {
        (Some(time), Some(cluster)) => Some((time, cluster)),
        _ => None,
    })
}

fn parse_seek_head(file: &mut File, mut pos: u64, end: u64) -> Result<Vec<(u64, u64)>, String> {
    let mut seeks = Vec::new();
    while pos + 2 < end {
        let (id, size, unknown, data_pos) = read_header(file, pos, end)?;
        if unknown {
            break;
        }
        if id == 0x4DBB {
            let mut cursor = data_pos;
            let limit = data_pos + size;
            let mut seek_id = None;
            let mut seek_pos = None;
            while cursor + 2 < limit {
                let (id, size, unknown, at) = read_header(file, cursor, limit)?;
                if unknown {
                    break;
                }
                if id == 0x53AB && size <= 8 {
                    let bytes = read_file(file, at, size as u32)?;
                    let mut value = 0u64;
                    for byte in bytes {
                        value = (value << 8) | byte as u64;
                    }
                    seek_id = Some(value);
                } else if id == 0x53AC {
                    seek_pos = Some(read_uint(file, at, size)?);
                }
                cursor = at + size;
            }
            if let (Some(id), Some(at)) = (seek_id, seek_pos) {
                seeks.push((id, at));
            }
        }
        pos = data_pos + size;
    }
    Ok(seeks)
}

fn open_mov(mut file: File) -> Result<Session, String> {
    let len = file.seek(SeekFrom::End(0)).map_err(|_| "Vidéo illisible.".to_string())?;
    let mut pos = 0u64;
    let mut moov = None;
    while pos + 8 <= len {
        let (kind, payload_pos, payload_end, next) = read_iso_box(&mut file, pos, len)?;
        if &kind == b"moov" {
            if payload_end - payload_pos > 64 * 1024 * 1024 {
                return Err("Cette vidéo est trop complexe pour l'aperçu.".into());
            }
            moov = Some(read_file(&mut file, payload_pos, (payload_end - payload_pos) as u32)?);
            break;
        }
        pos = next;
    }
    let moov = moov.ok_or("Cette vidéo MOV est illisible.")?;
    let tracks = parse_moov(&moov)?;
    session_from_tracks(file, tracks)
}

fn open_avi(mut file: File) -> Result<Session, String> {
    let len = file.seek(SeekFrom::End(0)).map_err(|_| "Vidéo illisible.".to_string())?;
    let header = read_file(&mut file, 0, 12)?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"AVI " {
        return Err("Cet AVI est illisible.".into());
    }
    let mut pos = 12u64;
    let mut hdrl = None;
    let mut movi_data = 0u64;
    let mut idx = None;
    while pos + 8 <= len {
        let chunk = read_file(&mut file, pos, 8)?;
        let size = u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as u64;
        let next = pos + 8 + size + (size & 1);
        if &chunk[0..4] == b"LIST" {
            let kind = read_file(&mut file, pos + 8, 4)?;
            if &kind == b"hdrl" && size < 8 * 1024 * 1024 {
                hdrl = Some(read_file(&mut file, pos + 12, (size - 4) as u32)?);
            } else if &kind == b"movi" {
                movi_data = pos + 12;
            }
        } else if &chunk[0..4] == b"idx1" && size < 32 * 1024 * 1024 {
            idx = Some(read_file(&mut file, pos + 8, size as u32)?);
        }
        pos = next;
    }
    let hdrl = hdrl.ok_or("Cet AVI n'a pas d'en-tête.")?;
    let streams = parse_avi_header(&hdrl)?;
    let video = streams.iter().find(|stream| stream.video).ok_or("Cet AVI n'a pas d'image lisible.")?;
    let mut samples = if let Some(idx) = idx {
        avi_samples_from_index(&mut file, &idx, movi_data, len, video.index)?
    } else {
        return Err("Cet AVI ne peut pas être parcouru.".into());
    };
    if samples.is_empty() {
        return Err("Cet AVI est vide.".into());
    }
    if video.mjpeg {
        let frame_ms = (video.sample_duration as u64 * 1000 / video.timescale.max(1) as u64).max(1);
        for (index, sample) in samples.iter_mut().enumerate() {
            sample.pts = index as u64 * frame_ms;
            sample.dts = sample.pts;
            sample.duration = frame_ms as u32;
        }
        let duration = samples.len() as f64 * video.frame_sec();
        return Ok(Session {
            mode: PlayMode::Jpeg,
            duration,
            width: video.width.max(1),
            height: video.height.max(1),
            mime: String::new(),
            video_mime: String::new(),
            use_audio: false,
            sent_init: true,
            seq: 0,
            origin_ticks: 0,
            video_scale: 1000,
            audio_rate: 1,
            channels: 0,
            avcc: Vec::new(),
            hevc: false,
            asc: None,
            source: Source::Jpeg { file, frames: samples, index: 0 },
        });
    }
    let mut avcc = video.avcc.clone();
    if avcc.is_empty() {
        for sample in samples.iter().take(12) {
            let raw = read_file(&mut file, sample.offset, sample.size.min(256 * 1024))?;
            if let Some(built) = avcc_from_annexb(&raw) {
                avcc = built;
                break;
            }
        }
    }
    if avcc.is_empty() {
        return Err("Cet AVI utilise un codec que l'aperçu ne décode pas.".into());
    }
    avi_fix_duration(&mut samples, video.sample_duration);
    let scale = video.timescale.max(1);
    let duration = samples.last().map(|sample| ticks_to_ms(sample.pts.saturating_add(sample.duration as u64), scale) as f64 / 1000.0).unwrap_or(0.0);
    let codec = codec_avc(&avcc);
    Ok(Session {
        mode: PlayMode::Mse,
        duration,
        width: video.width.max(1),
        height: video.height.max(1),
        mime: format!("video/mp4; codecs=\"{codec}\""),
        video_mime: format!("video/mp4; codecs=\"{codec}\""),
        use_audio: false,
        sent_init: false,
        seq: 0,
        origin_ticks: samples.first().map(|sample| sample.dts).unwrap_or(0),
        video_scale: scale,
        audio_rate: 1,
        channels: 0,
        avcc,
        hevc: false,
        asc: None,
        source: Source::Indexed { file, video: samples, audio: Vec::new(), video_i: 0, audio_i: 0 },
    })
}

struct AviStream {
    index: usize,
    video: bool,
    mjpeg: bool,
    width: u32,
    height: u32,
    timescale: u32,
    sample_duration: u32,
    avcc: Vec<u8>,
}

impl AviStream {
    fn frame_sec(&self) -> f64 {
        if self.timescale == 0 {
            return 1.0 / 25.0;
        }
        self.sample_duration.max(1) as f64 / self.timescale as f64
    }
}

fn parse_avi_header(data: &[u8]) -> Result<Vec<AviStream>, String> {
    let mut streams = Vec::new();
    let mut i = 0usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut default_frame_us = 40_000u32;
    while i + 8 <= data.len() {
        let size = u32::from_le_bytes(data[i + 4..i + 8].try_into().unwrap()) as usize;
        let next = i + 8 + size + (size & 1);
        if next > data.len() {
            break;
        }
        let kind = &data[i..i + 4];
        let body = &data[i + 8..i + 8 + size];
        if kind == b"avih" && body.len() >= 32 {
            default_frame_us = u32::from_le_bytes(body[0..4].try_into().unwrap()).max(1);
            width = u32::from_le_bytes(body[32..36].try_into().unwrap());
            height = u32::from_le_bytes(body[36..40].try_into().unwrap());
        } else if kind == b"LIST" && body.len() >= 4 && &body[0..4] == b"strl" {
            if let Some(stream) = parse_strl(&body[4..], streams.len(), width, height, default_frame_us) {
                streams.push(stream);
            }
        }
        i = next;
    }
    Ok(streams)
}

fn parse_strl(data: &[u8], index: usize, width: u32, height: u32, frame_us: u32) -> Option<AviStream> {
    let mut i = 0usize;
    let mut video = false;
    let mut scale = 1u32;
    let mut rate = 25u32;
    let mut compression = [0u8; 4];
    let mut extra = Vec::new();
    let mut w = width;
    let mut h = height;
    while i + 8 <= data.len() {
        let size = u32::from_le_bytes(data[i + 4..i + 8].try_into().ok()?) as usize;
        let next = i + 8 + size + (size & 1);
        if next > data.len() {
            break;
        }
        let kind = &data[i..i + 4];
        let body = &data[i + 8..i + 8 + size];
        if kind == b"strh" && body.len() >= 32 {
            video = &body[0..4] == b"vids";
            scale = u32::from_le_bytes(body[20..24].try_into().ok()?).max(1);
            rate = u32::from_le_bytes(body[24..28].try_into().ok()?).max(1);
        } else if kind == b"strf" && video && body.len() >= 16 {
            w = i32::from_le_bytes(body[4..8].try_into().ok()?).unsigned_abs();
            h = i32::from_le_bytes(body[8..12].try_into().ok()?).unsigned_abs();
            compression = body.get(16..20)?.try_into().ok()?;
            let header = u32::from_le_bytes(body[0..4].try_into().ok()?) as usize;
            if body.len() > header {
                extra = body[header..].to_vec();
            }
        }
        i = next;
    }
    if !video {
        return None;
    }
    let fourcc = compression.to_ascii_lowercase();
    let mjpeg = fourcc.as_slice() == b"mjpg" || fourcc.as_slice() == b"jpeg";
    let h264 = matches!(fourcc.as_slice(), b"h264" | b"avc1" | b"x264");
    if !mjpeg && !h264 {
        return None;
    }
    let avcc = if extra.first() == Some(&1) { extra } else { Vec::new() };
    let (timescale, sample_duration) = if rate > 1 { (rate, scale.max(1)) } else { (1_000_000, frame_us.max(1)) };
    Some(AviStream { index, video: true, mjpeg, width: w, height: h, timescale, sample_duration, avcc })
}

fn avi_samples_from_index(file: &mut File, idx: &[u8], movi_data: u64, len: u64, stream: usize) -> Result<Vec<SampleRef>, String> {
    if idx.len() < 16 {
        return Ok(Vec::new());
    }
    let base = avi_index_base(file, idx, movi_data, len);
    let mut samples = Vec::new();
    let mut i = 0usize;
    let mut n = 0u64;
    while i + 16 <= idx.len() {
        let id = [idx[i], idx[i + 1], idx[i + 2], idx[i + 3]];
        let flags = u32::from_le_bytes(idx[i + 4..i + 8].try_into().unwrap());
        let offset = u32::from_le_bytes(idx[i + 8..i + 12].try_into().unwrap()) as u64;
        let size = u32::from_le_bytes(idx[i + 12..i + 16].try_into().unwrap());
        let stream_index = ((id[0] - b'0') as usize) * 10 + (id[1] - b'0') as usize;
        let video_chunk = id[2] == b'd' && (id[3] == b'c' || id[3] == b'b');
        if video_chunk && stream_index == stream && size > 0 {
            let at = base + offset;
            let (data_at, data_size) = locate_avi_payload(file, at, size, len);
            samples.push(SampleRef {
                offset: data_at,
                size: data_size,
                dts: n,
                pts: n,
                duration: 1,
                key: flags & 0x10 != 0 || n == 0,
            });
            n += 1;
        }
        i += 16;
    }
    if samples.iter().all(|sample| sample.duration == 1) && !samples.is_empty() {
        // duration is filled by the caller via timescale; keep 1 tick and fix below
    }
    Ok(samples)
}

fn avi_index_base(file: &mut File, idx: &[u8], movi_data: u64, len: u64) -> u64 {
    let offset = u32::from_le_bytes(idx[8..12].try_into().unwrap()) as u64;
    for base in [0, movi_data.saturating_sub(4), movi_data] {
        let at = base + offset;
        if at + 8 < len {
            if let Ok(head) = read_file(file, at, 4) {
                if head[2] == b'd' || head == [0xFF, 0xD8, 0xFF, 0xE0] || head.starts_with(&[0, 0, 0, 1]) || head.starts_with(&[0, 0, 1]) {
                    return base;
                }
            }
        }
    }
    movi_data
}

fn locate_avi_payload(file: &mut File, at: u64, size: u32, len: u64) -> (u64, u32) {
    if at + 8 < len {
        if let Ok(head) = read_file(file, at, 8) {
            let chunk = u32::from_le_bytes(head[4..8].try_into().unwrap());
            if head[2] == b'd' && (head[3] == b'c' || head[3] == b'b') {
                return (at + 8, chunk.min(size.saturating_add(32)).max(1));
            }
        }
    }
    (at, size)
}

fn session_from_tracks(file: File, tracks: Vec<BuiltTrack>) -> Result<Session, String> {
    let video = tracks.iter().find(|track| track.video).ok_or("Cette vidéo n'a pas de piste lisible.")?;
    if video.samples.is_empty() || video.config.is_empty() {
        return Err("Cette vidéo n'a pas d'image décodable.".into());
    }
    let audio = tracks.iter().find(|track| !track.video && track.aac);
    let codec = if video.hevc { codec_hevc(&video.config) } else { codec_avc(&video.config) };
    let video_mime = format!("video/mp4; codecs=\"{codec}\"");
    let asc = audio.and_then(|track| if track.config.is_empty() { None } else { Some(track.config.clone()) });
    let mime = if let Some(asc) = &asc {
        format!("video/mp4; codecs=\"{codec},{}\"", codec_aac(asc))
    } else {
        video_mime.clone()
    };
    let scale = video.timescale.max(1);
    let duration = video.duration_ticks as f64 / scale as f64;
    let rate = audio.map(|track| aac_rate(&track.config, track.timescale.max(1))).unwrap_or(1);
    Ok(Session {
        mode: PlayMode::Mse,
        duration,
        width: video.width.max(1),
        height: video.height.max(1),
        mime,
        video_mime,
        use_audio: asc.is_some(),
        sent_init: false,
        seq: 0,
        origin_ticks: video.samples.first().map(|sample| sample.dts).unwrap_or(0),
        video_scale: scale,
        audio_rate: if asc.is_some() { rate } else { 1 },
        channels: audio.map(|track| track.channels.max(1)).unwrap_or(2),
        avcc: video.config.clone(),
        hevc: video.hevc,
        asc,
        source: Source::Indexed {
            file,
            video: video.samples.clone(),
            audio: audio.map(|track| track.samples.clone()).unwrap_or_default(),
            video_i: 0,
            audio_i: 0,
        },
    })
}

struct BuiltTrack {
    video: bool,
    hevc: bool,
    aac: bool,
    width: u32,
    height: u32,
    timescale: u32,
    duration_ticks: u64,
    channels: u16,
    config: Vec<u8>,
    samples: Vec<SampleRef>,
}

fn parse_moov(data: &[u8]) -> Result<Vec<BuiltTrack>, String> {
    let mut tracks = Vec::new();
    let mut i = 0usize;
    while let Some(bx) = read_slice_box(data, i)? {
        if &bx.kind == b"trak" {
            if let Some(track) = parse_trak(bx.payload)? {
                tracks.push(track);
            }
        }
        i = bx.next;
    }
    Ok(tracks)
}

fn parse_trak(data: &[u8]) -> Result<Option<BuiltTrack>, String> {
    let mut timescale = 1000u32;
    let mut duration_ticks = 0u64;
    let mut handler = *b"vide";
    let mut tables = SampleTables::default();
    let mut i = 0usize;
    while let Some(bx) = read_slice_box(data, i)? {
        if &bx.kind == b"mdia" {
            let mut j = 0usize;
            while let Some(child) = read_slice_box(bx.payload, j)? {
                if &child.kind == b"mdhd" {
                    let (scale, duration) = parse_mdhd(child.payload)?;
                    timescale = scale;
                    duration_ticks = duration;
                } else if &child.kind == b"hdlr" {
                    if child.payload.len() >= 12 {
                        handler = child.payload[8..12].try_into().unwrap_or(*b"vide");
                    }
                } else if &child.kind == b"minf" {
                    tables = parse_minf(child.payload)?;
                }
                j = child.next;
            }
        }
        i = bx.next;
    }
    let video = &handler == b"vide" || tables.hevc || tables.avc;
    let aac = tables.aac && !video;
    if !tables.avc && !tables.hevc && !aac {
        return Ok(None);
    }
    if tables.sizes.len() > 4_000_000 {
        return Err("Cette vidéo contient trop d'images pour l'aperçu.".into());
    }
    let samples = build_samples(&tables, timescale);
    Ok(Some(BuiltTrack {
        video: video && (tables.avc || tables.hevc),
        hevc: tables.hevc,
        aac,
        width: tables.width,
        height: tables.height,
        timescale,
        duration_ticks,
        channels: tables.channels,
        config: tables.config,
        samples,
    }))
}

#[derive(Default)]
struct SampleTables {
    avc: bool,
    hevc: bool,
    aac: bool,
    width: u32,
    height: u32,
    channels: u16,
    config: Vec<u8>,
    stts: Vec<(u32, u32)>,
    stsc: Vec<(u32, u32)>,
    sizes: Vec<u32>,
    chunks: Vec<u64>,
    sync: Vec<u32>,
    ctts: Vec<(u32, i32)>,
}

fn parse_mdhd(payload: &[u8]) -> Result<(u32, u64), String> {
    if payload.len() < 8 {
        return Err("Durée illisible.".into());
    }
    let version = payload[0];
    if version == 1 {
        if payload.len() < 32 {
            return Err("Durée illisible.".into());
        }
        let scale = u32::from_be_bytes(payload[20..24].try_into().unwrap()).max(1);
        let duration = u64::from_be_bytes(payload[24..32].try_into().unwrap());
        Ok((scale, duration))
    } else {
        if payload.len() < 20 {
            return Err("Durée illisible.".into());
        }
        let scale = u32::from_be_bytes(payload[12..16].try_into().unwrap()).max(1);
        let duration = u32::from_be_bytes(payload[16..20].try_into().unwrap()) as u64;
        Ok((scale, duration))
    }
}

fn parse_minf(data: &[u8]) -> Result<SampleTables, String> {
    let mut tables = SampleTables::default();
    let mut i = 0usize;
    while let Some(bx) = read_slice_box(data, i)? {
        if &bx.kind == b"stbl" {
            let mut j = 0usize;
            while let Some(child) = read_slice_box(bx.payload, j)? {
                match &child.kind {
                    b"stsd" => parse_stsd(child.payload, &mut tables)?,
                    b"stts" => tables.stts = parse_pairs_u32(child.payload)?,
                    b"stsc" => tables.stsc = parse_stsc(child.payload)?,
                    b"stsz" => tables.sizes = parse_stsz(child.payload)?,
                    b"stco" => tables.chunks = parse_stco(child.payload, false)?,
                    b"co64" => tables.chunks = parse_stco(child.payload, true)?,
                    b"stss" => tables.sync = parse_sync(child.payload)?,
                    b"ctts" => tables.ctts = parse_ctts(child.payload)?,
                    _ => {}
                }
                j = child.next;
            }
        }
        i = bx.next;
    }
    Ok(tables)
}

fn parse_stsd(payload: &[u8], tables: &mut SampleTables) -> Result<(), String> {
    if payload.len() < 8 {
        return Ok(());
    }
    let mut i = 8usize;
    if let Some(entry) = read_slice_box(payload, i)? {
        let name = entry.kind;
        if &name == b"avc1" || &name == b"avc3" {
            tables.avc = true;
            if entry.payload.len() >= 28 {
                tables.width = u16::from_be_bytes(entry.payload[24..26].try_into().unwrap()) as u32;
                tables.height = u16::from_be_bytes(entry.payload[26..28].try_into().unwrap()) as u32;
            }
            if let Some(cfg) = find_box_loose(entry.payload, b"avcC") {
                tables.config = cfg.to_vec();
            }
        } else if &name == b"hvc1" || &name == b"hev1" {
            tables.hevc = true;
            if entry.payload.len() >= 28 {
                tables.width = u16::from_be_bytes(entry.payload[24..26].try_into().unwrap()) as u32;
                tables.height = u16::from_be_bytes(entry.payload[26..28].try_into().unwrap()) as u32;
            }
            if let Some(cfg) = find_box_loose(entry.payload, b"hvcC") {
                tables.config = cfg.to_vec();
            }
        } else if &name == b"mp4a" {
            tables.aac = true;
            if entry.payload.len() >= 20 {
                tables.channels = u16::from_be_bytes(entry.payload[16..18].try_into().unwrap());
            }
            if let Some(esds) = find_box_loose(entry.payload, b"esds") {
                if let Some(asc) = extract_asc(esds) {
                    tables.config = asc;
                }
            }
        }
        i = entry.next;
        let _ = i;
    }
    Ok(())
}

fn extract_asc(esds: &[u8]) -> Option<Vec<u8>> {
    let data = if esds.len() > 4 { &esds[4..] } else { esds };
    find_descriptor(data, 0x05)
}

fn find_descriptor(data: &[u8], tag: u8) -> Option<Vec<u8>> {
    let mut i = 0usize;
    while i + 2 < data.len() {
        if data[i] == tag {
            let (size, len) = read_desc_size(data, i + 1)?;
            let start = i + 1 + len;
            if start + size <= data.len() && size < 64 {
                return Some(data[start..start + size].to_vec());
            }
        }
        i += 1;
    }
    None
}

fn read_desc_size(data: &[u8], mut i: usize) -> Option<(usize, usize)> {
    let mut size = 0usize;
    let mut used = 0usize;
    for _ in 0..4 {
        if i >= data.len() {
            return None;
        }
        let byte = data[i];
        i += 1;
        used += 1;
        size = (size << 7) | (byte & 0x7F) as usize;
        if byte & 0x80 == 0 {
            break;
        }
    }
    Some((size, used))
}

fn find_box_loose<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    let mut i = 0usize;
    while i + 8 <= data.len() {
        if &data[i + 4..i + 8] == kind {
            let size = u32::from_be_bytes(data[i..i + 4].try_into().ok()?) as usize;
            if size >= 8 && i + size <= data.len() {
                return Some(&data[i + 8..i + size]);
            }
        }
        i += 1;
    }
    None
}

fn parse_pairs_u32(payload: &[u8]) -> Result<Vec<(u32, u32)>, String> {
    if payload.len() < 8 {
        return Ok(Vec::new());
    }
    let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(count.min(10_000));
    let mut i = 8usize;
    for _ in 0..count {
        if i + 8 > payload.len() {
            break;
        }
        let a = u32::from_be_bytes(payload[i..i + 4].try_into().unwrap());
        let b = u32::from_be_bytes(payload[i + 4..i + 8].try_into().unwrap());
        out.push((a, b));
        i += 8;
    }
    Ok(out)
}

fn parse_stsc(payload: &[u8]) -> Result<Vec<(u32, u32)>, String> {
    if payload.len() < 8 {
        return Ok(Vec::new());
    }
    let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    let mut i = 8usize;
    for _ in 0..count {
        if i + 12 > payload.len() {
            break;
        }
        let first = u32::from_be_bytes(payload[i..i + 4].try_into().unwrap());
        let per = u32::from_be_bytes(payload[i + 4..i + 8].try_into().unwrap());
        out.push((first, per));
        i += 12;
    }
    Ok(out)
}

fn parse_stsz(payload: &[u8]) -> Result<Vec<u32>, String> {
    if payload.len() < 12 {
        return Ok(Vec::new());
    }
    let sample_size = u32::from_be_bytes(payload[4..8].try_into().unwrap());
    let count = u32::from_be_bytes(payload[8..12].try_into().unwrap()) as usize;
    if count > 4_000_000 {
        return Err("Trop d'images dans cette vidéo.".into());
    }
    if sample_size > 0 {
        return Ok(vec![sample_size; count]);
    }
    let mut sizes = Vec::with_capacity(count);
    let mut i = 12usize;
    for _ in 0..count {
        if i + 4 > payload.len() {
            break;
        }
        sizes.push(u32::from_be_bytes(payload[i..i + 4].try_into().unwrap()));
        i += 4;
    }
    Ok(sizes)
}

fn parse_stco(payload: &[u8], large: bool) -> Result<Vec<u64>, String> {
    if payload.len() < 8 {
        return Ok(Vec::new());
    }
    let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(count);
    let width = if large { 8 } else { 4 };
    let mut i = 8usize;
    for _ in 0..count {
        if i + width > payload.len() {
            break;
        }
        let value = if large {
            u64::from_be_bytes(payload[i..i + 8].try_into().unwrap())
        } else {
            u32::from_be_bytes(payload[i..i + 4].try_into().unwrap()) as u64
        };
        out.push(value);
        i += width;
    }
    Ok(out)
}

fn parse_sync(payload: &[u8]) -> Result<Vec<u32>, String> {
    if payload.len() < 8 {
        return Ok(Vec::new());
    }
    let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    let mut i = 8usize;
    for _ in 0..count {
        if i + 4 > payload.len() {
            break;
        }
        out.push(u32::from_be_bytes(payload[i..i + 4].try_into().unwrap()));
        i += 4;
    }
    Ok(out)
}

fn parse_ctts(payload: &[u8]) -> Result<Vec<(u32, i32)>, String> {
    if payload.len() < 8 {
        return Ok(Vec::new());
    }
    let version = payload[0];
    let count = u32::from_be_bytes(payload[4..8].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    let mut i = 8usize;
    for _ in 0..count {
        if i + 8 > payload.len() {
            break;
        }
        let n = u32::from_be_bytes(payload[i..i + 4].try_into().unwrap());
        let offset = if version == 0 {
            u32::from_be_bytes(payload[i + 4..i + 8].try_into().unwrap()) as i32
        } else {
            i32::from_be_bytes(payload[i + 4..i + 8].try_into().unwrap())
        };
        out.push((n, offset));
        i += 8;
    }
    Ok(out)
}

fn build_samples(tables: &SampleTables, _scale: u32) -> Vec<SampleRef> {
    let count = tables.sizes.len();
    if count == 0 || tables.chunks.is_empty() || tables.stsc.is_empty() {
        return Vec::new();
    }
    let mut durations = Vec::with_capacity(count);
    for &(n, delta) in &tables.stts {
        for _ in 0..n {
            if durations.len() >= count {
                break;
            }
            durations.push(delta.max(1));
        }
    }
    while durations.len() < count {
        durations.push(*durations.last().unwrap_or(&1).max(&1));
    }
    let mut offsets = vec![0i32; count];
    let mut filled = 0usize;
    for &(n, offset) in &tables.ctts {
        for _ in 0..n {
            if filled >= count {
                break;
            }
            offsets[filled] = offset;
            filled += 1;
        }
    }
    let mut sync = vec![tables.sync.is_empty(); count];
    if !tables.sync.is_empty() {
        sync.fill(false);
        for number in &tables.sync {
            if *number >= 1 && (*number as usize) <= count {
                sync[*number as usize - 1] = true;
            }
        }
    }
    let mut samples = Vec::with_capacity(count);
    let mut sample_index = 0usize;
    let mut dts = 0u64;
    for (entry_i, &(first, per)) in tables.stsc.iter().enumerate() {
        if per == 0 {
            continue;
        }
        let next_first = tables.stsc.get(entry_i + 1).map(|item| item.0).unwrap_or(tables.chunks.len() as u32 + 1);
        let start_chunk = first.max(1) as usize;
        let end_chunk = (next_first as usize).min(tables.chunks.len() + 1);
        for chunk in start_chunk..end_chunk {
            let mut file_at = tables.chunks[chunk - 1];
            for _ in 0..per {
                if sample_index >= count {
                    return samples;
                }
                let size = tables.sizes[sample_index];
                let pts = dts as i64 + offsets[sample_index] as i64;
                samples.push(SampleRef {
                    offset: file_at,
                    size,
                    dts,
                    pts: pts.max(0) as u64,
                    duration: durations[sample_index],
                    key: sync[sample_index],
                });
                file_at += size as u64;
                dts += durations[sample_index] as u64;
                sample_index += 1;
            }
        }
    }
    samples
}

struct SliceBox<'a> {
    kind: [u8; 4],
    payload: &'a [u8],
    next: usize,
}

fn read_slice_box(data: &[u8], start: usize) -> Result<Option<SliceBox<'_>>, String> {
    if start >= data.len() || data.len() - start < 8 {
        return Ok(None);
    }
    let mut size = u32::from_be_bytes(data[start..start + 4].try_into().unwrap()) as u64;
    let kind = data[start + 4..start + 8].try_into().unwrap();
    let mut header = 8usize;
    if size == 1 {
        if data.len() - start < 16 {
            return Err("Boîte vidéo tronquée.".into());
        }
        size = u64::from_be_bytes(data[start + 8..start + 16].try_into().unwrap());
        header = 16;
    } else if size == 0 {
        size = (data.len() - start) as u64;
    }
    if size < header as u64 {
        return Err("Boîte vidéo invalide.".into());
    }
    let next = start + size as usize;
    if next > data.len() {
        return Err("Boîte vidéo trop grande.".into());
    }
    Ok(Some(SliceBox { kind, payload: &data[start + header..next], next }))
}

fn read_iso_box(file: &mut File, pos: u64, len: u64) -> Result<([u8; 4], u64, u64, u64), String> {
    let head = read_file(file, pos, 8)?;
    let mut size = u32::from_be_bytes(head[0..4].try_into().unwrap()) as u64;
    let kind = head[4..8].try_into().unwrap();
    let mut header = 8u64;
    if size == 1 {
        let extra = read_file(file, pos + 8, 8)?;
        size = u64::from_be_bytes(extra.try_into().unwrap());
        header = 16;
    } else if size == 0 {
        size = len.saturating_sub(pos);
    }
    if size < header {
        return Err("Vidéo MOV illisible.".into());
    }
    let next = pos + size;
    Ok((kind, pos + header, next.min(len), next.min(len)))
}

fn avi_fix_duration(samples: &mut [SampleRef], duration: u32) {
    for sample in samples {
        sample.duration = duration.max(1);
        sample.dts = sample.pts.saturating_mul(duration.max(1) as u64);
        sample.pts = sample.dts;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annex_b_becomes_length_prefixed() {
        let data = [0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x68, 4];
        let out = annexb_to_length(&data, 4);
        assert_eq!(&out[0..4], &4u32.to_be_bytes());
        assert_eq!(out[4], 0x67);
        assert!(avcc_from_annexb(&data).is_some());
    }

    #[test]
    fn decode_order_sorts_presentation() {
        let frames = vec![(0, true, 1, 1), (3, false, 2, 1), (1, false, 3, 1), (2, false, 4, 1)];
        let timed = assign_decode(&frames);
        assert_eq!(timed[0].0, 0);
        assert_eq!(timed[1].0, 1);
        assert_eq!(timed[1].1, 3);
        assert_eq!(timed[2].0, 2);
    }

    #[test]
    fn init_segment_is_a_valid_fragmented_mp4() {
        let session = Session {
            mode: PlayMode::Mse,
            duration: 1.5,
            width: 320,
            height: 180,
            mime: String::new(),
            video_mime: String::new(),
            use_audio: false,
            sent_init: false,
            seq: 1,
            origin_ticks: 0,
            video_scale: 1000,
            audio_rate: 48000,
            channels: 2,
            avcc: vec![1, 0x64, 0x00, 0x1F, 0xFF, 0xE1, 0, 3, 0x67, 0x64, 0x00, 1, 0x68],
            hevc: false,
            asc: None,
            source: Source::Jpeg { file: File::open("Cargo.toml").unwrap(), frames: Vec::new(), index: 0 },
        };
        let init = build_init(&session);
        assert_eq!(&init[4..8], b"ftyp");
        let ftyp_size = u32::from_be_bytes(init[0..4].try_into().unwrap()) as usize;
        assert_eq!(&init[ftyp_size + 4..ftyp_size + 8], b"moov");
        let moov_size = u32::from_be_bytes(init[ftyp_size..ftyp_size + 4].try_into().unwrap()) as usize;
        assert_eq!(ftyp_size + moov_size, init.len());
        assert!(init.windows(4).any(|bytes| bytes == b"avc1"));
    }

    #[test]
    fn fragment_points_at_the_mdat_payload() {
        let session = Session {
            mode: PlayMode::Mse,
            duration: 1.0,
            width: 16,
            height: 16,
            mime: String::new(),
            video_mime: String::new(),
            use_audio: false,
            sent_init: true,
            seq: 1,
            origin_ticks: 0,
            video_scale: 1000,
            audio_rate: 48000,
            channels: 2,
            avcc: vec![1, 0x42, 0x00, 0x1E, 0xFF],
            hevc: false,
            asc: None,
            source: Source::Jpeg { file: File::open("Cargo.toml").unwrap(), frames: Vec::new(), index: 0 },
        };
        let sample = Owned { dts: 0, pts: 0, duration: 40, key: true, data: vec![0, 0, 0, 1, 0x65], at: None };
        let fragment = build_fragment(&session, &[sample], &[]);
        let moof_size = u32::from_be_bytes(fragment[0..4].try_into().unwrap()) as usize;
        assert_eq!(&fragment[4..8], b"moof");
        let trun_at = fragment.windows(4).position(|bytes| bytes == b"trun").unwrap() - 4;
        let offset = i32::from_be_bytes(fragment[trun_at + 16..trun_at + 20].try_into().unwrap());
        assert_eq!(offset as usize, moof_size + 8);
        assert_eq!(&fragment[moof_size + 4..moof_size + 8], b"mdat");
    }
}

//! Pure-Rust media source adapter powered by OxideAV.

use crate::audio::{CHANNELS, SAMPLE_RATE, resample_interleaved};
use crate::media_source::MediaSource;
use crate::pipeline::{HEIGHT, WIDTH};
use crate::ytdlp::{ResolvedMedia, ResolvedStreams};
use oxideav::StreamDecoder;
use oxideav::core::registry::container::ReadSeek;
use oxideav::core::registry::source::{BytesSource, SourceOutput};
use oxideav::core::{
    AudioFrame, CodecParameters, Demuxer, Error, Frame, MediaType, PixelFormat, RuntimeContext,
    SampleFormat, TimeBase, VideoFrame,
};
use oxideav_pixfmt::{ConvertOptions, FrameInfo};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

/// Input source passed into `OxideSource` and `PipelineManager`.
#[derive(Debug, Clone)]
pub enum MediaInput {
    File(PathBuf),
    Stream(ResolvedMedia),
}

struct BytesAsReadSeek(Box<dyn BytesSource>);

impl std::io::Read for BytesAsReadSeek {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl std::io::Seek for BytesAsReadSeek {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(pos)
    }
}

fn open_demuxer_from_uri(
    ctx: &RuntimeContext,
    uri: &str,
    ext_hint: Option<&str>,
) -> Result<Box<dyn Demuxer>, String> {
    let bytes_src = match ctx
        .sources
        .open(uri)
        .map_err(|e| format!("Failed to open '{}': {:?}", uri, e))?
    {
        SourceOutput::Bytes(src) => src,
        _ => return Err(format!("Unsupported non-byte source for '{}'", uri)),
    };

    let mut reader: Box<dyn ReadSeek> = Box::new(BytesAsReadSeek(bytes_src));

    let fmt_name = ctx
        .containers
        .probe_input(&mut *reader, ext_hint)
        .map_err(|e| format!("Failed to probe media format: {:?}", e))?;

    ctx.containers
        .open_demuxer(&fmt_name, reader, &ctx.codecs)
        .map_err(|e| format!("Failed to open demuxer ({}): {:?}", fmt_name, e))
}

struct AudioTrack {
    dmx: Option<Box<dyn Demuxer>>,
    idx: u32,
    tb: TimeBase,
    dec: StreamDecoder,
    last_pts_ns: u64,
    eos: bool,
}

pub struct OxideSource {
    dmx: Box<dyn Demuxer>,
    video_idx: u32,
    video_tb: TimeBase,
    video_dec: StreamDecoder,
    video_out: VecDeque<(Vec<u8>, u64)>,
    audio: Option<AudioTrack>,
    audio_out: VecDeque<(Vec<f32>, u64)>,
    eos: bool,
    duration_ns: Option<u64>,
    last_pts_ns: u64,
}

impl OxideSource {
    pub fn open(input: &MediaInput) -> Result<Self, String> {
        let mut ctx = RuntimeContext::new();
        oxideav_meta::register_all(&mut ctx);

        match input {
            MediaInput::File(path) => {
                let path_str = path.to_string_lossy();
                let ext = path.extension().and_then(|e| e.to_str());
                let dmx = open_demuxer_from_uri(&ctx, &path_str, ext)?;
                Self::from_muxed_demuxer(&ctx, dmx, None)
            }
            MediaInput::Stream(media) => match &media.streams {
                ResolvedStreams::Muxed(ep) => {
                    let dmx = open_demuxer_from_uri(&ctx, &ep.url, None)?;
                    Self::from_muxed_demuxer(&ctx, dmx, media.duration_ns)
                }
                ResolvedStreams::Split { video, audio } => {
                    let v_dmx = open_demuxer_from_uri(&ctx, &video.url, None)?;
                    let a_dmx = open_demuxer_from_uri(&ctx, &audio.url, None)?;
                    Self::from_split_demuxers(&ctx, v_dmx, a_dmx, media.duration_ns)
                }
            },
        }
    }

    pub fn open_reader(
        mut reader: Box<dyn ReadSeek>,
        ext_hint: Option<&str>,
        duration_hint_ns: Option<u64>,
    ) -> Result<Self, String> {
        let mut ctx = RuntimeContext::new();
        oxideav_meta::register_all(&mut ctx);

        let fmt_name = ctx
            .containers
            .probe_input(&mut *reader, ext_hint)
            .map_err(|e| format!("Failed to probe media format: {:?}", e))?;

        let dmx = ctx
            .containers
            .open_demuxer(&fmt_name, reader, &ctx.codecs)
            .map_err(|e| format!("Failed to open demuxer ({}): {:?}", fmt_name, e))?;

        Self::from_muxed_demuxer(&ctx, dmx, duration_hint_ns)
    }

    fn from_muxed_demuxer(
        ctx: &RuntimeContext,
        dmx: Box<dyn Demuxer>,
        duration_hint_ns: Option<u64>,
    ) -> Result<Self, String> {
        let video_stream = dmx
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Video)
            .cloned()
            .ok_or_else(|| "No video stream found in media".to_string())?;

        let video_dec = StreamDecoder::open(ctx, &video_stream.params)
            .map_err(|e| format!("Failed to open video decoder: {:?}", e))?;

        let audio = if let Some(audio_stream) = dmx
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Audio)
            .cloned()
        {
            let audio_dec = StreamDecoder::open(ctx, &audio_stream.params)
                .map_err(|e| format!("Failed to open audio decoder: {:?}", e))?;
            Some(AudioTrack {
                dmx: None,
                idx: audio_stream.index,
                tb: audio_stream.time_base,
                dec: audio_dec,
                last_pts_ns: 0,
                eos: false,
            })
        } else {
            None
        };

        let duration_ns = dmx
            .duration_micros()
            .map(|us| (us.max(0) as u64).saturating_mul(1_000))
            .or(duration_hint_ns);

        Ok(Self {
            dmx,
            video_idx: video_stream.index,
            video_tb: video_stream.time_base,
            video_dec,
            video_out: VecDeque::with_capacity(8),
            audio,
            audio_out: VecDeque::with_capacity(16),
            eos: false,
            duration_ns,
            last_pts_ns: 0,
        })
    }

    fn from_split_demuxers(
        ctx: &RuntimeContext,
        v_dmx: Box<dyn Demuxer>,
        a_dmx: Box<dyn Demuxer>,
        duration_hint_ns: Option<u64>,
    ) -> Result<Self, String> {
        let video_stream = v_dmx
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Video)
            .cloned()
            .ok_or_else(|| "No video stream found in video source".to_string())?;

        let video_dec = StreamDecoder::open(ctx, &video_stream.params)
            .map_err(|e| format!("Failed to open video decoder: {:?}", e))?;

        let audio_stream = a_dmx
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Audio)
            .cloned()
            .ok_or_else(|| "No audio stream found in audio source".to_string())?;

        let audio_dec = StreamDecoder::open(ctx, &audio_stream.params)
            .map_err(|e| format!("Failed to open audio decoder: {:?}", e))?;

        let duration_ns = v_dmx
            .duration_micros()
            .map(|us| (us.max(0) as u64).saturating_mul(1_000))
            .or(duration_hint_ns);

        Ok(Self {
            dmx: v_dmx,
            video_idx: video_stream.index,
            video_tb: video_stream.time_base,
            video_dec,
            video_out: VecDeque::with_capacity(8),
            audio: Some(AudioTrack {
                dmx: Some(a_dmx),
                idx: audio_stream.index,
                tb: audio_stream.time_base,
                dec: audio_dec,
                last_pts_ns: 0,
                eos: false,
            }),
            audio_out: VecDeque::with_capacity(16),
            eos: false,
            duration_ns,
            last_pts_ns: 0,
        })
    }

    fn drain_video_frames(&mut self) -> Result<(), String> {
        loop {
            match self.video_dec.receive_frame() {
                Ok(Frame::Video(vf)) => {
                    let pts_ns = vf
                        .pts
                        .map(|pts| self.video_tb.rescale(pts, TimeBase::NANOS).max(0) as u64)
                        .unwrap_or(self.last_pts_ns);

                    // Drop out-of-order B-frames emitted right after a seek/reset so
                    // downstream MediaBuffer always receives strictly monotonic PTS.
                    if pts_ns < self.last_pts_ns {
                        continue;
                    }
                    self.last_pts_ns = pts_ns;

                    let rgba = video_frame_to_rgba(&vf, self.video_dec.stream_params())?;
                    self.video_out.push_back((rgba, pts_ns));
                }
                Ok(_) => {}
                Err(Error::NeedMore) | Err(Error::Eof) => break,
                Err(e) => return Err(format!("Video decode error: {:?}", e)),
            }
        }
        Ok(())
    }

    fn drain_audio_frames(&mut self) -> Result<(), String> {
        let Some(audio) = self.audio.as_mut() else {
            return Ok(());
        };
        loop {
            match audio.dec.receive_frame() {
                Ok(Frame::Audio(frame)) => {
                    let pts_ns = frame
                        .pts
                        .map(|pts| audio.tb.rescale(pts, TimeBase::NANOS).max(0) as u64)
                        .unwrap_or(audio.last_pts_ns);
                    audio.last_pts_ns = pts_ns;

                    let samples = audio_frame_to_stereo_f32(&frame, audio.dec.stream_params())?;
                    if !samples.is_empty() {
                        self.audio_out.push_back((samples, pts_ns));
                    }
                }
                Ok(_) => {}
                Err(Error::NeedMore) | Err(Error::Eof) => break,
                Err(e) => return Err(format!("Audio decode error: {:?}", e)),
            }
        }
        Ok(())
    }

    fn pump_muxed_step(&mut self) -> Result<(), String> {
        match self.dmx.next_packet() {
            Ok(pkt) => {
                if pkt.stream_index == self.video_idx {
                    self.video_dec
                        .send_packet(&pkt)
                        .map_err(|e| format!("send_packet failed: {:?}", e))?;
                    self.drain_video_frames()?;
                } else if self
                    .audio
                    .as_ref()
                    .is_some_and(|a| a.idx == pkt.stream_index)
                {
                    if let Some(audio) = self.audio.as_mut() {
                        audio
                            .dec
                            .send_packet(&pkt)
                            .map_err(|e| format!("audio send_packet failed: {:?}", e))?;
                    }
                    self.drain_audio_frames()?;
                }
            }
            Err(Error::Eof) => {
                let _ = self.video_dec.flush();
                let _ = self.drain_video_frames();
                if let Some(audio) = self.audio.as_mut() {
                    let _ = audio.dec.flush();
                    audio.eos = true;
                }
                let _ = self.drain_audio_frames();
                self.eos = true;
            }
            Err(e) => return Err(format!("Demux error: {:?}", e)),
        }
        Ok(())
    }

    fn pump_split_video_step(&mut self) -> Result<(), String> {
        match self.dmx.next_packet() {
            Ok(pkt) => {
                if pkt.stream_index == self.video_idx {
                    self.video_dec
                        .send_packet(&pkt)
                        .map_err(|e| format!("send_packet failed: {:?}", e))?;
                    self.drain_video_frames()?;
                }
            }
            Err(Error::Eof) => {
                let _ = self.video_dec.flush();
                let _ = self.drain_video_frames();
                self.eos = true;
            }
            Err(e) => return Err(format!("Video demux error: {:?}", e)),
        }
        Ok(())
    }

    fn pump_split_audio_step(&mut self) -> Result<(), String> {
        let Some(audio) = self.audio.as_mut() else {
            return Ok(());
        };
        let Some(a_dmx) = audio.dmx.as_mut() else {
            return Ok(());
        };
        match a_dmx.next_packet() {
            Ok(pkt) => {
                if pkt.stream_index == audio.idx {
                    audio
                        .dec
                        .send_packet(&pkt)
                        .map_err(|e| format!("audio send_packet failed: {:?}", e))?;
                    self.drain_audio_frames()?;
                }
            }
            Err(Error::Eof) => {
                let _ = audio.dec.flush();
                audio.eos = true;
                self.drain_audio_frames()?;
            }
            Err(e) => return Err(format!("Audio demux error: {:?}", e)),
        }
        Ok(())
    }
}

fn video_frame_to_rgba(vf: &VideoFrame, params: &CodecParameters) -> Result<Vec<u8>, String> {
    let src_w = params.width.unwrap_or(WIDTH);
    let src_h = params.height.unwrap_or(HEIGHT);
    let src_fmt = params.pixel_format.unwrap_or(PixelFormat::Yuv420P);

    let rgba_frame = oxideav_pixfmt::convert(
        vf,
        FrameInfo::new(src_fmt, src_w, src_h),
        PixelFormat::Rgba,
        &ConvertOptions::default(),
    )
    .map_err(|e| format!("Pixel format conversion failed: {:?}", e))?;

    let plane = rgba_frame
        .image_planes()
        .first()
        .ok_or_else(|| "Converted RGBA frame has no planes".to_string())?;

    let dst_w = WIDTH as usize;
    let dst_h = HEIGHT as usize;
    let mut out = vec![0u8; dst_w * dst_h * 4];

    if src_w == WIDTH && src_h == HEIGHT {
        let row_bytes = dst_w * 4;
        for y in 0..dst_h {
            let src_off = y * plane.stride;
            let dst_off = y * row_bytes;
            out[dst_off..dst_off + row_bytes]
                .copy_from_slice(&plane.data[src_off..src_off + row_bytes]);
        }
    } else {
        for y in 0..dst_h {
            let sy = (y * src_h as usize) / dst_h;
            let src_row = sy * plane.stride;
            let dst_row = y * dst_w * 4;
            for x in 0..dst_w {
                let sx = (x * src_w as usize) / dst_w;
                let s = src_row + sx * 4;
                let d = dst_row + x * 4;
                out[d..d + 4].copy_from_slice(&plane.data[s..s + 4]);
            }
        }
    }

    Ok(out)
}

fn audio_frame_to_stereo_f32(
    frame: &AudioFrame,
    params: &CodecParameters,
) -> Result<Vec<f32>, String> {
    let n_samples = frame.samples as usize;
    if n_samples == 0 || frame.data.is_empty() {
        return Ok(Vec::new());
    }

    let fmt = params.sample_format.unwrap_or(SampleFormat::F32P);
    let channels = params.resolved_channels().unwrap_or(CHANNELS).max(1) as usize;
    let src_rate = params.sample_rate.unwrap_or(SAMPLE_RATE);

    let read_sample = |plane: &[u8], idx: usize| -> f32 {
        match fmt {
            SampleFormat::F32 | SampleFormat::F32P => {
                let off = idx * 4;
                plane
                    .get(off..off + 4)
                    .map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
                    .unwrap_or(0.0)
            }
            SampleFormat::F64 | SampleFormat::F64P => {
                let off = idx * 8;
                plane
                    .get(off..off + 8)
                    .map(|b| f64::from_ne_bytes(b.try_into().unwrap()) as f32)
                    .unwrap_or(0.0)
            }
            SampleFormat::S16 | SampleFormat::S16P => {
                let off = idx * 2;
                plane
                    .get(off..off + 2)
                    .map(|b| i16::from_ne_bytes([b[0], b[1]]) as f32 / 32768.0)
                    .unwrap_or(0.0)
            }
            SampleFormat::S32 | SampleFormat::S32P => {
                let off = idx * 4;
                plane
                    .get(off..off + 4)
                    .map(|b| i32::from_ne_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0)
                    .unwrap_or(0.0)
            }
            SampleFormat::U8 | SampleFormat::U8P => plane
                .get(idx)
                .map(|&b| (b as f32 - 128.0) / 128.0)
                .unwrap_or(0.0),
            _ => 0.0,
        }
    };

    let mut stereo = Vec::with_capacity(n_samples * 2);
    if fmt.is_planar() {
        let left_plane = &frame.data[0];
        let right_plane = if channels >= 2 && frame.data.len() >= 2 {
            &frame.data[1]
        } else {
            left_plane
        };
        for i in 0..n_samples {
            stereo.push(read_sample(left_plane, i));
            stereo.push(read_sample(right_plane, i));
        }
    } else {
        let interleaved = &frame.data[0];
        for i in 0..n_samples {
            let base = i * channels;
            let l = read_sample(interleaved, base);
            let r = if channels >= 2 {
                read_sample(interleaved, base + 1)
            } else {
                l
            };
            stereo.push(l);
            stereo.push(r);
        }
    }

    Ok(resample_interleaved(
        &stereo,
        src_rate,
        SAMPLE_RATE,
        CHANNELS as usize,
    ))
}

impl MediaSource for OxideSource {
    fn duration_ns(&self) -> Option<u64> {
        self.duration_ns
    }

    fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    fn try_pull_video_frame(&mut self, _timeout: Duration) -> Option<(Vec<u8>, u64)> {
        let is_split = self.audio.as_ref().is_some_and(|a| a.dmx.is_some());
        while self.video_out.is_empty() && !self.eos {
            let res = if is_split {
                self.pump_split_video_step()
            } else {
                self.pump_muxed_step()
            };
            if let Err(e) = res {
                eprintln!("[OXIDEAV] {}", e);
                self.eos = true;
                break;
            }
        }
        self.video_out.pop_front()
    }

    fn try_pull_audio_frame(&mut self, _timeout: Duration) -> Option<(Vec<f32>, u64)> {
        let is_split = self.audio.as_ref().is_some_and(|a| a.dmx.is_some());
        if is_split {
            while self.audio_out.is_empty() && self.audio.as_ref().is_some_and(|a| !a.eos) {
                if let Err(e) = self.pump_split_audio_step() {
                    eprintln!("[OXIDEAV] {}", e);
                    if let Some(audio) = self.audio.as_mut() {
                        audio.eos = true;
                    }
                    break;
                }
            }
        } else {
            while self.audio_out.is_empty() && !self.eos {
                if let Err(e) = self.pump_muxed_step() {
                    eprintln!("[OXIDEAV] {}", e);
                    self.eos = true;
                    break;
                }
            }
        }
        self.audio_out.pop_front()
    }

    fn is_video_eos(&self) -> bool {
        self.eos && self.video_out.is_empty()
    }

    fn is_audio_eos(&self) -> bool {
        match &self.audio {
            None => true,
            Some(a) if a.dmx.is_some() => a.eos && self.audio_out.is_empty(),
            Some(_) => self.eos && self.audio_out.is_empty(),
        }
    }

    fn seek(&mut self, delta_ns: i64) -> Result<(), String> {
        let max_ns = self.duration_ns.unwrap_or(u64::MAX) as i64;
        let mut target_ns = (self.last_pts_ns as i64 + delta_ns).clamp(0, max_ns) as u64;
        let target_pts = TimeBase::NANOS.rescale(target_ns as i64, self.video_tb);

        let mut landed_pts = self
            .dmx
            .seek_to(self.video_idx, target_pts)
            .map_err(|e| format!("OxideAV seek failed: {:?}", e))?;
        let mut landed_ns = self.video_tb.rescale(landed_pts, TimeBase::NANOS).max(0) as u64;

        // If a forward seek landed at or before our current position due to a wide keyframe gap,
        // nudge forward by another step so we advance to the next keyframe.
        if delta_ns > 0 && landed_ns <= self.last_pts_ns && (target_ns as i64) < max_ns {
            target_ns = (target_ns as i64 + delta_ns).clamp(0, max_ns) as u64;
            let retry_pts = TimeBase::NANOS.rescale(target_ns as i64, self.video_tb);
            if let Ok(pts) = self.dmx.seek_to(self.video_idx, retry_pts) {
                landed_pts = pts;
                landed_ns = self.video_tb.rescale(landed_pts, TimeBase::NANOS).max(0) as u64;
            }
        }

        self.video_out.clear();
        self.audio_out.clear();
        self.eos = false;
        self.last_pts_ns = landed_ns;

        self.video_dec
            .reset()
            .map_err(|e| format!("Video decoder reset failed: {:?}", e))?;

        if let Some(audio) = self.audio.as_mut() {
            if let Some(a_dmx) = audio.dmx.as_mut() {
                let audio_target_pts = TimeBase::NANOS.rescale(landed_ns as i64, audio.tb);
                a_dmx
                    .seek_to(audio.idx, audio_target_pts)
                    .map_err(|e| format!("Audio seek failed: {:?}", e))?;
            }
            audio.eos = false;
            audio.last_pts_ns = landed_ns;
            audio
                .dec
                .reset()
                .map_err(|e| format!("Audio decoder reset failed: {:?}", e))?;
        }

        Ok(())
    }

    fn pause(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/oxide_source_test.rs"]
mod tests;

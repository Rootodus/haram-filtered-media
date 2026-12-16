//! Pure-Rust media source adapter powered by OxideAV.

use crate::media_source::MediaSource;
use hfm_core::pipeline::{HEIGHT, WIDTH};
use oxideav::StreamDecoder;
use oxideav::core::{
    CodecParameters, Demuxer, Error, Frame, MediaType, PixelFormat, RuntimeContext, TimeBase,
    VideoFrame,
};
use oxideav_pixfmt::{ConvertOptions, FrameInfo};
use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;
use std::time::Duration;

pub struct OxideSource {
    dmx: Box<dyn Demuxer>,
    video_idx: u32,
    video_tb: TimeBase,
    video_dec: StreamDecoder,
    video_out: VecDeque<(Vec<u8>, u64)>,
    eos: bool,
    duration_ns: Option<u64>,
    last_pts_ns: u64,
}

impl OxideSource {
    pub fn new(path: &str) -> Result<Self, String> {
        let mut ctx = RuntimeContext::new();
        oxideav_meta::register_all(&mut ctx);

        let mut file = File::open(path).map_err(|e| format!("Failed to open '{}': {}", path, e))?;
        let ext = Path::new(path).extension().and_then(|e| e.to_str());

        let fmt_name = ctx
            .containers
            .probe_input(&mut file, ext)
            .map_err(|e| format!("Failed to probe media format: {:?}", e))?;

        let dmx = ctx
            .containers
            .open_demuxer(&fmt_name, Box::new(file), &ctx.codecs)
            .map_err(|e| format!("Failed to open demuxer ({}): {:?}", fmt_name, e))?;

        let video_stream = dmx
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Video)
            .cloned()
            .ok_or_else(|| "No video stream found in media".to_string())?;

        let video_dec = StreamDecoder::open(&ctx, &video_stream.params)
            .map_err(|e| format!("Failed to open video decoder: {:?}", e))?;

        let duration_ns = dmx
            .duration_micros()
            .map(|us| (us.max(0) as u64).saturating_mul(1_000));

        Ok(Self {
            dmx,
            video_idx: video_stream.index,
            video_tb: video_stream.time_base,
            video_dec,
            video_out: VecDeque::with_capacity(8),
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

    fn pump_step(&mut self) -> Result<(), String> {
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
            Err(e) => return Err(format!("Demux error: {:?}", e)),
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

impl MediaSource for OxideSource {
    fn duration_ns(&self) -> Option<u64> {
        self.duration_ns
    }

    fn has_audio(&self) -> bool {
        false
    }

    fn try_pull_video_frame(&mut self, _timeout: Duration) -> Option<(Vec<u8>, u64)> {
        while self.video_out.is_empty() && !self.eos {
            if let Err(e) = self.pump_step() {
                eprintln!("[OXIDEAV] {}", e);
                self.eos = true;
                break;
            }
        }
        self.video_out.pop_front()
    }

    fn try_pull_audio_frame(&mut self, _timeout: Duration) -> Option<(Vec<f32>, u64)> {
        None
    }

    fn is_video_eos(&self) -> bool {
        self.eos && self.video_out.is_empty()
    }

    fn is_audio_eos(&self) -> bool {
        true
    }

    fn seek(&mut self, _delta_ns: i64) -> Result<(), String> {
        Err("OxideSource seek not implemented yet".to_string())
    }

    fn pause(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        Ok(())
    }
}

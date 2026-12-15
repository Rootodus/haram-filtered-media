//! GStreamer source adapter.
//!
//! This module is responsible only for owning a GStreamer pipeline and
//! exposing raw video/audio buffers to the rest of the application.
//!
//! It must not know about:
//! - ONNX inference
//! - CPAL audio playback
//! - wgpu rendering
//! - playback / buffering state
//!
//! It only produces raw data packages and performs seeks.

use crate::media_source::MediaSource;
use gst::glib::ControlFlow;
use gst::{ClockTime, SeekFlags};
use gstreamer as gst;
use gstreamer::glib::object::Cast;
use gstreamer::prelude::GstBinExtManual;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use hfm_core::pipeline::{HEIGHT, WIDTH};
use std::time::Duration;

pub struct GstSource {
    pipeline: gst::Pipeline,
    video_sink: gst_app::AppSink,
    audio_sink: gst_app::AppSink,
    _bus_guard: gst::bus::BusWatchGuard,
}

impl GstSource {
    pub fn new(video_path: &str) -> Result<Self, Box<dyn std::error::Error>> {
        gst::init()?;

        let pipeline = gst::Pipeline::new();
        let src = gst::ElementFactory::make("filesrc")
            .property("location", video_path)
            .build()?;
        let decodebin = gst::ElementFactory::make("decodebin").build()?;

        // ---- Video branch ----
        let video_convert = gst::ElementFactory::make("videoconvert").build()?;
        let video_scale = gst::ElementFactory::make("videoscale").build()?;
        let video_sink = gst_app::AppSink::builder()
            .caps(
                &gst::Caps::builder("video/x-raw")
                    .field("format", "RGBA")
                    .field("width", WIDTH as i32)
                    .field("height", HEIGHT as i32)
                    .build(),
            )
            .async_(true)
            .drop(false)
            .max_buffers(2) // Prevents RAM exhaustion if frames queue up
            .build();
        let video_sink_element = video_sink.upcast_ref::<gst::Element>().clone();

        // ---- Audio branch ----
        let audio_convert = gst::ElementFactory::make("audioconvert").build()?;
        let audio_resample = gst::ElementFactory::make("audioresample").build()?;
        let audio_sink = gst_app::AppSink::builder()
            .caps(
                &gst::Caps::builder("audio/x-raw")
                    .field("format", "F32LE")
                    .field("rate", 44100_i32)
                    .field("channels", 2_i32)
                    .field("layout", "interleaved")
                    .build(),
            )
            .async_(true)
            .drop(false)
            .max_buffers(8)
            .build();
        let audio_sink_element = audio_sink.upcast_ref::<gst::Element>().clone();

        pipeline.add_many([
            &src,
            &decodebin,
            &video_convert,
            &video_scale,
            &video_sink_element,
            &audio_convert,
            &audio_resample,
            &audio_sink_element,
        ])?;

        gst::Element::link_many([&src, &decodebin])?;

        let video_convert_clone = video_convert.clone();
        let audio_convert_clone = audio_convert.clone();
        let video_scale_clone = video_scale.clone();
        let audio_resample_clone = audio_resample.clone();
        let video_sink_element_clone = video_sink_element.clone();
        let audio_sink_element_clone = audio_sink_element.clone();

        decodebin.connect_pad_added(move |_, src_pad| {
            let caps = src_pad.current_caps().expect("Failed to get caps");
            let structure = caps.structure(0).expect("No structure");
            let name = structure.name();

            if name.starts_with("video/") {
                let sink_pad = video_convert_clone
                    .static_pad("sink")
                    .expect("videoconvert has no sink pad");
                if !sink_pad.is_linked() {
                    let src_pad = src_pad.clone();
                    if let Err(e) = src_pad.link(&sink_pad) {
                        eprintln!("Failed to link video pad to videoconvert: {}", e);
                    } else if let Err(e) = gst::Element::link_many([
                        &video_convert_clone,
                        &video_scale_clone,
                        &video_sink_element_clone,
                    ]) {
                        eprintln!("Failed to link video branch: {}", e);
                    }
                }
            } else if name.starts_with("audio/") {
                let sink_pad = audio_convert_clone
                    .static_pad("sink")
                    .expect("audioconvert has no sink pad");
                if !sink_pad.is_linked() {
                    let src_pad = src_pad.clone();
                    if let Err(e) = src_pad.link(&sink_pad) {
                        eprintln!("Failed to link audio pad to audioconvert: {}", e);
                    } else if let Err(e) = gst::Element::link_many([
                        &audio_convert_clone,
                        &audio_resample_clone,
                        &audio_sink_element_clone,
                    ]) {
                        eprintln!("Failed to link audio branch: {}", e);
                    }
                }
            }
        });

        pipeline.set_state(gst::State::Playing)?;

        let bus = pipeline.bus().expect("No bus");
        let bus_guard = bus.add_watch(move |_, msg| {
            use gst::MessageView;
            match msg.view() {
                MessageView::Error(err) => {
                    eprintln!("GStreamer error: {}", err.error());
                    if let Some(debug) = err.debug() {
                        eprintln!("Debug info: {}", debug);
                    }
                    ControlFlow::Break
                }
                MessageView::Eos(_) => {
                    println!("End of stream");
                    ControlFlow::Break
                }
                _ => ControlFlow::Continue,
            }
        })?;

        Ok(Self {
            pipeline,
            video_sink,
            audio_sink,
            _bus_guard: bus_guard,
        })
    }

    /// Try to pull a raw video frame.
    pub fn try_pull_video_frame(&self, timeout: Duration) -> Option<(Vec<u8>, u64)> {
        let sample = self
            .video_sink
            .try_pull_sample(Some(gst::ClockTime::from_nseconds(
                timeout.as_nanos() as u64
            )))?;

        let buffer = sample.buffer()?;
        let map = buffer.map_readable().ok()?;
        let data = map.as_slice().to_vec();
        let pts_ns = buffer.pts().map(|c| c.nseconds()).unwrap_or(0);
        Some((data, pts_ns))
    }

    /// Try to pull a raw audio chunk.
    pub fn try_pull_audio_frame(&self, timeout: Duration) -> Option<(Vec<f32>, u64)> {
        let sample = self
            .audio_sink
            .try_pull_sample(Some(gst::ClockTime::from_nseconds(
                timeout.as_nanos() as u64
            )))?;

        let buffer = sample.buffer()?;
        let map = buffer.map_readable().ok()?;
        let data = map.as_slice();
        let samples =
            unsafe { std::slice::from_raw_parts(data.as_ptr() as *const f32, data.len() / 4) };
        let pts_ns = buffer.pts().map(|c| c.nseconds()).unwrap_or(0);
        Some((samples.to_vec(), pts_ns))
    }

    pub fn is_video_eos(&self) -> bool {
        self.video_sink.is_eos()
    }

    pub fn is_audio_eos(&self) -> bool {
        self.audio_sink.is_eos()
    }

    pub fn seek(&mut self, delta_ns: i64) -> Result<(), String> {
        let current_pos = self
            .pipeline
            .query_position::<ClockTime>()
            .unwrap_or_else(|| ClockTime::from_seconds(0));
        let current_ns = current_pos.nseconds() as i64;
        let new_ns = (current_ns + delta_ns).max(0);
        let new_pos = ClockTime::from_nseconds(new_ns as u64);
        self.pipeline
            .seek_simple(SeekFlags::FLUSH, new_pos)
            .map_err(|e| format!("Seek failed: {:?}", e))
    }

    pub fn pause(&self) -> Result<(), String> {
        self.pipeline
            .set_state(gstreamer::State::Paused)
            .map_err(|e| e.to_string())?;

        // Wait up to 100ms for pipeline to complete transition to PAUSED
        let _ = self
            .pipeline
            .state(Some(gstreamer::ClockTime::from_mseconds(100)));
        Ok(())
    }

    pub fn resume(&self) -> Result<(), String> {
        let res = self.pipeline.set_state(gst::State::Playing);
        if res == Ok(gst::StateChangeSuccess::Async) {
            // Wait up to 200ms for state change to complete.
            let _ = self.pipeline.state(gst::ClockTime::from_mseconds(200));
        }
        // Handle other success cases.
        match res {
            Ok(gst::StateChangeSuccess::Success)
            | Ok(gst::StateChangeSuccess::Async)
            | Ok(gst::StateChangeSuccess::NoPreroll) => Ok(()),
            Err(e) => Err(format!("Resume failed: {}", e)),
        }
    }

    pub fn duration_ns(&self) -> Option<u64> {
        self.pipeline
            .query_duration::<gst::ClockTime>()
            .map(|c| c.nseconds())
    }
}

impl MediaSource for GstSource {
    fn duration_ns(&self) -> Option<u64> {
        GstSource::duration_ns(self)
    }

    fn has_audio(&self) -> bool {
        true
    }

    fn try_pull_video_frame(&mut self, timeout: Duration) -> Option<(Vec<u8>, u64)> {
        GstSource::try_pull_video_frame(self, timeout)
    }

    fn try_pull_audio_frame(&mut self, timeout: Duration) -> Option<(Vec<f32>, u64)> {
        GstSource::try_pull_audio_frame(self, timeout)
    }

    fn is_video_eos(&self) -> bool {
        GstSource::is_video_eos(self)
    }

    fn is_audio_eos(&self) -> bool {
        GstSource::is_audio_eos(self)
    }

    fn seek(&mut self, delta_ns: i64) -> Result<(), String> {
        GstSource::seek(self, delta_ns)
    }

    fn pause(&mut self) -> Result<(), String> {
        GstSource::pause(self)
    }

    fn resume(&mut self) -> Result<(), String> {
        GstSource::resume(self)
    }
}

impl Drop for GstSource {
    fn drop(&mut self) {
        eprintln!("[GSTREAMER] Shutting down pipeline...");

        // Send EOS to flush internal buffers
        let _ = self.pipeline.send_event(gstreamer::event::Eos::new());

        // Set pipeline state to NULL
        let _ = self.pipeline.set_state(gst::State::Null);

        // Wait up to 3 seconds for state change to complete
        let _ = self.pipeline.state(Some(gst::ClockTime::from_seconds(3)));

        // Flush the bus to remove any pending messages
        if let Some(bus) = self.pipeline.bus() {
            bus.set_flushing(true);
        }

        eprintln!("[GSTREAMER] Pipeline set to NULL.");
    }
}

use super::*;

#[test]
fn test_channel_video_source_filters_stale_frames_and_propagates_eos() {
    let (tx, rx) = bounded(4);
    let generation = Arc::new(SeekGeneration::new());
    let source_eos = Arc::new(AtomicBool::new(false));
    let playback_state = Arc::new(AtomicU8::new(PlaybackState::Playing as u8));

    // Create a dummy PipelineController just to bump SeekGeneration to 1 via flush_for_seek().
    let (dummy_tx, dummy_rx) = bounded(1);
    let dummy_source = ChannelVideoSource {
        rx: dummy_rx,
        generation: generation.clone(),
        source_eos: source_eos.clone(),
    };
    let ctrl = PipelineController::new(
        Box::new(dummy_source),
        None,
        generation.clone(),
        Arc::new(AtomicBool::new(false)),
        playback_state,
    );
    assert_eq!(ctrl.flush_for_seek(), 1);
    drop(dummy_tx);

    let mut video_source = ChannelVideoSource {
        rx,
        generation: generation.clone(),
        source_eos: source_eos.clone(),
    };

    // 1. Stale frame (gen 0) is discarded; fresh frame (gen 1) is returned.
    tx.send(RawVideoFrame {
        data: vec![1, 2, 3],
        pts_ns: 100,
        generation: 0,
    })
    .unwrap();
    tx.send(RawVideoFrame {
        data: vec![4, 5, 6],
        pts_ns: 200,
        generation: 1,
    })
    .unwrap();

    match video_source.try_pull_frame(Duration::from_millis(20)) {
        PullOutcome::Frame(data, pts) => {
            assert_eq!(data, vec![4, 5, 6]);
            assert_eq!(pts, 200);
        }
        _ => panic!("Expected fresh frame from generation 1"),
    }

    // 2. Empty channel with source_eos == false returns Empty.
    assert!(matches!(
        video_source.try_pull_frame(Duration::from_millis(2)),
        PullOutcome::Empty
    ));

    // 3. Empty channel with source_eos == true returns Eos.
    source_eos.store(true, Ordering::Release);
    assert!(matches!(
        video_source.try_pull_frame(Duration::from_millis(2)),
        PullOutcome::Eos
    ));
}

#[test]
fn test_audio_passthrough_discards_stale_chunks() {
    let (raw_tx, raw_rx) = bounded(4);
    let (proc_tx, proc_rx) = bounded(4);
    let generation = Arc::new(SeekGeneration::new());
    let source_eos = Arc::new(AtomicBool::new(false));
    let playback_state = Arc::new(AtomicU8::new(PlaybackState::Playing as u8));

    // Bump generation to 1.
    let (_dummy_tx, dummy_rx) = bounded(1);
    let dummy_source = ChannelVideoSource {
        rx: dummy_rx,
        generation: generation.clone(),
        source_eos,
    };
    let ctrl = PipelineController::new(
        Box::new(dummy_source),
        None,
        generation.clone(),
        Arc::new(AtomicBool::new(false)),
        playback_state,
    );
    assert_eq!(ctrl.flush_for_seek(), 1);

    let handle = spawn_audio_passthrough(raw_rx, proc_tx, generation);

    // Send one stale chunk (gen 0) and one current chunk (gen 1).
    raw_tx
        .send(RawAudioChunk {
            samples: vec![0.1, 0.2],
            pts_ns: 100,
            generation: 0,
        })
        .unwrap();
    raw_tx
        .send(RawAudioChunk {
            samples: vec![0.3, 0.4],
            pts_ns: 500,
            generation: 1,
        })
        .unwrap();
    drop(raw_tx);

    let out = proc_rx.recv_timeout(Duration::from_millis(200)).unwrap();
    assert_eq!(out.samples, vec![0.3, 0.4]);
    assert_eq!(out.pts_ns, 500);
    assert_eq!(out.generation, 1);

    handle.join().unwrap();
}

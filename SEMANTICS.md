# Playback Semantics

Behavioral contract for `hfm-player` and `hfm-media`. Changes to playback must follow these rules.

1. **Single State Authority:** `PlaybackState` (`Stopped`, `Buffering`, `Playing`, `Paused`) is the sole playback status. No duplicate state enums.
2. **Underrun (Slow ML):** Never drop frames or samples. If either buffer empties during `Playing`, enter `Buffering` (freeze video, mute audio) until refilled.
3. **Pause:** Freeze video, mute audio, and stop pulling from the source while keeping already-buffered frames intact for instant resume.
4. **Seek (Playing or Buffering):** Debounce (`200ms`), hold last frame, mute audio (`Buffering`), bump `SeekGeneration`, reset `AudioClock` and `SyncState`, flush buffers, ignore stale in-flight ML (`gen != current`), then seek the source (clamped to `0..duration`).
5. **Seek While Paused:** Execute the same flush and generation bump, decode and display one preview frame at the target position, and remain `Paused` with audio muted.
6. **Master Clock:** `AudioClock` (driven by played audio frames) is authoritative when `has_audio == true`; monotonic wall-clock (`Instant`) is used when `has_audio == false`.
7. **A/V Sync:** Never drop late video frames. Hold early frames (`pts > clock + 50ms`) until `AudioClock` catches up; present late frames immediately.
8. **Startup & Error Recovery:** Enter `Buffering` on confirm, auto-play once pre-filled. On startup failure, clean up all partial threads/state and return to Setup.
9. **EOS & Track Mismatch:** If audio ends first, stop triggering audio underruns so remaining video finishes. At EOS, hold the last frame as `Paused` and keep worker threads alive for backward seeks.
10. **Shutdown:** Transition to `Stopped` and drop upstream channel senders first so workers exit cleanly without blocking.

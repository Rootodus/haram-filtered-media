//! Background status/log polling and non-blocking action runner for `hfm-gui`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded};

use crate::ipc::{ModelConfigRequest, ServerClient, ServerStatusResponse};
use crate::process::{LaunchConfig, ProcessInfo, spawn_server_process};

pub(crate) enum PollEvent {
    Status(ServerStatusResponse),
    Logs(Vec<String>),
    Disconnected,
    ActionDone(Result<(), String>),
    ConfigUpdated(Result<ServerStatusResponse, String>),
    SpawnFinished(Result<ProcessInfo, String>),
}

pub(crate) struct PollerHandle {
    running: Arc<AtomicBool>,
    event_rx: Receiver<PollEvent>,
    thread: Option<thread::JoinHandle<()>>,
}

impl PollerHandle {
    pub(crate) fn spawn(port: u16, show_logs: Arc<AtomicBool>) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let (event_tx, event_rx) = bounded(32);

        let thread_running = Arc::clone(&running);
        let thread = thread::Builder::new()
            .name("hfm-gui-poller".to_string())
            .spawn(move || {
                let mut client = ServerClient::connect(port);
                let mut consecutive_failures = 0u8;

                while thread_running.load(Ordering::Acquire) {
                    match client.fetch_status() {
                        Ok(status) => {
                            consecutive_failures = 0;
                            if event_tx.send(PollEvent::Status(status)).is_err() {
                                break;
                            }
                            if show_logs.load(Ordering::Acquire)
                                && let Ok(lines) = client.fetch_logs()
                                && event_tx.send(PollEvent::Logs(lines)).is_err()
                            {
                                break;
                            }
                        }
                        Err(_) => {
                            consecutive_failures = consecutive_failures.saturating_add(1);
                            if consecutive_failures >= 3 {
                                let _ = event_tx.send(PollEvent::Disconnected);
                                break;
                            }
                        }
                    }

                    for _ in 0..5 {
                        if !thread_running.load(Ordering::Acquire) {
                            return;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .expect("Failed to spawn poller thread");

        Self {
            running,
            event_rx,
            thread: Some(thread),
        }
    }

    pub(crate) fn drain_into(&self, out: &mut Vec<PollEvent>) {
        while let Ok(ev) = self.event_rx.try_recv() {
            out.push(ev);
        }
    }

    pub(crate) fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PollerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) fn spawn_start_action(cfg: LaunchConfig, tx: Sender<PollEvent>) {
    thread::spawn(move || {
        let res = spawn_server_process(&cfg).map_err(|e| e.to_string());
        let _ = tx.send(PollEvent::SpawnFinished(res));
    });
}

pub(crate) fn spawn_stop_action(port: u16, pid: Option<u32>, tx: Sender<PollEvent>) {
    thread::spawn(move || {
        let mut client = ServerClient::connect(port);
        let res = client.shutdown(pid).map_err(|e| e.to_string());
        let _ = tx.send(PollEvent::ActionDone(res));
    });
}

pub(crate) fn spawn_config_action(port: u16, req: ModelConfigRequest, tx: Sender<PollEvent>) {
    thread::spawn(move || {
        let mut client = ServerClient::connect(port);
        let res = client.update_config(&req).map_err(|e| e.to_string());
        let _ = tx.send(PollEvent::ConfigUpdated(res));
    });
}

pub(crate) fn spawn_unload_action(port: u16, model: &'static str, tx: Sender<PollEvent>) {
    thread::spawn(move || {
        let mut client = ServerClient::connect(port);
        let res = client.unload_model(model).map_err(|e| e.to_string());
        let _ = tx.send(PollEvent::ActionDone(res));
    });
}

pub(crate) fn spawn_clear_logs_action(port: u16) {
    thread::spawn(move || {
        let mut client = ServerClient::connect(port);
        let _ = client.clear_logs();
    });
}

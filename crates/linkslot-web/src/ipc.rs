//! Daemon-side IPC link to the main process (stdin/stdout pipes).

use std::collections::HashMap;
use std::io::{BufReader, Stdin, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use slot_web_proto::{
    envelope_for, parse_envelope, read_frame, write_frame, Envelope, Message, WebActivity,
};

use crate::web::Shared;

pub struct Remote {
    writer: Mutex<Box<dyn Write + Send>>,
    pending: Mutex<HashMap<u64, SyncSender<Result<Message, String>>>>,
    next_id: AtomicU64,
    shared: OnceLock<Weak<Shared>>,
    started: Instant,
    last_activity_ms: AtomicU64,
}

impl Remote {
    pub fn new(writer: Box<dyn Write + Send>) -> Arc<Remote> {
        Arc::new(Remote {
            writer: Mutex::new(writer),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            shared: OnceLock::new(),
            started: Instant::now(),
            last_activity_ms: AtomicU64::new(0),
        })
    }

    /// Report served HTTP traffic to the main process (at most once per
    /// second) so the device Wi-Fi/LED idle policy can see helper activity.
    pub fn notify_activity(&self) {
        let now_ms = (self.started.elapsed().as_millis() as u64).max(1);
        let last = self.last_activity_ms.load(Ordering::Relaxed);
        if last != 0 && now_ms.saturating_sub(last) < 1000 {
            return;
        }
        if self
            .last_activity_ms
            .compare_exchange(last, now_ms, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let _ = self.notify(&Message::WebActivity(WebActivity {
            request_age_ms: 0,
        }));
    }

    pub fn attach(self: &Arc<Self>, shared: &Arc<Shared>) {
        let _ = self.shared.set(Arc::downgrade(shared));
    }

    fn id(&self) -> u64 {
        loop {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                return id;
            }
        }
    }

    pub fn send_raw(&self, env: &Envelope) -> Result<(), String> {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        write_frame(&mut *writer, env).map_err(|e| e.to_string())
    }

    pub fn send_with_id(&self, id: u64, message: &Message) -> Result<(), String> {
        let env = envelope_for(id, message).map_err(|e| e.to_string())?;
        self.send_raw(&env)
    }

    pub fn notify(&self, message: &Message) -> Result<(), String> {
        let id = self.id();
        self.send_with_id(id, message)
    }

    /// Send a request and block until its reply arrives (bounded by timeout).
    pub fn request(&self, message: &Message, timeout: Duration) -> Result<Message, String> {
        let id = self.id();
        let (tx, rx) = sync_channel::<Result<Message, String>>(1);
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.insert(id, tx).is_some() {
                return Err("duplicate IPC request id".to_string());
            }
        }
        if let Err(error) = self.send_with_id(id, message) {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(error);
        }
        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                Err("等待主程序响应超时".to_string())
            }
        }
    }

    fn deliver_reply(&self, env: &Envelope) {
        let Some(reply_to) = env.reply_to else {
            return;
        };
        let waiter = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&reply_to);
        if let Some(tx) = waiter {
            let result = parse_envelope(env).map_err(|e| e.to_string());
            let _ = tx.send(result);
        }
    }

    /// Start the stdin reader thread.  Policy updates and shutdown/EOF are
    /// applied directly to the attached [`Shared`].
    pub fn start_reader(self: &Arc<Self>, mut reader: BufReader<Stdin>) {
        let remote = self.clone();
        let _ = std::thread::Builder::new()
            .name("slot-web-main-ipc".into())
            .spawn(move || loop {
                match read_frame(&mut reader) {
                    Ok(None) => {
                        remote.pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        if let Some(shared) = remote.shared.get().and_then(Weak::upgrade) {
                            shared.request_shutdown();
                        }
                        break;
                    }
                    Err(error) => {
                        eprintln!("slot: web: IPC read error: {error}");
                        remote.pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        if let Some(shared) = remote.shared.get().and_then(Weak::upgrade) {
                            shared.request_shutdown();
                        }
                        break;
                    }
                    Ok(Some(env)) => {
                        if env.reply_to.is_some() {
                            remote.deliver_reply(&env);
                            continue;
                        }
                        match parse_envelope(&env) {
                            Ok(Message::Policy(policy)) => {
                                if let Some(shared) =
                                    remote.shared.get().and_then(Weak::upgrade)
                                {
                                    if let Err(error) = shared.apply_policy(policy) {
                                        eprintln!("slot: web: policy rejected: {error}");
                                    }
                                }
                            }
                            Ok(Message::Shutdown) | Ok(Message::Init(_)) | Ok(Message::Reply(_)) => {
                                if let Some(shared) =
                                    remote.shared.get().and_then(Weak::upgrade)
                                {
                                    shared.request_shutdown();
                                }
                            }
                            Ok(Message::Fatal(fatal)) => {
                                eprintln!("slot: web: fatal from main: {}", fatal.message);
                            }
                            Ok(_) => {}
                            Err(error) => {
                                eprintln!("slot: web: IPC protocol error: {error}");
                            }
                        }
                    }
                }
            });
    }
}

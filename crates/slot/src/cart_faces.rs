use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use slot_gfx::{Compositor, TexId};
use slot_store::Cart;
use slot_ui::{cart_face_with_title_mode, CartFace, LabelTitleMode};

use crate::app::{App, FaceWant};
use crate::label_cache::label_art;

const WORKERS: usize = 2;

type Key = (usize, usize);

struct Job {
    key: Key,
    cart: Cart,
    generation: u64,
    revision: u64,
    mode: LabelTitleMode,
}

struct Built {
    key: Key,
    generation: u64,
    revision: u64,
    /// True when the face used the generated label (dynamic title depends on
    /// the label font); false when custom label art was baked in.
    generated: bool,
    face: CartFace,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    closed: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

pub struct CartFaces {
    queue: Shared,
    built: Receiver<Built>,
    pending: HashSet<Key>,
    /// Missing on-screen faces whose arrival blocks the current sync (boot /
    /// page-turn); held-face upgrade jobs are not blocking.
    blocking: HashSet<Key>,
    asked: Vec<FaceWant>,
    free: Vec<TexId>,
    generation: u64,
    revision: u64,
    /// Keys whose held face has been rebuilt in the current label revision.
    upgraded: HashSet<Key>,
    /// Keys whose current face is baked custom label art (not font dependent),
    /// so font/label-mode rebuild rounds can leave them untouched.
    custom: HashSet<Key>,
}

impl CartFaces {
    pub fn spawn(root: PathBuf) -> Self {
        let queue: Shared = Arc::default();
        let (outbox, built) = mpsc::channel();
        for n in 0..WORKERS {
            let (queue, outbox, root) = (queue.clone(), outbox.clone(), root.clone());
            let spawned = thread::Builder::new()
                .name(format!("slot-carts-{n}"))
                .spawn(move || work(&queue, &outbox, &root));
            if let Err(e) = spawned {
                eprintln!("slot: cart faces: worker thread failed to start: {e}");
            }
        }
        CartFaces {
            queue,
            built,
            pending: HashSet::new(),
            blocking: HashSet::new(),
            asked: Vec::new(),
            free: Vec::new(),
            generation: 0,
            revision: 0,
            upgraded: HashSet::new(),
            custom: HashSet::new(),
        }
    }

    /// Enqueue the current shelf's needed cart faces before an OpenGL context
    /// exists, letting the worker threads bake on-screen carts in parallel with
    /// boot prebake instead of sitting idle until `upload_boot_faces`.
    pub fn prefetch(&mut self, app: &App) {
        let generation = app.face_generation();
        if generation != self.generation {
            self.generation = generation;
            self.pending.clear();
            self.blocking.clear();
            self.asked.clear();
            self.upgraded.clear();
            self.custom.clear();
            let (lock, _) = &*self.queue;
            lock.lock()
                .unwrap_or_else(|e| e.into_inner())
                .jobs
                .clear();
        }
        let wants = app.face_wants();
        if wants != self.asked {
            let mode = app.cart_label_mode();
            self.requeue(app, &wants, mode);
            self.asked = wants;
        }
    }

    /// Return textures that no longer need to be drawn to the reuse pool.
    pub fn recycle(&mut self, textures: Vec<TexId>) {
        self.free.extend(textures);
    }

    /// Whether every on-screen cart that keeps an old base face has finished
    /// its rebuild round in the current revision (so the global crossfade can
    /// start on all visible labels at once).
    pub fn overlay_transition_ready(&self, app: &App) -> bool {
        if !app.cart_face_overlay_staging() || self.revision == 0 {
            return true;
        }
        for w in app.face_wants_all() {
            if !w.on_screen {
                continue;
            }
            let key = (w.shelf, w.index);
            if app.face_tex_at(w.shelf, w.index).is_none() {
                continue;
            }
            if app.face_overlay_at(w.shelf, w.index).is_some() {
                continue;
            }
            if self.upgraded.contains(&key) || self.custom.contains(&key) {
                continue;
            }
            return false;
        }
        true
    }

    pub fn sync(&mut self, app: &mut App, compositor: &mut Compositor) {
        let generation = app.face_generation();
        if generation != self.generation {
            // A folder switch or a cover refresh retired every in-flight job.
            // Clearing "asked" too makes the new wants schedule immediately
            // instead of waiting for a key that may now mean another cart.
            self.generation = generation;
            self.pending.clear();
            self.blocking.clear();
            self.asked.clear();
            self.upgraded.clear();
            self.custom.clear();
            let (lock, _) = &*self.queue;
            lock.lock()
                .unwrap_or_else(|e| e.into_inner())
                .jobs
                .clear();
        }
        let revision = app.cart_label_revision();
        if revision != self.revision {
            // Font/mode round changed: keep the faces on screen as the
            // outgoing layer and rebuild the held ones asynchronously.
            self.revision = revision;
            self.pending.clear();
            self.blocking.clear();
            self.asked.clear();
            self.upgraded.clear();
            let (lock, _) = &*self.queue;
            lock.lock()
                .unwrap_or_else(|e| e.into_inner())
                .jobs
                .clear();
        }
        self.free.extend(app.shed_faces());
        let invalidated = app.take_invalidated_faces();
        if !invalidated.is_empty() {
            self.free.extend(invalidated);
            // Drop both queued work and the "asked" snapshot: every face must
            // be rebuilt from the new label, and a worker already inside the
            // old job must not satisfy the new generation.
            self.pending.clear();
            self.blocking.clear();
            self.asked.clear();
        }
        while let Ok(built) = self.built.try_recv() {
            self.place(app, compositor, built);
        }
        let mode = app.cart_label_mode();
        let mut desired: Vec<FaceWant> = Vec::new();
        for want in app.face_wants_all() {
            let key = (want.shelf, want.index);
            let missing = app.face_tex_at(want.shelf, want.index).is_none();
            let needs_upgrade = !missing
                && self.revision > 0
                && !self.upgraded.contains(&key)
                && !self.custom.contains(&key)
                && app.face_overlay_at(want.shelf, want.index).is_none();
            if missing || needs_upgrade {
                desired.push(want);
            }
        }
        if desired != self.asked {
            self.requeue(app, &desired, mode);
            self.asked = desired;
        }
        // Only missing on-screen faces block this frame; held faces already
        // display their placeholder/fallback while the upgrade builds.
        let mut waiting: Vec<Key> = self
            .asked
            .iter()
            .filter(|w| w.on_screen)
            .map(|w| (w.shelf, w.index))
            .filter(|key| self.blocking.contains(key))
            .collect();
        while !waiting.is_empty() {
            let Ok(built) = self.built.recv() else {
                return;
            };
            let key = built.key;
            waiting.retain(|k| *k != key);
            self.place(app, compositor, built);
        }
    }

    fn requeue(&mut self, app: &App, wants: &[FaceWant], mode: LabelTitleMode) {
        let (lock, wake) = &*self.queue;
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        for job in queue.jobs.drain(..) {
            self.pending.remove(&job.key);
            self.blocking.remove(&job.key);
        }
        let generation = app.face_generation();
        let revision = app.cart_label_revision();
        for w in wants {
            let key = (w.shelf, w.index);
            if self.pending.contains(&key) {
                continue;
            }
            if let Some(cart) = app.face_cart(w.shelf, w.index) {
                if app.face_tex_at(w.shelf, w.index).is_none() {
                    self.blocking.insert(key);
                }
                queue.jobs.push_back(Job {
                    key,
                    cart: cart.clone(),
                    generation,
                    revision,
                    mode,
                });
                self.pending.insert(key);
            }
        }
        wake.notify_all();
    }

    fn alloc_tex(
        &mut self,
        compositor: &mut Compositor,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> TexId {
        match self.free.pop() {
            Some(tex) => {
                compositor.update_texture(tex, w, h, rgba);
                tex
            }
            None => compositor.create_texture(w, h, rgba),
        }
    }

    fn place(&mut self, app: &mut App, compositor: &mut Compositor, built: Built) {
        let Built {
            key,
            generation,
            revision,
            generated,
            face,
        } = built;
        if generation != app.face_generation() {
            return;
        }
        if revision != app.cart_label_revision() {
            // Stale round (mode/font changed while the worker was busy): drop
            // it and let the next sync requeue the key in the current round.
            self.pending.remove(&key);
            self.blocking.remove(&key);
            self.asked.retain(|w| (w.shelf, w.index) != key);
            return;
        }
        self.pending.remove(&key);
        self.blocking.remove(&key);
        self.asked.retain(|w| (w.shelf, w.index) != key);
        let has_base = app.face_tex_at(key.0, key.1).is_some();
        let stage_overlay = generated
            && has_base
            && app.cart_label_mode() == LabelTitleMode::Full
            && app.cart_face_overlay_staging()
            && app.face_overlay_at(key.0, key.1).is_none();
        let tex = self.alloc_tex(compositor, face.w, face.h, &face.rgba);
        if stage_overlay {
            if let Some(old) = app.set_cart_face_overlay(key.0, key.1, tex) {
                self.free.push(old);
            }
        } else if let Some(old) = app.set_cart_face(key.0, key.1, tex) {
            self.free.push(old);
        }
        if generated {
            self.custom.remove(&key);
        } else {
            self.custom.insert(key);
        }
        self.upgraded.insert(key);
    }
}

impl Drop for CartFaces {
    fn drop(&mut self) {
        let (lock, wake) = &*self.queue;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        wake.notify_all();
    }
}

fn work(queue: &Shared, outbox: &Sender<Built>, root: &Path) {
    let (lock, wake) = &**queue;
    loop {
        let job = {
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if q.closed {
                    return;
                }
                if let Some(job) = q.jobs.pop_front() {
                    break job;
                }
                q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let art = label_art(root, &job.cart);
        let generated = art.is_none();
        let face = cart_face_with_title_mode(&job.cart, art, job.mode);
        if outbox
            .send(Built {
                key: job.key,
                generation: job.generation,
                revision: job.revision,
                generated,
                face,
            })
            .is_err()
        {
            return;
        }
    }
}

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use slot_store::{Cart, Core, Platform};
use slot_ui::{board_face, cart_face, padded, CartFace, TURN_PAD};

pub struct BuiltFaces {
    pub stem: String,
    /// Platform whose artwork produced this board. A same-named cart on another shelf (for
    /// example a GBA and a GBC release both called `Racer`) must never reuse or accept the
    /// other platform's photographic PCB.
    pub platform: Platform,
    /// The front that was current when this build started.  A result for an
    /// older front must not overwrite a newer default-shell selection.
    pub front: Option<PathBuf>,
    pub board: CartFace,
    pub lid: CartFace,
    /// Active core used to render a GBA stage; lets the frontend reject stale build results.
    pub core: Core,
    /// Revision token of the optional mod-owned QFP artwork used by this build. `None` means the
    /// core LS-SYNC finish. Lets the frontend reject stale builds after cycling/updating mods.
    pub sync_skin_revision: Option<String>,
    /// Plugin name stamped when the selected sync plugin ships no usable QFP artwork.
    pub sync_fallback_label: Option<String>,
}

struct FaceRequest {
    cart: Cart,
    active: Option<Core>,
    sync_skin_path: Option<PathBuf>,
    sync_skin_revision: Option<String>,
    sync_fallback_label: Option<String>,
}

pub struct FaceBuilder {
    requests: Sender<FaceRequest>,
    built: Receiver<BuiltFaces>,
}

impl FaceBuilder {
    pub fn spawn() -> Self {
        let (requests, inbox) = mpsc::channel::<FaceRequest>();
        let (outbox, built) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("slot-faces".into())
            .spawn(move || {
                while let Ok(mut request) = inbox.recv() {
                    while let Ok(newer) = inbox.try_recv() {
                        request = newer;
                    }
                    let FaceRequest {
                        cart,
                        active,
                        sync_skin_path,
                        sync_skin_revision,
                        sync_fallback_label,
                    } = request;
                    let active_core = active.unwrap_or(Core::Mgba);
                    let skin_bytes = match sync_skin_path.as_deref().map(std::fs::read) {
                        Some(Ok(bytes)) => Some(bytes),
                        Some(Err(error)) => {
                            eprintln!(
                                "slot: faces: cannot read sync PCB artwork {}: {error}",
                                sync_skin_path
                                    .as_deref()
                                    .unwrap_or_else(|| std::path::Path::new(""))
                                    .display()
                            );
                            None
                        }
                        None => None,
                    };
                    let board = match cart.platform {
                        slot_store::Platform::Gba => slot_ui::gba_picker::stage_face_for_sync(
                            &cart,
                            active_core,
                            skin_bytes.as_deref(),
                            sync_fallback_label.as_deref(),
                        ),
                        slot_store::Platform::Gb => slot_ui::gb_picker::stage_face_for_sync(
                            &cart,
                            skin_bytes.as_deref(),
                            sync_fallback_label.as_deref(),
                        ),
                        slot_store::Platform::Gbc => slot_ui::gbc_picker::stage_face_for_sync(
                            &cart,
                            skin_bytes.as_deref(),
                            sync_fallback_label.as_deref(),
                        ),
                        slot_store::Platform::Fc => slot_ui::fc_picker::stage_face_for_sync(
                            &cart,
                            skin_bytes.as_deref(),
                            sync_fallback_label.as_deref(),
                        ),
                        slot_store::Platform::Sfc => slot_ui::sfc_picker::stage_face_for_sync(
                            &cart,
                            skin_bytes.as_deref(),
                            sync_fallback_label.as_deref(),
                        ),
                        slot_store::Platform::Md => slot_ui::md_picker::stage_face(&cart),
                        _ => board_face(&cart),
                    };
                    // Coloured/glitter shells and every other platform keep the lid tinted
                    // with the cart's assigned plastic colour, matching the opened interior.
                    // The reference clear GBC shell is the exception: its opened card keeps
                    // the native grey-white photograph, so the lid uses the untinted clear front.
                    let lid = if cart.platform == slot_store::Platform::Gbc
                        && slot_ui::gbc_picker::uses_native_clear_shell(&cart)
                    {
                        slot_ui::original_shell_face(&cart).unwrap_or_else(|| cart_face(&cart))
                    } else {
                        cart_face(&cart)
                    };
                    let faces = BuiltFaces {
                        stem: cart.stem.clone(),
                        platform: cart.platform,
                        front: cart.front.clone(),
                        board,
                        lid: padded(&lid, TURN_PAD),
                        core: active_core,
                        sync_skin_revision,
                        sync_fallback_label,
                    };
                    if outbox.send(faces).is_err() {
                        return;
                    }
                }
            });
        if let Err(e) = spawned {
            eprintln!("slot: faces: worker thread failed to start: {e}");
        }
        FaceBuilder { requests, built }
    }

    pub fn request(&self, cart: Cart) {
        self.request_for(cart, None);
    }

    pub fn request_for(&self, cart: Cart, active: Option<Core>) {
        self.request_for_sync(cart, active, None, None);
    }

    /// Build a photographic stage with optional cloud-save QFP artwork owned by the currently
    /// highlighted sync mod. `sync_skin_revision` identifies the file version (path, size and
    /// modification time).
    pub fn request_for_sync(
        &self,
        cart: Cart,
        active: Option<Core>,
        sync_skin_path: Option<PathBuf>,
        sync_skin_revision: Option<String>,
    ) {
        self.request_for_sync_chip(cart, active, sync_skin_path, sync_skin_revision, None);
    }

    /// Like [`Self::request_for_sync`], with the plugin name used when no usable artwork exists.
    pub fn request_for_sync_chip(
        &self,
        cart: Cart,
        active: Option<Core>,
        sync_skin_path: Option<PathBuf>,
        sync_skin_revision: Option<String>,
        sync_fallback_label: Option<String>,
    ) {
        let _ = self.requests.send(FaceRequest {
            cart,
            active,
            sync_skin_path,
            sync_skin_revision,
            sync_fallback_label,
        });
    }

    pub fn take(&self) -> Option<BuiltFaces> {
        let mut newest = None;
        while let Ok(faces) = self.built.try_recv() {
            newest = Some(faces);
        }
        newest
    }
}

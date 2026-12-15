use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use slot_store::Cart;
use slot_ui::{board_face, cart_face, padded, CartFace, TURN_PAD};

pub struct BuiltFaces {
    pub stem: String,
    /// The front that was current when this build started.  A result for an
    /// older front must not overwrite a newer default-shell selection.
    pub front: Option<PathBuf>,
    pub board: CartFace,
    pub lid: CartFace,
}

pub struct FaceBuilder {
    requests: Sender<Cart>,
    built: Receiver<BuiltFaces>,
}

impl FaceBuilder {
    pub fn spawn() -> Self {
        let (requests, inbox) = mpsc::channel::<Cart>();
        let (outbox, built) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("slot-faces".into())
            .spawn(move || {
                while let Ok(mut cart) = inbox.recv() {
                    while let Ok(newer) = inbox.try_recv() {
                        cart = newer;
                    }
                    let board = match cart.platform {
                        slot_store::Platform::Gba => slot_ui::gba_picker::stage_face(&cart),
                        slot_store::Platform::Gb => slot_ui::gb_picker::stage_face(&cart),
                        slot_store::Platform::Gbc => slot_ui::gbc_picker::stage_face(&cart),
                        slot_store::Platform::Fc => slot_ui::fc_picker::stage_face(&cart),
                        slot_store::Platform::Sfc => slot_ui::sfc_picker::stage_face(&cart),
                        slot_store::Platform::Md => slot_ui::md_picker::stage_face(&cart),
                        _ => board_face(&cart),
                    };
                    // The opened interior shares the cart's assigned plastic colour (stage_face
                    // tints the shell with shell_for(cart)), so use the same tinted shell front
                    // as the shelf instead of replacing it with an untinted canonical art face.
                    let lid = cart_face(&cart);
                    let faces = BuiltFaces {
                        stem: cart.stem.clone(),
                        front: cart.front.clone(),
                        board,
                        lid: padded(&lid, TURN_PAD),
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
        let _ = self.requests.send(cart);
    }

    pub fn take(&self) -> Option<BuiltFaces> {
        let mut newest = None;
        while let Ok(faces) = self.built.try_recv() {
            newest = Some(faces);
        }
        newest
    }
}

use super::*;

impl App {
    /// Persist SHA-256 values computed on demand (or by the optional background
    /// index) since the last frame. `set_sha256_many` re-checks the file stamp,
    /// so a ROM replaced after hashing is not labelled with the old content.
    pub(super) fn persist_rom_sha_updates(&mut self) {
        let updates = self.rom_index.take_sha_updates();
        if updates.is_empty() {
            return;
        }
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let updates: Vec<_> = updates
            .into_iter()
            .map(|update| (update.path, update.sha256, update.size, update.mtime))
            .collect();
        let _ = slot_store::cart_meta::set_sha256_many(root, &updates);
    }

    /// Start the background content-hash index for the current shelves.
    pub fn start_rom_index(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let carts: Vec<PathBuf> = self
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .map(|cart| cart.rom.clone())
            .collect();
        self.rom_index.start(&root, carts);
    }

    /// Find the local cart for a peer's announced game.
    pub fn app_find_follow(&mut self, game: &crate::cable::GameStart) -> Option<String> {
        self.find_follow_cart_named(game.platform, game.core, game.rom, &game.name)
    }

    /// A joiner pressing A over a different cart on the four-seat page.
    pub fn room_follow_host(&mut self) -> bool {
        if self.link_client_id() == Some(0) || !self.link_capacity.is_four() {
            return false;
        }
        let Some(host) = self.peer_game().cloned() else {
            return false;
        };
        let Some(stem) = self.app_find_follow(&host) else {
            return false;
        };
        if self.follow_game(&stem, host.core).is_err() {
            return false;
        }
        self.room_ready = false;
        self.close_room_panel();
        true
    }

    /// A cart's SHA-256, computed on demand and persisted to `rom_sha256.tsv`
    /// (and queued for `cart_meta` SQLite) on first miss.
    pub fn cart_hash(&self, stem: &str, path: &Path) -> Digest {
        if let Some(hash) = self.rom_index.hash(path) {
            return hash;
        }
        if let Some(hash) = self.rom_hashes.get(stem) {
            return *hash;
        }
        self.rom_index
            .hash_or_compute(path)
            .unwrap_or([0u8; 32])
    }

    /// Find the cart the peer is playing: same machine, same ROM **content**.
    ///
    /// Checks already-cached hashes first, then hashes remaining carts on
    /// demand and persists each computed digest into `rom_index`.
    pub fn find_follow_cart(&mut self, platform: u8, _core: u8, rom: Digest) -> Option<String> {
        let want = Platform::ALL
            .into_iter()
            .find(|candidate| candidate.index() as u8 == platform)?;
        let carts: Vec<(String, PathBuf)> = self
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .filter(|cart| cart.platform == want)
            .map(|cart| (cart.stem.clone(), cart.rom.clone()))
            .collect();
        for (stem, path) in &carts {
            let cached = self
                .rom_index
                .hash(path)
                .or_else(|| self.rom_hashes.get(stem).copied());
            if cached == Some(rom) {
                return Some(stem.clone());
            }
        }
        for (stem, path) in carts {
            if self.rom_index.hash(&path).is_some() || self.rom_hashes.contains_key(&stem) {
                continue;
            }
            let hash = self
                .rom_index
                .hash_or_compute(&path)
                .unwrap_or([0u8; 32]);
            self.rom_hashes.insert(stem.clone(), hash);
            if hash == rom {
                return Some(stem);
            }
        }
        None
    }

    /// Match a peer's game without scanning a huge library on the main thread:
    /// 1) check already-cached hashes across the platform,
    /// 2) hash only the same-name candidate on demand,
    /// 3) only fall back to scanning unindexed carts when the platform has at
    ///    most 32 carts (avoiding multi-minute I/O freezes on 1,000+ ROM cards).
    pub fn find_follow_cart_named(
        &mut self,
        platform: u8,
        core: u8,
        rom: Digest,
        name: &str,
    ) -> Option<String> {
        let want = Platform::ALL
            .into_iter()
            .find(|candidate| candidate.index() as u8 == platform)?;
        let carts: Vec<(String, PathBuf)> = self
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .filter(|cart| cart.platform == want)
            .map(|cart| (cart.stem.clone(), cart.rom.clone()))
            .collect();
        for (stem, path) in &carts {
            let cached = self
                .rom_index
                .hash(path)
                .or_else(|| self.rom_hashes.get(stem).copied());
            if cached == Some(rom) {
                return Some(stem.clone());
            }
        }
        for (stem, path) in &carts {
            if stem.eq_ignore_ascii_case(name) {
                let hash = self.cart_hash(stem, path);
                self.rom_hashes.insert(stem.clone(), hash);
                if hash == rom {
                    return Some(stem.clone());
                }
            }
        }
        if carts.len() <= 32 {
            return self.find_follow_cart(platform, core, rom);
        }
        None
    }
}

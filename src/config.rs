use std::path::PathBuf;

use botw_utils::hashes::Platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Base,
    Update,
    Dlc,
}

impl Layer {
    pub fn name(self) -> &'static str {
        match self {
            Layer::Base => "base",
            Layer::Update => "update",
            Layer::Dlc => "dlc",
        }
    }
}

pub struct Config {
    /// Roots in lookup priority order: update, dlc, base.
    pub roots: Vec<(PathBuf, Layer)>,
    /// Which stock table `find` and `is_stock` consult by default.
    pub platform: Platform,
    pub read_only: bool,
    pub max_items: usize,
    pub max_value_bytes: usize,
}

impl Config {
    pub fn new(
        base: Vec<PathBuf>,
        update: Vec<PathBuf>,
        dlc: Vec<PathBuf>,
        platform: Platform,
        read_only: bool,
        max_items: usize,
        max_value_bytes: usize,
    ) -> Self {
        let mut roots = Vec::new();
        // Game lookup order: update first, then DLC, then base.
        roots.extend(update.into_iter().map(|p| (p, Layer::Update)));
        roots.extend(dlc.into_iter().map(|p| (p, Layer::Dlc)));
        roots.extend(base.into_iter().map(|p| (p, Layer::Base)));
        Self {
            roots,
            platform,
            read_only,
            max_items,
            max_value_bytes,
        }
    }

    pub fn has_roots(&self) -> bool {
        !self.roots.is_empty()
    }
}

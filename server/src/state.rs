//! What request handlers and background jobs share.

use std::sync::Arc;

use crate::probe::Ffprobe;

/// Cheap to clone: everything inside is shared.
#[derive(Clone)]
pub struct AppState {
    pub ffprobe: Arc<Ffprobe>,
}

impl AppState {
    pub fn new(ffprobe: Ffprobe) -> Self {
        Self {
            ffprobe: Arc::new(ffprobe),
        }
    }

    /// State for handler tests, which never run ffprobe.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        Self::new(Ffprobe::unchecked("9.9.9-test"))
    }
}

//! `list_lenses` (#135): the lens descriptions with the open repository's
//! real ranges. The repository thread builds them
//! ([`crate::repo::lenses`]); the main thread keeps the latest in a
//! [`LensCatalog`] in Tauri's state; the command reads it. Before the first
//! repository is ready the answer is the words with no scale.

use std::sync::{Arc, Mutex, PoisonError};

use atlas_api::{ApiError, LensInfo};
use tauri::{AppHandle, Manager, Runtime};

use crate::repo::lenses::default_lenses;

/// The latest lens descriptions. Cheap to share.
#[derive(Default)]
pub struct LensCatalog(Mutex<Option<Vec<LensInfo>>>);

impl LensCatalog {
    /// Replaces the descriptions.
    pub fn set(&self, lenses: Vec<LensInfo>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(lenses);
    }

    /// Forgets the values (a repository is opening).
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The descriptions, or the words alone when there are no values.
    #[must_use]
    pub fn get(&self) -> Vec<LensInfo> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(default_lenses)
    }
}

/// The lenses the map offers, each with what its colour and height mean
/// and, once the index is ready, the real range or the unit names.
#[tauri::command]
pub async fn list_lenses<R: Runtime>(app: AppHandle<R>) -> Result<Vec<LensInfo>, ApiError> {
    Ok(app
        .try_state::<Arc<LensCatalog>>()
        .map_or_else(default_lenses, |c| c.get()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::LensScale;

    #[test]
    fn catalog_answers_words_until_values_arrive() {
        let c = LensCatalog::default();
        let before = c.get();
        assert_eq!(before.len(), 13);
        assert!(before.iter().all(|l| l.scale == LensScale::None));
        let mut one = before.clone();
        one[1].scale = LensScale::Sequential {
            min: 1.0,
            max: 9.0,
            unit: "lines".into(),
        };
        c.set(one.clone());
        assert_eq!(c.get(), one);
        c.clear();
        assert_eq!(c.get(), before);
    }
}

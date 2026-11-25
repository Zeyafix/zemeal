use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cart::Cart;
use crate::error::Result;
use crate::geo::LocationPin;
use crate::model::{LocalFeed, ManualPrice, ProductOffer, Store};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AppState {
    pub location: Option<LocationPin>,
    pub stores: Vec<Store>,
    pub last_query: Option<String>,
    pub last_offers: Vec<ProductOffer>,
    pub feeds: Vec<LocalFeed>,
    pub manual_prices: Vec<ManualPrice>,
    pub cart: Cart,
}

impl AppState {
    #[must_use]
    pub fn default_path() -> PathBuf {
        PathBuf::from("temp").join("zemeal-state.json")
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let state = serde_json::from_str(&raw)?;
        Ok(state)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let serialized = serde_json::to_string_pretty(self)?;
        let tmp_name = format!(
            "{}.tmp",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("state.json")
        );
        let tmp_path = path.with_file_name(tmp_name);
        fs::write(&tmp_path, serialized)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

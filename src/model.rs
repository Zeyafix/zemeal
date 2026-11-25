use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ZemealError};
use crate::geo::Coordinates;

const MAX_PRICE_RUBLES: f64 = 10_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoreSource {
    LentaMcp,
    OsmOverpass,
    LocalFeed,
}

impl fmt::Display for StoreSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LentaMcp => f.write_str("lenta-mcp"),
            Self::OsmOverpass => f.write_str("osm-overpass"),
            Self::LocalFeed => f.write_str("local-feed"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogCapability {
    LiveApi,
    OpenPrices,
    LocalCatalog,
    DiscoveryOnly,
}

impl fmt::Display for CatalogCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LiveApi => f.write_str("live-api"),
            Self::OpenPrices => f.write_str("open-prices"),
            Self::LocalCatalog => f.write_str("local-catalog"),
            Self::DiscoveryOnly => f.write_str("discovery-only"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub id: String,
    pub name: String,
    pub brand: Option<String>,
    pub address: String,
    pub coords: Option<Coordinates>,
    pub distance_km: f64,
    pub source: StoreSource,
    pub external_id: String,
    pub osm_type: Option<String>,
    pub osm_id: Option<u64>,
    pub format_tag: Option<String>,
    pub capability: CatalogCapability,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductOffer {
    pub offer_id: String,
    pub store_id: String,
    pub store_name: String,
    pub store_address: String,
    pub store_distance_km: f64,
    pub product_id: String,
    pub name: String,
    pub unit: Option<String>,
    pub barcode: Option<String>,
    pub price_kopecks: u64,
    pub regular_price_kopecks: Option<u64>,
    pub discount_percent: Option<u32>,
    pub stock: Option<f64>,
    pub url: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderReport {
    pub provider: String,
    pub stores_found: usize,
    pub offers_found: usize,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreComparisonRow {
    pub store_id: String,
    pub store_name: String,
    pub store_address: String,
    pub store_distance_km: f64,
    pub matching_offers: usize,
    pub cheapest_offer_id: String,
    pub cheapest_product_name: String,
    pub cheapest_price_kopecks: u64,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalFeedStore {
    pub id: String,
    pub name: String,
    pub brand: Option<String>,
    pub address: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalFeedOffer {
    pub store_id: Option<String>,
    pub match_brand: Option<String>,
    pub product_id: String,
    pub name: String,
    pub unit: Option<String>,
    pub barcode: Option<String>,
    pub price_rub: f64,
    pub regular_price_rub: Option<f64>,
    #[serde(default)]
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalFeed {
    pub id: String,
    pub name: String,
    pub source_path: String,
    #[serde(default)]
    pub stores: Vec<LocalFeedStore>,
    #[serde(default)]
    pub offers: Vec<LocalFeedOffer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualPrice {
    pub id: String,
    pub store_id: String,
    pub product_name: String,
    pub unit: Option<String>,
    pub barcode: Option<String>,
    pub price_kopecks: u64,
    pub updated_at: String,
}

pub fn parse_rubles_to_kopecks(raw: &str) -> Result<u64> {
    let trimmed = raw.trim().replace(',', ".");
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(ZemealError::InvalidPrice(raw.to_owned()));
    }

    let mut parts = trimmed.split('.');
    let whole_str = parts
        .next()
        .ok_or_else(|| ZemealError::InvalidPrice(raw.to_owned()))?;
    let frac_str = parts.next();
    if parts.next().is_some() {
        return Err(ZemealError::InvalidPrice(raw.to_owned()));
    }

    let whole: u64 = whole_str
        .parse()
        .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?;
    let frac: u64 = match frac_str {
        None | Some("") => 0,
        Some(digits) => {
            if !digits.chars().all(|ch| ch.is_ascii_digit()) {
                return Err(ZemealError::InvalidPrice(raw.to_owned()));
            }
            match digits.len() {
                1 => {
                    digits
                        .parse::<u64>()
                        .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?
                        * 10
                }
                2 => digits
                    .parse::<u64>()
                    .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?,
                _ => {
                    let first_two = digits
                        .get(..2)
                        .ok_or_else(|| ZemealError::InvalidPrice(raw.to_owned()))?;
                    let third = digits.as_bytes().get(2).copied().unwrap_or(b'0');
                    let base = first_two
                        .parse::<u64>()
                        .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?;
                    if third >= b'5' { base + 1 } else { base }
                }
            }
        }
    };

    let kopecks = whole
        .checked_mul(100)
        .and_then(|value| value.checked_add(frac))
        .ok_or_else(|| ZemealError::InvalidPrice(raw.to_owned()))?;

    if kopecks == 0 {
        return Err(ZemealError::InvalidPrice(raw.to_owned()));
    }
    Ok(kopecks)
}

pub fn f64_rubles_to_kopecks(value: f64) -> Result<u64> {
    if !value.is_finite() || value <= 0.0 || value > MAX_PRICE_RUBLES {
        return Err(ZemealError::InvalidPrice(value.to_string()));
    }
    parse_rubles_to_kopecks(&format!("{value:.2}"))
}

#[must_use]
pub fn format_kopecks(kopecks: u64) -> String {
    format!("{}.{:02} RUB", kopecks / 100, kopecks % 100)
}

#[must_use]
pub fn sanitize_text(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !ch.is_control() || *ch == ' ')
        .collect::<String>()
        .trim()
        .to_owned()
}

#[must_use]
pub fn sanitize_https_url(input: &str) -> Option<String> {
    let cleaned = sanitize_text(input);
    if cleaned.starts_with("https://")
        && cleaned.len() > "https://".len()
        && !cleaned.chars().any(char::is_whitespace)
    {
        Some(cleaned)
    } else {
        None
    }
}

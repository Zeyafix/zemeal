use std::io;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ZemealError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("could not geocode address: {0}")]
    GeocodeNotFound(String),

    #[error("invalid coordinates: lat={lat}, lon={lon}")]
    InvalidCoordinates { lat: f64, lon: f64 },

    #[error("invalid radius {0} km (allowed range: 0.1..=50.0 km)")]
    InvalidRadius(f64),

    #[error("invalid price value: {0}")]
    InvalidPrice(String),

    #[error("invalid quantity: {0}")]
    InvalidQuantity(u32),

    #[error("location pin is not set; run `zemeal location set` first")]
    LocationNotSet,

    #[error("store not found: {0}")]
    StoreNotFound(String),

    #[error("offer not found in last search results: {0}")]
    OfferNotFound(String),

    #[error("cart item not found: {0}")]
    CartItemNotFound(String),

    #[error("nothing to undo in cart history")]
    UndoEmpty,

    #[error("invalid cart share hash: {0}")]
    ShareFormat(String),

    #[error("cart share hash checksum mismatch")]
    ShareChecksum,

    #[error("cart share hash payload exceeds safety limit")]
    SharePayloadTooLarge,

    #[error("feed not found: {0}")]
    FeedNotFound(String),

    #[error("manual price entry not found: {0}")]
    ManualPriceNotFound(String),

    #[error("provider `{provider}` error: {message}")]
    Provider { provider: String, message: String },

    #[error("invalid input: {0}")]
    InvalidInput(String),
}

pub type Result<T> = std::result::Result<T, ZemealError>;

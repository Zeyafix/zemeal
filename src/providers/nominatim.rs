use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;

use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin};
use crate::model::sanitize_text;

const NOMINATIM_SEARCH_URL: &str = "https://nominatim.openstreetmap.org/search";
const NOMINATIM_REVERSE_URL: &str = "https://nominatim.openstreetmap.org/reverse";
const REVERSE_TIMEOUT_SECS: u64 = 2;

#[derive(Debug, Deserialize)]
struct NominatimPlace {
    lat: String,
    lon: String,
    display_name: String,
}

#[derive(Debug, Deserialize)]
struct NominatimReversePlace {
    display_name: Option<String>,
}

pub fn geocode_address(client: &Client, address: &str, radius_km: f64) -> Result<LocationPin> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Err(ZemealError::InvalidInput(
            "address must not be empty".to_owned(),
        ));
    }

    let response = client
        .get(NOMINATIM_SEARCH_URL)
        .header("Accept-Language", "ru")
        .query(&[("q", trimmed), ("format", "jsonv2"), ("limit", "1")])
        .send()?
        .error_for_status()?;

    let places: Vec<NominatimPlace> = response.json()?;
    let first = places
        .into_iter()
        .next()
        .ok_or_else(|| ZemealError::GeocodeNotFound(trimmed.to_owned()))?;

    let lat: f64 = first.lat.parse().map_err(|_| ZemealError::Provider {
        provider: "nominatim".to_owned(),
        message: format!("invalid latitude `{}`", first.lat),
    })?;
    let lon: f64 = first.lon.parse().map_err(|_| ZemealError::Provider {
        provider: "nominatim".to_owned(),
        message: format!("invalid longitude `{}`", first.lon),
    })?;

    let coords = Coordinates::new(lat, lon)?;
    LocationPin::new(trimmed.to_owned(), first.display_name, coords, radius_km)
}

#[must_use]
pub fn geocode_coords_fast(client: &Client, address: &str) -> Option<Coordinates> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return None;
    }
    let response = client
        .get(NOMINATIM_SEARCH_URL)
        .timeout(Duration::from_secs(3))
        .header("Accept-Language", "ru")
        .query(&[("q", trimmed), ("format", "jsonv2"), ("limit", "1")])
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    let places: Vec<NominatimPlace> = response.json().ok()?;
    let first = places.into_iter().next()?;
    let lat: f64 = first.lat.parse().ok()?;
    let lon: f64 = first.lon.parse().ok()?;
    Coordinates::new(lat, lon).ok()
}

#[must_use]
pub fn reverse_geocode(client: &Client, coords: Coordinates) -> Option<String> {
    let lat_str = format!("{:.7}", coords.lat);
    let lon_str = format!("{:.7}", coords.lon);
    let response = client
        .get(NOMINATIM_REVERSE_URL)
        .timeout(Duration::from_secs(REVERSE_TIMEOUT_SECS))
        .header("Accept-Language", "ru")
        .query(&[
            ("lat", lat_str.as_str()),
            ("lon", lon_str.as_str()),
            ("format", "jsonv2"),
        ])
        .send()
        .ok()?
        .error_for_status()
        .ok()?;

    let parsed: NominatimReversePlace = response.json().ok()?;
    parsed
        .display_name
        .as_deref()
        .map(sanitize_text)
        .filter(|name| !name.is_empty())
}

use reqwest::blocking::Client;
use serde::Deserialize;

use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin};

const NOMINATIM_URL: &str = "https://nominatim.openstreetmap.org/search";

#[derive(Debug, Deserialize)]
struct NominatimPlace {
    lat: String,
    lon: String,
    display_name: String,
}

pub fn geocode_address(client: &Client, address: &str, radius_km: f64) -> Result<LocationPin> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Err(ZemealError::InvalidInput(
            "address must not be empty".to_owned(),
        ));
    }

    let response = client
        .get(NOMINATIM_URL)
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

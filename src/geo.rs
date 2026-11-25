use serde::{Deserialize, Serialize};

use crate::error::{Result, ZemealError};

pub const DEFAULT_RADIUS_KM: f64 = 2.0;
pub const MIN_RADIUS_KM: f64 = 0.1;
pub const MAX_RADIUS_KM: f64 = 50.0;
const EARTH_RADIUS_KM: f64 = 6371.0088;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Coordinates {
    pub lat: f64,
    pub lon: f64,
}

impl Coordinates {
    pub fn new(lat: f64, lon: f64) -> Result<Self> {
        if !lat.is_finite()
            || !lon.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
        {
            return Err(ZemealError::InvalidCoordinates { lat, lon });
        }
        Ok(Self { lat, lon })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocationPin {
    pub query: String,
    pub display_name: String,
    pub coords: Coordinates,
    pub radius_km: f64,
}

impl LocationPin {
    pub fn new(
        query: String,
        display_name: String,
        coords: Coordinates,
        radius_km: f64,
    ) -> Result<Self> {
        validate_radius_km(radius_km)?;
        Ok(Self {
            query,
            display_name,
            coords,
            radius_km,
        })
    }
}

pub fn validate_radius_km(radius_km: f64) -> Result<()> {
    if !radius_km.is_finite() || !(MIN_RADIUS_KM..=MAX_RADIUS_KM).contains(&radius_km) {
        return Err(ZemealError::InvalidRadius(radius_km));
    }
    Ok(())
}

#[must_use]
pub fn haversine_distance_km(from: Coordinates, to: Coordinates) -> f64 {
    let lat1 = from.lat.to_radians();
    let lat2 = to.lat.to_radians();
    let dlat = (to.lat - from.lat).to_radians();
    let dlon = (to.lon - from.lon).to_radians();

    let sin_dlat = (dlat * 0.5).sin();
    let sin_dlon = (dlon * 0.5).sin();
    let a = sin_dlat.mul_add(sin_dlat, lat1.cos() * lat2.cos() * sin_dlon * sin_dlon);
    let clamped = a.clamp(0.0, 1.0);
    let c = 2.0 * clamped.sqrt().atan2((1.0 - clamped).sqrt());
    EARTH_RADIUS_KM * c
}

#[must_use]
pub fn round_distance_km(distance_km: f64) -> f64 {
    (distance_km * 1000.0).round() / 1000.0
}

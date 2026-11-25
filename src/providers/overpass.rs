use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;

use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin, haversine_distance_km, round_distance_km};
use crate::model::{CatalogCapability, Store, StoreSource, sanitize_text};

const PRIMARY_OVERPASS_ENDPOINT: &str = "https://overpass.openstreetmap.fr/api/interpreter";
const FALLBACK_OVERPASS_ENDPOINTS: [&str; 2] = [
    "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
    "https://overpass-api.de/api/interpreter",
];
const OVERPASS_REQUEST_TIMEOUT_SECS: u64 = 6;
const KM_PER_LAT_DEGREE: f64 = 111.32;

#[derive(Debug, Deserialize)]
struct OverpassResponse {
    #[serde(default)]
    elements: Vec<OverpassElement>,
}

#[derive(Debug, Deserialize)]
struct OverpassCenter {
    lat: f64,
    lon: f64,
}

#[derive(Debug, Deserialize)]
struct OverpassElement {
    #[serde(rename = "type")]
    element_type: String,
    id: u64,
    lat: Option<f64>,
    lon: Option<f64>,
    center: Option<OverpassCenter>,
    #[serde(default)]
    tags: HashMap<String, String>,
}

pub fn fetch_nearby_stores(client: &Client, pin: &LocationPin) -> Result<Vec<Store>> {
    let query = build_bbox_query(pin);

    let mut errors = Vec::new();
    match query_single_endpoint(client, PRIMARY_OVERPASS_ENDPOINT, &query, pin) {
        Ok(stores) => return Ok(stores),
        Err(err) => errors.push(err),
    }

    let fallback_results: Vec<std::result::Result<Vec<Store>, String>> = thread::scope(|scope| {
        let query_ref = query.as_str();
        let mut handles = Vec::with_capacity(FALLBACK_OVERPASS_ENDPOINTS.len());
        for &endpoint in &FALLBACK_OVERPASS_ENDPOINTS {
            handles
                .push(scope.spawn(move || query_single_endpoint(client, endpoint, query_ref, pin)));
        }
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("overpass worker thread failed".to_owned()))
            })
            .collect()
    });

    for outcome in fallback_results {
        match outcome {
            Ok(stores) => return Ok(stores),
            Err(err) => errors.push(err),
        }
    }

    Err(ZemealError::Provider {
        provider: "osm-overpass".to_owned(),
        message: errors.join(" | "),
    })
}

fn build_bbox_query(pin: &LocationPin) -> String {
    let delta_lat = pin.radius_km / KM_PER_LAT_DEGREE;
    let cos_lat = pin.coords.lat.to_radians().cos().abs().max(0.1);
    let delta_lon = pin.radius_km / (KM_PER_LAT_DEGREE * cos_lat);

    let south = (pin.coords.lat - delta_lat).clamp(-89.9, 89.9);
    let north = (pin.coords.lat + delta_lat).clamp(-89.9, 89.9);
    let west = (pin.coords.lon - delta_lon).clamp(-179.9, 179.9);
    let east = (pin.coords.lon + delta_lon).clamp(-179.9, 179.9);

    format!(
        "[out:json][timeout:6];(node[\"shop\"=\"supermarket\"]({south:.5},{west:.5},{north:.5},{east:.5});way[\"shop\"=\"supermarket\"]({south:.5},{west:.5},{north:.5},{east:.5});node[\"shop\"=\"convenience\"]({south:.5},{west:.5},{north:.5},{east:.5}););out center 250;"
    )
}

fn query_single_endpoint(
    client: &Client,
    endpoint: &str,
    query: &str,
    pin: &LocationPin,
) -> std::result::Result<Vec<Store>, String> {
    let resp = client
        .post(endpoint)
        .timeout(Duration::from_secs(OVERPASS_REQUEST_TIMEOUT_SECS))
        .form(&[("data", query)])
        .send()
        .map_err(|err| format!("{endpoint}: {err}"))?;
    let ok_resp = resp
        .error_for_status()
        .map_err(|err| format!("{endpoint}: {err}"))?;
    let parsed = ok_resp
        .json::<OverpassResponse>()
        .map_err(|err| format!("{endpoint}: {err}"))?;
    Ok(map_elements(parsed.elements, pin))
}

fn map_elements(elements: Vec<OverpassElement>, pin: &LocationPin) -> Vec<Store> {
    let mut stores = Vec::new();
    for element in elements {
        let Some((lat, lon)) = extract_coords(&element) else {
            continue;
        };
        let Ok(coords) = Coordinates::new(lat, lon) else {
            continue;
        };
        let distance_km = round_distance_km(haversine_distance_km(pin.coords, coords));
        if distance_km > pin.radius_km {
            continue;
        }

        let brand = element
            .tags
            .get("brand")
            .map(|val| sanitize_text(val))
            .filter(|val| !val.is_empty());
        let name = element
            .tags
            .get("name")
            .map(|val| sanitize_text(val))
            .filter(|val| !val.is_empty())
            .or_else(|| brand.clone())
            .unwrap_or_else(|| {
                let shop_kind = element.tags.get("shop").map_or("shop", String::as_str);
                format!("OSM {shop_kind} #{}", element.id)
            });

        let address = format_osm_address(&element.tags, coords);
        let format_tag = element.tags.get("shop").cloned();
        let store_id = format!("osm:{}:{}", element.element_type, element.id);

        stores.push(Store {
            id: store_id,
            name,
            brand,
            address,
            coords: Some(coords),
            distance_km,
            source: StoreSource::OsmOverpass,
            external_id: element.id.to_string(),
            osm_type: Some(element.element_type.to_uppercase()),
            osm_id: Some(element.id),
            format_tag,
            capability: CatalogCapability::DiscoveryOnly,
        });
    }

    stores
}

fn extract_coords(element: &OverpassElement) -> Option<(f64, f64)> {
    if let (Some(lat), Some(lon)) = (element.lat, element.lon) {
        return Some((lat, lon));
    }
    element
        .center
        .as_ref()
        .map(|center| (center.lat, center.lon))
}

fn format_osm_address(tags: &HashMap<String, String>, coords: Coordinates) -> String {
    let street = tags
        .get("addr:street")
        .map(|val| sanitize_text(val))
        .filter(|val| !val.is_empty());
    let house = tags
        .get("addr:housenumber")
        .map(|val| sanitize_text(val))
        .filter(|val| !val.is_empty());

    match (street, house) {
        (Some(street_name), Some(house_number)) => format!("{street_name}, {house_number}"),
        (Some(street_name), None) => street_name,
        _ => format!("{:.5}, {:.5}", coords.lat, coords.lon),
    }
}

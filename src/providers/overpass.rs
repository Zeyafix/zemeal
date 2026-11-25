use std::collections::HashMap;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;

use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin, haversine_distance_km, round_distance_km};
use crate::model::{CatalogCapability, Store, StoreSource, sanitize_text};

const OVERPASS_ENDPOINTS: [&str; 3] = [
    "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
    "https://overpass-api.de/api/interpreter",
    "https://overpass.private.coffee/api/interpreter",
];
const OVERPASS_REQUEST_TIMEOUT_SECS: u64 = 12;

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
    let radius_m = format!("{:.0}", pin.radius_km * 1000.0);
    let query = format!(
        "[out:json][timeout:10];(node[\"shop\"~\"supermarket|convenience|greengrocer|bakery|butcher|dairy\"](around:{radius_m},{lat},{lon});way[\"shop\"~\"supermarket|convenience|greengrocer|bakery|butcher|dairy\"](around:{radius_m},{lat},{lon}););out center 250;",
        lat = pin.coords.lat,
        lon = pin.coords.lon
    );

    let mut last_error = String::from("no endpoints attempted");
    for endpoint in OVERPASS_ENDPOINTS {
        let attempt = client
            .post(endpoint)
            .timeout(Duration::from_secs(OVERPASS_REQUEST_TIMEOUT_SECS))
            .form(&[("data", query.as_str())])
            .send();

        match attempt {
            Ok(resp) => match resp.error_for_status() {
                Ok(ok_resp) => match ok_resp.json::<OverpassResponse>() {
                    Ok(parsed) => return Ok(map_elements(parsed.elements, pin)),
                    Err(err) => {
                        last_error = format!("{endpoint}: {err}");
                    }
                },
                Err(err) => {
                    last_error = format!("{endpoint}: {err}");
                }
            },
            Err(err) => {
                last_error = format!("{endpoint}: {err}");
            }
        }
    }

    Err(ZemealError::Provider {
        provider: "osm-overpass".to_owned(),
        message: last_error,
    })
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

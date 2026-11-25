use std::collections::HashMap;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;

use crate::error::Result;
use crate::geo::{Coordinates, LocationPin, haversine_distance_km, round_distance_km};
use crate::model::{
    ProductCategory, ProductOffer, Store, f64_rubles_to_kopecks, sanitize_https_url, sanitize_text,
};

const OPEN_PRICES_BASE: &str = "https://prices.openfoodfacts.org/api/v1";
const MAX_LOCATIONS_TO_QUERY: usize = 10;
const OPEN_PRICES_TIMEOUT_SECS: u64 = 3;

#[derive(Debug, Deserialize)]
struct LocationsPage {
    #[serde(default)]
    items: Vec<OpenPricesLocation>,
}

#[derive(Debug, Deserialize)]
struct OpenPricesLocation {
    id: u64,
    osm_id: Option<u64>,
    osm_name: Option<String>,
    osm_display_name: Option<String>,
    osm_lat: Option<f64>,
    osm_lon: Option<f64>,
    #[serde(default)]
    price_count: u64,
}

#[derive(Debug, Deserialize)]
struct PricesPage {
    #[serde(default)]
    items: Vec<OpenPriceItem>,
}

#[derive(Debug, Deserialize)]
struct OpenPriceItem {
    id: u64,
    product_code: Option<String>,
    product_name: Option<String>,
    product: Option<OpenPriceProduct>,
    price: Option<f64>,
    price_without_discount: Option<f64>,
    currency: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenPriceProduct {
    product_name: Option<String>,
    image_url: Option<String>,
}

pub fn search_nearby_prices(
    client: &Client,
    pin: &LocationPin,
    stores: &[Store],
    query: &str,
) -> Result<Vec<ProductOffer>> {
    let osm_index: HashMap<u64, &Store> = stores
        .iter()
        .filter_map(|store| store.osm_id.map(|id| (id, store)))
        .collect();

    let url = format!("{OPEN_PRICES_BASE}/locations");
    let response = client
        .get(url)
        .timeout(Duration::from_secs(OPEN_PRICES_TIMEOUT_SECS))
        .query(&[("osm_address_country_code", "RU"), ("size", "100")])
        .send()?
        .error_for_status()?;
    let page: LocationsPage = response.json()?;

    let mut matched_locations = Vec::new();
    for loc in page.items {
        if loc.price_count == 0 {
            continue;
        }
        let distance_km = match (loc.osm_lat, loc.osm_lon) {
            (Some(lat), Some(lon)) => match Coordinates::new(lat, lon) {
                Ok(coords) => round_distance_km(haversine_distance_km(pin.coords, coords)),
                Err(_) => continue,
            },
            _ => continue,
        };
        if distance_km <= pin.radius_km {
            matched_locations.push((loc, distance_km));
            if matched_locations.len() >= MAX_LOCATIONS_TO_QUERY {
                break;
            }
        }
    }

    let needle = query.trim().to_lowercase();
    let mut offers = Vec::new();

    for (loc, distance_km) in matched_locations {
        let linked_store = loc.osm_id.and_then(|id| osm_index.get(&id).copied());
        let loc_offers = fetch_location_prices(client, &loc, linked_store, distance_km, &needle)?;
        offers.extend(loc_offers);
    }

    Ok(offers)
}

fn fetch_location_prices(
    client: &Client,
    loc: &OpenPricesLocation,
    linked_store: Option<&Store>,
    distance_km: f64,
    needle: &str,
) -> Result<Vec<ProductOffer>> {
    let prices_url = format!("{OPEN_PRICES_BASE}/prices");
    let loc_id_str = loc.id.to_string();
    let prices_resp = client
        .get(prices_url)
        .timeout(Duration::from_secs(OPEN_PRICES_TIMEOUT_SECS))
        .query(&[("location_id", loc_id_str.as_str()), ("size", "50")])
        .send()?
        .error_for_status()?;
    let prices_page: PricesPage = prices_resp.json()?;

    let store_id = linked_store.map_or_else(
        || format!("open-prices-loc:{}", loc.id),
        |store| store.id.clone(),
    );
    let store_name = linked_store.map_or_else(
        || {
            loc.osm_name
                .as_deref()
                .map(sanitize_text)
                .filter(|val| !val.is_empty())
                .unwrap_or_else(|| format!("Open Prices #{}", loc.id))
        },
        |store| store.name.clone(),
    );
    let store_address = linked_store.map_or_else(
        || {
            loc.osm_display_name
                .as_deref()
                .map(sanitize_text)
                .unwrap_or_default()
        },
        |store| store.address.clone(),
    );

    let mut offers = Vec::new();
    for item in prices_page.items {
        if let Some(currency) = item.currency.as_deref()
            && !currency.eq_ignore_ascii_case("RUB")
        {
            continue;
        }
        let Some(price_val) = item.price else {
            continue;
        };
        let Ok(price_kopecks) = f64_rubles_to_kopecks(price_val) else {
            continue;
        };
        let resolved_name = item
            .product_name
            .as_deref()
            .or_else(|| {
                item.product
                    .as_ref()
                    .and_then(|prod| prod.product_name.as_deref())
            })
            .or(item.product_code.as_deref())
            .map(sanitize_text)
            .unwrap_or_default();
        if resolved_name.is_empty() {
            continue;
        }
        if !needle.is_empty() && !resolved_name.to_lowercase().contains(needle) {
            continue;
        }
        let regular_price_kopecks = item
            .price_without_discount
            .and_then(|val| f64_rubles_to_kopecks(val).ok());
        let image_url = item
            .product
            .as_ref()
            .and_then(|prod| prod.image_url.as_deref())
            .and_then(sanitize_https_url);

        let category = ProductCategory::classify_name(&resolved_name);
        offers.push(ProductOffer {
            offer_id: String::new(),
            store_id: store_id.clone(),
            store_name: store_name.clone(),
            store_address: store_address.clone(),
            store_distance_km: distance_km,
            product_id: format!("op:{}", item.id),
            name: resolved_name,
            unit: None,
            barcode: item.product_code,
            price_kopecks,
            regular_price_kopecks,
            discount_percent: None,
            stock: None,
            url: None,
            image_url,
            category: Some(category),
            is_weight: false,
            source: "open-prices".to_owned(),
        });
    }

    Ok(offers)
}

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin, haversine_distance_km, round_distance_km};
use crate::model::{
    CatalogCapability, LocalFeed, LocalFeedOffer, LocalFeedStore, ManualPrice, ProductCategory,
    ProductOffer, Store, StoreSource, f64_rubles_to_kopecks, sanitize_https_url, sanitize_text,
};

#[derive(Debug, Deserialize)]
struct RawFeedFile {
    id: String,
    name: String,
    #[serde(default)]
    stores: Vec<LocalFeedStore>,
    #[serde(default)]
    offers: Vec<LocalFeedOffer>,
}

pub fn load_feed_from_path(path: &Path) -> Result<LocalFeed> {
    let raw_text = fs::read_to_string(path)?;
    let parsed: RawFeedFile = serde_json::from_str(&raw_text)?;
    let id = sanitize_text(&parsed.id);
    let name = sanitize_text(&parsed.name);
    if id.is_empty() || name.is_empty() {
        return Err(ZemealError::InvalidInput(
            "feed `id` and `name` must not be empty".to_owned(),
        ));
    }

    for store in &parsed.stores {
        let _coords = Coordinates::new(store.lat, store.lon)?;
        if sanitize_text(&store.id).is_empty() || sanitize_text(&store.name).is_empty() {
            return Err(ZemealError::InvalidInput(
                "feed store `id` and `name` must not be empty".to_owned(),
            ));
        }
    }

    for offer in &parsed.offers {
        let _price = f64_rubles_to_kopecks(offer.price_rub)?;
        if let Some(regular) = offer.regular_price_rub {
            let _regular_price = f64_rubles_to_kopecks(regular)?;
        }
        if offer.store_id.is_none() && offer.match_brand.is_none() {
            return Err(ZemealError::InvalidInput(
                "each feed offer must set `store_id` or `match_brand`".to_owned(),
            ));
        }
    }

    Ok(LocalFeed {
        id,
        name,
        source_path: path.display().to_string(),
        stores: parsed.stores,
        offers: parsed.offers,
    })
}

#[must_use]
pub fn stores_from_feeds(feeds: &[LocalFeed], pin: &LocationPin) -> Vec<Store> {
    let mut stores = Vec::new();
    for feed in feeds {
        for raw_store in &feed.stores {
            let Ok(coords) = Coordinates::new(raw_store.lat, raw_store.lon) else {
                continue;
            };
            let distance_km = round_distance_km(haversine_distance_km(pin.coords, coords));
            if distance_km > pin.radius_km {
                continue;
            }
            stores.push(Store {
                id: sanitize_text(&raw_store.id),
                name: sanitize_text(&raw_store.name),
                brand: raw_store
                    .brand
                    .as_deref()
                    .map(sanitize_text)
                    .filter(|val| !val.is_empty()),
                address: sanitize_text(&raw_store.address),
                coords: Some(coords),
                distance_km,
                source: StoreSource::LocalFeed,
                external_id: sanitize_text(&raw_store.id),
                osm_type: None,
                osm_id: None,
                format_tag: Some("local-feed".to_owned()),
                capability: CatalogCapability::LocalCatalog,
            });
        }
    }
    stores
}

#[must_use]
pub fn store_has_local_catalog(
    store: &Store,
    feeds: &[LocalFeed],
    manual_prices: &[ManualPrice],
) -> bool {
    if manual_prices.iter().any(|entry| entry.store_id == store.id) {
        return true;
    }
    feeds.iter().any(|feed| {
        feed.offers.iter().any(|offer| {
            offer.store_id.as_deref() == Some(store.id.as_str())
                || offer
                    .match_brand
                    .as_deref()
                    .is_some_and(|brand| store_matches_brand(store, brand))
        })
    })
}

#[must_use]
pub fn search_feeds_and_manual(
    stores: &[Store],
    feeds: &[LocalFeed],
    manual_prices: &[ManualPrice],
    query: &str,
) -> Vec<ProductOffer> {
    let needle = query.trim().to_lowercase();
    let mut offers = Vec::new();

    for feed in feeds {
        for raw_offer in &feed.offers {
            let name = sanitize_text(&raw_offer.name);
            if !matches_query(&name, raw_offer.barcode.as_deref(), &needle) {
                continue;
            }
            let Ok(price_kopecks) = f64_rubles_to_kopecks(raw_offer.price_rub) else {
                continue;
            };
            let regular_price_kopecks = raw_offer
                .regular_price_rub
                .and_then(|val| f64_rubles_to_kopecks(val).ok());

            let target_store = resolve_target_store(stores, raw_offer);
            let Some(store) = target_store else {
                continue;
            };

            let discount_percent = regular_price_kopecks.and_then(|regular| {
                if regular > price_kopecks {
                    let saved = regular.saturating_sub(price_kopecks).saturating_mul(100);
                    u32::try_from(saved / regular).ok()
                } else {
                    None
                }
            });

            let category = raw_offer
                .category
                .unwrap_or_else(|| ProductCategory::classify_name(&name));
            offers.push(ProductOffer {
                offer_id: String::new(),
                store_id: store.id.clone(),
                store_name: store.name.clone(),
                store_address: store.address.clone(),
                store_distance_km: store.distance_km,
                product_id: sanitize_text(&raw_offer.product_id),
                name,
                unit: raw_offer
                    .unit
                    .as_deref()
                    .map(sanitize_text)
                    .filter(|val| !val.is_empty()),
                barcode: raw_offer.barcode.clone(),
                price_kopecks,
                regular_price_kopecks,
                discount_percent,
                stock: None,
                url: None,
                image_url: raw_offer.image_url.as_deref().and_then(sanitize_https_url),
                category: Some(category),
                is_weight: raw_offer.is_weight,
                source: format!("feed:{}", feed.id),
            });
        }
    }

    for entry in manual_prices {
        if !matches_query(&entry.product_name, entry.barcode.as_deref(), &needle) {
            continue;
        }
        let Some(store) = stores.iter().find(|store| store.id == entry.store_id) else {
            continue;
        };
        let category = ProductCategory::classify_name(&entry.product_name);
        offers.push(ProductOffer {
            offer_id: String::new(),
            store_id: store.id.clone(),
            store_name: store.name.clone(),
            store_address: store.address.clone(),
            store_distance_km: store.distance_km,
            product_id: entry.id.clone(),
            name: entry.product_name.clone(),
            unit: entry.unit.clone(),
            barcode: entry.barcode.clone(),
            price_kopecks: entry.price_kopecks,
            regular_price_kopecks: None,
            discount_percent: None,
            stock: None,
            url: None,
            image_url: None,
            category: Some(category),
            is_weight: false,
            source: "manual-price".to_owned(),
        });
    }

    offers
}

fn resolve_target_store<'a>(stores: &'a [Store], offer: &LocalFeedOffer) -> Option<&'a Store> {
    if let Some(store_id) = offer.store_id.as_deref() {
        return stores.iter().find(|store| store.id == store_id);
    }
    let brand = offer.match_brand.as_deref()?;
    stores
        .iter()
        .filter(|store| store_matches_brand(store, brand))
        .min_by(|left, right| left.distance_km.total_cmp(&right.distance_km))
}

fn store_matches_brand(store: &Store, expected_brand: &str) -> bool {
    let expected = expected_brand.trim().to_lowercase();
    if expected.is_empty() {
        return false;
    }
    store
        .brand
        .as_deref()
        .is_some_and(|brand| brand.to_lowercase().contains(&expected))
        || store.name.to_lowercase().contains(&expected)
}

fn matches_query(name: &str, barcode: Option<&str>, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    name.to_lowercase().contains(needle)
        || barcode.is_some_and(|code| code.to_lowercase().contains(needle))
}

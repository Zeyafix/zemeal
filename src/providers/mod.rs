pub mod lenta_mcp;
pub mod local_feed;
pub mod nominatim;
pub mod open_prices;
pub mod overpass;

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use reqwest::blocking::Client;

use crate::error::Result;
use crate::geo::LocationPin;
use crate::model::{
    CatalogCapability, LocalFeed, ManualPrice, ProductOffer, ProviderReport, Store,
    StoreComparisonRow, StoreSource,
};

const USER_AGENT: &str = "zemeal-prototype/0.1 (https://github.com/Zeyafix/zemeal)";
const HTTP_TIMEOUT_SECS: u64 = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferSort {
    Price,
    Distance,
    Store,
}

#[derive(Debug, Clone, Copy)]
pub struct OfferQuery<'a> {
    pub text: &'a str,
    pub store_filter: Option<&'a str>,
    pub sort: OfferSort,
}

pub fn build_http_client() -> Result<Client> {
    let client = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .build()?;
    Ok(client)
}

#[must_use]
pub fn discover_nearby_stores(
    client: &Client,
    pin: &LocationPin,
    feeds: &[LocalFeed],
    manual_prices: &[ManualPrice],
    cached_stores: &[Store],
) -> (Vec<Store>, Vec<ProviderReport>) {
    let mut stores = Vec::new();
    let mut reports = Vec::new();
    let mut seen_ids = HashSet::new();

    match lenta_mcp::resolve_nearby_stores(client, pin) {
        Ok(found) => {
            let count = found.len();
            for store in found {
                if seen_ids.insert(store.id.clone()) {
                    stores.push(store);
                }
            }
            reports.push(ProviderReport {
                provider: "lenta-mcp".to_owned(),
                stores_found: count,
                offers_found: 0,
                warning: None,
            });
        }
        Err(err) => {
            let kept = retain_cached_by_source(
                cached_stores,
                StoreSource::LentaMcp,
                pin,
                feeds,
                manual_prices,
                &mut seen_ids,
                &mut stores,
            );
            reports.push(ProviderReport {
                provider: "lenta-mcp".to_owned(),
                stores_found: kept,
                offers_found: 0,
                warning: Some(format!("{err} (retained {kept} cached)")),
            });
        }
    }

    match overpass::fetch_nearby_stores(client, pin) {
        Ok(found) => {
            let count = found.len();
            for mut store in found {
                if local_feed::store_has_local_catalog(&store, feeds, manual_prices) {
                    store.capability = CatalogCapability::LocalCatalog;
                }
                if seen_ids.insert(store.id.clone()) {
                    stores.push(store);
                }
            }
            reports.push(ProviderReport {
                provider: "osm-overpass".to_owned(),
                stores_found: count,
                offers_found: 0,
                warning: None,
            });
        }
        Err(err) => {
            let kept = retain_cached_by_source(
                cached_stores,
                StoreSource::OsmOverpass,
                pin,
                feeds,
                manual_prices,
                &mut seen_ids,
                &mut stores,
            );
            reports.push(ProviderReport {
                provider: "osm-overpass".to_owned(),
                stores_found: kept,
                offers_found: 0,
                warning: Some(format!("{err} (retained {kept} cached)")),
            });
        }
    }

    let feed_stores = local_feed::stores_from_feeds(feeds, pin);
    let feed_count = feed_stores.len();
    for store in feed_stores {
        if seen_ids.insert(store.id.clone()) {
            stores.push(store);
        }
    }
    if feed_count > 0 {
        reports.push(ProviderReport {
            provider: "local-feed".to_owned(),
            stores_found: feed_count,
            offers_found: 0,
            warning: None,
        });
    }

    stores.sort_by(|left, right| {
        left.distance_km
            .total_cmp(&right.distance_km)
            .then_with(|| left.name.cmp(&right.name))
    });

    (stores, reports)
}

fn retain_cached_by_source(
    cached_stores: &[Store],
    source: StoreSource,
    pin: &LocationPin,
    feeds: &[LocalFeed],
    manual_prices: &[ManualPrice],
    seen_ids: &mut HashSet<String>,
    out: &mut Vec<Store>,
) -> usize {
    let mut kept = 0usize;
    for store in cached_stores {
        if store.source != source || store.distance_km > pin.radius_km {
            continue;
        }
        let mut cloned = store.clone();
        if source == StoreSource::OsmOverpass {
            cloned.capability =
                if local_feed::store_has_local_catalog(&cloned, feeds, manual_prices) {
                    CatalogCapability::LocalCatalog
                } else {
                    CatalogCapability::DiscoveryOnly
                };
        }
        if seen_ids.insert(cloned.id.clone()) {
            out.push(cloned);
            kept += 1;
        }
    }
    kept
}

#[must_use]
pub fn aggregate_offers(
    client: &Client,
    pin: &LocationPin,
    stores: &[Store],
    feeds: &[LocalFeed],
    manual_prices: &[ManualPrice],
    query: OfferQuery<'_>,
) -> (Vec<ProductOffer>, Vec<ProviderReport>) {
    let scoped_stores: Vec<Store> = stores
        .iter()
        .filter(|store| query.store_filter.is_none_or(|target| store.id == target))
        .cloned()
        .collect();

    let mut offers = Vec::new();
    let mut reports = Vec::new();

    let mut lenta_offers_count = 0usize;
    let mut lenta_stores_count = 0usize;
    let mut lenta_warnings = Vec::new();
    for store in scoped_stores
        .iter()
        .filter(|store| store.source == StoreSource::LentaMcp)
    {
        lenta_stores_count += 1;
        match lenta_mcp::search_store_products(client, store, query.text) {
            Ok(found) => {
                lenta_offers_count += found.len();
                offers.extend(found);
            }
            Err(err) => {
                lenta_warnings.push(format!("{}: {err}", store.id));
            }
        }
    }
    reports.push(ProviderReport {
        provider: "lenta-mcp".to_owned(),
        stores_found: lenta_stores_count,
        offers_found: lenta_offers_count,
        warning: if lenta_warnings.is_empty() {
            None
        } else {
            Some(lenta_warnings.join("; "))
        },
    });

    let has_osm_scope = scoped_stores
        .iter()
        .any(|store| store.source == StoreSource::OsmOverpass);
    if has_osm_scope || query.store_filter.is_none() {
        match open_prices::search_nearby_prices(client, pin, &scoped_stores, query.text) {
            Ok(found) => {
                let count = found.len();
                offers.extend(found);
                reports.push(ProviderReport {
                    provider: "open-prices".to_owned(),
                    stores_found: scoped_stores
                        .iter()
                        .filter(|store| store.source == StoreSource::OsmOverpass)
                        .count(),
                    offers_found: count,
                    warning: None,
                });
            }
            Err(err) => {
                reports.push(ProviderReport {
                    provider: "open-prices".to_owned(),
                    stores_found: 0,
                    offers_found: 0,
                    warning: Some(err.to_string()),
                });
            }
        }
    }

    let local_offers =
        local_feed::search_feeds_and_manual(&scoped_stores, feeds, manual_prices, query.text);
    let local_count = local_offers.len();
    offers.extend(local_offers);
    reports.push(ProviderReport {
        provider: "local-catalog".to_owned(),
        stores_found: scoped_stores.len(),
        offers_found: local_count,
        warning: None,
    });

    finalize_offers(&mut offers, query.sort);
    (offers, reports)
}

pub fn finalize_offers(offers: &mut [ProductOffer], sort: OfferSort) {
    match sort {
        OfferSort::Price => offers.sort_by(|left, right| {
            left.price_kopecks
                .cmp(&right.price_kopecks)
                .then_with(|| left.store_distance_km.total_cmp(&right.store_distance_km))
                .then_with(|| left.name.cmp(&right.name))
        }),
        OfferSort::Distance => offers.sort_by(|left, right| {
            left.store_distance_km
                .total_cmp(&right.store_distance_km)
                .then_with(|| left.price_kopecks.cmp(&right.price_kopecks))
                .then_with(|| left.name.cmp(&right.name))
        }),
        OfferSort::Store => offers.sort_by(|left, right| {
            left.store_name
                .cmp(&right.store_name)
                .then_with(|| left.price_kopecks.cmp(&right.price_kopecks))
                .then_with(|| left.name.cmp(&right.name))
        }),
    }

    for (idx, offer) in offers.iter_mut().enumerate() {
        offer.offer_id = format!("o{}", idx + 1);
    }
}

#[must_use]
pub fn compare_offers_by_store(offers: &[ProductOffer]) -> Vec<StoreComparisonRow> {
    let mut by_store: BTreeMap<&str, Vec<&ProductOffer>> = BTreeMap::new();
    for offer in offers {
        by_store
            .entry(offer.store_id.as_str())
            .or_default()
            .push(offer);
    }

    let mut rows = Vec::with_capacity(by_store.len());
    for (_store_id, mut group) in by_store {
        group.sort_by(|left, right| {
            left.price_kopecks
                .cmp(&right.price_kopecks)
                .then_with(|| left.name.cmp(&right.name))
        });
        if let Some(best) = group.first() {
            rows.push(StoreComparisonRow {
                store_id: best.store_id.clone(),
                store_name: best.store_name.clone(),
                store_address: best.store_address.clone(),
                store_distance_km: best.store_distance_km,
                matching_offers: group.len(),
                cheapest_offer_id: best.offer_id.clone(),
                cheapest_product_name: best.name.clone(),
                cheapest_price_kopecks: best.price_kopecks,
                source: best.source.clone(),
            });
        }
    }

    rows.sort_by(|left, right| {
        left.cheapest_price_kopecks
            .cmp(&right.cheapest_price_kopecks)
            .then_with(|| left.store_distance_km.total_cmp(&right.store_distance_km))
    });

    rows
}

pub mod lenta_mcp;
pub mod local_feed;
pub mod nominatim;
pub mod open_prices;
pub mod overpass;

use std::collections::{BTreeMap, HashSet};
use std::hash::BuildHasher;
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;

use crate::error::{Result, ZemealError};
use crate::geo::LocationPin;
use crate::model::{
    BROAD_BROWSE_QUERIES, CatalogCapability, LocalFeed, ManualPrice, ProductCategory, ProductOffer,
    ProviderReport, Store, StoreComparisonRow, StoreSource, offer_name_matches_query,
};
use crate::state::AppState;

const USER_AGENT: &str = "zemeal-prototype/0.1 (https://github.com/Zeyafix/zemeal)";
const HTTP_TIMEOUT_SECS: u64 = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferSort {
    Price,
    PriceDesc,
    Distance,
    Store,
}

#[derive(Debug, Clone, Copy)]
pub struct OfferQuery<'a> {
    pub text: &'a str,
    pub store_filter: Option<&'a str>,
    pub category_filter: Option<ProductCategory>,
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

    let query_overpass = !feeds.is_empty() || !manual_prices.is_empty();
    let (lenta_res, overpass_res) = run_remote_store_discovery(client, pin, query_overpass);
    {
        let mut target = MergeTarget {
            pin,
            feeds,
            manual_prices,
            cached_stores,
            seen_ids: &mut seen_ids,
            stores: &mut stores,
            reports: &mut reports,
        };
        merge_provider_stores(lenta_res, StoreSource::LentaMcp, "lenta-mcp", &mut target);
        if let Some(overpass_outcome) = overpass_res {
            merge_provider_stores(
                overpass_outcome,
                StoreSource::OsmOverpass,
                "osm-overpass",
                &mut target,
            );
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

    stores.retain(Store::has_catalog);
    stores.sort_by(|left, right| {
        left.distance_km
            .total_cmp(&right.distance_km)
            .then_with(|| left.name.cmp(&right.name))
    });

    (stores, reports)
}

fn run_remote_store_discovery(
    client: &Client,
    pin: &LocationPin,
    query_overpass: bool,
) -> (Result<Vec<Store>>, Option<Result<Vec<Store>>>) {
    thread::scope(|scope| {
        let lenta_handle = scope.spawn(|| lenta_mcp::resolve_nearby_stores(client, pin));
        let overpass_handle =
            query_overpass.then(|| scope.spawn(|| overpass::fetch_nearby_stores(client, pin)));
        let lenta_out = lenta_handle.join().unwrap_or_else(|_| {
            Err(ZemealError::Provider {
                provider: "lenta-mcp".to_owned(),
                message: "worker thread failed".to_owned(),
            })
        });
        let overpass_out = overpass_handle.map(|handle| {
            handle.join().unwrap_or_else(|_| {
                Err(ZemealError::Provider {
                    provider: "osm-overpass".to_owned(),
                    message: "worker thread failed".to_owned(),
                })
            })
        });
        (lenta_out, overpass_out)
    })
}

struct MergeTarget<'a> {
    pin: &'a LocationPin,
    feeds: &'a [LocalFeed],
    manual_prices: &'a [ManualPrice],
    cached_stores: &'a [Store],
    seen_ids: &'a mut HashSet<String>,
    stores: &'a mut Vec<Store>,
    reports: &'a mut Vec<ProviderReport>,
}

fn merge_provider_stores(
    outcome: Result<Vec<Store>>,
    source: StoreSource,
    provider_name: &str,
    target: &mut MergeTarget<'_>,
) {
    match outcome {
        Ok(found) => {
            let count = found.len();
            for mut store in found {
                if source == StoreSource::OsmOverpass
                    && local_feed::store_has_local_catalog(
                        &store,
                        target.feeds,
                        target.manual_prices,
                    )
                {
                    store.capability = CatalogCapability::LocalCatalog;
                }
                if target.seen_ids.insert(store.id.clone()) {
                    target.stores.push(store);
                }
            }
            target.reports.push(ProviderReport {
                provider: provider_name.to_owned(),
                stores_found: count,
                offers_found: 0,
                warning: None,
            });
        }
        Err(err) => {
            let kept = retain_cached_by_source(source, target);
            target.reports.push(ProviderReport {
                provider: provider_name.to_owned(),
                stores_found: kept,
                offers_found: 0,
                warning: Some(format!("{err} (retained {kept} cached)")),
            });
        }
    }
}

fn retain_cached_by_source(source: StoreSource, target: &mut MergeTarget<'_>) -> usize {
    let mut kept = 0usize;
    for store in target.cached_stores {
        if store.source != source || store.distance_km > target.pin.radius_km {
            continue;
        }
        let mut cloned = store.clone();
        if source == StoreSource::OsmOverpass {
            cloned.capability =
                if local_feed::store_has_local_catalog(&cloned, target.feeds, target.manual_prices)
                {
                    CatalogCapability::LocalCatalog
                } else {
                    CatalogCapability::DiscoveryOnly
                };
        }
        if target.seen_ids.insert(cloned.id.clone()) {
            target.stores.push(cloned);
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
        .filter(|store| {
            store.has_catalog() && query.store_filter.is_none_or(|target| store.id == target)
        })
        .cloned()
        .collect();

    let trimmed_text = query.text.trim();
    let lenta_stores: Vec<&Store> = scoped_stores
        .iter()
        .filter(|store| store.source == StoreSource::LentaMcp)
        .collect();
    let has_osm_scope = scoped_stores
        .iter()
        .any(|store| store.source == StoreSource::OsmOverpass);
    let query_open_prices = has_osm_scope || query.store_filter.is_none();

    let (lenta_outcomes, open_prices_outcome) = run_remote_offer_search(
        client,
        pin,
        &scoped_stores,
        &lenta_stores,
        trimmed_text,
        query.category_filter,
        query_open_prices,
    );

    let mut offers = Vec::new();
    let mut reports = Vec::new();
    collect_lenta_outcomes(
        lenta_stores.len(),
        lenta_outcomes,
        &mut offers,
        &mut reports,
    );

    if let Some(op_result) = open_prices_outcome {
        let osm_count = scoped_stores
            .iter()
            .filter(|store| store.source == StoreSource::OsmOverpass)
            .count();
        collect_open_prices_outcome(osm_count, op_result, &mut offers, &mut reports);
    }

    let local_offers =
        local_feed::search_feeds_and_manual(&scoped_stores, feeds, manual_prices, trimmed_text);
    let local_count = local_offers.len();
    offers.extend(local_offers);
    reports.push(ProviderReport {
        provider: "local-catalog".to_owned(),
        stores_found: scoped_stores.len(),
        offers_found: local_count,
        warning: None,
    });

    filter_offers_by_query(&mut offers, trimmed_text, query.category_filter);

    let mut seen_offer_keys = HashSet::with_capacity(offers.len());
    offers
        .retain(|offer| seen_offer_keys.insert((offer.store_id.clone(), offer.product_id.clone())));

    finalize_offers(&mut offers, query.sort);
    (offers, reports)
}

pub fn filter_offers_by_query(
    offers: &mut Vec<ProductOffer>,
    query_text: &str,
    category_filter: Option<ProductCategory>,
) {
    let trimmed = query_text.trim();
    if !trimmed.is_empty() {
        offers.retain(|offer| offer_name_matches_query(&offer.name, trimmed));
    }
    if let Some(target_cat) = category_filter {
        offers.retain(|offer| offer.effective_category() == target_cat);
    }
}

type LentaSearchOutcome<'a> = (&'a str, Result<Vec<ProductOffer>>);

fn run_remote_offer_search<'a>(
    client: &Client,
    pin: &LocationPin,
    scoped_stores: &[Store],
    lenta_stores: &[&'a Store],
    query_text: &str,
    category_filter: Option<ProductCategory>,
    query_open_prices: bool,
) -> (
    Vec<LentaSearchOutcome<'a>>,
    Option<Result<Vec<ProductOffer>>>,
) {
    let single_store = lenta_stores.len() <= 1;
    let search_pages = if single_store { 5 } else { 3 };
    let browse_pages = if single_store || category_filter.is_some() {
        2
    } else {
        1
    };
    let seed_queries =
        category_filter.map_or(BROAD_BROWSE_QUERIES, ProductCategory::browse_queries);

    thread::scope(|scope| {
        let mut lenta_handles = Vec::with_capacity(lenta_stores.len());
        for &store in lenta_stores {
            lenta_handles.push(scope.spawn(move || {
                let res = if query_text.is_empty() {
                    lenta_mcp::browse_store_products(client, store, seed_queries, browse_pages)
                } else {
                    lenta_mcp::search_store_products(client, store, query_text, search_pages)
                };
                (store.id.as_str(), res)
            }));
        }
        let op_handle = query_open_prices.then(|| {
            scope
                .spawn(|| open_prices::search_nearby_prices(client, pin, scoped_stores, query_text))
        });

        let lenta_results: Vec<_> = lenta_handles
            .into_iter()
            .map(|handle| {
                handle.join().unwrap_or_else(|_| {
                    (
                        "lenta",
                        Err(ZemealError::Provider {
                            provider: "lenta-mcp".to_owned(),
                            message: "worker thread failed".to_owned(),
                        }),
                    )
                })
            })
            .collect();
        let op_result = op_handle.map(|handle| {
            handle.join().unwrap_or_else(|_| {
                Err(ZemealError::Provider {
                    provider: "open-prices".to_owned(),
                    message: "worker thread failed".to_owned(),
                })
            })
        });
        (lenta_results, op_result)
    })
}

fn collect_lenta_outcomes(
    stores_count: usize,
    outcomes: Vec<LentaSearchOutcome<'_>>,
    offers: &mut Vec<ProductOffer>,
    reports: &mut Vec<ProviderReport>,
) {
    let mut offers_count = 0usize;
    let mut warnings = Vec::new();
    for (store_id, outcome) in outcomes {
        match outcome {
            Ok(found) => {
                offers_count += found.len();
                offers.extend(found);
            }
            Err(err) => warnings.push(format!("{store_id}: {err}")),
        }
    }
    reports.push(ProviderReport {
        provider: "lenta-mcp".to_owned(),
        stores_found: stores_count,
        offers_found: offers_count,
        warning: if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("; "))
        },
    });
}

fn collect_open_prices_outcome(
    osm_count: usize,
    outcome: Result<Vec<ProductOffer>>,
    offers: &mut Vec<ProductOffer>,
    reports: &mut Vec<ProviderReport>,
) {
    match outcome {
        Ok(found) => {
            let count = found.len();
            offers.extend(found);
            reports.push(ProviderReport {
                provider: "open-prices".to_owned(),
                stores_found: osm_count,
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

pub fn finalize_offers(offers: &mut [ProductOffer], sort: OfferSort) {
    match sort {
        OfferSort::Price => offers.sort_by(|left, right| {
            left.price_kopecks
                .cmp(&right.price_kopecks)
                .then_with(|| left.store_distance_km.total_cmp(&right.store_distance_km))
                .then_with(|| left.name.cmp(&right.name))
        }),
        OfferSort::PriceDesc => offers.sort_by(|left, right| {
            right
                .price_kopecks
                .cmp(&left.price_kopecks)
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
                cheapest_is_weight: best.is_weight,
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

pub fn hydrate_cart_images<S: BuildHasher>(
    state: &mut AppState,
    attempted_remote: &mut HashSet<String, S>,
    allow_remote: bool,
) -> usize {
    let mut updated = state.cart.backfill_images_from_offers(&state.last_offers);
    updated += state.cart.backfill_images_from_feeds(&state.feeds);
    if !allow_remote {
        return updated;
    }

    let pending_ids: Vec<String> = state
        .cart
        .items
        .iter()
        .filter(|item| {
            item.image_url.is_none()
                && item.product_id.starts_with("lenta-sku:")
                && !attempted_remote.contains(&item.product_id)
        })
        .map(|item| item.product_id.clone())
        .collect();
    if pending_ids.is_empty() {
        return updated;
    }

    if let Ok(client) = build_http_client() {
        updated +=
            lenta_mcp::hydrate_cart_item_images(&client, &mut state.cart.items, attempted_remote);
        for pid in pending_ids {
            let _inserted = attempted_remote.insert(pid);
        }
    }
    updated
}

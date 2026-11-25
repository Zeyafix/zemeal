use std::collections::HashSet;
use std::hash::BuildHasher;
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cart::CartItem;
use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin, haversine_distance_km, round_distance_km};
use crate::model::{
    CatalogCapability, ProductCategory, ProductOffer, Store, StoreSource, f64_rubles_to_kopecks,
    sanitize_https_url, sanitize_text,
};
use crate::providers::nominatim;

const LENTA_MCP_URL: &str = "https://mcp.lenta.com/mcp";
const DETAILS_TIMEOUT_SECS: u64 = 4;

#[derive(Debug, Serialize)]
struct JsonRpcRequest<'a> {
    jsonrpc: &'static str,
    id: u64,
    method: &'static str,
    params: ToolCallParams<'a>,
}

#[derive(Debug, Serialize)]
struct ToolCallParams<'a> {
    name: &'a str,
    arguments: Value,
}

#[derive(Debug, Deserialize)]
struct JsonRpcResponse {
    result: Option<McpToolResult>,
    error: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct McpToolResult {
    #[serde(default)]
    content: Vec<McpContentItem>,
}

#[derive(Debug, Deserialize)]
struct McpContentItem {
    #[serde(rename = "type")]
    item_type: String,
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ResolveStoreEnvelope {
    data: Option<ResolveStoreData>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ResolveStoreData {
    #[serde(default)]
    hubs: Vec<LentaHub>,
}

#[derive(Debug, Deserialize)]
struct LentaHub {
    #[serde(rename = "aliasId")]
    alias_id: u64,
    name: String,
    address: String,
    format: String,
    distance: f64,
}

#[derive(Debug, Deserialize)]
struct SearchProductsEnvelope {
    data: Option<SearchProductsData>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchProductsData {
    #[serde(default)]
    items: Vec<LentaProductItem>,
}

#[derive(Debug, Deserialize)]
struct LentaProductItem {
    id: u64,
    name: String,
    price: f64,
    #[serde(rename = "priceRegular")]
    price_regular: Option<f64>,
    #[serde(rename = "discountPercent")]
    discount_percent: Option<u32>,
    stock: Option<f64>,
    package: Option<String>,
    slug: Option<String>,
    url: Option<String>,
    image: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProductDetailsEnvelope {
    data: Option<ProductDetailsData>,
}

#[derive(Debug, Deserialize)]
struct ProductDetailsData {
    item: Option<ProductDetailsItem>,
}

#[derive(Debug, Deserialize)]
struct ProductDetailsItem {
    #[serde(flatten)]
    weight: LentaWeightInfo,
    image: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LentaWeightInfo {
    #[serde(rename = "isWeight", default)]
    pub is_weight: bool,
    #[serde(rename = "weightGrams")]
    pub weight_grams: Option<u32>,
    #[serde(rename = "pricePerKg")]
    pub price_per_kg: Option<f64>,
    #[serde(rename = "pricePerKgRegular")]
    pub price_per_kg_regular: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct StoresListEnvelope {
    data: Option<StoresListData>,
}

#[derive(Debug, Deserialize)]
struct StoresListData {
    #[serde(default)]
    items: Vec<LentaStoreDirectoryItem>,
}

#[derive(Debug, Deserialize)]
struct LentaStoreDirectoryItem {
    id: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
}

pub fn resolve_nearby_stores(client: &Client, pin: &LocationPin) -> Result<Vec<Store>> {
    let args = serde_json::json!({
        "latitude": pin.coords.lat,
        "longitude": pin.coords.lon,
    });
    let text = call_mcp_tool(client, "storefront_resolve_store", args)?;
    let parsed: ResolveStoreEnvelope = serde_json::from_str(&text)?;
    if let Some(error_msg) = parsed.error {
        return Err(ZemealError::Provider {
            provider: "lenta-mcp".to_owned(),
            message: error_msg,
        });
    }

    let nearby_hubs: Vec<LentaHub> = parsed
        .data
        .map_or_else(Vec::new, |data| data.hubs)
        .into_iter()
        .filter(|hub| round_distance_km(hub.distance / 1000.0) <= pin.radius_km)
        .collect();

    let hub_probes: Vec<(Option<Coordinates>, bool)> = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(nearby_hubs.len());
        for hub in &nearby_hubs {
            handles.push(scope.spawn(move || {
                let coords = lookup_hub_coords(client, pin, hub);
                let has_catalog = hub_has_catalog(client, hub.alias_id).unwrap_or(true);
                (coords, has_catalog)
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or((None, true)))
            .collect()
    });

    let mut stores = Vec::with_capacity(nearby_hubs.len());
    for (hub, (coords, has_catalog)) in nearby_hubs.into_iter().zip(hub_probes) {
        if !has_catalog {
            continue;
        }
        let distance_km = round_distance_km(hub.distance / 1000.0);
        let store_id = format!("lenta:{}", hub.alias_id);
        let format_clean = sanitize_text(&hub.format);
        let (brand_label, display_name) =
            format_hub_title(&format_clean, &sanitize_text(&hub.name));
        stores.push(Store {
            id: store_id,
            name: display_name,
            brand: Some(brand_label),
            address: sanitize_text(&hub.address),
            coords,
            distance_km,
            source: StoreSource::LentaMcp,
            external_id: hub.alias_id.to_string(),
            osm_type: None,
            osm_id: None,
            format_tag: Some(format_clean),
            capability: CatalogCapability::LiveApi,
        });
    }

    Ok(stores)
}

fn hub_has_catalog(client: &Client, alias_id: u64) -> Option<bool> {
    let mut saw_ok = false;
    for channel in ["locc", "lo"] {
        for probe_query in ["г", "100"] {
            let args = serde_json::json!({
                "query": probe_query,
                "storeId": alias_id,
                "channel": channel,
                "page": 1,
            });
            let Ok(text) = call_mcp_tool_with_timeout(
                client,
                "storefront_products_search",
                args,
                Some(Duration::from_secs(DETAILS_TIMEOUT_SECS)),
            ) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<SearchProductsEnvelope>(&text) else {
                continue;
            };
            if parsed.error.is_some() {
                continue;
            }
            saw_ok = true;
            if parsed.data.is_some_and(|data| !data.items.is_empty()) {
                return Some(true);
            }
        }
    }
    saw_ok.then_some(false)
}

#[must_use]
pub fn format_hub_title(format_code: &str, _hub_name: &str) -> (String, String) {
    let brand = match format_code {
        "hyper" => "Гипер Лента",
        "super" => "Супер Лента",
        "econom" => "Лента Эконом",
        "alco" => "Вингараж",
        "mm" => "Монетка",
        "dy" => "Дом Лента (DIY)",
        "zoo" => "Лента Зоомаркет",
        _ => "Лента",
    };
    (brand.to_owned(), brand.to_owned())
}

#[must_use]
pub fn normalize_address_for_geocode(raw: &str) -> String {
    let mut parts = Vec::new();
    for segment in raw.split(',') {
        let trimmed = segment.trim();
        let lower = trimmed.to_lowercase();
        if trimmed.is_empty()
            || lower.starts_with("лит.")
            || lower.starts_with("пом.")
            || lower.starts_with("помещ")
        {
            continue;
        }
        let cleaned = trimmed
            .replace("пр-кт", "проспект")
            .replace("пр.", "проспект")
            .replace("бул-р.", "бульвар")
            .replace("бул.", "бульвар")
            .replace("ул.", "улица")
            .replace("д.", "");
        let normalized_ws = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if !normalized_ws.is_empty() {
            parts.push(normalized_ws);
        }
    }
    parts.join(", ")
}

fn lookup_hub_coords(client: &Client, pin: &LocationPin, hub: &LentaHub) -> Option<Coordinates> {
    let max_allowed_km = (hub.distance / 1000.0) + 3.0;
    if let Some(coords) = lookup_hub_coords_in_directory(client, pin, hub, max_allowed_km) {
        return Some(coords);
    }

    let normalized = normalize_address_for_geocode(&hub.address);
    let coords = nominatim::geocode_coords_fast(client, &normalized)?;
    if haversine_distance_km(pin.coords, coords) <= max_allowed_km {
        return Some(coords);
    }
    None
}

fn lookup_hub_coords_in_directory(
    client: &Client,
    pin: &LocationPin,
    hub: &LentaHub,
    max_allowed_km: f64,
) -> Option<Coordinates> {
    let expected_code = hub.alias_id.to_string();
    let padded_code = if hub.alias_id < 10_000 {
        format!("{:04}", hub.alias_id)
    } else {
        expected_code.clone()
    };
    let city = hub
        .address
        .split(',')
        .next()
        .map(str::trim)
        .filter(|part| !part.is_empty());

    let args = city.map_or_else(
        || serde_json::json!({ "query": padded_code, "page": 1 }),
        |city_name| serde_json::json!({ "city": city_name, "query": padded_code, "page": 1 }),
    );
    let text = call_mcp_tool(client, "storefront_stores_list", args).ok()?;
    let parsed: StoresListEnvelope = serde_json::from_str(&text).ok()?;

    for item in parsed.data?.items {
        let id_matches = item
            .id
            .as_deref()
            .is_some_and(|raw| raw.trim_start_matches('0') == expected_code);
        if !id_matches {
            continue;
        }
        let (Some(lat), Some(lon)) = (item.latitude, item.longitude) else {
            continue;
        };
        let Ok(coords) = Coordinates::new(lat, lon) else {
            continue;
        };
        if haversine_distance_km(pin.coords, coords) <= max_allowed_km {
            return Some(coords);
        }
    }
    None
}

pub fn search_store_products(
    client: &Client,
    store: &Store,
    query: &str,
    max_pages: u32,
) -> Result<Vec<ProductOffer>> {
    let alias_id = parse_alias_id(store)?;
    let pages_cap = max_pages.max(1);

    for channel in ["locc", "lo"] {
        let first_items = fetch_search_page(client, alias_id, channel, query, 1)?;
        if first_items.is_empty() {
            continue;
        }
        let mut combined = first_items;
        if combined.len() >= 10 && pages_cap > 1 {
            let extra_batches: Vec<Vec<LentaProductItem>> = thread::scope(|scope| {
                let mut handles = Vec::new();
                for page in 2..=pages_cap {
                    handles.push(scope.spawn(move || {
                        fetch_search_page(client, alias_id, channel, query, page)
                            .unwrap_or_default()
                    }));
                }
                handles
                    .into_iter()
                    .filter_map(|handle| handle.join().ok())
                    .collect()
            });
            for batch in extra_batches {
                combined.extend(batch);
            }
        }
        let deduped = dedup_lenta_items(combined);
        return Ok(map_products(client, store, alias_id, channel, deduped));
    }

    Ok(Vec::new())
}

pub fn browse_store_products(
    client: &Client,
    store: &Store,
    seed_queries: &[&str],
    pages_per_seed: u32,
) -> Result<Vec<ProductOffer>> {
    let alias_id = parse_alias_id(store)?;
    let pages = pages_per_seed.max(1);

    for channel in ["locc", "lo"] {
        let batches: Vec<Vec<LentaProductItem>> = thread::scope(|scope| {
            let mut handles = Vec::new();
            for &seed in seed_queries {
                for page in 1..=pages {
                    handles.push(scope.spawn(move || {
                        fetch_search_page(client, alias_id, channel, seed, page).unwrap_or_default()
                    }));
                }
            }
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect()
        });
        let mut combined = Vec::new();
        for batch in batches {
            combined.extend(batch);
        }
        if !combined.is_empty() {
            let deduped = dedup_lenta_items(combined);
            return Ok(map_products(client, store, alias_id, channel, deduped));
        }
    }

    Ok(Vec::new())
}

fn parse_alias_id(store: &Store) -> Result<u64> {
    store
        .external_id
        .parse()
        .map_err(|_| ZemealError::Provider {
            provider: "lenta-mcp".to_owned(),
            message: format!("invalid lenta store id `{}`", store.external_id),
        })
}

fn fetch_search_page(
    client: &Client,
    alias_id: u64,
    channel: &str,
    query: &str,
    page: u32,
) -> Result<Vec<LentaProductItem>> {
    let args = serde_json::json!({
        "query": query,
        "storeId": alias_id,
        "channel": channel,
        "page": page,
    });
    let text = call_mcp_tool(client, "storefront_products_search", args)?;
    let parsed: SearchProductsEnvelope = serde_json::from_str(&text)?;
    if let Some(error_msg) = parsed.error {
        return Err(ZemealError::Provider {
            provider: "lenta-mcp".to_owned(),
            message: error_msg,
        });
    }
    Ok(parsed.data.map_or_else(Vec::new, |data| data.items))
}

fn dedup_lenta_items(items: Vec<LentaProductItem>) -> Vec<LentaProductItem> {
    let mut seen = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if seen.insert(item.id) {
            out.push(item);
        }
    }
    out
}

#[must_use]
pub fn resolve_per_kg_pricing(
    item_price: f64,
    item_regular: Option<f64>,
    weight_info: Option<LentaWeightInfo>,
) -> (f64, Option<f64>, bool) {
    let Some(info) = weight_info.filter(|details| details.is_weight) else {
        return (item_price, item_regular, false);
    };
    let price_kg = info
        .price_per_kg
        .filter(|val| val.is_finite() && *val > 0.0)
        .or_else(|| scale_price_to_kg(item_price, info.weight_grams))
        .unwrap_or(item_price);
    let regular_kg = info
        .price_per_kg_regular
        .filter(|val| val.is_finite() && *val > 0.0)
        .or_else(|| item_regular.and_then(|reg| scale_price_to_kg(reg, info.weight_grams)));
    (price_kg, regular_kg, true)
}

fn scale_price_to_kg(price: f64, weight_grams: Option<u32>) -> Option<f64> {
    let grams = weight_grams.filter(|val| *val > 0)?;
    let scaled = price * 1000.0 / f64::from(grams);
    (scaled.is_finite() && scaled > 0.0).then_some(scaled)
}

fn is_weight_candidate(item: &LentaProductItem) -> bool {
    let empty_pkg = item
        .package
        .as_deref()
        .is_none_or(|pkg| pkg.trim().is_empty());
    if empty_pkg {
        return true;
    }
    let name_lower = item.name.to_lowercase();
    let slug_lower = item.slug.as_deref().unwrap_or("").to_lowercase();
    name_lower.contains("весов") || name_lower.contains("развес") || slug_lower.contains("-ves")
}

fn fetch_product_details(
    client: &Client,
    store_id: u64,
    channel: &str,
    product_id: u64,
) -> Option<ProductDetailsItem> {
    let args = serde_json::json!({
        "id": product_id,
        "storeId": store_id,
        "channel": channel,
    });
    let text = call_mcp_tool_with_timeout(
        client,
        "storefront_product_details",
        args,
        Some(Duration::from_secs(DETAILS_TIMEOUT_SECS)),
    )
    .ok()?;
    let parsed: ProductDetailsEnvelope = serde_json::from_str(&text).ok()?;
    parsed.data?.item
}

fn fetch_weight_info(
    client: &Client,
    store_id: u64,
    channel: &str,
    product_id: u64,
) -> Option<LentaWeightInfo> {
    fetch_product_details(client, store_id, channel, product_id).map(|details| details.weight)
}

fn parse_lenta_cart_target(item: &CartItem) -> Option<(u64, u64, &str)> {
    let product_id = item
        .product_id
        .strip_prefix("lenta-sku:")?
        .parse::<u64>()
        .ok()?;
    let store_id = item.store_id.strip_prefix("lenta:")?.parse::<u64>().ok()?;
    let channel = item
        .source
        .strip_prefix("lenta-mcp:")
        .filter(|ch| *ch == "locc" || *ch == "lo")
        .unwrap_or("locc");
    Some((store_id, product_id, channel))
}

fn fetch_cart_item_image(
    client: &Client,
    store_id: u64,
    product_id: u64,
    primary_channel: &str,
) -> Option<String> {
    let fallback_channel = if primary_channel == "locc" {
        "lo"
    } else {
        "locc"
    };
    for channel in [primary_channel, fallback_channel] {
        if let Some(url) = fetch_product_details(client, store_id, channel, product_id)
            .and_then(|details| details.image)
            .and_then(|raw| sanitize_https_url(&raw))
        {
            return Some(url);
        }
    }
    None
}

pub fn hydrate_cart_item_images<S: BuildHasher>(
    client: &Client,
    items: &mut [CartItem],
    skip_product_ids: &HashSet<String, S>,
) -> usize {
    let targets: Vec<(usize, u64, u64, &str)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.image_url.is_none() && !skip_product_ids.contains(&item.product_id)
        })
        .filter_map(|(idx, item)| {
            let (store_id, product_id, channel) = parse_lenta_cart_target(item)?;
            Some((idx, store_id, product_id, channel))
        })
        .collect();
    if targets.is_empty() {
        return 0;
    }

    let fetched: Vec<(usize, Option<String>)> = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(targets.len());
        for (idx, store_id, product_id, channel) in targets {
            handles.push(scope.spawn(move || {
                (
                    idx,
                    fetch_cart_item_image(client, store_id, product_id, channel),
                )
            }));
        }
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });

    let mut updated = 0usize;
    for (idx, maybe_url) in fetched {
        if let Some(url) = maybe_url
            && let Some(item) = items.get_mut(idx)
            && item.image_url.is_none()
        {
            item.image_url = Some(url);
            updated += 1;
        }
    }
    updated
}

fn map_products(
    client: &Client,
    store: &Store,
    alias_id: u64,
    channel: &str,
    items: Vec<LentaProductItem>,
) -> Vec<ProductOffer> {
    let weight_infos: Vec<Option<LentaWeightInfo>> = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(items.len());
        for item in &items {
            let candidate = is_weight_candidate(item);
            let product_id = item.id;
            handles.push(scope.spawn(move || {
                candidate
                    .then(|| fetch_weight_info(client, alias_id, channel, product_id))
                    .flatten()
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().ok().flatten())
            .collect()
    });

    let mut offers = Vec::new();
    for (item, weight_info) in items.into_iter().zip(weight_infos) {
        let (effective_price, effective_regular, is_weight) =
            resolve_per_kg_pricing(item.price, item.price_regular, weight_info);
        let Ok(price_kopecks) = f64_rubles_to_kopecks(effective_price) else {
            continue;
        };
        let regular_price_kopecks =
            effective_regular.and_then(|val| f64_rubles_to_kopecks(val).ok());
        let name = sanitize_text(&item.name);
        if name.is_empty() {
            continue;
        }
        let category = ProductCategory::classify_name(&name);
        let unit = if is_weight {
            Some("кг".to_owned())
        } else {
            item.package
                .as_deref()
                .map(sanitize_text)
                .filter(|val| !val.is_empty())
        };
        offers.push(ProductOffer {
            offer_id: String::new(),
            store_id: store.id.clone(),
            store_name: store.name.clone(),
            store_address: store.address.clone(),
            store_distance_km: store.distance_km,
            product_id: format!("lenta-sku:{}", item.id),
            name,
            unit,
            barcode: None,
            price_kopecks,
            regular_price_kopecks,
            discount_percent: item.discount_percent,
            stock: item.stock,
            url: item.url,
            image_url: item.image.as_deref().and_then(sanitize_https_url),
            category: Some(category),
            is_weight,
            source: format!("lenta-mcp:{channel}"),
        });
    }
    offers
}

fn call_mcp_tool(client: &Client, tool_name: &str, arguments: Value) -> Result<String> {
    call_mcp_tool_with_timeout(client, tool_name, arguments, None)
}

fn call_mcp_tool_with_timeout(
    client: &Client,
    tool_name: &str,
    arguments: Value,
    timeout: Option<Duration>,
) -> Result<String> {
    let payload = JsonRpcRequest {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: ToolCallParams {
            name: tool_name,
            arguments,
        },
    };

    let mut req = client
        .post(LENTA_MCP_URL)
        .header("Accept", "application/json, text/event-stream")
        .json(&payload);
    if let Some(dur) = timeout {
        req = req.timeout(dur);
    }
    let response = req.send()?.error_for_status()?;

    let rpc: JsonRpcResponse = response.json()?;
    if let Some(error_val) = rpc.error {
        return Err(ZemealError::Provider {
            provider: "lenta-mcp".to_owned(),
            message: error_val.to_string(),
        });
    }

    let result = rpc.result.ok_or_else(|| ZemealError::Provider {
        provider: "lenta-mcp".to_owned(),
        message: "missing result field in JSON-RPC response".to_owned(),
    })?;

    result
        .content
        .into_iter()
        .find(|item| item.item_type == "text")
        .and_then(|item| item.text)
        .ok_or_else(|| ZemealError::Provider {
            provider: "lenta-mcp".to_owned(),
            message: "missing text payload in MCP tool result".to_owned(),
        })
}

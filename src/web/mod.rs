pub mod map;
pub mod render;

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::Path;
use std::thread;

use chrono::Utc;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::cart::{CustomCartItem, ImportMode};
use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, DEFAULT_RADIUS_KM, LocationPin, validate_radius_km};
use crate::model::{
    CatalogCapability, ManualPrice, ProductCategory, ProviderReport, StoreSource,
    parse_rubles_to_kopecks, sanitize_text,
};
use crate::providers::{
    OfferQuery, OfferSort, aggregate_offers, build_http_client, discover_nearby_stores,
    hydrate_cart_images, local_feed, nominatim,
};
use crate::share::decode_cart;
use crate::state::AppState;
use crate::web::map::{MapCamera, choose_zoom, click_to_coordinates, render_overlay_svg};
use crate::web::render::{ViewContext, render_page};

const MAX_POST_BODY_BYTES: u64 = 131_072;
const DEFAULT_SPB_LAT: f64 = 59.847_993_4;
const DEFAULT_SPB_LON: f64 = 30.261_357_2;
const CSP_HEADER: &str = "default-src 'self'; img-src 'self' https: data:; style-src 'unsafe-inline'; script-src 'self'; form-action 'self'; frame-ancestors 'self'";

#[derive(Debug, Default)]
struct UiSession {
    camera: Option<MapCamera>,
    notice: Option<String>,
    error: Option<String>,
    reports: Vec<ProviderReport>,
    inspected_hash: Option<String>,
    selected_search_store: String,
    selected_search_category: String,
    selected_sort: String,
    attempted_image_hydration: HashSet<String>,
}

impl UiSession {
    fn resolve_camera(&mut self, state: &AppState) -> MapCamera {
        if let Some(cam) = self.camera {
            return cam;
        }
        let initial = default_camera_for_state(state);
        self.camera = Some(initial);
        initial
    }
}

fn default_camera_for_state(state: &AppState) -> MapCamera {
    state.location.as_ref().map_or_else(
        || MapCamera {
            center: Coordinates {
                lat: DEFAULT_SPB_LAT,
                lon: DEFAULT_SPB_LON,
            },
            zoom: choose_zoom(DEFAULT_SPB_LAT, DEFAULT_RADIUS_KM),
        },
        MapCamera::for_pin,
    )
}

pub fn serve(host: &str, port: u16, state_path: &Path) -> Result<()> {
    let bind_addr = format!("{host}:{port}");
    let server = Server::http(&bind_addr).map_err(|err| ZemealError::Provider {
        provider: "web-server".to_owned(),
        message: format!("failed to bind {bind_addr}: {err}"),
    })?;
    let origin_url = format!("http://{bind_addr}");
    {
        let mut out = io::stdout().lock();
        let _res = writeln!(
            out,
            "ZeMeal browser UI running at {origin_url} (state: {})",
            state_path.display()
        );
    }

    let mut session = UiSession::default();
    for request in server.incoming_requests() {
        handle_request(request, state_path, &origin_url, &mut session);
    }
    Ok(())
}

fn handle_request(
    mut request: Request,
    state_path: &Path,
    origin_url: &str,
    session: &mut UiSession,
) {
    let raw_url = request.url().to_owned();
    let (path, query_str) = raw_url
        .split_once('?')
        .map_or((raw_url.as_str(), ""), |(p, q)| (p, q));
    let query = parse_form_pairs(query_str.as_bytes());
    let method = request.method().clone();

    if method == Method::Get && path == "/map-overlay.svg" {
        serve_map_overlay(request, state_path, session);
        return;
    }

    if method == Method::Get && path == "/app.js" {
        serve_app_js(request);
        return;
    }

    if method == Method::Get && path == "/api/state" {
        serve_api_state(request, state_path);
        return;
    }

    if method == Method::Get && path == "/" {
        serve_index(request, state_path, origin_url, &query, session);
        return;
    }

    if method == Method::Post {
        if !is_loopback_origin(&request) {
            respond_text(request, 403, "Forbidden: non-local origin");
            return;
        }
        let is_partial = has_partial_header(&request);
        let body = match read_bounded_body(&mut request) {
            Ok(bytes) => bytes,
            Err(err) => {
                session.error = Some(err.to_string());
                respond_redirect(request, "/");
                return;
            }
        };
        let form = parse_form_pairs(&body);
        let redirect_to = dispatch_post(path, &form, state_path, session, is_partial);
        respond_redirect(request, &redirect_to);
        return;
    }

    respond_text(request, 404, "Not found");
}

fn serve_index(
    request: Request,
    state_path: &Path,
    origin_url: &str,
    query: &HashMap<String, String>,
    session: &mut UiSession,
) {
    let mut state = match AppState::load(state_path) {
        Ok(loaded) => loaded,
        Err(err) => {
            respond_text(request, 500, &format!("State load error: {err}"));
            return;
        }
    };
    if hydrate_cart_images(&mut state, &mut session.attempted_image_hydration, true) > 0 {
        let _saved = state.save(state_path);
    }

    let camera = session.resolve_camera(&state);
    let inspected_raw = query
        .get("inspect_hash")
        .cloned()
        .or_else(|| session.inspected_hash.take());
    let mut inspect_err = None;
    let inspected_cart = match inspected_raw.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match decode_cart(raw) {
            Ok(decoded) => Some(decoded),
            Err(err) => {
                inspect_err = Some(err.to_string());
                None
            }
        },
        _ => None,
    };

    let store_filter = query
        .get("store")
        .cloned()
        .unwrap_or_else(|| session.selected_search_store.clone());
    let category_filter = query
        .get("category")
        .and_then(|raw| ProductCategory::parse_slug(raw))
        .map_or_else(
            || session.selected_search_category.clone(),
            |cat| cat.slug().to_owned(),
        );
    let offer_store_filter = query.get("offer_store").cloned().unwrap_or_default();
    let offer_category_filter = query
        .get("offer_category")
        .and_then(|raw| ProductCategory::parse_slug(raw))
        .map_or_else(String::new, |cat| cat.slug().to_owned());
    let cart_store_filter = query
        .get("cart_store")
        .map(|val| val.trim().to_owned())
        .filter(|val| is_safe_store_id(val))
        .unwrap_or_default();
    let page = query
        .get("page")
        .and_then(|val| val.trim().parse::<usize>().ok())
        .filter(|val| *val >= 1)
        .unwrap_or(1);
    let selected_sort = if query
        .get("sort")
        .is_some_and(|val| val.trim() == "price_desc")
    {
        "price_desc".to_owned()
    } else {
        "price".to_owned()
    };
    session.selected_sort.clone_from(&selected_sort);

    let ctx = ViewContext {
        camera,
        notice: session.notice.take(),
        error: session.error.take().or(inspect_err),
        reports: std::mem::take(&mut session.reports),
        store_filter,
        category_filter,
        offer_store_filter,
        offer_category_filter,
        cart_store_filter,
        page,
        selected_sort,
        brand_filter: query.get("brand").cloned().unwrap_or_default(),
        inspected_hash: inspected_raw,
        inspected_cart,
        origin_url: origin_url.to_owned(),
    };

    let html = render_page(&state, &ctx);
    respond_html(request, 200, html);
}

fn serve_app_js(request: Request) {
    let mut response = Response::from_string(APP_JS).with_status_code(StatusCode(200));
    add_header(
        &mut response,
        "Content-Type",
        "application/javascript; charset=utf-8",
    );
    add_header(&mut response, "Cache-Control", "no-store");
    add_header(&mut response, "X-Content-Type-Options", "nosniff");
    let _res = request.respond(response);
}

fn serve_map_overlay(request: Request, state_path: &Path, session: &mut UiSession) {
    let state = AppState::load(state_path).unwrap_or_default();
    let camera = session.resolve_camera(&state);
    let svg = render_overlay_svg(camera, state.location.as_ref(), &state.stores);
    let mut response = Response::from_string(svg).with_status_code(StatusCode(200));
    add_header(
        &mut response,
        "Content-Type",
        "image/svg+xml; charset=utf-8",
    );
    add_header(&mut response, "Cache-Control", "no-store");
    add_header(&mut response, "X-Content-Type-Options", "nosniff");
    let _res = request.respond(response);
}

fn serve_api_state(request: Request, state_path: &Path) {
    match AppState::load(state_path).and_then(|st| Ok(serde_json::to_string_pretty(&st)?)) {
        Ok(json) => {
            let mut response = Response::from_string(json).with_status_code(StatusCode(200));
            add_header(
                &mut response,
                "Content-Type",
                "application/json; charset=utf-8",
            );
            add_header(&mut response, "Cache-Control", "no-store");
            add_header(&mut response, "X-Content-Type-Options", "nosniff");
            let _res = request.respond(response);
        }
        Err(err) => respond_text(request, 500, &format!("State serialization error: {err}")),
    }
}

fn dispatch_post(
    path: &str,
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
    is_partial: bool,
) -> String {
    let outcome = match path {
        "/location/set" => post_location_set(form, state_path, session),
        "/location/coords" => post_location_coords(form, state_path, session),
        "/location/radius" => post_location_radius(form, state_path, session),
        "/location/map-click" => post_location_map_click(form, state_path, session),
        "/location/clear" => post_location_clear(state_path, session),
        "/map/pan" => post_map_pan(form, state_path, session),
        "/map/zoom" => post_map_zoom(form, state_path, session),
        "/map/center" => post_map_center(state_path, session),
        "/stores/refresh" => post_stores_refresh(state_path, session),
        "/stores/clear" => post_stores_clear(state_path, session),
        "/products/search" => post_products_search(form, state_path, session),
        "/cart/add" => post_cart_add(form, state_path),
        "/cart/add-custom" => post_cart_add_custom(form, state_path),
        "/cart/set-qty" => post_cart_set_qty(form, state_path),
        "/cart/check" => post_cart_check(form, state_path, true),
        "/cart/uncheck" => post_cart_check(form, state_path, false),
        "/cart/remove" => post_cart_remove(form, state_path),
        "/cart/clear" => post_cart_clear(state_path),
        "/cart/undo" => post_cart_undo(state_path),
        "/cart/share-action" => post_cart_share_action(form, state_path, session),
        "/price/set" => post_price_set(form, state_path),
        "/price/remove" => post_price_remove(form, state_path),
        _ => Err(ZemealError::InvalidInput(format!("unknown route `{path}`"))),
    };

    match outcome {
        Ok(message) => {
            if !message.is_empty() {
                session.notice = Some(message);
            }
        }
        Err(err) => {
            session.error = Some(err.to_string());
        }
    }

    build_safe_redirect(path, form, is_partial)
}

fn is_safe_store_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == ':' || ch == '-' || ch == '_')
}

fn build_safe_redirect(path: &str, form: &HashMap<String, String>, is_partial: bool) -> String {
    let mut pairs: Vec<(&str, String)> = Vec::new();
    if let Some(raw_store) = form.get("return_offer_store") {
        let trimmed = raw_store.trim();
        if is_safe_store_id(trimmed) {
            pairs.push(("offer_store", trimmed.to_owned()));
        }
    }
    if let Some(cat) = form
        .get("return_offer_category")
        .and_then(|raw| ProductCategory::parse_slug(raw))
    {
        pairs.push(("offer_category", cat.slug().to_owned()));
    }
    if let Some(raw_cart_store) = form.get("return_cart_store") {
        let trimmed = raw_cart_store.trim();
        if is_safe_store_id(trimmed) {
            pairs.push(("cart_store", trimmed.to_owned()));
        }
    }
    if let Some(raw_sort) = form.get("return_sort").map(|val| val.trim())
        && raw_sort == "price_desc"
    {
        pairs.push(("sort", "price_desc".to_owned()));
    }
    if !path.starts_with("/products/")
        && let Some(page_num) = form
            .get("return_page")
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            .filter(|val| *val > 1)
    {
        pairs.push(("page", page_num.to_string()));
    }

    let mut url = if pairs.is_empty() {
        "/".to_owned()
    } else {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        for (key, val) in &pairs {
            let _ = serializer.append_pair(key, val);
        }
        format!("/?{}", serializer.finish())
    };

    if !is_partial {
        let anchor = if path.starts_with("/products/") || path == "/cart/add" {
            "#products"
        } else if path.starts_with("/cart/") {
            "#cart"
        } else if path.starts_with("/stores/") || path.starts_with("/price/") {
            "#stores"
        } else {
            ""
        };
        url.push_str(anchor);
    }

    url
}

fn post_location_set(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let address = required_field(form, "address")?;
    let radius_km = parse_f64_or(form, "radius_km", DEFAULT_RADIUS_KM)?;
    validate_radius_km(radius_km)?;

    let client = build_http_client()?;
    let pin = nominatim::geocode_address(&client, &address, radius_km)?;

    let mut state = AppState::load(state_path)?;
    let same_coords = state.location.as_ref().is_some_and(|prev| {
        (prev.coords.lat - pin.coords.lat).abs() < 0.000_1
            && (prev.coords.lon - pin.coords.lon).abs() < 0.000_1
    });
    let cached = if same_coords {
        state.stores.clone()
    } else {
        Vec::new()
    };

    let (stores, reports) =
        discover_nearby_stores(&client, &pin, &state.feeds, &state.manual_prices, &cached);
    let count = stores.len();
    session.camera = Some(MapCamera::for_pin(&pin));
    state.location = Some(pin.clone());
    state.stores = stores;
    state.last_offers.clear();
    state.save(state_path)?;
    session.reports = reports;

    Ok(format!(
        "Метка установлена ({}), найдено магазинов в {:.2} км: {count}",
        pin.display_name, pin.radius_km
    ))
}

fn post_location_coords(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let lat = parse_f64_required(form, "lat")?;
    let lon = parse_f64_required(form, "lon")?;
    let radius_km = parse_f64_or(form, "radius_km", DEFAULT_RADIUS_KM)?;
    let coords = Coordinates::new(lat, lon)?;
    validate_radius_km(radius_km)?;

    let (pin, count) = place_pin_by_coords(coords, radius_km, state_path, session)?;
    session.camera = Some(MapCamera::for_pin(&pin));
    Ok(format!(
        "Метка поставлена: {} ({:.5}, {:.5}); магазинов: {count}",
        pin.display_name, coords.lat, coords.lon
    ))
}

fn post_location_radius(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let km = parse_f64_or(form, "km", DEFAULT_RADIUS_KM)?;
    validate_radius_km(km)?;

    let mut state = AppState::load(state_path)?;
    let mut pin = state.location.clone().ok_or(ZemealError::LocationNotSet)?;
    pin.radius_km = km;

    let client = build_http_client()?;
    let (stores, reports) = discover_nearby_stores(
        &client,
        &pin,
        &state.feeds,
        &state.manual_prices,
        &state.stores,
    );
    let count = stores.len();
    session.camera = Some(MapCamera::for_pin(&pin));
    state.location = Some(pin);
    state.stores = stores;
    state.last_offers.clear();
    state.save(state_path)?;
    session.reports = reports;

    Ok(format!("Радиус обновлён до {km:.2} км, магазинов: {count}"))
}

fn post_location_map_click(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let view_lat = parse_f64_required(form, "view_lat")?;
    let view_lon = parse_f64_required(form, "view_lon")?;
    let click_x = parse_f64_required(form, "pt.x")?;
    let click_y = parse_f64_required(form, "pt.y")?;
    let radius_km = parse_f64_or(form, "radius_km", DEFAULT_RADIUS_KM)?;
    let zoom: u8 = required_field(form, "view_zoom")?
        .parse()
        .map_err(|_| ZemealError::InvalidInput("invalid map zoom".to_owned()))?;

    let camera = MapCamera {
        center: Coordinates::new(view_lat, view_lon)?,
        zoom,
    };
    session.camera = Some(camera);
    let clicked = click_to_coordinates(camera, click_x, click_y)?;

    let (pin, count) = place_pin_by_coords(clicked, radius_km, state_path, session)?;
    Ok(format!(
        "Метка поставлена на карте: {} ({:.5}, {:.5}); найдено магазинов: {count}",
        pin.display_name, clicked.lat, clicked.lon
    ))
}

fn place_pin_by_coords(
    coords: Coordinates,
    radius_km: f64,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<(LocationPin, usize)> {
    let fallback_label = format!("Точка ({:.5}, {:.5})", coords.lat, coords.lon);
    let draft_pin = LocationPin::new(
        fallback_label.clone(),
        fallback_label.clone(),
        coords,
        radius_km,
    )?;

    let mut state = AppState::load(state_path)?;
    let client = build_http_client()?;
    let feeds_ref = &state.feeds;
    let manual_ref = &state.manual_prices;

    let (resolved_name, stores, reports) = thread::scope(|scope| {
        let rev_handle = scope.spawn(|| nominatim::reverse_geocode(&client, coords));
        let stores_handle =
            scope.spawn(|| discover_nearby_stores(&client, &draft_pin, feeds_ref, manual_ref, &[]));
        let name = rev_handle.join().ok().flatten();
        let (found_stores, found_reports) = stores_handle
            .join()
            .unwrap_or_else(|_| (Vec::new(), Vec::new()));
        (name, found_stores, found_reports)
    });

    let display_name = resolved_name.unwrap_or(fallback_label);
    let pin = LocationPin::new(display_name.clone(), display_name, coords, radius_km)?;
    let count = stores.len();
    state.location = Some(pin.clone());
    state.stores = stores;
    state.last_offers.clear();
    state.save(state_path)?;
    session.reports = reports;
    Ok((pin, count))
}

fn post_location_clear(state_path: &Path, session: &mut UiSession) -> Result<String> {
    let mut state = AppState::load(state_path)?;
    state.location = None;
    state.stores.clear();
    state.last_offers.clear();
    state.last_query = None;
    state.save(state_path)?;
    session.camera = Some(default_camera_for_state(&state));
    session.selected_search_store.clear();
    session.selected_search_category.clear();
    Ok("Метка и кеш магазинов сброшены".to_owned())
}

fn post_map_pan(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let dx = parse_f64_or(form, "dx", 0.0)?;
    let dy = parse_f64_or(form, "dy", 0.0)?;
    let state = AppState::load(state_path)?;
    let current = session.resolve_camera(&state);
    session.camera = Some(current.pan_by_px(dx, dy)?);
    Ok(String::new())
}

fn post_map_zoom(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let delta: i8 = required_field(form, "delta")?
        .parse()
        .map_err(|_| ZemealError::InvalidInput("invalid zoom delta".to_owned()))?;
    let state = AppState::load(state_path)?;
    let current = session.resolve_camera(&state);
    session.camera = Some(current.zoom_by(delta));
    Ok(String::new())
}

fn post_map_center(state_path: &Path, session: &mut UiSession) -> Result<String> {
    let state = AppState::load(state_path)?;
    session.camera = Some(default_camera_for_state(&state));
    Ok(String::new())
}

fn post_stores_refresh(state_path: &Path, session: &mut UiSession) -> Result<String> {
    let mut state = AppState::load(state_path)?;
    let pin = state.location.clone().ok_or(ZemealError::LocationNotSet)?;
    let client = build_http_client()?;
    let (stores, reports) = discover_nearby_stores(
        &client,
        &pin,
        &state.feeds,
        &state.manual_prices,
        &state.stores,
    );
    let count = stores.len();
    state.stores = stores;
    state.save(state_path)?;
    session.reports = reports;
    Ok(format!("Список магазинов обновлён: {count}"))
}

fn post_stores_clear(state_path: &Path, session: &mut UiSession) -> Result<String> {
    let mut state = AppState::load(state_path)?;
    let count = state.stores.len();
    state.stores.clear();
    state.last_offers.clear();
    state.save(state_path)?;
    session.selected_search_store.clear();
    session.selected_search_category.clear();
    Ok(format!("Очищено магазинов: {count}"))
}

fn post_products_search(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let raw_query = form
        .get("query")
        .map(|val| sanitize_text(val))
        .unwrap_or_default();
    let category_filter = form
        .get("category")
        .and_then(|raw| ProductCategory::parse_slug(raw));
    let sort_raw = form.get("sort").map_or("price", String::as_str);
    let sort = match sort_raw {
        "price_desc" => OfferSort::PriceDesc,
        "distance" => OfferSort::Distance,
        "store" => OfferSort::Store,
        _ => OfferSort::Price,
    };
    let store_filter = form
        .get("store")
        .map(|val| sanitize_text(val))
        .filter(|val| !val.is_empty());

    let mut state = AppState::load(state_path)?;
    let pin = state.location.clone().ok_or(ZemealError::LocationNotSet)?;
    let client = build_http_client()?;

    if !state.stores.iter().any(crate::model::Store::has_catalog) {
        let (stores, _rep) =
            discover_nearby_stores(&client, &pin, &state.feeds, &state.manual_prices, &[]);
        state.stores = stores;
    }

    let valid_store_filter = store_filter.filter(|target| {
        state
            .stores
            .iter()
            .any(|store| store.has_catalog() && store.id == *target)
    });
    session.selected_search_store = valid_store_filter.clone().unwrap_or_default();
    if let Some(cat) = category_filter {
        cat.slug().clone_into(&mut session.selected_search_category);
    } else {
        session.selected_search_category.clear();
    }
    sort_raw.clone_into(&mut session.selected_sort);

    let query = OfferQuery {
        text: &raw_query,
        store_filter: valid_store_filter.as_deref(),
        category_filter,
        sort,
    };
    let (offers, reports) = aggregate_offers(
        &client,
        &pin,
        &state.stores,
        &state.feeds,
        &state.manual_prices,
        query,
    );
    let count = offers.len();
    state.last_query = (!raw_query.is_empty()).then_some(raw_query.clone());
    state.last_offers = offers;
    let _backfilled = state.cart.backfill_images_from_offers(&state.last_offers);
    state.save(state_path)?;
    session.reports = reports;

    Ok(if raw_query.is_empty() {
        format!("Найдено предложений: {count}")
    } else {
        format!("По запросу «{raw_query}» найдено предложений: {count}")
    })
}

fn post_cart_add(form: &HashMap<String, String>, state_path: &Path) -> Result<String> {
    let offer_id = required_field(form, "offer")?;
    let qty = parse_u32_or(form, "qty", 1)?;
    let note = form
        .get("note")
        .map(|val| sanitize_text(val))
        .filter(|val| !val.is_empty());

    let mut state = AppState::load(state_path)?;
    let found = state
        .last_offers
        .iter()
        .find(|entry| entry.offer_id == offer_id)
        .cloned()
        .ok_or(ZemealError::OfferNotFound(offer_id))?;
    let _item_id = state.cart.add_offer(&found, qty, note)?;
    state.save(state_path)?;
    Ok(format!("Добавлено в корзину: {}", found.name))
}

fn post_cart_add_custom(form: &HashMap<String, String>, state_path: &Path) -> Result<String> {
    let store_id = required_field(form, "store")?;
    let name = required_field(form, "name")?;
    let price_raw = required_field(form, "price")?;
    let qty = parse_u32_or(form, "qty", 1)?;
    let note = form
        .get("note")
        .map(|val| sanitize_text(val))
        .filter(|val| !val.is_empty());
    let category = form
        .get("category")
        .and_then(|raw| ProductCategory::parse_slug(raw));

    let price_kopecks = parse_rubles_to_kopecks(&price_raw)?;
    let mut state = AppState::load(state_path)?;
    let store = state
        .stores
        .iter()
        .find(|s| s.id == store_id)
        .cloned()
        .ok_or(ZemealError::StoreNotFound(store_id))?;
    let _id = state.cart.add_custom(
        &store,
        CustomCartItem {
            product_name: &name,
            price_kopecks,
            quantity: qty,
            unit: None,
            note,
            category,
        },
    )?;
    state.save(state_path)?;
    Ok(format!("Заметка добавлена в корзину: {name}"))
}

fn post_cart_set_qty(form: &HashMap<String, String>, state_path: &Path) -> Result<String> {
    let item_id = required_field(form, "item")?;
    let qty = parse_u32_or(form, "qty", 0)?;
    let mut state = AppState::load(state_path)?;
    state.cart.set_quantity(&item_id, qty)?;
    state.save(state_path)?;
    Ok(format!("Количество обновлено: {qty}"))
}

fn post_cart_check(
    form: &HashMap<String, String>,
    state_path: &Path,
    checked: bool,
) -> Result<String> {
    let item_id = required_field(form, "item")?;
    let mut state = AppState::load(state_path)?;
    state.cart.set_checked(&item_id, checked)?;
    state.save(state_path)?;
    Ok(if checked {
        "Позиция отмечена как взятая".to_owned()
    } else {
        "Отметка снята".to_owned()
    })
}

fn post_cart_remove(form: &HashMap<String, String>, state_path: &Path) -> Result<String> {
    let item_id = required_field(form, "item")?;
    let mut state = AppState::load(state_path)?;
    let removed = state.cart.remove_item(&item_id)?;
    state.save(state_path)?;
    Ok(format!("Удалено из корзины: {}", removed.product_name))
}

fn post_cart_clear(state_path: &Path) -> Result<String> {
    let mut state = AppState::load(state_path)?;
    let removed = state.cart.clear();
    state.save(state_path)?;
    Ok(format!(
        "Корзина очищена ({removed} поз.). Нажмите «Отменить», чтобы вернуть."
    ))
}

fn post_cart_undo(state_path: &Path) -> Result<String> {
    let mut state = AppState::load(state_path)?;
    state.cart.undo()?;
    let mut attempted = HashSet::new();
    let _backfilled = hydrate_cart_images(&mut state, &mut attempted, false);
    state.save(state_path)?;
    Ok("Последнее действие в корзине отменено".to_owned())
}

fn post_cart_share_action(
    form: &HashMap<String, String>,
    state_path: &Path,
    session: &mut UiSession,
) -> Result<String> {
    let hash = required_field(form, "hash")?;
    let op = form.get("op").map_or("inspect", String::as_str);
    let apply_location = form.get("apply_location").is_some_and(|v| v == "1");

    let decoded = decode_cart(&hash)?;
    if op == "inspect" {
        session.inspected_hash = Some(hash);
        return Ok(format!(
            "Предпросмотр хеша: {} позиций (текущая корзина не изменена)",
            decoded.items.len()
        ));
    }

    let mode = if op == "merge" {
        ImportMode::Merge
    } else {
        ImportMode::Replace
    };

    let mut state = AppState::load(state_path)?;
    let count = state.cart.apply_import(decoded.items, mode);
    if apply_location && let Some(pin) = decoded.location {
        session.camera = Some(MapCamera::for_pin(&pin));
        state.location = Some(pin);
    }
    let _hydrated = hydrate_cart_images(&mut state, &mut session.attempted_image_hydration, true);
    state.save(state_path)?;
    Ok(format!(
        "Импортировано позиций из хеша: {count} (можно откатить кнопкой «Отменить»)"
    ))
}

fn post_price_set(form: &HashMap<String, String>, state_path: &Path) -> Result<String> {
    let store_id = required_field(form, "store")?;
    let name = sanitize_text(&required_field(form, "name")?);
    let price_raw = required_field(form, "price")?;
    if name.is_empty() {
        return Err(ZemealError::InvalidInput(
            "название товара не должно быть пустым".to_owned(),
        ));
    }
    let price_kopecks = parse_rubles_to_kopecks(&price_raw)?;
    let unit = form
        .get("unit")
        .map(|val| sanitize_text(val))
        .filter(|val| !val.is_empty());

    let mut state = AppState::load(state_path)?;
    if !state.stores.iter().any(|store| store.id == store_id) {
        return Err(ZemealError::StoreNotFound(store_id));
    }
    let id = format!("mp{}", state.manual_prices.len() + 1);
    state.manual_prices.push(ManualPrice {
        id,
        store_id,
        product_name: name.clone(),
        unit,
        barcode: None,
        price_kopecks,
        updated_at: Utc::now().to_rfc3339(),
    });
    update_store_capabilities(&mut state);
    state.save(state_path)?;
    Ok(format!("Локальная цена сохранена: {name}"))
}

fn post_price_remove(form: &HashMap<String, String>, state_path: &Path) -> Result<String> {
    let id = required_field(form, "id")?;
    let mut state = AppState::load(state_path)?;
    let before = state.manual_prices.len();
    state.manual_prices.retain(|entry| entry.id != id);
    if state.manual_prices.len() == before {
        return Err(ZemealError::ManualPriceNotFound(id));
    }
    update_store_capabilities(&mut state);
    state.save(state_path)?;
    Ok("Локальная цена удалена".to_owned())
}

fn update_store_capabilities(state: &mut AppState) {
    for store in &mut state.stores {
        if store.source == StoreSource::OsmOverpass {
            store.capability =
                if local_feed::store_has_local_catalog(store, &state.feeds, &state.manual_prices) {
                    CatalogCapability::LocalCatalog
                } else {
                    CatalogCapability::DiscoveryOnly
                };
        }
    }
}

fn has_partial_header(request: &Request) -> bool {
    request
        .headers()
        .iter()
        .any(|header| header.field.equiv("X-Zemeal-Partial"))
}

fn is_loopback_origin(request: &Request) -> bool {
    for header in request.headers() {
        if header.field.equiv("Origin") {
            let val = header.value.as_str();
            return val.starts_with("http://127.0.0.1")
                || val.starts_with("http://localhost")
                || val.starts_with("http://[::1]");
        }
    }
    true
}

fn read_bounded_body(request: &mut Request) -> Result<Vec<u8>> {
    let mut reader = request.as_reader().take(MAX_POST_BODY_BYTES + 1);
    let mut buf = Vec::new();
    let _read = reader.read_to_end(&mut buf)?;
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > MAX_POST_BODY_BYTES {
        return Err(ZemealError::SharePayloadTooLarge);
    }
    Ok(buf)
}

fn parse_form_pairs(bytes: &[u8]) -> HashMap<String, String> {
    form_urlencoded::parse(bytes)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn required_field(form: &HashMap<String, String>, key: &str) -> Result<String> {
    form.get(key)
        .map(|val| val.trim().to_owned())
        .filter(|val| !val.is_empty())
        .ok_or_else(|| ZemealError::InvalidInput(format!("missing field `{key}`")))
}

fn parse_f64_required(form: &HashMap<String, String>, key: &str) -> Result<f64> {
    let raw = required_field(form, key)?.replace(',', ".");
    raw.parse::<f64>()
        .map_err(|_| ZemealError::InvalidInput(format!("invalid number for `{key}`")))
}

fn parse_f64_or(form: &HashMap<String, String>, key: &str, default: f64) -> Result<f64> {
    match form.get(key).map(|val| val.trim()) {
        None | Some("") => Ok(default),
        Some(raw) => raw
            .replace(',', ".")
            .parse::<f64>()
            .map_err(|_| ZemealError::InvalidInput(format!("invalid number for `{key}`"))),
    }
}

fn parse_u32_or(form: &HashMap<String, String>, key: &str, default: u32) -> Result<u32> {
    match form.get(key).map(|val| val.trim()) {
        None | Some("") => Ok(default),
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| ZemealError::InvalidInput(format!("invalid integer for `{key}`"))),
    }
}

fn respond_html(request: Request, status: u16, body: String) {
    let mut response = Response::from_string(body).with_status_code(StatusCode(status));
    add_header(&mut response, "Content-Type", "text/html; charset=utf-8");
    add_header(&mut response, "Content-Security-Policy", CSP_HEADER);
    add_header(&mut response, "X-Content-Type-Options", "nosniff");
    add_header(
        &mut response,
        "Referrer-Policy",
        "strict-origin-when-cross-origin",
    );
    add_header(&mut response, "Cache-Control", "no-store");
    let _res = request.respond(response);
}

fn respond_text(request: Request, status: u16, body: &str) {
    let mut response = Response::from_string(body).with_status_code(StatusCode(status));
    add_header(&mut response, "Content-Type", "text/plain; charset=utf-8");
    add_header(&mut response, "X-Content-Type-Options", "nosniff");
    let _res = request.respond(response);
}

fn respond_redirect(request: Request, location: &str) {
    let mut response = Response::empty(StatusCode(303));
    add_header(&mut response, "Location", location);
    add_header(&mut response, "Cache-Control", "no-store");
    let _res = request.respond(response);
}

fn add_header<R: Read>(response: &mut Response<R>, name: &str, value: &str) {
    if let Ok(header) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
        response.add_header(header);
    }
}

const APP_JS: &str = r#"(() => {
  const MIN_ZOOM = 9;
  const MAX_ZOOM = 17;
  const syncQtyWidth = (el) => {
    const len = Math.max(1, String(el.value || '1').length);
    el.style.width = `calc(${len}ch + 18px)`;
  };

  const syncAllQtyInputs = () => {
    document.querySelectorAll('input.w-qty').forEach(syncQtyWidth);
  };

  const swapFrom = async (url, init, scope, scrollTargetId) => {
    const sx = window.scrollX;
    const sy = window.scrollY;
    const resp = await fetch(url, init);
    if (!resp.ok) {
      window.location.assign(url);
      return;
    }
    const html = await resp.text();
    const doc = new DOMParser().parseFromString(html, 'text/html');
    if (scope === 'all' || scope === 'map') {
      const nextMap = doc.getElementById('map-hero');
      const curMap = document.getElementById('map-hero');
      if (nextMap && curMap) curMap.replaceWith(document.importNode(nextMap, true));
    }
    if (scope === 'map') {
      window.scrollTo(sx, sy);
      return;
    }
    const nextWs = doc.getElementById('workspace');
    const curWs = document.getElementById('workspace');
    if (nextWs && curWs) curWs.replaceWith(document.importNode(nextWs, true));
    const nextDock = doc.getElementById('mobile-dock');
    const curDock = document.getElementById('mobile-dock');
    if (nextDock && curDock) curDock.replaceWith(document.importNode(nextDock, true));
    syncAllQtyInputs();
    if (resp.url) {
      window.history.replaceState(null, '', resp.url);
    }
    if (scrollTargetId) {
      const target = document.getElementById(scrollTargetId);
      if (target) {
        target.scrollIntoView({ behavior: 'auto', block: 'start' });
        requestAnimationFrame(() => {
          const el = document.getElementById(scrollTargetId);
          if (el) el.scrollIntoView({ behavior: 'auto', block: 'start' });
        });
        return;
      }
    }
    window.scrollTo(sx, sy);
    requestAnimationFrame(() => window.scrollTo(sx, sy));
  };

  let mapBusy = false;
  const postMap = (path, fields, scope) => {
    if (mapBusy) return Promise.resolve();
    mapBusy = true;
    const params = new URLSearchParams();
    for (const [k, v] of Object.entries(fields)) {
      params.append(k, String(v));
    }
    return swapFrom(
      path,
      {
        method: 'POST',
        headers: {
          'Content-Type': 'application/x-www-form-urlencoded;charset=UTF-8',
          'X-Zemeal-Partial': '1',
        },
        body: params.toString(),
      },
      scope,
      ''
    )
      .catch(() => {
        const stage = document.querySelector('#map-hero .map-stage');
        if (stage) stage.style.transform = '';
      })
      .finally(() => {
        mapBusy = false;
      });
  };

  const pointers = new Map();
  let gesture = null;
  let suppressMapClickUntil = 0;

  const pinchDist = () => {
    const pts = Array.from(pointers.values());
    if (pts.length < 2) return 0;
    return Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y);
  };

  document.addEventListener('dragstart', (event) => {
    if (event.target instanceof Element && event.target.closest('#map-hero .map-stage')) {
      event.preventDefault();
    }
  });

  document.addEventListener('pointerdown', (event) => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    if (target.closest('.map-overlay')) return;
    const stage = target.closest('#map-hero .map-stage');
    if (!stage) return;
    if (event.pointerType === 'mouse' && event.button !== 0) return;
    if (mapBusy) return;
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    try {
      stage.setPointerCapture(event.pointerId);
    } catch (_) {}
    if (pointers.size === 1) {
      gesture = {
        stage,
        mode: 'click',
        startX: event.clientX,
        startY: event.clientY,
        dx: 0,
        dy: 0,
        pinchStart: 0,
        pinchScale: 1,
      };
    } else if (pointers.size === 2 && gesture) {
      gesture.mode = 'pinch';
      gesture.pinchStart = Math.max(10, pinchDist());
      gesture.pinchScale = 1;
      gesture.stage.classList.remove('is-dragging');
    }
  });

  document.addEventListener('pointermove', (event) => {
    if (!pointers.has(event.pointerId) || !gesture) return;
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    if (gesture.mode === 'pinch' && pointers.size >= 2) {
      const dist = pinchDist();
      const scale = Math.max(0.45, Math.min(2.6, dist / gesture.pinchStart));
      gesture.pinchScale = scale;
      gesture.stage.style.transform = `scale(${scale.toFixed(3)})`;
      return;
    }
    if (gesture.mode === 'click' || gesture.mode === 'pan') {
      const dx = event.clientX - gesture.startX;
      const dy = event.clientY - gesture.startY;
      if (gesture.mode === 'click' && Math.hypot(dx, dy) > 6) {
        gesture.mode = 'pan';
        gesture.stage.classList.add('is-dragging');
      }
      if (gesture.mode === 'pan') {
        gesture.dx = dx;
        gesture.dy = dy;
        gesture.stage.style.transform = `translate3d(${Math.round(dx)}px,${Math.round(dy)}px,0)`;
      }
    }
  });

  const finishPointer = (event, cancelled) => {
    if (!pointers.has(event.pointerId)) return;
    pointers.delete(event.pointerId);
    if (!gesture || pointers.size > 0) return;
    const active = gesture;
    gesture = null;
    active.stage.classList.remove('is-dragging');
    if (cancelled) {
      active.stage.style.transform = '';
      return;
    }
    suppressMapClickUntil = Date.now() + 300;
    if (active.mode === 'pinch') {
      const ratio = active.pinchScale || 1;
      let delta = 0;
      if (ratio >= 1.18) delta = ratio >= 1.75 ? 2 : 1;
      else if (ratio <= 0.85) delta = ratio <= 0.57 ? -2 : -1;
      if (delta !== 0) {
        postMap('/map/zoom', { delta }, 'map');
      } else {
        active.stage.style.transform = '';
      }
      return;
    }
    if (active.mode === 'pan') {
      const panDx = -Math.round(active.dx);
      const panDy = -Math.round(active.dy);
      if (Math.hypot(panDx, panDy) >= 4) {
        postMap('/map/pan', { dx: panDx, dy: panDy }, 'map');
      } else {
        active.stage.style.transform = '';
      }
      return;
    }
    const form = active.stage.querySelector('.map-click-form');
    const img = active.stage.querySelector('.map-overlay-input');
    if (!form || !img) return;
    const rect = img.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const mapW = Number(img.getAttribute('width') || rect.width);
    const mapH = Number(img.getAttribute('height') || rect.height);
    const ptX = ((event.clientX - rect.left) * mapW) / rect.width;
    const ptY = ((event.clientY - rect.top) * mapH) / rect.height;
    const fd = new FormData(form);
    const fields = { 'pt.x': ptX.toFixed(1), 'pt.y': ptY.toFixed(1) };
    for (const [k, v] of fd.entries()) {
      if (typeof v === 'string') fields[k] = v;
    }
    const slider = document.getElementById('radius-slider');
    if (slider instanceof HTMLInputElement) {
      fields.radius_km = slider.value;
    }
    postMap('/location/map-click', fields, 'all');
  };

  document.addEventListener('pointerup', (event) => finishPointer(event, false));
  document.addEventListener('pointercancel', (event) => finishPointer(event, true));

  let wheelTimer = 0;
  let wheelDelta = 0;
  document.addEventListener(
    'wheel',
    (event) => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      const hero = target.closest('#map-hero');
      if (!hero || target.closest('.map-overlay')) return;
      event.preventDefault();
      if (mapBusy) return;
      const step = event.deltaY < 0 ? 1 : event.deltaY > 0 ? -1 : 0;
      if (step === 0) return;
      const stage = hero.querySelector('.map-stage');
      const curZoom = Number(stage?.dataset.zoom || 12);
      const nextZoom = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, curZoom + wheelDelta + step));
      const effectiveDelta = nextZoom - curZoom;
      if (effectiveDelta === 0) return;
      wheelDelta = Math.max(-3, Math.min(3, effectiveDelta));
      if (stage) {
        const previewScale = wheelDelta > 0 ? 1.12 : 0.89;
        stage.style.transform = `scale(${previewScale})`;
      }
      clearTimeout(wheelTimer);
      wheelTimer = setTimeout(() => {
        const delta = wheelDelta;
        wheelDelta = 0;
        if (delta !== 0) {
          postMap('/map/zoom', { delta }, 'map');
        }
      }, 130);
    },
    { passive: false }
  );

  syncAllQtyInputs();

  document.addEventListener('input', (event) => {
    const target = event.target;
    if (!(target instanceof HTMLInputElement)) return;
    if (target.classList.contains('w-qty')) {
      syncQtyWidth(target);
      return;
    }
    if (target.id === 'radius-slider') {
      const val = Number(target.value);
      const formatted = Number.isFinite(val) ? val.toFixed(1) : target.value;
      const out = document.getElementById('radius-value');
      if (out) out.textContent = `${formatted} км`;
      document.querySelectorAll('input[name="radius_km"]').forEach((el) => {
        if (el instanceof HTMLInputElement) el.value = formatted;
      });
    }
  });

  document.addEventListener('change', (event) => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    if (target instanceof HTMLInputElement && target.id === 'radius-slider') {
      if (target.form && target.form.dataset.hasPin === '1') {
        target.form.requestSubmit();
      }
      return;
    }
    const select = target.closest('select[data-autosubmit]');
    if (select && select.form) {
      select.form.requestSubmit();
    }
  });

  document.addEventListener('click', (event) => {
    const target = event.target;
    if (target instanceof Element && target.closest('.map-overlay-input') && Date.now() < suppressMapClickUntil) {
      event.preventDefault();
      return;
    }
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = target instanceof Element ? target.closest('a[data-partial]') : null;
    if (!link) return;
    const href = link.getAttribute('href');
    if (!href) return;
    event.preventDefault();
    const scope = link.dataset.partial || 'workspace';
    const scrollTarget = link.dataset.scrollTarget || '';
    swapFrom(href, { method: 'GET', headers: { 'X-Zemeal-Partial': '1' } }, scope, scrollTarget).catch(() => {
      window.location.assign(href);
    });
  });

  document.addEventListener('submit', (event) => {
    const form = event.target.closest('form[data-partial]');
    if (!form) return;
    event.preventDefault();
    const scope = form.dataset.partial || 'workspace';
    const action = form.getAttribute('action') || '/';
    const method = (form.getAttribute('method') || 'get').toUpperCase();
    const fd = new FormData(form);
    const submitter = event.submitter;
    if (submitter && submitter.name) {
      fd.append(submitter.name, submitter.value || '');
    }
    form.setAttribute('aria-busy', 'true');
    if (submitter) submitter.disabled = true;
    const params = new URLSearchParams();
    for (const [k, v] of fd.entries()) {
      if (typeof v === 'string') params.append(k, v);
    }
    let reqUrl = action;
    let init;
    if (method === 'GET') {
      const target = new URL(action, window.location.origin);
      target.search = params.toString();
      reqUrl = target.pathname + target.search;
      init = { method: 'GET', headers: { 'X-Zemeal-Partial': '1' } };
    } else {
      init = {
        method: 'POST',
        headers: {
          'Content-Type': 'application/x-www-form-urlencoded;charset=UTF-8',
          'X-Zemeal-Partial': '1',
        },
        body: params.toString(),
      };
    }
    swapFrom(reqUrl, init, scope, '').catch(() => {
      form.removeAttribute('aria-busy');
      if (submitter) submitter.disabled = false;
      form.submit();
    });
  });
})();
"#;

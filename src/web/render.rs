use std::fmt::Write as _;

use crate::cart::{CartStoreGroup, CartSummary};
use crate::geo::{Coordinates, DEFAULT_RADIUS_KM, LocationPin};
use crate::model::{
    CatalogCapability, ManualPrice, ProductOffer, ProviderReport, Store, StoreComparisonRow,
    format_kopecks,
};
use crate::providers::compare_offers_by_store;
use crate::share::{DecodedSharedCart, encode_cart};
use crate::state::AppState;
use crate::web::map::{MAP_HEIGHT, MAP_WIDTH, MapCamera, build_viewport};

const DEFAULT_SPB_LAT: f64 = 59.847_993_4;
const DEFAULT_SPB_LON: f64 = 30.261_357_2;

#[derive(Debug, Clone)]
pub struct ViewContext {
    pub camera: MapCamera,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub reports: Vec<ProviderReport>,
    pub store_filter: String,
    pub brand_filter: String,
    pub catalog_only: bool,
    pub inspected_hash: Option<String>,
    pub inspected_cart: Option<DecodedSharedCart>,
    pub origin_url: String,
}

#[must_use]
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[must_use]
pub fn render_page(state: &AppState, ctx: &ViewContext) -> String {
    let summary = state.cart.summarize();
    let share_hash = encode_cart(&state.cart, state.location.as_ref()).ok();
    let mut html = String::with_capacity(32_768);

    html.push_str("<!DOCTYPE html><html lang=\"ru\"><head><meta charset=\"utf-8\">");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    html.push_str("<title>ZeMeal — локальный агрегатор товаров рядом</title>");
    html.push_str("<style>");
    html.push_str(STYLESHEET);
    html.push_str("</style></head><body><div class=\"shell\">");

    render_header(&mut html, state, &summary);
    render_banners(&mut html, ctx);

    html.push_str("<main class=\"layout\">");
    html.push_str("<section class=\"col-main\">");
    render_location_card(&mut html, state, ctx.camera);
    render_products_card(&mut html, state, ctx);
    render_stores_card(&mut html, state, ctx);
    html.push_str("</section>");

    html.push_str("<aside class=\"col-side\">");
    render_cart_card(&mut html, state, &summary);
    render_share_card(&mut html, share_hash.as_deref(), ctx);
    html.push_str("</aside>");
    html.push_str("</main></div></body></html>");
    html
}

fn render_header(html: &mut String, state: &AppState, summary: &CartSummary) {
    let radius_badge = state.location.as_ref().map_or_else(
        || "Метка не задана".to_owned(),
        |pin| format!("Радиус: {:.2} км", pin.radius_km),
    );
    let _res = write!(
        html,
        "<header class=\"topbar\"><div><h1>ZeMeal</h1><p class=\"subtitle\">Локальный прототип агрегации товаров ближайших магазинов (Rust, без JS)</p></div>\
        <div class=\"topbar-meta\">\
        <span class=\"pill pill-blue\">{}</span>\
        <span class=\"pill\">Магазинов: {}</span>\
        <span class=\"pill pill-green\">Корзина: {} ({})</span>\
        <a class=\"btn btn-ghost btn-sm\" href=\"/api/state\">JSON API</a>\
        </div></header>",
        escape_html(&radius_badge),
        state.stores.len(),
        summary.item_count,
        escape_html(&format_kopecks(summary.total_kopecks))
    );
}

fn render_banners(html: &mut String, ctx: &ViewContext) {
    if let Some(err) = &ctx.error {
        let _res = write!(
            html,
            "<div class=\"banner banner-error\" role=\"alert\">{}</div>",
            escape_html(err)
        );
    }
    if let Some(notice) = &ctx.notice {
        let _res = write!(
            html,
            "<div class=\"banner banner-ok\" role=\"status\">{}</div>",
            escape_html(notice)
        );
    }
    for report in &ctx.reports {
        if let Some(warn) = &report.warning {
            let _res = write!(
                html,
                "<div class=\"banner banner-warn\"><strong>{}</strong>: {}</div>",
                escape_html(&report.provider),
                escape_html(warn)
            );
        }
    }
}

fn render_location_card(html: &mut String, state: &AppState, camera: MapCamera) {
    let default_addr = state.location.as_ref().map_or(
        "Санкт-Петербург, улица Подводника Кузьмина, 12",
        |pin| pin.query.as_str(),
    );
    let radius_km = state
        .location
        .as_ref()
        .map_or(DEFAULT_RADIUS_KM, |pin| pin.radius_km);

    html.push_str("<div class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>1. Метка и радиус поиска</h2>");
    if state.location.is_some() {
        html.push_str("<form method=\"post\" action=\"/location/clear\"><button class=\"btn btn-ghost btn-sm\" type=\"submit\">Сбросить метку</button></form>");
    }
    html.push_str("</div>");

    let _res = write!(
        html,
        "<form class=\"form-row\" method=\"post\" action=\"/location/set\">\
        <label class=\"field grow\"><span>Адрес</span>\
        <input type=\"text\" name=\"address\" value=\"{}\" placeholder=\"Санкт-Петербург, улица Подводника Кузьмина, 12\" required></label>\
        <label class=\"field field-sm\"><span>Радиус (км)</span>\
        <input type=\"number\" name=\"radius_km\" value=\"{radius_km:.1}\" min=\"0.1\" max=\"50\" step=\"0.1\" required></label>\
        <button class=\"btn btn-primary\" type=\"submit\">Поставить метку и найти</button>\
        </form>",
        escape_html(default_addr)
    );

    if let Some(pin) = &state.location {
        render_radius_presets(html, pin);
        let _res = write!(
            html,
            "<p class=\"muted loc-meta\"><strong>{}</strong> · {:.6}, {:.6}</p>",
            escape_html(&pin.display_name),
            pin.coords.lat,
            pin.coords.lon
        );
    }

    render_map_widget(html, state, camera);
    render_coords_form(html, state);
    html.push_str("</div>");
}

fn render_radius_presets(html: &mut String, pin: &LocationPin) {
    html.push_str("<div class=\"presets\"><span class=\"muted\">Быстрый радиус:</span>");
    for km in [0.5_f64, 1.0, 2.0, 2.5, 3.0, 5.0] {
        let active = (pin.radius_km - km).abs() < 0.05;
        let cls = if active {
            "btn btn-primary btn-xs"
        } else {
            "btn btn-ghost btn-xs"
        };
        let _res = write!(
            html,
            "<form method=\"post\" action=\"/location/radius\"><input type=\"hidden\" name=\"km\" value=\"{km}\"><button class=\"{cls}\" type=\"submit\">{km} км</button></form>"
        );
    }
    html.push_str("</div>");
}

fn render_map_widget(html: &mut String, state: &AppState, camera: MapCamera) {
    let radius_km = state
        .location
        .as_ref()
        .map_or(DEFAULT_RADIUS_KM, |pin| pin.radius_km);
    let viewport = build_viewport(camera);
    let pin_tag = state.location.as_ref().map_or_else(
        || "none".to_owned(),
        |pin| {
            format!(
                "{:.5}_{:.5}_{:.2}",
                pin.coords.lat, pin.coords.lon, pin.radius_km
            )
        },
    );
    let cache_bust = format!(
        "{:.5}_{:.5}_{}_{}_{}",
        camera.center.lat,
        camera.center.lon,
        camera.zoom,
        pin_tag,
        state.stores.len()
    );

    let _res = write!(
        html,
        "<div class=\"map-wrap\">\
        <div class=\"map-toolbar\">\
        <span class=\"pill pill-blue\">Кликните в любую точку карты, чтобы поставить метку</span>\
        <div class=\"btn-group\">\
        <form method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"-160\"><input type=\"hidden\" name=\"dy\" value=\"0\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" title=\"Сдвинуть влево\">←</button></form>\
        <form method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"0\"><input type=\"hidden\" name=\"dy\" value=\"-120\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" title=\"Сдвинуть вверх\">↑</button></form>\
        <form method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"0\"><input type=\"hidden\" name=\"dy\" value=\"120\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" title=\"Сдвинуть вниз\">↓</button></form>\
        <form method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"160\"><input type=\"hidden\" name=\"dy\" value=\"0\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" title=\"Сдвинуть вправо\">→</button></form>\
        <form method=\"post\" action=\"/map/zoom\"><input type=\"hidden\" name=\"delta\" value=\"-1\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" title=\"Отдалить\">−</button></form>\
        <span class=\"pill\">z{}</span>\
        <form method=\"post\" action=\"/map/zoom\"><input type=\"hidden\" name=\"delta\" value=\"1\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" title=\"Приблизить\">+</button></form>\
        <form method=\"post\" action=\"/map/center\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\">К метке</button></form>\
        </div></div>\
        <div class=\"map-stage\" style=\"width:{MAP_WIDTH}px;height:{MAP_HEIGHT}px;\">",
        camera.zoom
    );
    for tile in &viewport.tiles {
        let _res = write!(
            html,
            "<img class=\"map-tile\" src=\"https://tile.openstreetmap.org/{}/{}/{}.png\" alt=\"\" style=\"left:{:.1}px;top:{:.1}px;\" width=\"256\" height=\"256\" loading=\"lazy\">",
            tile.z, tile.x, tile.y, tile.left_px, tile.top_px
        );
    }
    let mapped_count = state
        .stores
        .iter()
        .filter(|store| store.coords.is_some())
        .count();
    let _res = write!(
        html,
        "<form class=\"map-click-form\" method=\"post\" action=\"/location/map-click\">\
        <input type=\"hidden\" name=\"view_lat\" value=\"{:.7}\">\
        <input type=\"hidden\" name=\"view_lon\" value=\"{:.7}\">\
        <input type=\"hidden\" name=\"view_zoom\" value=\"{}\">\
        <input type=\"hidden\" name=\"radius_km\" value=\"{:.2}\">\
        <input class=\"map-overlay-input\" type=\"image\" name=\"pt\" src=\"/map-overlay.svg?v={}\" width=\"{MAP_WIDTH}\" height=\"{MAP_HEIGHT}\" alt=\"Кликните по карте, чтобы поставить метку\">\
        </form>\
        <span class=\"map-attr\">© OpenStreetMap contributors</span>\
        </div>\
        <div class=\"map-legend\">\
        <span><i class=\"dot dot-red\"></i>Метка</span>\
        <span><i class=\"dot dot-green\"></i>Живой каталог (API)</span>\
        <span><i class=\"dot dot-amber\"></i>Локальные цены</span>\
        <span><i class=\"dot dot-slate\"></i>Найден в OSM</span>\
        <span class=\"muted\">На карте: {mapped_count} из {}</span>\
        </div></div>",
        camera.center.lat,
        camera.center.lon,
        camera.zoom,
        radius_km,
        cache_bust,
        state.stores.len()
    );
}

fn render_coords_form(html: &mut String, state: &AppState) {
    let coords = state.location.as_ref().map_or(
        Coordinates {
            lat: DEFAULT_SPB_LAT,
            lon: DEFAULT_SPB_LON,
        },
        |pin| pin.coords,
    );
    let radius_km = state
        .location
        .as_ref()
        .map_or(DEFAULT_RADIUS_KM, |pin| pin.radius_km);

    let _res = write!(
        html,
        "<details class=\"subpanel\"><summary>Или указать точные координаты вручную (lat / lon)</summary>\
        <form class=\"form-row\" method=\"post\" action=\"/location/coords\" style=\"margin-top:8px;\">\
        <label class=\"field field-md\"><span>Широта (lat)</span><input type=\"text\" name=\"lat\" value=\"{:.6}\" required></label>\
        <label class=\"field field-md\"><span>Долгота (lon)</span><input type=\"text\" name=\"lon\" value=\"{:.6}\" required></label>\
        <label class=\"field field-sm\"><span>Радиус (км)</span><input type=\"number\" name=\"radius_km\" value=\"{radius_km:.1}\" min=\"0.1\" max=\"50\" step=\"0.1\" required></label>\
        <button class=\"btn btn-primary btn-sm\" type=\"submit\">Поставить точку</button>\
        </form></details>",
        coords.lat, coords.lon
    );
}

fn render_products_card(html: &mut String, state: &AppState, ctx: &ViewContext) {
    let last_q = state.last_query.as_deref().unwrap_or("молоко");
    html.push_str("<div class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>2. Поиск и сравнение товаров</h2></div>");

    let _res = write!(
        html,
        "<form class=\"form-row\" method=\"post\" action=\"/products/search\">\
        <label class=\"field grow\"><span>Товар</span>\
        <input type=\"text\" name=\"query\" value=\"{}\" placeholder=\"молоко, вода, хлеб, сыр...\" required></label>\
        <label class=\"field field-md\"><span>Сортировка</span>\
        <select name=\"sort\">\
        <option value=\"price\">Сначала дешевле</option>\
        <option value=\"distance\">Сначала ближе</option>\
        <option value=\"store\">По магазину</option>\
        </select></label>\
        <input type=\"hidden\" name=\"store\" value=\"{}\">\
        <button class=\"btn btn-primary\" type=\"submit\">Найти и сравнить</button>\
        </form>",
        escape_html(last_q),
        escape_html(&ctx.store_filter)
    );

    render_quick_queries(html);

    if state.last_offers.is_empty() {
        html.push_str("<p class=\"muted\">Введите запрос выше (например, «молоко» или «вода»), чтобы агрегировать предложения из ближайших магазинов.</p>");
    } else {
        let comparison = compare_offers_by_store(&state.last_offers);
        render_comparison_block(html, &comparison);
        render_offers_table(html, &state.last_offers);
    }

    html.push_str("</div>");
}

fn render_quick_queries(html: &mut String) {
    html.push_str("<div class=\"presets\"><span class=\"muted\">Быстрый поиск:</span>");
    for sample in ["молоко", "вода", "хлеб", "сыр", "масло"] {
        let _res = write!(
            html,
            "<form method=\"post\" action=\"/products/search\"><input type=\"hidden\" name=\"query\" value=\"{sample}\"><input type=\"hidden\" name=\"sort\" value=\"price\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\">{sample}</button></form>"
        );
    }
    html.push_str("</div>");
}

fn render_comparison_block(html: &mut String, rows: &[StoreComparisonRow]) {
    if rows.is_empty() {
        return;
    }
    html.push_str(
        "<div class=\"compare-box\"><h3>Где дешевле по магазинам</h3><div class=\"compare-grid\">",
    );
    for (idx, row) in rows.iter().enumerate() {
        let best_cls = if idx == 0 {
            "compare-item compare-best"
        } else {
            "compare-item"
        };
        let badge = if idx == 0 {
            "<span class=\"pill pill-green\">ЛУЧШАЯ ЦЕНА</span>"
        } else {
            ""
        };
        let _res = write!(
            html,
            "<div class=\"{best_cls}\">\
            <div class=\"compare-top\"><strong>{}</strong>{badge}</div>\
            <div class=\"compare-price\">{}</div>\
            <div class=\"muted small\">{} · {:.2} км · {} предл.</div>\
            <div class=\"small\">{}</div>\
            </div>",
            escape_html(&row.store_name),
            escape_html(&format_kopecks(row.cheapest_price_kopecks)),
            escape_html(&row.store_address),
            row.store_distance_km,
            row.matching_offers,
            escape_html(&row.cheapest_product_name)
        );
    }
    html.push_str("</div></div>");
}

fn render_offers_table(html: &mut String, offers: &[ProductOffer]) {
    html.push_str("<div class=\"table-wrap\"><table class=\"data-table\"><thead><tr>");
    html.push_str("<th>Цена</th><th>Товар</th><th>Магазин</th><th>В корзину</th>");
    html.push_str("</tr></thead><tbody>");

    for offer in offers.iter().take(40) {
        let regular_html = offer
            .regular_price_kopecks
            .filter(|regular| *regular > offer.price_kopecks)
            .map_or_else(String::new, |regular| {
                format!(
                    "<div class=\"strike\">{}</div>",
                    escape_html(&format_kopecks(regular))
                )
            });
        let disc_html = offer
            .discount_percent
            .filter(|pct| *pct > 0)
            .map_or_else(String::new, |pct| {
                format!(" <span class=\"pill pill-amber\">-{pct}%</span>")
            });
        let unit_html = offer.unit.as_deref().map_or_else(String::new, |u| {
            format!(" <span class=\"muted\">({})</span>", escape_html(u))
        });

        let _res = write!(
            html,
            "<tr>\
            <td class=\"nowrap\"><strong>{}</strong>{disc_html}{regular_html}</td>\
            <td>{}{unit_html}<div class=\"small muted\">{}</div></td>\
            <td><strong>{}</strong><div class=\"small muted\">{} · {:.2} км</div></td>\
            <td><form class=\"inline-add\" method=\"post\" action=\"/cart/add\">\
            <input type=\"hidden\" name=\"offer\" value=\"{}\">\
            <input class=\"qty-input\" type=\"number\" name=\"qty\" value=\"1\" min=\"1\" max=\"99\" aria-label=\"Количество\">\
            <input class=\"note-input\" type=\"text\" name=\"note\" placeholder=\"заметка\">\
            <button class=\"btn btn-primary btn-sm\" type=\"submit\">+ В корзину</button>\
            </form></td>\
            </tr>",
            escape_html(&format_kopecks(offer.price_kopecks)),
            escape_html(&offer.name),
            escape_html(&offer.source),
            escape_html(&offer.store_name),
            escape_html(&offer.store_address),
            offer.store_distance_km,
            escape_html(&offer.offer_id)
        );
    }

    html.push_str("</tbody></table></div>");
}

fn render_stores_card(html: &mut String, state: &AppState, ctx: &ViewContext) {
    html.push_str("<div class=\"card\">");
    html.push_str(
        "<div class=\"card-head\"><h2>3. Магазины в радиусе</h2><div class=\"btn-group\">",
    );
    html.push_str("<form method=\"post\" action=\"/stores/refresh\"><button class=\"btn btn-primary btn-sm\" type=\"submit\">Обновить магазины</button></form>");
    if !state.stores.is_empty() {
        html.push_str("<form method=\"post\" action=\"/stores/clear\"><button class=\"btn btn-ghost btn-sm\" type=\"submit\">Очистить список</button></form>");
    }
    html.push_str("</div></div>");

    let checked_attr = if ctx.catalog_only { " checked" } else { "" };
    let _res = write!(
        html,
        "<form class=\"form-row\" method=\"get\" action=\"/\">\
        <label class=\"field grow\"><span>Фильтр по названию/бренду</span>\
        <input type=\"text\" name=\"brand\" value=\"{}\" placeholder=\"Лента, Пятёрочка, Магнит...\"></label>\
        <label class=\"check-field\"><input type=\"checkbox\" name=\"catalog_only\" value=\"1\"{checked_attr}><span>Только с каталогом</span></label>\
        <button class=\"btn btn-ghost btn-sm\" type=\"submit\">Применить</button>\
        <a class=\"btn btn-ghost btn-sm\" href=\"/\">Сброс</a>\
        </form>",
        escape_html(&ctx.brand_filter)
    );

    let brand_needle = ctx.brand_filter.trim().to_lowercase();
    let filtered: Vec<&Store> = state
        .stores
        .iter()
        .filter(|store| {
            (!ctx.catalog_only || store.capability != CatalogCapability::DiscoveryOnly)
                && (brand_needle.is_empty()
                    || store.name.to_lowercase().contains(&brand_needle)
                    || store
                        .brand
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(&brand_needle)))
        })
        .collect();

    let _res = write!(
        html,
        "<p class=\"muted small\">Показано {} из {} найденных магазинов (до 25 в таблице).</p>",
        filtered.len().min(25),
        state.stores.len()
    );

    if !filtered.is_empty() {
        render_stores_table(html, &filtered);
    }

    render_manual_prices_section(html, state);
    html.push_str("</div>");
}

fn render_stores_table(html: &mut String, stores: &[&Store]) {
    html.push_str("<div class=\"table-wrap\"><table class=\"data-table\"><thead><tr>");
    html.push_str("<th>Расстояние</th><th>Магазин</th><th>Статус</th><th>ID</th>");
    html.push_str("</tr></thead><tbody>");

    for store in stores.iter().take(25) {
        let cap_cls = match store.capability {
            CatalogCapability::LiveApi => "pill pill-green",
            CatalogCapability::LocalCatalog | CatalogCapability::OpenPrices => "pill pill-amber",
            CatalogCapability::DiscoveryOnly => "pill",
        };
        let coord_badge = if store.coords.is_some() {
            ""
        } else {
            " <span class=\"pill\">нет координат</span>"
        };
        let _res = write!(
            html,
            "<tr>\
            <td class=\"nowrap\">{:.2} км</td>\
            <td><strong>{}</strong><div class=\"small muted\">{}</div></td>\
            <td><span class=\"{cap_cls}\">{}</span>{coord_badge}</td>\
            <td class=\"mono small\">{}</td>\
            </tr>",
            store.distance_km,
            escape_html(&store.name),
            escape_html(&store.address),
            escape_html(&store.capability.to_string()),
            escape_html(&store.id)
        );
    }

    html.push_str("</tbody></table></div>");
}

fn render_manual_prices_section(html: &mut String, state: &AppState) {
    html.push_str("<details class=\"subpanel\"><summary>Добавить или удалить локальную цену для любого найденного магазина</summary>");
    if state.stores.is_empty() {
        html.push_str(
            "<p class=\"muted small\">Сначала поставьте метку и подберите ближайшие магазины.</p>",
        );
    } else {
        html.push_str("<form class=\"form-stack\" method=\"post\" action=\"/price/set\">");
        html.push_str(
            "<label class=\"field\"><span>Магазин</span><select name=\"store\" required>",
        );
        for store in state.stores.iter().take(60) {
            let _res = write!(
                html,
                "<option value=\"{}\">{} ({:.2} км) — {}</option>",
                escape_html(&store.id),
                escape_html(&store.name),
                store.distance_km,
                escape_html(&store.address)
            );
        }
        html.push_str("</select></label>");
        html.push_str("<div class=\"form-row\">\
            <label class=\"field grow\"><span>Название товара</span><input type=\"text\" name=\"name\" placeholder=\"Молоко 2.5% 1л\" required></label>\
            <label class=\"field field-sm\"><span>Цена (₽)</span><input type=\"text\" name=\"price\" placeholder=\"79.90\" required></label>\
            <label class=\"field field-sm\"><span>Фасовка</span><input type=\"text\" name=\"unit\" placeholder=\"1л\"></label>\
            <button class=\"btn btn-primary btn-sm\" type=\"submit\">Сохранить цену</button>\
            </div></form>");
    }

    render_manual_prices_list(html, &state.manual_prices);
    html.push_str("</details>");
}

fn render_manual_prices_list(html: &mut String, prices: &[ManualPrice]) {
    if prices.is_empty() {
        return;
    }
    html.push_str("<ul class=\"compact-list\">");
    for entry in prices {
        let _res = write!(
            html,
            "<li><span><strong>{}</strong> — {} <span class=\"muted\">({})</span></span>\
            <form method=\"post\" action=\"/price/remove\"><input type=\"hidden\" name=\"id\" value=\"{}\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\">Удалить</button></form></li>",
            escape_html(&entry.product_name),
            escape_html(&format_kopecks(entry.price_kopecks)),
            escape_html(&entry.store_id),
            escape_html(&entry.id)
        );
    }
    html.push_str("</ul>");
}

fn render_cart_card(html: &mut String, state: &AppState, summary: &CartSummary) {
    html.push_str("<div class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>Корзина-заметки</h2><div class=\"btn-group\">");
    if summary.undo_available > 0 {
        let _res = write!(
            html,
            "<form method=\"post\" action=\"/cart/undo\"><button class=\"btn btn-ghost btn-sm\" type=\"submit\">Отменить ({})</button></form>",
            summary.undo_available
        );
    }
    if !summary.groups.is_empty() {
        html.push_str("<form method=\"post\" action=\"/cart/clear\"><button class=\"btn btn-danger btn-sm\" type=\"submit\">Очистить</button></form>");
    }
    html.push_str("</div></div>");

    let _res = write!(
        html,
        "<div class=\"kpi-grid\">\
        <div class=\"kpi\"><span>Итого</span><strong>{}</strong></div>\
        <div class=\"kpi\"><span>Осталось</span><strong>{}</strong></div>\
        <div class=\"kpi\"><span>Экономия</span><strong>{}</strong></div>\
        <div class=\"kpi\"><span>Взято</span><strong>{}/{}</strong></div>\
        </div>",
        escape_html(&format_kopecks(summary.total_kopecks)),
        escape_html(&format_kopecks(summary.remaining_kopecks)),
        escape_html(&format_kopecks(summary.total_savings_kopecks)),
        summary.checked_count,
        summary.item_count
    );

    if summary.groups.is_empty() {
        html.push_str("<p class=\"muted\">Корзина пуста. Добавьте товары из результатов поиска или импортируйте хеш ниже.</p>");
    } else {
        for group in &summary.groups {
            render_cart_group(html, group);
        }
    }

    render_cart_custom_add(html, state);
    html.push_str("</div>");
}

fn render_cart_group(html: &mut String, group: &CartStoreGroup) {
    let dist = group
        .store_distance_km
        .map_or_else(String::new, |km| format!(" · {km:.2} км"));
    let _res = write!(
        html,
        "<div class=\"store-group\"><div class=\"store-group-head\"><div><strong>{}</strong><div class=\"small muted\">{}{dist}</div></div><span class=\"pill\">{}</span></div><ul class=\"cart-list\">",
        escape_html(&group.store_name),
        escape_html(&group.store_address),
        escape_html(&format_kopecks(group.subtotal_kopecks))
    );

    for item in &group.items {
        let toggle_action = if item.checked {
            "/cart/uncheck"
        } else {
            "/cart/check"
        };
        let check_mark = if item.checked { "✓" } else { "" };
        let item_cls = if item.checked {
            "cart-item is-checked"
        } else {
            "cart-item"
        };
        let note_html = item.note.as_deref().map_or_else(String::new, |n| {
            format!(
                "<div class=\"small muted\">Заметка: {}</div>",
                escape_html(n)
            )
        });
        let dec_qty = item.quantity.saturating_sub(1);
        let inc_qty = item.quantity.saturating_add(1);

        let _res = write!(
            html,
            "<li class=\"{item_cls}\">\
            <form method=\"post\" action=\"{toggle_action}\"><input type=\"hidden\" name=\"item\" value=\"{}\"><button class=\"check-btn\" type=\"submit\" aria-label=\"Отметить\">{check_mark}</button></form>\
            <div class=\"cart-item-body\"><div class=\"cart-item-title\">{}</div>{note_html}\
            <div class=\"small muted\">{} × {} = <strong>{}</strong></div></div>\
            <div class=\"cart-item-actions\">\
            <form method=\"post\" action=\"/cart/set-qty\"><input type=\"hidden\" name=\"item\" value=\"{}\"><input type=\"hidden\" name=\"qty\" value=\"{dec_qty}\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\">−</button></form>\
            <form method=\"post\" action=\"/cart/set-qty\"><input type=\"hidden\" name=\"item\" value=\"{}\"><input type=\"hidden\" name=\"qty\" value=\"{inc_qty}\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\">+</button></form>\
            <form method=\"post\" action=\"/cart/remove\"><input type=\"hidden\" name=\"item\" value=\"{}\"><button class=\"btn btn-ghost btn-xs\" type=\"submit\" aria-label=\"Удалить\">✕</button></form>\
            </div></li>",
            escape_html(&item.id),
            escape_html(&item.product_name),
            item.quantity,
            escape_html(&format_kopecks(item.price_kopecks)),
            escape_html(&format_kopecks(item.line_total_kopecks())),
            escape_html(&item.id),
            escape_html(&item.id),
            escape_html(&item.id)
        );
    }

    html.push_str("</ul></div>");
}

fn render_cart_custom_add(html: &mut String, state: &AppState) {
    if state.stores.is_empty() {
        return;
    }
    html.push_str(
        "<details class=\"subpanel\"><summary>+ Добавить заметку вручную в корзину</summary>",
    );
    html.push_str("<form class=\"form-stack\" method=\"post\" action=\"/cart/add-custom\">");
    html.push_str("<label class=\"field\"><span>Магазин</span><select name=\"store\" required>");
    for store in state.stores.iter().take(60) {
        let _res = write!(
            html,
            "<option value=\"{}\">{} ({:.2} км)</option>",
            escape_html(&store.id),
            escape_html(&store.name),
            store.distance_km
        );
    }
    html.push_str("</select></label>\
        <label class=\"field\"><span>Товар</span><input type=\"text\" name=\"name\" placeholder=\"Хлеб, овощи...\" required></label>\
        <div class=\"form-row\">\
        <label class=\"field grow\"><span>Цена (₽)</span><input type=\"text\" name=\"price\" placeholder=\"65.00\" required></label>\
        <label class=\"field field-xs\"><span>Кол-во</span><input type=\"number\" name=\"qty\" value=\"1\" min=\"1\" max=\"99\"></label>\
        </div>\
        <label class=\"field\"><span>Заметка</span><input type=\"text\" name=\"note\" placeholder=\"опционально\"></label>\
        <button class=\"btn btn-primary btn-sm\" type=\"submit\">Добавить в корзину</button>\
        </form></details>");
}

fn render_share_card(html: &mut String, share_hash: Option<&str>, ctx: &ViewContext) {
    html.push_str("<div class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>Поделиться через хеш</h2></div>");

    if let Some(hash) = share_hash {
        let _res = write!(
            html,
            "<div class=\"field\"><span>Хеш текущей корзины ({} симв.) — скопируйте и передайте другому</span>\
            <textarea class=\"hash-box\" readonly rows=\"4\">{}</textarea></div>",
            hash.len(),
            escape_html(hash)
        );
        if !ctx.origin_url.is_empty() {
            let link = format!("{}/?inspect_hash={hash}", ctx.origin_url);
            let _res = write!(
                html,
                "<p class=\"small muted\">Локальная ссылка-предпросмотр: <a href=\"/?inspect_hash={}\">открыть</a> · <span class=\"mono\">{}</span></p>",
                escape_html(hash),
                escape_html(&link)
            );
        }
    }

    if let (Some(raw_hash), Some(decoded)) = (&ctx.inspected_hash, &ctx.inspected_cart) {
        render_inspected_preview(html, raw_hash, decoded);
    }

    let prefill = ctx.inspected_hash.as_deref().unwrap_or("");
    let _res = write!(
        html,
        "<form class=\"form-stack\" method=\"post\" action=\"/cart/share-action\">\
        <label class=\"field\"><span>Вставить чужой хеш (или ссылку с #cart=...)</span>\
        <textarea class=\"hash-box\" name=\"hash\" rows=\"3\" placeholder=\"zm1....\" required>{}</textarea></label>\
        <label class=\"check-field\"><input type=\"checkbox\" name=\"apply_location\" value=\"1\" checked><span>Также применить метку и радиус из хеша</span></label>\
        <div class=\"btn-group\">\
        <button class=\"btn btn-ghost btn-sm\" type=\"submit\" name=\"op\" value=\"inspect\">Предпросмотр</button>\
        <button class=\"btn btn-primary btn-sm\" type=\"submit\" name=\"op\" value=\"replace\">Заменить корзину</button>\
        <button class=\"btn btn-ghost btn-sm\" type=\"submit\" name=\"op\" value=\"merge\">Объединить</button>\
        </div></form>",
        escape_html(prefill)
    );

    html.push_str("</div>");
}

fn render_inspected_preview(html: &mut String, raw_hash: &str, decoded: &DecodedSharedCart) {
    let total_kopecks = decoded.items.iter().fold(0u64, |acc, item| {
        acc.saturating_add(item.line_total_kopecks())
    });
    let _res = write!(
        html,
        "<div class=\"preview-box\"><div class=\"card-head\"><strong>Предпросмотр хеша ({} поз., {})</strong>\
        <a class=\"btn btn-ghost btn-xs\" href=\"/\">Закрыть</a></div>",
        decoded.items.len(),
        escape_html(&format_kopecks(total_kopecks))
    );
    if let Some(loc) = &decoded.location {
        let _res = write!(
            html,
            "<div class=\"small muted\">Метка: {} (радиус {:.2} км)</div>",
            escape_html(&loc.display_name),
            loc.radius_km
        );
    }
    html.push_str("<ul class=\"compact-list\">");
    for item in &decoded.items {
        let _res = write!(
            html,
            "<li><span>{} × {} — <strong>{}</strong></span><span class=\"muted small\">{}</span></li>",
            item.quantity,
            escape_html(&format_kopecks(item.price_kopecks)),
            escape_html(&item.product_name),
            escape_html(&item.store_name)
        );
    }
    let _res = write!(
        html,
        "</ul><form class=\"btn-group\" method=\"post\" action=\"/cart/share-action\">\
        <input type=\"hidden\" name=\"hash\" value=\"{}\">\
        <input type=\"hidden\" name=\"apply_location\" value=\"1\">\
        <button class=\"btn btn-primary btn-sm\" type=\"submit\" name=\"op\" value=\"replace\">Импортировать (заменить)</button>\
        <button class=\"btn btn-ghost btn-sm\" type=\"submit\" name=\"op\" value=\"merge\">Добавить к текущей</button>\
        </form></div>",
        escape_html(raw_hash)
    );
}

const STYLESHEET: &str = "\
*{box-sizing:border-box}\
body{margin:0;font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;background:#f1f5f9;color:#0f172a;line-height:1.45}\
.shell{max-width:1360px;margin:0 auto;padding:16px}\
.topbar{display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:12px;background:#ffffff;border:1px solid #e2e8f0;border-radius:14px;padding:14px 18px;margin-bottom:14px}\
.topbar h1{margin:0;font-size:1.35rem;letter-spacing:-0.02em}\
.subtitle{margin:2px 0 0;font-size:.85rem;color:#64748b}\
.topbar-meta{display:flex;flex-wrap:wrap;align-items:center;gap:8px}\
.layout{display:grid;grid-template-columns:minmax(0,1.45fr) minmax(320px,0.95fr);gap:16px;align-items:start}\
@media(max-width:980px){.layout{grid-template-columns:1fr}}\
.col-main,.col-side{display:flex;flex-direction:column;gap:16px}\
.col-side{position:sticky;top:14px}\
@media(max-width:980px){.col-side{position:static}}\
.card{background:#ffffff;border:1px solid #e2e8f0;border-radius:14px;padding:16px;box-shadow:0 1px 2px rgba(15,23,42,.04)}\
.card-head{display:flex;justify-content:space-between;align-items:center;gap:10px;margin-bottom:12px;flex-wrap:wrap}\
.card h2{margin:0;font-size:1.08rem}\
.card h3{margin:0 0 8px;font-size:.95rem}\
.banner{padding:10px 14px;border-radius:10px;margin-bottom:10px;font-size:.9rem;border:1px solid transparent}\
.banner-ok{background:#ecfdf5;color:#065f46;border-color:#a7f3d0}\
.banner-warn{background:#fffbeb;color:#92400e;border-color:#fde68a}\
.banner-error{background:#fef2f2;color:#991b1b;border-color:#fecaca}\
.form-row{display:flex;flex-wrap:wrap;gap:8px;align-items:flex-end;margin-bottom:10px}\
.form-stack{display:flex;flex-direction:column;gap:8px;margin-top:8px}\
.field{display:flex;flex-direction:column;gap:4px;font-size:.82rem;color:#334155}\
.grow{flex:1 1 200px}\
.field-md{flex:0 0 160px}\
.field-sm{flex:0 0 104px}\
.field-xs{flex:0 0 74px}\
input[type=text],input[type=number],select,textarea{width:100%;padding:8px 10px;border:1px solid #cbd5e1;border-radius:8px;font:inherit;font-size:.9rem;background:#fff;color:#0f172a}\
input:focus,select:focus,textarea:focus{outline:2px solid #2563eb;outline-offset:1px;border-color:#2563eb}\
.check-field{display:inline-flex;align-items:center;gap:6px;font-size:.84rem;color:#334155;cursor:pointer}\
.btn{display:inline-flex;align-items:center;justify-content:center;gap:4px;border-radius:8px;border:1px solid #cbd5e1;padding:8px 12px;font:inherit;font-size:.86rem;font-weight:600;cursor:pointer;text-decoration:none;background:#fff;color:#0f172a}\
.btn:hover{background:#f8fafc}\
.btn-primary{background:#2563eb;border-color:#2563eb;color:#fff}\
.btn-primary:hover{background:#1d4ed8}\
.btn-danger{background:#fff;border-color:#fca5a5;color:#b91c1c}\
.btn-danger:hover{background:#fef2f2}\
.btn-ghost{background:#f8fafc;border-color:#e2e8f0;color:#334155}\
.btn-sm{padding:6px 10px;font-size:.82rem}\
.btn-xs{padding:3px 8px;font-size:.78rem}\
.btn-group{display:flex;flex-wrap:wrap;gap:6px;align-items:center}\
.presets{display:flex;flex-wrap:wrap;gap:6px;align-items:center;margin:6px 0 10px}\
.presets form{margin:0}\
.pill{display:inline-block;padding:2px 8px;border-radius:999px;font-size:.74rem;font-weight:600;background:#f1f5f9;color:#334155;white-space:nowrap}\
.pill-blue{background:#dbeafe;color:#1d4ed8}\
.pill-green{background:#d1fae5;color:#065f46}\
.pill-amber{background:#fef3c7;color:#92400e}\
.muted{color:#64748b}\
.small{font-size:.8rem}\
.mono{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;word-break:break-all}\
.nowrap{white-space:nowrap}\
.strike{font-size:.76rem;color:#94a3b8;text-decoration:line-through}\
.loc-meta{margin:6px 0 10px;font-size:.84rem}\
.map-wrap{display:flex;flex-direction:column;gap:8px;align-items:flex-start;overflow-x:auto}\
.map-toolbar{display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:8px;width:520px;max-width:100%}\
.map-toolbar form{margin:0}\
.map-stage{position:relative;border-radius:10px;overflow:hidden;border:2px solid #cbd5e1;background:#e2e8f0;flex-shrink:0;transition:border-color .15s,box-shadow .15s}\
.map-stage:hover{border-color:#2563eb;box-shadow:0 0 0 3px rgba(37,99,235,.15)}\
.map-tile{position:absolute;display:block;pointer-events:none;user-select:none}\
.map-click-form{position:absolute;inset:0;margin:0}\
.map-overlay-input{display:block;width:100%;height:100%;cursor:crosshair;background:transparent;border:0;padding:0}\
.map-attr{position:absolute;right:6px;bottom:6px;background:rgba(255,255,255,.85);padding:2px 6px;border-radius:4px;font-size:.7rem;color:#334155;pointer-events:none}\
.map-legend{display:flex;flex-wrap:wrap;gap:12px;font-size:.78rem;align-items:center}\
.dot{display:inline-block;width:9px;height:9px;border-radius:50%;margin-right:5px;vertical-align:middle}\
.dot-red{background:#dc2626}.dot-green{background:#059669}.dot-amber{background:#d97706}.dot-slate{background:#475569}\
.compare-box{background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin:10px 0 12px}\
.compare-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:8px}\
.compare-item{background:#fff;border:1px solid #e2e8f0;border-radius:8px;padding:10px}\
.compare-best{border-color:#10b981;background:#f0fdf4}\
.compare-top{display:flex;justify-content:space-between;align-items:center;gap:6px;font-size:.86rem}\
.compare-price{font-size:1.15rem;font-weight:700;margin:4px 0}\
.table-wrap{overflow-x:auto}\
.data-table{width:100%;border-collapse:collapse;font-size:.86rem}\
.data-table th,.data-table td{text-align:left;padding:8px 6px;border-bottom:1px solid #e2e8f0;vertical-align:top}\
.data-table th{font-size:.76rem;text-transform:uppercase;letter-spacing:.03em;color:#64748b}\
.inline-add{display:flex;gap:4px;align-items:center;flex-wrap:wrap}\
.qty-input{width:54px !important;padding:5px 6px !important}\
.note-input{width:108px !important;padding:5px 7px !important}\
.kpi-grid{display:grid;grid-template-columns:repeat(2,1fr);gap:8px;margin-bottom:12px}\
.kpi{background:#f8fafc;border:1px solid #e2e8f0;border-radius:8px;padding:8px 10px;display:flex;flex-direction:column}\
.kpi span{font-size:.75rem;color:#64748b}\
.kpi strong{font-size:1rem}\
.store-group{border:1px solid #e2e8f0;border-radius:10px;padding:10px;margin-bottom:10px;background:#fcfdff}\
.store-group-head{display:flex;justify-content:space-between;align-items:flex-start;gap:8px;margin-bottom:8px}\
.cart-list,.compact-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:6px}\
.cart-item{display:flex;gap:8px;align-items:flex-start;padding:6px;border-radius:8px;background:#fff;border:1px solid #f1f5f9}\
.cart-item.is-checked{opacity:.65}\
.cart-item.is-checked .cart-item-title{text-decoration:line-through}\
.cart-item-body{flex:1;min-width:0}\
.cart-item-title{font-size:.88rem;font-weight:600}\
.cart-item-actions{display:flex;gap:3px;flex-shrink:0}\
.check-btn{width:24px;height:24px;border-radius:6px;border:1px solid #94a3b8;background:#fff;cursor:pointer;font-weight:700;color:#059669;padding:0}\
.compact-list li{display:flex;justify-content:space-between;align-items:center;gap:8px;font-size:.82rem;padding:4px 0;border-bottom:1px solid #f1f5f9}\
.subpanel{margin-top:12px;border-top:1px solid #e2e8f0;padding-top:10px}\
.subpanel summary{cursor:pointer;font-size:.86rem;font-weight:600;color:#1d4ed8}\
.hash-box{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;font-size:.78rem;resize:vertical}\
.preview-box{background:#eff6ff;border:1px solid #bfdbfe;border-radius:10px;padding:10px;margin:10px 0}\
";

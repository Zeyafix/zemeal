use std::fmt::Write as _;

use crate::cart::{CartItem, CartSummary};
use crate::geo::{Coordinates, DEFAULT_RADIUS_KM, LocationPin};
use crate::model::{
    CatalogCapability, ManualPrice, ProductCategory, ProductOffer, ProviderReport, Store,
    StoreComparisonRow, format_kopecks, sanitize_https_url,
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
    pub category_filter: String,
    pub offer_store_filter: String,
    pub offer_category_filter: String,
    pub cart_category_filter: String,
    pub selected_sort: String,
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
    html.push_str("<title>ZeMeal</title>");
    html.push_str("<style>");
    html.push_str(STYLESHEET);
    html.push_str("</style><script src=\"/app.js\" defer></script></head><body>");

    render_map_hero(&mut html, state, ctx.camera, &summary);

    html.push_str("<div id=\"workspace\" class=\"workspace\">");
    render_location_bar(&mut html, state, ctx);
    render_banners(&mut html, ctx);

    html.push_str("<main class=\"layout\">");
    html.push_str("<section class=\"col-main\">");
    render_products_card(&mut html, state, ctx);
    render_stores_card(&mut html, state, ctx);
    html.push_str("</section>");

    html.push_str("<aside class=\"col-side\">");
    render_cart_card(&mut html, state, &summary, ctx);
    render_share_card(&mut html, share_hash.as_deref(), ctx);
    html.push_str("</aside>");
    html.push_str("</main></div></body></html>");
    html
}

fn render_map_hero(html: &mut String, state: &AppState, camera: MapCamera, summary: &CartSummary) {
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
    let mapped_count = state
        .stores
        .iter()
        .filter(|store| store.coords.is_some())
        .count();
    let radius_badge = state.location.as_ref().map_or_else(
        || "Без метки".to_owned(),
        |pin| format!("{:.1} км", pin.radius_km),
    );

    let _res = write!(
        html,
        "<section id=\"map-hero\" class=\"map-hero\" style=\"height:{MAP_HEIGHT}px;\">\
        <div id=\"map-hud\" class=\"map-overlay map-tl\">\
        <strong class=\"brand\">ZeMeal</strong>\
        <span class=\"tag tag-blue\">{}</span>\
        <span class=\"tag\">Магазины: {mapped_count}/{}</span>\
        <span class=\"tag tag-green\">Корзина: {} · {}</span>\
        </div>\
        <div class=\"map-overlay map-tr\">\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"-240\"><input type=\"hidden\" name=\"dy\" value=\"0\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Влево\">←</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"0\"><input type=\"hidden\" name=\"dy\" value=\"-140\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Вверх\">↑</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"0\"><input type=\"hidden\" name=\"dy\" value=\"140\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Вниз\">↓</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"240\"><input type=\"hidden\" name=\"dy\" value=\"0\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Вправо\">→</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/zoom\"><input type=\"hidden\" name=\"delta\" value=\"-1\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Отдалить\">−</button></form>\
        <span class=\"tag\">z{}</span>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/zoom\"><input type=\"hidden\" name=\"delta\" value=\"1\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Приблизить\">+</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/center\"><button class=\"btn btn-map\" type=\"submit\">К метке</button></form>\
        <a class=\"btn btn-map\" href=\"/api/state\">JSON</a>\
        </div>\
        <div class=\"map-stage\" style=\"width:{MAP_WIDTH}px;height:{MAP_HEIGHT}px;\">",
        escape_html(&radius_badge),
        state.stores.len(),
        summary.item_count,
        escape_html(&format_kopecks(summary.total_kopecks)),
        camera.zoom
    );

    for tile in &viewport.tiles {
        let _res = write!(
            html,
            "<img class=\"map-tile\" src=\"https://tile.openstreetmap.org/{}/{}/{}.png\" alt=\"\" style=\"left:{:.1}px;top:{:.1}px;\" width=\"256\" height=\"256\" loading=\"lazy\">",
            tile.z, tile.x, tile.y, tile.left_px, tile.top_px
        );
    }

    let _res = write!(
        html,
        "<form class=\"map-click-form\" method=\"post\" action=\"/location/map-click\">\
        <input type=\"hidden\" name=\"view_lat\" value=\"{:.7}\">\
        <input type=\"hidden\" name=\"view_lon\" value=\"{:.7}\">\
        <input type=\"hidden\" name=\"view_zoom\" value=\"{}\">\
        <input type=\"hidden\" name=\"radius_km\" value=\"{:.2}\">\
        <input class=\"map-overlay-input\" type=\"image\" name=\"pt\" src=\"/map-overlay.svg?v={}\" width=\"{MAP_WIDTH}\" height=\"{MAP_HEIGHT}\" alt=\"Карта\">\
        </form>\
        </div>\
        <div class=\"map-overlay map-bl\">\
        <span><i class=\"dot dot-red\"></i>Метка</span>\
        <span><i class=\"dot dot-green\"></i>Каталог</span>\
        <span><i class=\"dot dot-amber\"></i>Свои цены</span>\
        <span><i class=\"dot dot-slate\"></i>OSM</span>\
        </div>\
        <span class=\"map-attr\">© OpenStreetMap</span>\
        </section>",
        camera.center.lat, camera.center.lon, camera.zoom, radius_km, cache_bust
    );
}

fn render_location_bar(html: &mut String, state: &AppState, ctx: &ViewContext) {
    let default_addr = state.location.as_ref().map_or(
        "Санкт-Петербург, улица Подводника Кузьмина, 12",
        |pin| pin.query.as_str(),
    );
    let radius_km = state
        .location
        .as_ref()
        .map_or(DEFAULT_RADIUS_KM, |pin| pin.radius_km);

    html.push_str("<div class=\"card bar-card\">");
    let _res = write!(
        html,
        "<div class=\"bar-top\">\
        <form data-partial=\"all\" class=\"row grow\" method=\"post\" action=\"/location/set\">\
        <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">\
        <input class=\"grow\" type=\"text\" name=\"address\" value=\"{}\" placeholder=\"Адрес\" aria-label=\"Адрес\" required>\
        <input class=\"w-radius\" type=\"number\" name=\"radius_km\" value=\"{radius_km:.1}\" min=\"0.1\" max=\"50\" step=\"0.1\" aria-label=\"Радиус км\" required>\
        <button class=\"btn btn-primary\" type=\"submit\">Найти магазины</button>\
        </form>",
        escape_html(&ctx.cart_category_filter),
        escape_html(default_addr)
    );

    if let Some(pin) = &state.location {
        render_radius_presets(html, pin, ctx);
        let _res = write!(
            html,
            "<form data-partial=\"all\" method=\"post\" action=\"/location/clear\">\
            <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">\
            <button class=\"btn btn-ghost\" type=\"submit\">Сбросить</button></form>",
            escape_html(&ctx.cart_category_filter)
        );
    }
    html.push_str("</div>");

    if let Some(pin) = &state.location {
        let _res = write!(
            html,
            "<div class=\"addr-line\">{}</div>",
            escape_html(&pin.display_name)
        );
    }

    render_coords_form(html, state, ctx);
    html.push_str("</div>");
}

fn render_radius_presets(html: &mut String, pin: &LocationPin, ctx: &ViewContext) {
    html.push_str("<div class=\"group\">");
    for km in [0.5_f64, 1.0, 2.0, 2.5, 3.0, 5.0] {
        let active = (pin.radius_km - km).abs() < 0.05;
        let cls = if active {
            "btn btn-primary"
        } else {
            "btn btn-ghost"
        };
        let _res = write!(
            html,
            "<form data-partial=\"all\" method=\"post\" action=\"/location/radius\">\
            <input type=\"hidden\" name=\"km\" value=\"{km}\">\
            <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">\
            <button class=\"{cls}\" type=\"submit\">{km} км</button></form>",
            escape_html(&ctx.cart_category_filter)
        );
    }
    html.push_str("</div>");
}

fn render_coords_form(html: &mut String, state: &AppState, ctx: &ViewContext) {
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
        "<details class=\"drawer\"><summary>Координаты</summary>\
        <form data-partial=\"all\" class=\"row mt-8\" method=\"post\" action=\"/location/coords\">\
        <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">\
        <input class=\"w-coord\" type=\"text\" name=\"lat\" value=\"{:.6}\" aria-label=\"Широта\" required>\
        <input class=\"w-coord\" type=\"text\" name=\"lon\" value=\"{:.6}\" aria-label=\"Долгота\" required>\
        <input class=\"w-radius\" type=\"number\" name=\"radius_km\" value=\"{radius_km:.1}\" min=\"0.1\" max=\"50\" step=\"0.1\" aria-label=\"Радиус км\" required>\
        <button class=\"btn btn-primary\" type=\"submit\">Поставить точку</button>\
        </form></details>",
        escape_html(&ctx.cart_category_filter),
        coords.lat,
        coords.lon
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

fn render_products_card(html: &mut String, state: &AppState, ctx: &ViewContext) {
    let last_q = state.last_query.as_deref().unwrap_or("");
    html.push_str("<div id=\"products\" class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>Товары</h2><div class=\"group\">");
    for sample in ["молоко", "вода", "хлеб", "сыр", "масло"] {
        let _res = write!(
            html,
            "<form data-partial=\"workspace\" method=\"post\" action=\"/products/search\">\
            <input type=\"hidden\" name=\"query\" value=\"{sample}\">\
            <input type=\"hidden\" name=\"store\" value=\"{}\">\
            <input type=\"hidden\" name=\"sort\" value=\"{}\">\
            <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">\
            <button class=\"btn btn-ghost\" type=\"submit\">{sample}</button></form>",
            escape_html(&ctx.store_filter),
            escape_html(&ctx.selected_sort),
            escape_html(&ctx.cart_category_filter)
        );
    }
    html.push_str("</div></div>");

    let price_sel = if ctx.selected_sort == "distance" || ctx.selected_sort == "store" {
        ""
    } else {
        " selected"
    };
    let dist_sel = if ctx.selected_sort == "distance" {
        " selected"
    } else {
        ""
    };
    let store_sel = if ctx.selected_sort == "store" {
        " selected"
    } else {
        ""
    };

    let _res = write!(
        html,
        "<form data-partial=\"workspace\" class=\"row mb-12\" method=\"post\" action=\"/products/search\">\
        <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">\
        <input class=\"grow\" type=\"text\" name=\"query\" value=\"{}\" placeholder=\"Поиск товара\" aria-label=\"Поиск товара\">\
        <select class=\"w-cat\" name=\"category\" aria-label=\"Категория\">\
        <option value=\"\">Все категории</option>",
        escape_html(&ctx.cart_category_filter),
        escape_html(last_q)
    );
    render_category_options(html, &ctx.category_filter);
    html.push_str(
        "</select>\
        <select class=\"w-store\" name=\"store\" aria-label=\"Фильтр по магазину\">\
        <option value=\"\">Все магазины</option>",
    );
    render_store_filter_options(html, &state.stores, &ctx.store_filter);
    let _res = write!(
        html,
        "</select>\
        <select class=\"w-sort\" name=\"sort\" aria-label=\"Сортировка\">\
        <option value=\"price\"{price_sel}>Дешевле</option>\
        <option value=\"distance\"{dist_sel}>Ближе</option>\
        <option value=\"store\"{store_sel}>Магазин</option>\
        </select>\
        <button class=\"btn btn-primary\" type=\"submit\">Искать</button>\
        </form>"
    );

    if !state.last_offers.is_empty() {
        let comparison = compare_offers_by_store(&state.last_offers);
        render_comparison_block(html, &comparison);
        render_offer_store_chips(html, &comparison, state.last_offers.len(), ctx);
        render_offer_category_chips(html, &state.last_offers, ctx);
        render_offers_table(html, &state.last_offers, ctx);
    }

    html.push_str("</div>");
}

fn render_category_options(html: &mut String, selected_slug: &str) {
    for cat in ProductCategory::ALL {
        let sel = if cat.slug() == selected_slug {
            " selected"
        } else {
            ""
        };
        let _res = write!(
            html,
            "<option value=\"{}\"{sel}>{}</option>",
            cat.slug(),
            escape_html(cat.label())
        );
    }
}

fn render_store_filter_options(html: &mut String, stores: &[Store], selected_store: &str) {
    let mut catalog_stores: Vec<&Store> = stores
        .iter()
        .filter(|store| store.capability != CatalogCapability::DiscoveryOnly)
        .collect();
    if catalog_stores.is_empty() {
        catalog_stores = stores.iter().take(40).collect();
    }
    for store in catalog_stores {
        let sel = if store.id == selected_store {
            " selected"
        } else {
            ""
        };
        let _res = write!(
            html,
            "<option value=\"{}\"{sel}>{} ({:.2} км)</option>",
            escape_html(&store.id),
            escape_html(&store.name),
            store.distance_km
        );
    }
}

fn build_filter_url(
    offer_store: &str,
    offer_category: &str,
    cart_category: &str,
    anchor: &str,
) -> String {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    if !offer_store.is_empty() {
        let _ = serializer.append_pair("offer_store", offer_store);
    }
    if !offer_category.is_empty() {
        let _ = serializer.append_pair("offer_category", offer_category);
    }
    if !cart_category.is_empty() {
        let _ = serializer.append_pair("cart_category", cart_category);
    }
    let encoded = serializer.finish();
    let mut url = if encoded.is_empty() {
        "/".to_owned()
    } else {
        format!("/?{encoded}")
    };
    if !anchor.is_empty() {
        url.push('#');
        url.push_str(anchor);
    }
    url
}

fn render_hidden_return_filters(html: &mut String, ctx: &ViewContext) {
    let _res = write!(
        html,
        "<input type=\"hidden\" name=\"return_offer_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"return_offer_category\" value=\"{}\">\
        <input type=\"hidden\" name=\"return_cart_category\" value=\"{}\">",
        escape_html(&ctx.offer_store_filter),
        escape_html(&ctx.offer_category_filter),
        escape_html(&ctx.cart_category_filter)
    );
}

fn render_offer_store_chips(
    html: &mut String,
    comparison: &[StoreComparisonRow],
    total_offers: usize,
    ctx: &ViewContext,
) {
    if comparison.len() <= 1 && ctx.offer_store_filter.is_empty() {
        return;
    }
    let all_cls = if ctx.offer_store_filter.is_empty() {
        "btn btn-primary"
    } else {
        "btn btn-ghost"
    };
    let all_href = build_filter_url(
        "",
        &ctx.offer_category_filter,
        &ctx.cart_category_filter,
        "products",
    );
    let _res = write!(
        html,
        "<div class=\"filter-row\"><a data-partial=\"workspace\" class=\"{all_cls}\" href=\"{}\">Все магазины ({total_offers})</a>",
        escape_html(&all_href)
    );
    for row in comparison {
        let cls = if row.store_id == ctx.offer_store_filter {
            "btn btn-primary"
        } else {
            "btn btn-ghost"
        };
        let href = build_filter_url(
            &row.store_id,
            &ctx.offer_category_filter,
            &ctx.cart_category_filter,
            "products",
        );
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" class=\"{cls}\" href=\"{}\">{} ({})</a>",
            escape_html(&href),
            escape_html(&row.store_name),
            row.matching_offers
        );
    }
    html.push_str("</div>");
}

fn render_offer_category_chips(html: &mut String, offers: &[ProductOffer], ctx: &ViewContext) {
    let counts: Vec<(ProductCategory, usize)> = ProductCategory::ALL
        .into_iter()
        .filter_map(|cat| {
            let count = offers
                .iter()
                .filter(|offer| offer.effective_category() == cat)
                .count();
            (count > 0).then_some((cat, count))
        })
        .collect();
    if counts.len() <= 1 && ctx.offer_category_filter.is_empty() {
        return;
    }
    let all_cls = if ctx.offer_category_filter.is_empty() {
        "btn btn-primary"
    } else {
        "btn btn-ghost"
    };
    let all_href = build_filter_url(
        &ctx.offer_store_filter,
        "",
        &ctx.cart_category_filter,
        "products",
    );
    let _res = write!(
        html,
        "<div class=\"filter-row mb-12\"><a data-partial=\"workspace\" class=\"{all_cls}\" href=\"{}\">Все категории ({})</a>",
        escape_html(&all_href),
        offers.len()
    );
    for (cat, count) in counts {
        let cls = if cat.slug() == ctx.offer_category_filter {
            "btn btn-primary"
        } else {
            "btn btn-ghost"
        };
        let href = build_filter_url(
            &ctx.offer_store_filter,
            cat.slug(),
            &ctx.cart_category_filter,
            "products",
        );
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" class=\"{cls}\" href=\"{}\">{} ({count})</a>",
            escape_html(&href),
            escape_html(cat.label())
        );
    }
    html.push_str("</div>");
}

fn render_comparison_block(html: &mut String, rows: &[StoreComparisonRow]) {
    if rows.is_empty() {
        return;
    }
    html.push_str("<div class=\"compare-grid\">");
    for (idx, row) in rows.iter().enumerate() {
        let best_cls = if idx == 0 {
            "compare-item compare-best"
        } else {
            "compare-item"
        };
        let badge = if idx == 0 {
            "<span class=\"tag tag-green\">Лучшая цена</span>"
        } else {
            ""
        };
        let _res = write!(
            html,
            "<div class=\"{best_cls}\">\
            <div class=\"compare-top\"><strong>{}</strong>{badge}</div>\
            <div class=\"compare-price\">{}</div>\
            <div>{}</div>\
            <div class=\"muted\">{:.2} км</div>\
            </div>",
            escape_html(&row.store_name),
            escape_html(&format_kopecks(row.cheapest_price_kopecks)),
            escape_html(&row.cheapest_product_name),
            row.store_distance_km
        );
    }
    html.push_str("</div>");
}

fn render_offers_table(html: &mut String, offers: &[ProductOffer], ctx: &ViewContext) {
    let active_cat = ProductCategory::parse_slug(&ctx.offer_category_filter);
    let visible: Vec<&ProductOffer> = offers
        .iter()
        .filter(|offer| {
            (ctx.offer_store_filter.is_empty() || offer.store_id == ctx.offer_store_filter)
                && active_cat.is_none_or(|cat| offer.effective_category() == cat)
        })
        .take(40)
        .collect();

    if visible.is_empty() {
        let reset_href = build_filter_url("", "", &ctx.cart_category_filter, "products");
        let _res = write!(
            html,
            "<div class=\"row\"><span class=\"muted\">Нет товаров по выбранным фильтрам</span>\
            <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Сбросить фильтры</a></div>",
            escape_html(&reset_href)
        );
        return;
    }

    html.push_str("<div class=\"table-wrap\"><table class=\"data-table\"><thead><tr>");
    html.push_str(
        "<th class=\"col-thumb\"></th><th>Цена</th><th>Товар</th><th>Магазин</th><th>Км</th><th>Корзина</th>",
    );
    html.push_str("</tr></thead><tbody>");

    for offer in visible {
        let cat = offer.effective_category();
        let thumb_html = offer
            .image_url
            .as_deref()
            .and_then(sanitize_https_url)
            .map_or_else(
                || {
                    "<div class=\"prod-thumb prod-thumb-empty\" aria-hidden=\"true\"></div>"
                        .to_owned()
                },
                |img_url| {
                    format!(
                        "<img class=\"prod-thumb\" src=\"{}\" alt=\"\" width=\"56\" height=\"56\" loading=\"lazy\" referrerpolicy=\"no-referrer\">",
                        escape_html(&img_url)
                    )
                },
            );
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
                format!(" <span class=\"tag tag-amber\">-{pct}%</span>")
            });

        let _res = write!(
            html,
            "<tr>\
            <td class=\"col-thumb\">{thumb_html}</td>\
            <td class=\"nowrap\"><strong>{}</strong>{disc_html}{regular_html}</td>\
            <td><div>{}</div><span class=\"tag mt-4\">{}</span></td>\
            <td><strong>{}</strong><div class=\"muted\">{}</div></td>\
            <td class=\"nowrap\">{:.2}</td>\
            <td><form data-partial=\"workspace\" class=\"row\" method=\"post\" action=\"/cart/add\">\
            <input type=\"hidden\" name=\"offer\" value=\"{}\">",
            escape_html(&format_kopecks(offer.price_kopecks)),
            escape_html(&offer.name),
            escape_html(cat.label()),
            escape_html(&offer.store_name),
            escape_html(&offer.store_address),
            offer.store_distance_km,
            escape_html(&offer.offer_id)
        );
        render_hidden_return_filters(html, ctx);
        html.push_str(
            "<input class=\"w-qty\" type=\"number\" name=\"qty\" value=\"1\" min=\"1\" max=\"99\" aria-label=\"Количество\">\
            <button class=\"btn btn-primary\" type=\"submit\">+ В корзину</button>\
            </form></td></tr>",
        );
    }

    html.push_str("</tbody></table></div>");
}

fn render_stores_card(html: &mut String, state: &AppState, ctx: &ViewContext) {
    html.push_str("<div id=\"stores\" class=\"card\">");
    let _res = write!(
        html,
        "<div class=\"card-head\"><h2>Магазины ({})</h2><div class=\"group\">\
        <form data-partial=\"all\" method=\"post\" action=\"/stores/refresh\">",
        state.stores.len()
    );
    render_hidden_return_filters(html, ctx);
    html.push_str("<button class=\"btn btn-primary\" type=\"submit\">Обновить</button></form>");
    if !state.stores.is_empty() {
        html.push_str("<form data-partial=\"all\" method=\"post\" action=\"/stores/clear\">");
        render_hidden_return_filters(html, ctx);
        html.push_str("<button class=\"btn btn-ghost\" type=\"submit\">Очистить</button></form>");
    }
    html.push_str("</div></div>");

    let checked_attr = if ctx.catalog_only { " checked" } else { "" };
    let reset_href = build_filter_url(
        &ctx.offer_store_filter,
        &ctx.offer_category_filter,
        &ctx.cart_category_filter,
        "stores",
    );
    let _res = write!(
        html,
        "<form data-partial=\"workspace\" class=\"row mb-12\" method=\"get\" action=\"/\">\
        <input type=\"hidden\" name=\"offer_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"offer_category\" value=\"{}\">\
        <input type=\"hidden\" name=\"cart_category\" value=\"{}\">\
        <input class=\"grow\" type=\"text\" name=\"brand\" value=\"{}\" placeholder=\"Фильтр магазинов\" aria-label=\"Фильтр магазинов\">\
        <label class=\"check-label\"><input type=\"checkbox\" name=\"catalog_only\" value=\"1\"{checked_attr}><span>С каталогом</span></label>\
        <button class=\"btn btn-ghost\" type=\"submit\">Применить</button>\
        <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Сброс</a>\
        </form>",
        escape_html(&ctx.offer_store_filter),
        escape_html(&ctx.offer_category_filter),
        escape_html(&ctx.cart_category_filter),
        escape_html(&ctx.brand_filter),
        escape_html(&reset_href)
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

    if !filtered.is_empty() {
        render_stores_table(html, &filtered);
    }

    render_manual_prices_section(html, state, ctx);
    html.push_str("</div>");
}

fn render_stores_table(html: &mut String, stores: &[&Store]) {
    html.push_str("<div class=\"table-wrap\"><table class=\"data-table\"><thead><tr>");
    html.push_str("<th>Км</th><th>Магазин</th><th>Адрес</th><th>Каталог</th>");
    html.push_str("</tr></thead><tbody>");

    for store in stores.iter().take(30) {
        let (cap_cls, cap_label) = match store.capability {
            CatalogCapability::LiveApi => ("tag tag-green", "Живой"),
            CatalogCapability::LocalCatalog | CatalogCapability::OpenPrices => {
                ("tag tag-amber", "Локальный")
            }
            CatalogCapability::DiscoveryOnly => ("tag", "OSM"),
        };
        let coord_badge = if store.coords.is_some() {
            ""
        } else {
            " <span class=\"tag\">нет на карте</span>"
        };
        let _res = write!(
            html,
            "<tr>\
            <td class=\"nowrap\">{:.2}</td>\
            <td><strong>{}</strong></td>\
            <td class=\"muted\">{}</td>\
            <td class=\"nowrap\"><span class=\"{cap_cls}\">{cap_label}</span>{coord_badge}</td>\
            </tr>",
            store.distance_km,
            escape_html(&store.name),
            escape_html(&store.address)
        );
    }

    html.push_str("</tbody></table></div>");
}

fn render_manual_prices_section(html: &mut String, state: &AppState, ctx: &ViewContext) {
    html.push_str("<details class=\"drawer\"><summary>Свои цены</summary>");
    if !state.stores.is_empty() {
        html.push_str(
            "<form data-partial=\"workspace\" class=\"stack mt-8\" method=\"post\" action=\"/price/set\">",
        );
        render_hidden_return_filters(html, ctx);
        html.push_str("<select name=\"store\" aria-label=\"Магазин\" required>");
        for store in state.stores.iter().take(60) {
            let _res = write!(
                html,
                "<option value=\"{}\">{} ({:.2} км)</option>",
                escape_html(&store.id),
                escape_html(&store.name),
                store.distance_km
            );
        }
        html.push_str("</select><div class=\"row\">\
            <input class=\"grow\" type=\"text\" name=\"name\" placeholder=\"Товар\" aria-label=\"Товар\" required>\
            <input class=\"w-price\" type=\"text\" name=\"price\" placeholder=\"Цена ₽\" aria-label=\"Цена\" required>\
            <button class=\"btn btn-primary\" type=\"submit\">Сохранить</button>\
            </div></form>");
    }

    render_manual_prices_list(html, &state.manual_prices, ctx);
    html.push_str("</details>");
}

fn render_manual_prices_list(html: &mut String, prices: &[ManualPrice], ctx: &ViewContext) {
    if prices.is_empty() {
        return;
    }
    html.push_str("<ul class=\"compact-list mt-8\">");
    for entry in prices {
        let _res = write!(
            html,
            "<li><span><strong>{}</strong> · {}</span>\
            <form data-partial=\"workspace\" method=\"post\" action=\"/price/remove\">\
            <input type=\"hidden\" name=\"id\" value=\"{}\">",
            escape_html(&entry.product_name),
            escape_html(&format_kopecks(entry.price_kopecks)),
            escape_html(&entry.id)
        );
        render_hidden_return_filters(html, ctx);
        html.push_str(
            "<button class=\"btn btn-ghost\" type=\"submit\">Удалить</button></form></li>",
        );
    }
    html.push_str("</ul>");
}

fn render_cart_card(html: &mut String, state: &AppState, summary: &CartSummary, ctx: &ViewContext) {
    html.push_str("<div id=\"cart\" class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>Корзина</h2><div class=\"group\">");
    if summary.undo_available > 0 {
        html.push_str("<form data-partial=\"workspace\" method=\"post\" action=\"/cart/undo\">");
        render_hidden_return_filters(html, ctx);
        let _res = write!(
            html,
            "<button class=\"btn btn-ghost\" type=\"submit\">Отменить ({})</button></form>",
            summary.undo_available
        );
    }
    if !state.cart.items.is_empty() {
        html.push_str("<form data-partial=\"workspace\" method=\"post\" action=\"/cart/clear\">");
        render_hidden_return_filters(html, ctx);
        html.push_str("<button class=\"btn btn-danger\" type=\"submit\">Очистить</button></form>");
    }
    html.push_str("</div></div>");

    let _res = write!(
        html,
        "<div class=\"kpi-grid\">\
        <div class=\"kpi\"><span>Итого</span><strong>{}</strong></div>\
        <div class=\"kpi\"><span>Осталось</span><strong>{}</strong></div>\
        <div class=\"kpi\"><span>Взято</span><strong>{}/{}</strong></div>\
        </div>",
        escape_html(&format_kopecks(summary.total_kopecks)),
        escape_html(&format_kopecks(summary.remaining_kopecks)),
        summary.checked_count,
        summary.item_count
    );

    render_cart_category_chips(html, &state.cart.items, ctx);
    render_cart_items(html, &state.cart.items, ctx);
    render_cart_custom_add(html, state, ctx);
    html.push_str("</div>");
}

fn render_cart_category_chips(html: &mut String, items: &[CartItem], ctx: &ViewContext) {
    if items.is_empty() && ctx.cart_category_filter.is_empty() {
        return;
    }
    let counts: Vec<(ProductCategory, usize)> = ProductCategory::ALL
        .into_iter()
        .filter_map(|cat| {
            let count = items
                .iter()
                .filter(|item| item.effective_category() == cat)
                .count();
            (count > 0).then_some((cat, count))
        })
        .collect();
    if counts.is_empty() && ctx.cart_category_filter.is_empty() {
        return;
    }
    let all_cls = if ctx.cart_category_filter.is_empty() {
        "btn btn-primary"
    } else {
        "btn btn-ghost"
    };
    let all_href = build_filter_url(
        &ctx.offer_store_filter,
        &ctx.offer_category_filter,
        "",
        "cart",
    );
    let _res = write!(
        html,
        "<div class=\"filter-row mb-12\"><a data-partial=\"workspace\" class=\"{all_cls}\" href=\"{}\">Все ({})</a>",
        escape_html(&all_href),
        items.len()
    );
    for (cat, count) in counts {
        let cls = if cat.slug() == ctx.cart_category_filter {
            "btn btn-primary"
        } else {
            "btn btn-ghost"
        };
        let href = build_filter_url(
            &ctx.offer_store_filter,
            &ctx.offer_category_filter,
            cat.slug(),
            "cart",
        );
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" class=\"{cls}\" href=\"{}\">{} ({count})</a>",
            escape_html(&href),
            escape_html(cat.label())
        );
    }
    html.push_str("</div>");
}

fn render_cart_items(html: &mut String, items: &[CartItem], ctx: &ViewContext) {
    if items.is_empty() {
        return;
    }
    let active_cat = ProductCategory::parse_slug(&ctx.cart_category_filter);
    let visible: Vec<&CartItem> = items
        .iter()
        .filter(|item| active_cat.is_none_or(|cat| item.effective_category() == cat))
        .collect();

    if visible.is_empty() {
        let reset_href = build_filter_url(
            &ctx.offer_store_filter,
            &ctx.offer_category_filter,
            "",
            "cart",
        );
        let _res = write!(
            html,
            "<div class=\"row\"><span class=\"muted\">Нет позиций в категории</span>\
            <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Все</a></div>",
            escape_html(&reset_href)
        );
        return;
    }

    html.push_str("<ul class=\"cart-list\">");
    for item in visible {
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
        let dec_qty = item.quantity.saturating_sub(1);
        let inc_qty = item.quantity.saturating_add(1);
        let cat = item.effective_category();

        let _res = write!(
            html,
            "<li class=\"{item_cls}\">\
            <form data-partial=\"workspace\" method=\"post\" action=\"{toggle_action}\">\
            <input type=\"hidden\" name=\"item\" value=\"{}\">",
            escape_html(&item.id)
        );
        render_hidden_return_filters(html, ctx);
        let _res = write!(
            html,
            "<button class=\"check-btn\" type=\"submit\" aria-label=\"Отметить\">{check_mark}</button></form>\
            <div class=\"cart-item-body\"><div class=\"cart-item-title\">{}</div>\
            <div class=\"cart-item-meta\"><span class=\"muted\">{}</span><span class=\"tag\">{}</span></div>\
            <div class=\"muted\">{} × {} = <strong>{}</strong></div></div>\
            <div class=\"cart-item-actions\">\
            <form data-partial=\"workspace\" method=\"post\" action=\"/cart/set-qty\">\
            <input type=\"hidden\" name=\"item\" value=\"{}\">\
            <input type=\"hidden\" name=\"qty\" value=\"{dec_qty}\">",
            escape_html(&item.product_name),
            escape_html(&item.store_name),
            escape_html(cat.label()),
            item.quantity,
            escape_html(&format_kopecks(item.price_kopecks)),
            escape_html(&format_kopecks(item.line_total_kopecks())),
            escape_html(&item.id)
        );
        render_hidden_return_filters(html, ctx);
        let _res = write!(
            html,
            "<button class=\"btn btn-ghost btn-sq\" type=\"submit\">−</button></form>\
            <form data-partial=\"workspace\" method=\"post\" action=\"/cart/set-qty\">\
            <input type=\"hidden\" name=\"item\" value=\"{}\">\
            <input type=\"hidden\" name=\"qty\" value=\"{inc_qty}\">",
            escape_html(&item.id)
        );
        render_hidden_return_filters(html, ctx);
        let _res = write!(
            html,
            "<button class=\"btn btn-ghost btn-sq\" type=\"submit\">+</button></form>\
            <form data-partial=\"workspace\" method=\"post\" action=\"/cart/remove\">\
            <input type=\"hidden\" name=\"item\" value=\"{}\">",
            escape_html(&item.id)
        );
        render_hidden_return_filters(html, ctx);
        html.push_str("<button class=\"btn btn-ghost btn-sq\" type=\"submit\" aria-label=\"Удалить\">✕</button></form></div></li>");
    }
    html.push_str("</ul>");
}

fn render_cart_custom_add(html: &mut String, state: &AppState, ctx: &ViewContext) {
    if state.stores.is_empty() {
        return;
    }
    html.push_str("<details class=\"drawer\"><summary>Добавить вручную</summary>");
    html.push_str("<form data-partial=\"workspace\" class=\"stack mt-8\" method=\"post\" action=\"/cart/add-custom\">");
    render_hidden_return_filters(html, ctx);
    html.push_str("<select name=\"store\" aria-label=\"Магазин\" required>");
    for store in state.stores.iter().take(60) {
        let _res = write!(
            html,
            "<option value=\"{}\">{} ({:.2} км)</option>",
            escape_html(&store.id),
            escape_html(&store.name),
            store.distance_km
        );
    }
    html.push_str(
        "</select>\
        <select name=\"category\" aria-label=\"Категория\">\
        <option value=\"\">Категория: авто</option>",
    );
    render_category_options(html, "");
    html.push_str("</select>\
        <input type=\"text\" name=\"name\" placeholder=\"Товар\" aria-label=\"Товар\" required>\
        <div class=\"row\">\
        <input class=\"grow\" type=\"text\" name=\"price\" placeholder=\"Цена ₽\" aria-label=\"Цена\" required>\
        <input class=\"w-qty\" type=\"number\" name=\"qty\" value=\"1\" min=\"1\" max=\"99\" aria-label=\"Количество\">\
        <button class=\"btn btn-primary\" type=\"submit\">Добавить</button>\
        </div></form></details>");
}

fn render_share_card(html: &mut String, share_hash: Option<&str>, ctx: &ViewContext) {
    html.push_str("<div id=\"share\" class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>Хеш корзины</h2>");
    if let Some(hash) = share_hash
        && !ctx.origin_url.is_empty()
    {
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"/?inspect_hash={}\">Ссылка</a>",
            escape_html(hash)
        );
    }
    html.push_str("</div>");

    if let Some(hash) = share_hash {
        let _res = write!(
            html,
            "<textarea class=\"hash-box mb-12\" readonly rows=\"3\" aria-label=\"Хеш корзины\">{}</textarea>",
            escape_html(hash)
        );
    }

    if let (Some(raw_hash), Some(decoded)) = (&ctx.inspected_hash, &ctx.inspected_cart) {
        render_inspected_preview(html, raw_hash, decoded, ctx);
    }

    let prefill = ctx.inspected_hash.as_deref().unwrap_or("");
    html.push_str(
        "<form data-partial=\"all\" class=\"stack\" method=\"post\" action=\"/cart/share-action\">",
    );
    render_hidden_return_filters(html, ctx);
    let _res = write!(
        html,
        "<textarea class=\"hash-box\" name=\"hash\" rows=\"3\" placeholder=\"Вставьте хеш zm1...\" aria-label=\"Импорт хеша\" required>{}</textarea>\
        <label class=\"check-label\"><input type=\"checkbox\" name=\"apply_location\" value=\"1\" checked><span>Применить метку</span></label>\
        <div class=\"group\">\
        <button class=\"btn btn-ghost\" type=\"submit\" name=\"op\" value=\"inspect\">Предпросмотр</button>\
        <button class=\"btn btn-primary\" type=\"submit\" name=\"op\" value=\"replace\">Заменить</button>\
        <button class=\"btn btn-ghost\" type=\"submit\" name=\"op\" value=\"merge\">Объединить</button>\
        </div></form>",
        escape_html(prefill)
    );

    html.push_str("</div>");
}

fn render_inspected_preview(
    html: &mut String,
    raw_hash: &str,
    decoded: &DecodedSharedCart,
    ctx: &ViewContext,
) {
    let total_kopecks = decoded.items.iter().fold(0u64, |acc, item| {
        acc.saturating_add(item.line_total_kopecks())
    });
    let close_href = build_filter_url(
        &ctx.offer_store_filter,
        &ctx.offer_category_filter,
        &ctx.cart_category_filter,
        "share",
    );
    let _res = write!(
        html,
        "<div class=\"preview-box\"><div class=\"card-head\"><strong>Предпросмотр: {}</strong>\
        <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Закрыть</a></div><ul class=\"compact-list\">",
        escape_html(&format_kopecks(total_kopecks)),
        escape_html(&close_href)
    );
    for item in &decoded.items {
        let _res = write!(
            html,
            "<li><span>{} × {} — <strong>{}</strong></span><span class=\"muted\">{}</span></li>",
            item.quantity,
            escape_html(&format_kopecks(item.price_kopecks)),
            escape_html(&item.product_name),
            escape_html(&item.store_name)
        );
    }
    html.push_str("</ul><form data-partial=\"all\" class=\"group mt-8\" method=\"post\" action=\"/cart/share-action\">");
    render_hidden_return_filters(html, ctx);
    let _res = write!(
        html,
        "<input type=\"hidden\" name=\"hash\" value=\"{}\">\
        <input type=\"hidden\" name=\"apply_location\" value=\"1\">\
        <button class=\"btn btn-primary\" type=\"submit\" name=\"op\" value=\"replace\">Заменить корзину</button>\
        <button class=\"btn btn-ghost\" type=\"submit\" name=\"op\" value=\"merge\">Объединить</button>\
        </form></div>",
        escape_html(raw_hash)
    );
}

const STYLESHEET: &str = "\
*{box-sizing:border-box}\
body{margin:0;font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;background:#f1f5f9;color:#0f172a;line-height:1.45}\
.map-hero{position:relative;width:100%;overflow:hidden;display:flex;justify-content:center;align-items:center;background:#cbd5e1;border-bottom:2px solid #cbd5e1}\
.map-hero:hover{border-bottom-color:#2563eb}\
.map-overlay{position:absolute;z-index:10;display:flex;align-items:center;gap:8px;background:rgba(255,255,255,.94);backdrop-filter:blur(6px);border:1px solid #cbd5e1;border-radius:10px;padding:7px 12px;box-shadow:0 2px 8px rgba(15,23,42,.12)}\
.map-overlay form{margin:0}\
.map-tl{top:12px;left:16px;pointer-events:none}\
.map-tr{top:12px;right:16px}\
.map-bl{bottom:12px;left:16px;gap:14px;pointer-events:none}\
.brand{font-size:1.1rem;letter-spacing:-0.02em}\
.map-stage{position:relative;overflow:hidden;background:#e2e8f0;flex-shrink:0}\
.map-tile{position:absolute;display:block;pointer-events:none;user-select:none}\
.map-click-form{position:absolute;inset:0;margin:0}\
.map-overlay-input{display:block;width:100%;height:100%;cursor:crosshair;background:transparent;border:0;padding:0}\
.map-attr{position:absolute;right:16px;bottom:12px;z-index:10;background:rgba(255,255,255,.9);padding:4px 10px;border-radius:6px;font-size:12px;color:#334155;pointer-events:none}\
.workspace{width:100%;padding:16px 20px 28px}\
.layout{display:grid;grid-template-columns:minmax(0,1fr) 440px;gap:16px;align-items:start}\
.col-main,.col-side{display:flex;flex-direction:column;gap:16px}\
.col-side{position:sticky;top:16px}\
.card{background:#ffffff;border:1px solid #e2e8f0;border-radius:12px;padding:16px;box-shadow:0 1px 2px rgba(15,23,42,.04)}\
.bar-card{margin-bottom:14px}\
.bar-top{display:flex;align-items:center;gap:10px;flex-wrap:wrap}\
.bar-top form{margin:0}\
.addr-line{margin-top:10px;font-weight:500;color:#334155}\
.card-head{display:flex;justify-content:space-between;align-items:center;gap:10px;margin-bottom:12px;flex-wrap:wrap}\
.card-head form{margin:0}\
.card h2{margin:0;font-size:1.15rem}\
.row{display:flex;align-items:center;gap:8px}\
.stack{display:flex;flex-direction:column;gap:10px}\
.group{display:flex;align-items:center;gap:6px;flex-wrap:wrap}\
.group form{margin:0}\
.grow{flex:1;min-width:0}\
.w-radius{width:92px}\
.w-coord{width:140px}\
.w-cat{width:185px}\
.w-store{width:230px}\
.w-sort{width:130px}\
.w-qty{width:68px}\
.w-price{width:120px}\
.mb-12{margin-bottom:12px}\
.mt-8{margin-top:8px}\
.mt-4{margin-top:4px}\
.filter-row{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:8px}\
input[type=text],input[type=number],select,textarea{padding:9px 12px;border:1px solid #cbd5e1;border-radius:8px;font:inherit;font-size:14px;background:#fff;color:#0f172a}\
select,textarea{width:100%}\
input:focus,select:focus,textarea:focus{outline:2px solid #2563eb;outline-offset:1px;border-color:#2563eb}\
.check-label{display:inline-flex;align-items:center;gap:8px;cursor:pointer;white-space:nowrap}\
.btn{display:inline-flex;align-items:center;justify-content:center;border-radius:8px;border:1px solid #cbd5e1;padding:8px 13px;font:inherit;font-size:14px;font-weight:600;cursor:pointer;text-decoration:none;background:#fff;color:#0f172a;white-space:nowrap}\
.btn:hover{background:#f8fafc}\
.btn[disabled],form[aria-busy=\"true\"] .btn-primary{opacity:.65;cursor:wait}\
.btn-primary{background:#2563eb;border-color:#2563eb;color:#fff}\
.btn-primary:hover{background:#1d4ed8}\
.btn-danger{background:#fff;border-color:#fca5a5;color:#b91c1c}\
.btn-danger:hover{background:#fef2f2}\
.btn-ghost{background:#f8fafc;border-color:#e2e8f0;color:#334155}\
.btn-map{padding:5px 10px;background:#fff;border-color:#cbd5e1;color:#0f172a}\
.btn-map:hover{background:#eff6ff;border-color:#2563eb;color:#1d4ed8}\
.btn-sq{padding:5px 10px}\
.tag{display:inline-block;padding:3px 10px;border-radius:999px;font-size:13px;font-weight:600;background:#f1f5f9;color:#334155;white-space:nowrap}\
.tag-blue{background:#dbeafe;color:#1d4ed8}\
.tag-green{background:#d1fae5;color:#065f46}\
.tag-amber{background:#fef3c7;color:#92400e}\
.banner{padding:10px 14px;border-radius:10px;margin-bottom:12px;border:1px solid transparent}\
.banner-ok{background:#ecfdf5;color:#065f46;border-color:#a7f3d0}\
.banner-warn{background:#fffbeb;color:#92400e;border-color:#fde68a}\
.banner-error{background:#fef2f2;color:#991b1b;border-color:#fecaca}\
.muted{color:#64748b}\
.nowrap{white-space:nowrap}\
.strike{font-size:13px;color:#94a3b8;text-decoration:line-through}\
.dot{display:inline-block;width:10px;height:10px;border-radius:50%;margin-right:6px;vertical-align:middle}\
.dot-red{background:#dc2626}.dot-green{background:#059669}.dot-amber{background:#d97706}.dot-slate{background:#475569}\
.compare-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:10px;margin-bottom:14px}\
.compare-item{background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;padding:12px}\
.compare-best{border-color:#10b981;background:#f0fdf4}\
.compare-top{display:flex;justify-content:space-between;align-items:center;gap:8px}\
.compare-price{font-size:1.25rem;font-weight:700;margin:6px 0}\
.table-wrap{overflow-x:auto}\
.data-table{width:100%;border-collapse:collapse;font-size:14px}\
.data-table th,.data-table td{text-align:left;padding:10px 8px;border-bottom:1px solid #e2e8f0;vertical-align:middle}\
.data-table th{color:#64748b;font-weight:600}\
.col-thumb{width:68px;padding-right:4px}\
.prod-thumb{display:block;width:56px;height:56px;object-fit:contain;background:#fff;border:1px solid #e2e8f0;border-radius:8px;padding:2px}\
.prod-thumb-empty{background:#f8fafc}\
.kpi-grid{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;margin-bottom:12px}\
.kpi{background:#f8fafc;border:1px solid #e2e8f0;border-radius:8px;padding:10px 10px;display:flex;flex-direction:column;gap:2px}\
.kpi span{color:#64748b;font-size:13px}\
.kpi strong{font-size:1.05rem;white-space:nowrap}\
.cart-list,.compact-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}\
.cart-item{display:flex;gap:10px;align-items:center;padding:10px;border-radius:10px;background:#fcfdff;border:1px solid #e2e8f0}\
.cart-item.is-checked{opacity:.6}\
.cart-item.is-checked .cart-item-title{text-decoration:line-through}\
.cart-item-body{flex:1;min-width:0}\
.cart-item-title{font-weight:600}\
.cart-item-meta{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin:4px 0}\
.cart-item-actions{display:flex;gap:4px;flex-shrink:0}\
.check-btn{width:28px;height:28px;border-radius:6px;border:1px solid #94a3b8;background:#fff;cursor:pointer;font-weight:700;color:#059669;padding:0;font-size:15px}\
.compact-list li{display:flex;justify-content:space-between;align-items:center;gap:8px;padding:6px 0;border-bottom:1px solid #f1f5f9}\
.drawer{margin-top:12px;border-top:1px solid #e2e8f0;padding-top:10px}\
.drawer summary{cursor:pointer;font-weight:600;color:#1d4ed8}\
.hash-box{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;font-size:13px;resize:vertical}\
.preview-box{background:#eff6ff;border:1px solid #bfdbfe;border-radius:10px;padding:12px;margin-bottom:12px}\
";

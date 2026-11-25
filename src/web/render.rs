use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::cart::{CartItem, CartSummary};
use crate::geo::{DEFAULT_RADIUS_KM, LocationPin};
use crate::model::{
    CatalogCapability, ProductCategory, ProductOffer, ProviderReport, Store, StoreComparisonRow,
    format_kopecks, format_price_label, format_store_display_name, sanitize_https_url,
};
use crate::providers::compare_offers_by_store;
use crate::share::{DecodedSharedCart, encode_cart};
use crate::state::AppState;
use crate::web::map::{MAP_HEIGHT, MAP_WIDTH, MapCamera, build_viewport};

pub const OFFERS_PAGE_SIZE: usize = 50;
const CART_ICON_SVG: &str = "<svg class=\"cart-ico\" viewBox=\"0 0 24 24\" width=\"18\" height=\"18\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><circle cx=\"9\" cy=\"20\" r=\"1.5\"/><circle cx=\"18\" cy=\"20\" r=\"1.5\"/><path d=\"M2.5 3.5h3l2.2 11.2a1.5 1.5 0 0 0 1.5 1.3h8.8a1.5 1.5 0 0 0 1.4-1.1L21 7.5H6.5\"/></svg>";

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
    pub cart_store_filter: String,
    pub page: usize,
    pub selected_sort: String,
    pub brand_filter: String,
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

    html.push_str(
        "<!DOCTYPE html><html lang=\"ru\"><head><meta charset=\"utf-8\">\
        <meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\">",
    );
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
    html.push_str("</section>");

    html.push_str("<aside class=\"col-side\">");
    render_cart_card(&mut html, state, ctx);
    render_share_card(&mut html, share_hash.as_deref(), ctx);
    html.push_str("</aside>");
    html.push_str("</main></div>");
    render_mobile_dock(&mut html, &summary);
    html.push_str("</body></html>");
    html
}

fn render_mobile_dock(html: &mut String, summary: &CartSummary) {
    let _res = write!(
        html,
        "<nav id=\"mobile-dock\" class=\"mobile-dock\" aria-label=\"Навигация\">\
        <a class=\"dock-link\" href=\"#map-hero\">Карта</a>\
        <a class=\"dock-link\" href=\"#products\">Товары</a>\
        <a class=\"dock-link dock-cart\" href=\"#cart\">Корзина · {} · {}</a>\
        </nav>",
        summary.item_count,
        escape_html(&format_kopecks(summary.total_kopecks))
    );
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
    let catalog_stores_count = state.stores.iter().filter(|s| s.has_catalog()).count();
    let mapped_count = state
        .stores
        .iter()
        .filter(|store| store.has_catalog() && store.coords.is_some())
        .count();
    let radius_badge = state.location.as_ref().map_or_else(
        || "Без метки".to_owned(),
        |pin| format!("{:.1} км", pin.radius_km),
    );

    let _res = write!(
        html,
        "<section id=\"map-hero\" class=\"map-hero\">\
        <div id=\"map-hud\" class=\"map-overlay map-tl\">\
        <strong class=\"brand\">ZeMeal</strong>\
        <span class=\"tag tag-blue\">{}</span>\
        <span class=\"tag hud-stores\">Магазины: {mapped_count}/{catalog_stores_count}</span>\
        <a class=\"tag tag-green hud-cart\" href=\"#cart\">Корзина: {} · {}</a>\
        </div>\
        <div class=\"map-overlay map-tr\">\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"-240\"><input type=\"hidden\" name=\"dy\" value=\"0\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Влево\">←</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"0\"><input type=\"hidden\" name=\"dy\" value=\"-140\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Вверх\">↑</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"0\"><input type=\"hidden\" name=\"dy\" value=\"140\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Вниз\">↓</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/pan\"><input type=\"hidden\" name=\"dx\" value=\"240\"><input type=\"hidden\" name=\"dy\" value=\"0\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Вправо\">→</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/zoom\"><input type=\"hidden\" name=\"delta\" value=\"-1\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Отдалить\">−</button></form>\
        <span class=\"tag map-zoom-tag\">z{}</span>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/zoom\"><input type=\"hidden\" name=\"delta\" value=\"1\"><button class=\"btn btn-map\" type=\"submit\" aria-label=\"Приблизить\">+</button></form>\
        <form data-partial=\"all\" method=\"post\" action=\"/map/center\"><button class=\"btn btn-map\" type=\"submit\">К метке</button></form>\
        <a class=\"btn btn-map map-json-link\" href=\"/api/state\">JSON</a>\
        </div>\
        <div class=\"map-stage\" style=\"width:{MAP_WIDTH}px;height:{MAP_HEIGHT}px;\">",
        escape_html(&radius_badge),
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
        <span><i class=\"dot dot-green\"></i>Магазины</span>\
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
        <form data-partial=\"all\" class=\"row grow loc-form\" method=\"post\" action=\"/location/set\">\
        <input class=\"grow\" type=\"text\" name=\"address\" value=\"{}\" placeholder=\"Адрес\" aria-label=\"Адрес\" required>\
        <input class=\"w-radius\" type=\"number\" name=\"radius_km\" value=\"{radius_km:.1}\" min=\"0.1\" max=\"50\" step=\"0.1\" aria-label=\"Радиус км\" required>\
        <button class=\"btn btn-primary\" type=\"submit\">Найти магазины</button>\
        </form>",
        escape_html(default_addr)
    );

    if let Some(pin) = &state.location {
        html.push_str("<div class=\"bar-presets\">");
        render_radius_presets(html, pin);
        html.push_str("<form data-partial=\"all\" method=\"post\" action=\"/location/clear\"><button class=\"btn btn-ghost\" type=\"submit\">Сбросить</button></form>");
        html.push_str("</div>");
    }
    html.push_str("</div>");

    if let Some(pin) = &state.location {
        let _res = write!(
            html,
            "<div class=\"addr-line\">{}</div>",
            escape_html(&pin.display_name)
        );
    }

    render_stores_drawer(html, state, ctx);
    html.push_str("</div>");
}

fn render_radius_presets(html: &mut String, pin: &LocationPin) {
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
            <button class=\"{cls}\" type=\"submit\">{km} км</button></form>"
        );
    }
}

fn render_stores_drawer(html: &mut String, state: &AppState, ctx: &ViewContext) {
    let catalog_stores: Vec<&Store> = state
        .stores
        .iter()
        .filter(|store| store.has_catalog())
        .collect();
    let open_attr = if ctx.brand_filter.trim().is_empty() {
        ""
    } else {
        " open"
    };
    let _res = write!(
        html,
        "<details id=\"stores\" class=\"drawer\"{open_attr}><summary>Магазины ({})</summary>\
        <div class=\"stores-drawer-body\">",
        catalog_stores.len()
    );
    html.push_str("<div class=\"group mb-12\"><form data-partial=\"all\" method=\"post\" action=\"/stores/refresh\">");
    render_hidden_return_filters(html, ctx);
    html.push_str("<button class=\"btn btn-primary\" type=\"submit\">Обновить</button></form>");
    if !catalog_stores.is_empty() {
        html.push_str("<form data-partial=\"all\" method=\"post\" action=\"/stores/clear\">");
        render_hidden_return_filters(html, ctx);
        html.push_str("<button class=\"btn btn-ghost\" type=\"submit\">Очистить</button></form>");
    }
    html.push_str("</div>");

    let reset_href = build_filter_url(
        &ctx.offer_store_filter,
        &ctx.offer_category_filter,
        &ctx.cart_store_filter,
        &ctx.selected_sort,
        ctx.page,
        "stores",
    );
    let _res = write!(
        html,
        "<form data-partial=\"workspace\" class=\"row mb-12 stores-filter-form\" method=\"get\" action=\"/\">\
        <input type=\"hidden\" name=\"offer_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"offer_category\" value=\"{}\">\
        <input type=\"hidden\" name=\"cart_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"sort\" value=\"{}\">\
        <input type=\"hidden\" name=\"page\" value=\"{}\">\
        <input class=\"grow\" type=\"text\" name=\"brand\" value=\"{}\" placeholder=\"Фильтр магазинов\" aria-label=\"Фильтр магазинов\">\
        <button class=\"btn btn-ghost\" type=\"submit\">Применить</button>\
        <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Сброс</a>\
        </form>",
        escape_html(&ctx.offer_store_filter),
        escape_html(&ctx.offer_category_filter),
        escape_html(&ctx.cart_store_filter),
        escape_html(&ctx.selected_sort),
        ctx.page.max(1),
        escape_html(&ctx.brand_filter),
        escape_html(&reset_href)
    );

    let brand_needle = ctx.brand_filter.trim().to_lowercase();
    let filtered: Vec<&Store> = catalog_stores
        .into_iter()
        .filter(|store| {
            let display_name = format_store_display_name(&store.name).to_lowercase();
            brand_needle.is_empty()
                || display_name.contains(&brand_needle)
                || store
                    .brand
                    .as_deref()
                    .is_some_and(|b| b.to_lowercase().contains(&brand_needle))
                || store.address.to_lowercase().contains(&brand_needle)
        })
        .collect();

    if filtered.is_empty() {
        html.push_str("<div class=\"muted\">Нет магазинов с доступными товарами</div>");
    } else {
        render_stores_table(html, &filtered);
    }
    html.push_str("</div></details>");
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
    let is_desc = ctx.selected_sort == "price_desc";
    let asc_cls = if is_desc {
        "sort-btn"
    } else {
        "sort-btn is-active"
    };
    let desc_cls = if is_desc {
        "sort-btn is-active"
    } else {
        "sort-btn"
    };
    let asc_href = build_filter_url(
        &ctx.offer_store_filter,
        &ctx.offer_category_filter,
        &ctx.cart_store_filter,
        "price",
        1,
        "products",
    );
    let desc_href = build_filter_url(
        &ctx.offer_store_filter,
        &ctx.offer_category_filter,
        &ctx.cart_store_filter,
        "price_desc",
        1,
        "products",
    );

    html.push_str("<div id=\"products\" class=\"card\">");
    let _res = write!(
        html,
        "<div class=\"card-head\"><h2>Товары</h2>\
        <div class=\"sort-switch\" role=\"group\" aria-label=\"Сортировка по цене\">\
        <a data-partial=\"workspace\" class=\"{asc_cls}\" href=\"{}\">Цена ↑</a>\
        <a data-partial=\"workspace\" class=\"{desc_cls}\" href=\"{}\">Цена ↓</a>\
        </div></div>",
        escape_html(&asc_href),
        escape_html(&desc_href)
    );

    let _res = write!(
        html,
        "<form data-partial=\"workspace\" class=\"row mb-12 search-form\" method=\"post\" action=\"/products/search\">\
        <input type=\"hidden\" name=\"return_cart_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"return_sort\" value=\"{}\">\
        <input type=\"hidden\" name=\"sort\" value=\"{}\">\
        <input class=\"grow\" type=\"text\" name=\"query\" value=\"{}\" placeholder=\"Поиск товара\" aria-label=\"Поиск товара\">\
        <select class=\"w-cat\" name=\"category\" aria-label=\"Категория\">\
        <option value=\"\">Все категории</option>",
        escape_html(&ctx.cart_store_filter),
        escape_html(&ctx.selected_sort),
        escape_html(&ctx.selected_sort),
        escape_html(last_q)
    );
    render_category_options(html, &ctx.category_filter);
    html.push_str(
        "</select>\
        <select class=\"w-store\" name=\"store\" aria-label=\"Фильтр по магазину\">\
        <option value=\"\">Все магазины</option>",
    );
    render_store_filter_options(html, &state.stores, &ctx.store_filter);
    html.push_str(
        "</select>\
        <button class=\"btn btn-primary\" type=\"submit\">Искать</button>\
        </form>",
    );

    if !state.last_offers.is_empty() {
        let comparison = compare_offers_by_store(&state.last_offers);
        render_comparison_block(html, &comparison);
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
    for store in stores.iter().filter(|store| store.has_catalog()) {
        let sel = if store.id == selected_store {
            " selected"
        } else {
            ""
        };
        let display_name = format_store_display_name(&store.name);
        let _res = write!(
            html,
            "<option value=\"{}\"{sel}>{} ({:.2} км)</option>",
            escape_html(&store.id),
            escape_html(&display_name),
            store.distance_km
        );
    }
}

fn build_filter_url(
    offer_store: &str,
    offer_category: &str,
    cart_store: &str,
    sort: &str,
    page: usize,
    anchor: &str,
) -> String {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    if !offer_store.is_empty() {
        let _ = serializer.append_pair("offer_store", offer_store);
    }
    if !offer_category.is_empty() {
        let _ = serializer.append_pair("offer_category", offer_category);
    }
    if !cart_store.is_empty() {
        let _ = serializer.append_pair("cart_store", cart_store);
    }
    if sort == "price_desc" {
        let _ = serializer.append_pair("sort", "price_desc");
    }
    if page > 1 {
        let page_str = page.to_string();
        let _ = serializer.append_pair("page", &page_str);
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
        <input type=\"hidden\" name=\"return_cart_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"return_sort\" value=\"{}\">\
        <input type=\"hidden\" name=\"return_page\" value=\"{}\">",
        escape_html(&ctx.offer_store_filter),
        escape_html(&ctx.offer_category_filter),
        escape_html(&ctx.cart_store_filter),
        escape_html(&ctx.selected_sort),
        ctx.page.max(1)
    );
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
        let display_name = format_store_display_name(&row.store_name);
        let _res = write!(
            html,
            "<div class=\"{best_cls}\">\
            <div class=\"compare-top\"><strong>{}</strong>{badge}</div>\
            <div class=\"compare-price\">{}</div>\
            <div>{}</div>\
            <div class=\"muted\">{:.2} км</div>\
            </div>",
            escape_html(&display_name),
            escape_html(&format_price_label(
                row.cheapest_price_kopecks,
                row.cheapest_is_weight
            )),
            escape_html(&row.cheapest_product_name),
            row.store_distance_km
        );
    }
    html.push_str("</div>");
}

fn render_offers_table(html: &mut String, offers: &[ProductOffer], ctx: &ViewContext) {
    let active_cat = ProductCategory::parse_slug(&ctx.offer_category_filter);
    let mut filtered: Vec<&ProductOffer> = offers
        .iter()
        .filter(|offer| {
            (ctx.offer_store_filter.is_empty() || offer.store_id == ctx.offer_store_filter)
                && active_cat.is_none_or(|cat| offer.effective_category() == cat)
        })
        .collect();

    if filtered.is_empty() {
        let reset_href = build_filter_url(
            "",
            "",
            &ctx.cart_store_filter,
            &ctx.selected_sort,
            1,
            "products",
        );
        let _res = write!(
            html,
            "<div class=\"row\"><span class=\"muted\">Нет товаров по выбранным фильтрам</span>\
            <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Сбросить фильтры</a></div>",
            escape_html(&reset_href)
        );
        return;
    }

    if ctx.selected_sort == "price_desc" {
        filtered.sort_by(|left, right| {
            right
                .price_kopecks
                .cmp(&left.price_kopecks)
                .then_with(|| left.store_distance_km.total_cmp(&right.store_distance_km))
                .then_with(|| left.name.cmp(&right.name))
        });
    } else {
        filtered.sort_by(|left, right| {
            left.price_kopecks
                .cmp(&right.price_kopecks)
                .then_with(|| left.store_distance_km.total_cmp(&right.store_distance_km))
                .then_with(|| left.name.cmp(&right.name))
        });
    }

    let total_items = filtered.len();
    let total_pages = total_items.div_ceil(OFFERS_PAGE_SIZE).max(1);
    let current_page = ctx.page.clamp(1, total_pages);
    let start_idx = current_page
        .saturating_sub(1)
        .saturating_mul(OFFERS_PAGE_SIZE);
    let page_items = filtered
        .get(start_idx..)
        .unwrap_or(&[])
        .iter()
        .copied()
        .take(OFFERS_PAGE_SIZE);

    html.push_str(
        "<div id=\"offers-top\" class=\"table-wrap\"><table class=\"data-table offers-table\"><thead><tr>",
    );
    html.push_str(
        "<th class=\"col-thumb\"></th><th>Цена</th><th>Товар</th><th>Магазин</th><th>Корзина</th>",
    );
    html.push_str("</tr></thead><tbody>");

    for offer in page_items {
        render_offer_row(html, offer, ctx);
    }

    html.push_str("</tbody></table></div>");
    if total_pages > 1 {
        render_offers_pagination(html, current_page, total_pages, total_items, ctx);
    }
}

fn render_offer_row(html: &mut String, offer: &ProductOffer, ctx: &ViewContext) {
    let cat = offer.effective_category();
    let thumb_html = offer
        .image_url
        .as_deref()
        .and_then(sanitize_https_url)
        .map_or_else(
            || {
                "<div class=\"prod-thumb prod-thumb-empty\" aria-hidden=\"true\"></div>".to_owned()
            },
            |img_url| {
                format!(
                    "<img class=\"prod-thumb\" src=\"{}\" alt=\"\" width=\"56\" height=\"56\" loading=\"lazy\" referrerpolicy=\"no-referrer\">",
                    escape_html(&img_url)
                )
            },
        );
    let strike_html = offer
        .regular_price_kopecks
        .filter(|regular| *regular > offer.price_kopecks)
        .map_or_else(String::new, |regular| {
            format!(
                "<span class=\"strike\">{}</span>",
                escape_html(&format_price_label(regular, offer.is_weight))
            )
        });
    let disc_html = offer
        .discount_percent
        .filter(|pct| *pct > 0)
        .map_or_else(String::new, |pct| {
            format!("<span class=\"disc-badge\">-{pct}%</span>")
        });
    let price_meta_html = if strike_html.is_empty() && disc_html.is_empty() {
        String::new()
    } else {
        format!("<div class=\"price-old\">{strike_html}{disc_html}</div>")
    };
    let qty_label = if offer.is_weight {
        "Кг"
    } else {
        "Количество"
    };
    let display_store = format_store_display_name(&offer.store_name);

    let _res = write!(
        html,
        "<tr>\
        <td class=\"col-thumb td-thumb\">{thumb_html}</td>\
        <td class=\"nowrap td-price\"><div class=\"price-now\"><strong>{}</strong></div>{price_meta_html}</td>\
        <td class=\"td-name\"><div>{}</div><span class=\"tag mt-4\">{}</span></td>\
        <td class=\"td-store\"><strong>{}</strong><div class=\"muted\">{}</div></td>\
        <td class=\"td-action\"><form data-partial=\"workspace\" class=\"row\" method=\"post\" action=\"/cart/add\">\
        <input type=\"hidden\" name=\"offer\" value=\"{}\">",
        escape_html(&format_price_label(offer.price_kopecks, offer.is_weight)),
        escape_html(&offer.name),
        escape_html(cat.label()),
        escape_html(&display_store),
        escape_html(&offer.store_address),
        escape_html(&offer.offer_id)
    );
    render_hidden_return_filters(html, ctx);
    let _res = write!(
        html,
        "<input class=\"w-qty\" type=\"number\" name=\"qty\" value=\"1\" min=\"1\" max=\"999\" inputmode=\"numeric\" aria-label=\"{qty_label}\">\
        <button class=\"btn btn-primary btn-cart-add\" type=\"submit\" aria-label=\"В корзину\" title=\"В корзину\">{CART_ICON_SVG}</button>\
        </form></td></tr>"
    );
}

fn render_offers_pagination(
    html: &mut String,
    current_page: usize,
    total_pages: usize,
    total_items: usize,
    ctx: &ViewContext,
) {
    let from = (current_page - 1) * OFFERS_PAGE_SIZE + 1;
    let to = (current_page * OFFERS_PAGE_SIZE).min(total_items);
    let _res = write!(
        html,
        "<nav class=\"pagination\" aria-label=\"Страницы товаров\">\
        <span class=\"page-info\">{from}–{to} из {total_items}</span>\
        <div class=\"group\">"
    );
    if current_page > 1 {
        let prev_href = build_filter_url(
            &ctx.offer_store_filter,
            &ctx.offer_category_filter,
            &ctx.cart_store_filter,
            &ctx.selected_sort,
            current_page - 1,
            "offers-top",
        );
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" data-scroll-target=\"offers-top\" class=\"btn btn-ghost page-btn\" href=\"{}\">← Назад</a>",
            escape_html(&prev_href)
        );
    }
    let window_start = current_page.saturating_sub(2).max(1);
    let window_end = (current_page + 2).min(total_pages);
    for p in window_start..=window_end {
        let cls = if p == current_page {
            "btn btn-primary page-btn"
        } else {
            "btn btn-ghost page-btn"
        };
        let href = build_filter_url(
            &ctx.offer_store_filter,
            &ctx.offer_category_filter,
            &ctx.cart_store_filter,
            &ctx.selected_sort,
            p,
            "offers-top",
        );
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" data-scroll-target=\"offers-top\" class=\"{cls}\" href=\"{}\">{p}</a>",
            escape_html(&href)
        );
    }
    if current_page < total_pages {
        let next_href = build_filter_url(
            &ctx.offer_store_filter,
            &ctx.offer_category_filter,
            &ctx.cart_store_filter,
            &ctx.selected_sort,
            current_page + 1,
            "offers-top",
        );
        let _res = write!(
            html,
            "<a data-partial=\"workspace\" data-scroll-target=\"offers-top\" class=\"btn btn-ghost page-btn\" href=\"{}\">Вперёд →</a>",
            escape_html(&next_href)
        );
    }
    html.push_str("</div></nav>");
}

fn render_stores_table(html: &mut String, stores: &[&Store]) {
    html.push_str("<div class=\"table-wrap\"><table class=\"data-table stores-table\"><thead><tr>");
    html.push_str("<th>Км</th><th>Магазин</th><th>Адрес</th><th>Каталог</th>");
    html.push_str("</tr></thead><tbody>");

    for store in stores.iter().take(50) {
        let (cap_cls, cap_label) = match store.capability {
            CatalogCapability::LiveApi => ("tag tag-green", "Живой"),
            CatalogCapability::LocalCatalog | CatalogCapability::OpenPrices => {
                ("tag tag-amber", "Локальный")
            }
            CatalogCapability::DiscoveryOnly => continue,
        };
        let coord_badge = if store.coords.is_some() {
            ""
        } else {
            " <span class=\"tag\">нет на карте</span>"
        };
        let display_name = format_store_display_name(&store.name);
        let _res = write!(
            html,
            "<tr>\
            <td class=\"nowrap st-dist\">{:.2}</td>\
            <td class=\"st-name\"><strong>{}</strong></td>\
            <td class=\"muted st-addr\">{}</td>\
            <td class=\"nowrap st-cap\"><span class=\"{cap_cls}\">{cap_label}</span>{coord_badge}</td>\
            </tr>",
            store.distance_km,
            escape_html(&display_name),
            escape_html(&store.address)
        );
    }

    html.push_str("</tbody></table></div>");
}

fn render_cart_card(html: &mut String, state: &AppState, ctx: &ViewContext) {
    html.push_str("<div id=\"cart\" class=\"card\">");
    html.push_str("<div class=\"card-head\"><h2>Корзина</h2><div class=\"group\">");
    if !state.cart.items.is_empty() {
        let _res = write!(
            html,
            "<form data-partial=\"workspace\" method=\"post\" action=\"/cart/clear\">\
            <input type=\"hidden\" name=\"return_offer_store\" value=\"{}\">\
            <input type=\"hidden\" name=\"return_offer_category\" value=\"{}\">\
            <button class=\"btn btn-danger\" type=\"submit\">Очистить</button></form>",
            escape_html(&ctx.offer_store_filter),
            escape_html(&ctx.offer_category_filter)
        );
    }
    html.push_str("</div></div>");

    let visible_items: Vec<&CartItem> = state
        .cart
        .items
        .iter()
        .filter(|item| ctx.cart_store_filter.is_empty() || item.store_id == ctx.cart_store_filter)
        .collect();
    let total_kopecks = visible_items.iter().fold(0u64, |acc, item| {
        acc.saturating_add(item.line_total_kopecks())
    });
    let checked_count = visible_items.iter().filter(|item| item.checked).count();

    let _res = write!(
        html,
        "<div class=\"kpi-grid\">\
        <div class=\"kpi\"><span>Итого</span><strong>{}</strong></div>\
        <div class=\"kpi\"><span>Взято</span><strong>{checked_count}/{}</strong></div>\
        </div>",
        escape_html(&format_kopecks(total_kopecks)),
        visible_items.len()
    );

    render_cart_store_select(html, &state.cart.items, ctx);

    if visible_items.is_empty() && !ctx.cart_store_filter.is_empty() {
        let reset_href = build_filter_url(
            &ctx.offer_store_filter,
            &ctx.offer_category_filter,
            "",
            &ctx.selected_sort,
            ctx.page,
            "cart",
        );
        let _res = write!(
            html,
            "<div class=\"row mb-12\"><span class=\"muted\">Нет товаров этого магазина</span>\
            <a data-partial=\"workspace\" class=\"btn btn-ghost\" href=\"{}\">Все</a></div>",
            escape_html(&reset_href)
        );
    } else {
        render_cart_category_groups(html, &visible_items, ctx);
    }

    html.push_str("</div>");
}

fn render_cart_store_select(html: &mut String, items: &[CartItem], ctx: &ViewContext) {
    if items.is_empty() && ctx.cart_store_filter.is_empty() {
        return;
    }
    let mut stores: BTreeMap<(String, &str), usize> = BTreeMap::new();
    for item in items {
        let display_name = format_store_display_name(&item.store_name);
        *stores
            .entry((display_name, item.store_id.as_str()))
            .or_insert(0) += 1;
    }
    let all_sel = if ctx.cart_store_filter.is_empty() {
        " selected"
    } else {
        ""
    };
    let _res = write!(
        html,
        "<form data-partial=\"workspace\" class=\"cart-store-form\" method=\"get\" action=\"/\">\
        <input type=\"hidden\" name=\"offer_store\" value=\"{}\">\
        <input type=\"hidden\" name=\"offer_category\" value=\"{}\">\
        <input type=\"hidden\" name=\"sort\" value=\"{}\">\
        <input type=\"hidden\" name=\"page\" value=\"{}\">\
        <select class=\"cart-store-select\" name=\"cart_store\" aria-label=\"Магазин в корзине\" data-autosubmit=\"1\">\
        <option value=\"\"{all_sel}>Все магазины ({})</option>",
        escape_html(&ctx.offer_store_filter),
        escape_html(&ctx.offer_category_filter),
        escape_html(&ctx.selected_sort),
        ctx.page.max(1),
        items.len()
    );
    for ((store_name, store_id), count) in stores {
        let sel = if store_id == ctx.cart_store_filter {
            " selected"
        } else {
            ""
        };
        let _res = write!(
            html,
            "<option value=\"{}\"{sel}>{} ({count})</option>",
            escape_html(store_id),
            escape_html(&store_name)
        );
    }
    html.push_str(
        "</select><noscript><button class=\"btn btn-ghost mt-4\" type=\"submit\">Показать</button></noscript></form>",
    );
}

fn render_cart_category_groups(html: &mut String, items: &[&CartItem], ctx: &ViewContext) {
    if items.is_empty() {
        return;
    }
    for cat in ProductCategory::ALL {
        let group_items: Vec<&CartItem> = items
            .iter()
            .copied()
            .filter(|item| item.effective_category() == cat)
            .collect();
        if group_items.is_empty() {
            continue;
        }
        let subtotal_kopecks = group_items.iter().fold(0u64, |acc, item| {
            acc.saturating_add(item.line_total_kopecks())
        });
        let _res = write!(
            html,
            "<div class=\"cat-group\"><div class=\"cat-group-head\"><strong>{}</strong><span class=\"tag\">{}</span></div><ul class=\"cart-list\">",
            escape_html(cat.label()),
            escape_html(&format_kopecks(subtotal_kopecks))
        );
        for item in group_items {
            render_cart_item_row(html, item, ctx);
        }
        html.push_str("</ul></div>");
    }
}

fn render_cart_item_row(html: &mut String, item: &CartItem, ctx: &ViewContext) {
    let toggle_action = if item.checked {
        "/cart/uncheck"
    } else {
        "/cart/check"
    };
    let checked_attr = if item.checked { "true" } else { "false" };
    let item_cls = if item.checked {
        "cart-item is-checked"
    } else {
        "cart-item"
    };
    let dec_qty = item.quantity.saturating_sub(1);
    let inc_qty = item.quantity.saturating_add(1);
    let dec_disabled = if item.quantity == 0 { " disabled" } else { "" };
    let qty_display = if item.is_weight {
        format!("{} кг", item.quantity)
    } else {
        item.quantity.to_string()
    };
    let thumb_html = item
        .image_url
        .as_deref()
        .and_then(sanitize_https_url)
        .map_or_else(
            || "<div class=\"cart-thumb cart-thumb-empty\" aria-hidden=\"true\"></div>".to_owned(),
            |img_url| {
                format!(
                    "<img class=\"cart-thumb\" src=\"{}\" alt=\"\" width=\"44\" height=\"44\" loading=\"lazy\" referrerpolicy=\"no-referrer\">",
                    escape_html(&img_url)
                )
            },
        );

    let _res = write!(
        html,
        "<li class=\"{item_cls}\">{thumb_html}\
        <div class=\"cart-item-main\">\
        <div class=\"cart-item-top\">\
        <form class=\"cart-toggle-form\" data-partial=\"workspace\" method=\"post\" action=\"{toggle_action}\">\
        <input type=\"hidden\" name=\"item\" value=\"{}\">",
        escape_html(&item.id)
    );
    render_hidden_return_filters(html, ctx);
    let _res = write!(
        html,
        "<button class=\"cart-title-btn\" type=\"submit\" aria-pressed=\"{checked_attr}\">{}</button></form>\
        <form class=\"cart-del-form\" data-partial=\"workspace\" method=\"post\" action=\"/cart/remove\">\
        <input type=\"hidden\" name=\"item\" value=\"{}\">",
        escape_html(&item.product_name),
        escape_html(&item.id)
    );
    render_hidden_return_filters(html, ctx);
    let _res = write!(
        html,
        "<button class=\"cart-del\" type=\"submit\" aria-label=\"Удалить\">✕</button></form>\
        </div>\
        <div class=\"cart-item-bottom\">\
        <div class=\"cart-item-price\"><strong>{}</strong></div>\
        <div class=\"cart-stepper\">\
        <form data-partial=\"workspace\" method=\"post\" action=\"/cart/set-qty\">\
        <input type=\"hidden\" name=\"item\" value=\"{}\">\
        <input type=\"hidden\" name=\"qty\" value=\"{dec_qty}\">",
        escape_html(&format_kopecks(item.line_total_kopecks())),
        escape_html(&item.id)
    );
    render_hidden_return_filters(html, ctx);
    let _res = write!(
        html,
        "<button class=\"step-btn\" type=\"submit\" aria-label=\"Уменьшить\"{dec_disabled}>−</button></form>\
        <span class=\"cart-qty\">{qty_display}</span>\
        <form data-partial=\"workspace\" method=\"post\" action=\"/cart/set-qty\">\
        <input type=\"hidden\" name=\"item\" value=\"{}\">\
        <input type=\"hidden\" name=\"qty\" value=\"{inc_qty}\">",
        escape_html(&item.id)
    );
    render_hidden_return_filters(html, ctx);
    html.push_str("<button class=\"step-btn\" type=\"submit\" aria-label=\"Увеличить\">+</button></form></div></div></div></li>");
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
        &ctx.cart_store_filter,
        &ctx.selected_sort,
        ctx.page,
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
        let display_store = format_store_display_name(&item.store_name);
        let _res = write!(
            html,
            "<li><span>{} × {} — <strong>{}</strong></span><span class=\"muted\">{}</span></li>",
            item.quantity,
            escape_html(&format_kopecks(item.price_kopecks)),
            escape_html(&item.product_name),
            escape_html(&display_store)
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
html,body{margin:0;overflow-x:hidden}\
body{font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;font-size:15px;background:#f1f5f9;color:#0f172a;line-height:1.45;-webkit-text-size-adjust:100%}\
.map-hero{position:relative;width:min(calc(100% - 40px),1240px);height:400px;margin:14px auto 0;overflow:hidden;display:flex;justify-content:center;align-items:center;background:#cbd5e1;border:1px solid #cbd5e1;border-radius:12px}\
.map-hero:hover{border-color:#2563eb}\
.map-overlay{position:absolute;z-index:10;display:flex;align-items:center;gap:8px;background:rgba(255,255,255,.94);backdrop-filter:blur(6px);border:1px solid #cbd5e1;border-radius:10px;padding:7px 12px;box-shadow:0 2px 8px rgba(15,23,42,.12)}\
.map-overlay form{margin:0}\
.map-tl{top:12px;left:16px;pointer-events:none}\
.hud-cart{pointer-events:auto;text-decoration:none}\
.map-tr{top:12px;right:16px}\
.map-bl{bottom:12px;left:16px;gap:14px;pointer-events:none}\
.brand{font-size:1.1rem;letter-spacing:-0.02em}\
.map-stage{position:relative;overflow:hidden;background:#e2e8f0;flex-shrink:0}\
.map-tile{position:absolute;display:block;pointer-events:none;user-select:none}\
.map-click-form{position:absolute;inset:0;margin:0}\
.map-overlay-input{display:block;width:100%;height:100%;cursor:crosshair;background:transparent;border:0;padding:0}\
.map-attr{position:absolute;right:16px;bottom:12px;z-index:10;background:rgba(255,255,255,.9);padding:4px 10px;border-radius:6px;font-size:12px;color:#334155;pointer-events:none}\
.workspace{width:100%;max-width:1280px;margin:0 auto;padding:14px 20px 28px}\
.layout{display:grid;grid-template-columns:minmax(0,1fr) 400px;gap:16px;align-items:start}\
.col-main,.col-side{display:flex;flex-direction:column;gap:16px;min-width:0}\
.col-side{position:sticky;top:16px}\
.card{background:#ffffff;border:1px solid #e2e8f0;border-radius:12px;padding:16px;box-shadow:0 1px 2px rgba(15,23,42,.04);min-width:0}\
.bar-card{margin-bottom:14px}\
.bar-top{display:flex;align-items:center;gap:10px;flex-wrap:wrap}\
.bar-top form{margin:0}\
.bar-presets{display:flex;align-items:center;gap:6px;flex-wrap:wrap}\
.bar-presets form{margin:0}\
.addr-line{margin-top:10px;font-weight:500;color:#334155;overflow-wrap:anywhere}\
.card-head{display:flex;justify-content:space-between;align-items:center;gap:10px;margin-bottom:12px;flex-wrap:wrap}\
.card-head form{margin:0}\
.card h2{margin:0;font-size:1.15rem}\
.row{display:flex;align-items:center;gap:8px}\
.stack{display:flex;flex-direction:column;gap:10px}\
.group{display:flex;align-items:center;gap:6px;flex-wrap:wrap}\
.group form{margin:0}\
.grow{flex:1;min-width:0}\
.w-radius{width:92px}\
.w-cat{width:170px}\
.w-store{width:195px}\
input.w-qty{width:calc(1ch + 18px);min-width:28px;max-width:76px;height:36px;padding:6px 6px;text-align:center;field-sizing:content;-moz-appearance:textfield}\
input.w-qty::-webkit-inner-spin-button,input.w-qty::-webkit-outer-spin-button{-webkit-appearance:none;margin:0}\
.mb-12{margin-bottom:12px}\
.mt-8{margin-top:8px}\
.mt-4{margin-top:4px}\
.sort-switch{display:inline-flex;align-items:center;border:1px solid #cbd5e1;border-radius:8px;overflow:hidden;background:#f8fafc}\
.sort-btn{display:inline-flex;align-items:center;padding:5px 11px;font-size:13px;font-weight:600;color:#475569;text-decoration:none;white-space:nowrap;touch-action:manipulation}\
.sort-btn:hover{background:#e2e8f0;color:#0f172a}\
.sort-btn.is-active{background:#2563eb;color:#fff}\
.sort-btn.is-active:hover{background:#1d4ed8;color:#fff}\
.btn-cart-add{padding:8px 10px;min-width:38px;height:36px}\
.cart-ico{display:block}\
input[type=text],input[type=number],select,textarea{padding:9px 12px;border:1px solid #cbd5e1;border-radius:8px;font:inherit;font-size:14px;background:#fff;color:#0f172a}\
select,textarea{width:100%}\
input:focus,select:focus,textarea:focus{outline:2px solid #2563eb;outline-offset:1px;border-color:#2563eb}\
.check-label{display:inline-flex;align-items:center;gap:8px;cursor:pointer;white-space:nowrap}\
.btn{display:inline-flex;align-items:center;justify-content:center;border-radius:8px;border:1px solid #cbd5e1;padding:8px 13px;font:inherit;font-size:14px;font-weight:600;cursor:pointer;text-decoration:none;background:#fff;color:#0f172a;white-space:nowrap;touch-action:manipulation}\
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
.banner{padding:10px 14px;border-radius:10px;margin-bottom:12px;border:1px solid transparent;overflow-wrap:anywhere}\
.banner-ok{background:#ecfdf5;color:#065f46;border-color:#a7f3d0}\
.banner-warn{background:#fffbeb;color:#92400e;border-color:#fde68a}\
.banner-error{background:#fef2f2;color:#991b1b;border-color:#fecaca}\
.muted{color:#64748b}\
.nowrap{white-space:nowrap}\
.price-now{line-height:1.25}\
.price-old{display:flex;align-items:center;gap:5px;margin-top:2px;line-height:1.2}\
.strike{font-size:12px;color:#94a3b8;text-decoration:line-through}\
.disc-badge{display:inline-block;padding:1px 5px;border-radius:4px;font-size:11px;font-weight:700;background:#fef3c7;color:#92400e;white-space:nowrap}\
.dot{display:inline-block;width:10px;height:10px;border-radius:50%;margin-right:6px;vertical-align:middle}\
.dot-red{background:#dc2626}.dot-green{background:#059669}\
.compare-grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:10px;margin-bottom:14px}\
.compare-item{background:#f8fafc;border:1px solid #e2e8f0;border-radius:10px;padding:12px}\
.compare-best{border-color:#10b981;background:#f0fdf4}\
.compare-top{display:flex;justify-content:space-between;align-items:center;gap:8px}\
.compare-price{font-size:1.25rem;font-weight:700;margin:6px 0}\
.table-wrap{overflow-x:auto}\
#offers-top{scroll-margin-top:16px}\
.data-table{width:100%;border-collapse:collapse;font-size:14px}\
.data-table th,.data-table td{text-align:left;padding:10px 8px;border-bottom:1px solid #e2e8f0;vertical-align:middle}\
.data-table th{color:#64748b;font-weight:600}\
.col-thumb{width:64px;padding-right:4px}\
.offers-table .td-price{width:116px}\
.offers-table .td-store{width:26%}\
.offers-table .td-action{width:104px}\
.offers-table .td-action .row{gap:6px;justify-content:flex-end}\
.offers-table input.w-qty{padding:6px 6px}\
.prod-thumb{display:block;width:56px;height:56px;object-fit:contain;background:#fff;border:1px solid #e2e8f0;border-radius:8px;padding:2px}\
.prod-thumb-empty{background:#f8fafc}\
.pagination{display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap;margin-top:12px;padding-top:12px;border-top:1px solid #e2e8f0}\
.page-info{font-size:13px;color:#64748b}\
.page-btn{padding:6px 11px;font-size:13px}\
.stores-drawer-body{margin-top:10px}\
.kpi-grid{display:grid;grid-template-columns:repeat(2,1fr);gap:8px;margin-bottom:10px}\
.kpi{background:#f8fafc;border:1px solid #e2e8f0;border-radius:8px;padding:8px 10px;display:flex;justify-content:space-between;align-items:baseline}\
.kpi span{color:#64748b;font-size:13px}\
.kpi strong{font-size:1rem;white-space:nowrap}\
.cart-store-form{margin:0 0 10px}\
.cart-store-select{width:100%;padding:7px 10px;font-size:14px}\
.cat-group{border:1px solid #e2e8f0;border-radius:10px;padding:10px 12px;margin-bottom:8px;background:#fcfdff}\
.cat-group-head{display:flex;justify-content:space-between;align-items:center;gap:8px;margin-bottom:4px;font-size:14px}\
.cart-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:3px}\
.compact-list{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}\
.cart-item{position:relative;display:flex;gap:10px;align-items:center;padding:7px 6px;border-top:1px solid #f1f5f9;border-left:3px solid transparent;border-radius:8px;cursor:pointer;transition:background-color .15s,border-color .15s}\
.cart-item:first-child{border-top-color:transparent}\
.cart-item:hover{background:#f8fafc}\
.cart-item.is-checked{background:#ecfdf5;border-top-color:transparent;border-left-color:#10b981}\
.cart-item.is-checked:hover{background:#dcfce7}\
.cart-item.is-checked .cart-title-btn{text-decoration:line-through;color:#047857}\
.cart-item.is-checked .cart-item-price{color:#059669}\
.cart-item.is-checked .cart-thumb{border-color:#6ee7b7;opacity:.85}\
.cart-item.is-checked .cart-stepper{border-color:#a7f3d0;background:#f0fdf4}\
.cart-item.is-checked .step-btn{background:#ecfdf5;color:#065f46}\
.cart-item.is-checked .cart-qty{color:#065f46;border-color:#a7f3d0}\
.cart-thumb{display:block;width:44px;height:44px;object-fit:contain;background:#fff;border:1px solid #e2e8f0;border-radius:8px;padding:2px;flex-shrink:0}\
.cart-thumb-empty{background:#f8fafc}\
.cart-toggle-form,.cart-del-form,.cart-stepper form{margin:0}\
.cart-toggle-form{flex:1;min-width:0}\
.cart-del-form{position:relative;z-index:2}\
.cart-item-main{flex:1;min-width:0;display:flex;flex-direction:column;gap:4px}\
.cart-item-top{display:flex;align-items:flex-start;justify-content:space-between;gap:6px}\
.cart-title-btn{display:block;width:100%;border:0;background:transparent;padding:0;text-align:left;font:inherit;font-weight:600;font-size:14px;line-height:1.3;color:#0f172a;cursor:pointer;overflow-wrap:anywhere;touch-action:manipulation}\
.cart-title-btn::after{content:\"\";position:absolute;inset:0;z-index:1;border-radius:8px}\
.cart-title-btn:focus-visible{outline:none}\
.cart-title-btn:focus-visible::after{outline:2px solid #2563eb;outline-offset:-2px}\
.cart-item:hover .cart-title-btn{color:#1d4ed8}\
.cart-item.is-checked:hover .cart-title-btn{color:#065f46}\
.cart-del{width:26px;height:26px;border:0;border-radius:6px;background:transparent;color:#94a3b8;cursor:pointer;font-size:14px;padding:0;flex-shrink:0;display:inline-flex;align-items:center;justify-content:center;touch-action:manipulation}\
.cart-del:hover{background:#fef2f2;color:#b91c1c}\
.cart-item-bottom{display:flex;align-items:center;justify-content:space-between;gap:8px}\
.cart-item-price{font-size:14px;color:#0f172a;white-space:nowrap}\
.cart-stepper{position:relative;z-index:2;display:inline-flex;align-items:center;border:1px solid #cbd5e1;border-radius:8px;background:#fff;overflow:hidden;flex-shrink:0}\
.step-btn{width:28px;height:28px;border:0;background:#f8fafc;color:#0f172a;font:inherit;font-size:15px;font-weight:700;cursor:pointer;padding:0;display:inline-flex;align-items:center;justify-content:center;touch-action:manipulation}\
.step-btn:hover{background:#e2e8f0}\
.step-btn:disabled{opacity:.38;cursor:not-allowed}\
.step-btn:disabled:hover{background:#f8fafc}\
.cart-item.is-checked .step-btn:disabled:hover{background:#ecfdf5}\
.cart-qty{min-width:28px;text-align:center;font-weight:700;font-size:13px;color:#0f172a;padding:0 5px;white-space:nowrap;border-left:1px solid #e2e8f0;border-right:1px solid #e2e8f0;line-height:28px}\
.compact-list li{display:flex;justify-content:space-between;align-items:center;gap:8px;padding:6px 0;border-bottom:1px solid #f1f5f9}\
.drawer{margin-top:12px;border-top:1px solid #e2e8f0;padding-top:10px}\
.drawer summary{cursor:pointer;font-weight:600;color:#1d4ed8}\
.hash-box{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;font-size:13px;resize:vertical}\
.preview-box{background:#eff6ff;border:1px solid #bfdbfe;border-radius:10px;padding:12px;margin-bottom:12px}\
.mobile-dock{display:none}\
@media (max-width:960px){\
.map-hero{width:100%;margin:0;border:0;border-bottom:2px solid #cbd5e1;border-radius:0}\
.layout{grid-template-columns:minmax(0,1fr);gap:12px}\
.col-side{position:static}\
.workspace{max-width:none;padding:12px 12px calc(72px + env(safe-area-inset-bottom,0px))}\
.mobile-dock{display:flex;position:fixed;left:0;right:0;bottom:0;z-index:30;gap:8px;padding:8px 12px calc(8px + env(safe-area-inset-bottom,0px));background:rgba(255,255,255,.96);backdrop-filter:blur(8px);border-top:1px solid #cbd5e1;box-shadow:0 -2px 10px rgba(15,23,42,.08)}\
.dock-link{display:inline-flex;align-items:center;justify-content:center;padding:10px 12px;border-radius:10px;border:1px solid #e2e8f0;background:#f8fafc;color:#0f172a;text-decoration:none;font-weight:600;font-size:14px;white-space:nowrap}\
.dock-cart{flex:1;background:#2563eb;border-color:#2563eb;color:#fff}\
}\
@media (max-width:768px){\
.map-hero{height:270px}\
.map-tl{top:8px;left:8px;right:8px;padding:6px 10px;justify-content:space-between;gap:6px}\
.hud-stores,.map-zoom-tag,.map-json-link,.map-bl{display:none}\
.map-tr{top:auto;bottom:8px;left:8px;right:8px;padding:5px 8px;justify-content:space-between;gap:4px}\
.map-tr .btn-map{padding:6px 9px;min-width:34px;min-height:34px}\
.map-attr{top:50px;right:8px;bottom:auto;padding:2px 7px;font-size:11px}\
.card{padding:12px}\
.bar-card{margin-bottom:12px}\
input[type=text],input[type=number],select,textarea{font-size:16px;padding:10px 12px}\
.btn{min-height:38px;padding:8px 12px}\
.loc-form{flex-wrap:wrap;width:100%}\
.loc-form .grow{flex:1 1 100%}\
.loc-form .w-radius{width:88px}\
.loc-form .btn-primary{flex:1}\
.bar-presets{width:100%;flex-wrap:nowrap;overflow-x:auto;padding-bottom:2px;scrollbar-width:none}\
.bar-presets::-webkit-scrollbar,.compare-grid::-webkit-scrollbar{display:none}\
.search-form{display:grid;grid-template-columns:1fr 1fr;gap:8px}\
.search-form input[name=\"query\"]{grid-column:1 / -1;width:100%}\
.search-form .w-cat,.search-form .w-store{width:100%}\
.search-form .btn-primary{grid-column:1 / -1;width:100%}\
.compare-grid{display:flex;overflow-x:auto;scroll-snap-type:x mandatory;gap:8px;padding-bottom:4px;scrollbar-width:none}\
.compare-item{flex:0 0 78%;scroll-snap-align:start}\
.table-wrap{overflow-x:visible}\
.offers-table thead,.stores-table thead{display:none}\
.offers-table,.offers-table tbody,.stores-table,.stores-table tbody{display:block;width:100%}\
.offers-table tbody{display:flex;flex-direction:column;gap:10px}\
.offers-table tr{display:grid;grid-template-columns:64px minmax(0,1fr);grid-template-areas:\"thumb price\" \"thumb name\" \"thumb store\" \"action action\";gap:4px 12px;padding:12px;border:1px solid #e2e8f0;border-radius:10px;background:#fcfdff}\
.offers-table td{display:block;padding:0;border:0;min-width:0}\
.offers-table .td-thumb{grid-area:thumb;width:64px;align-self:start}\
.offers-table .prod-thumb{width:64px;height:64px}\
.offers-table .td-price{grid-area:price;width:auto;white-space:normal;font-size:16px}\
.offers-table .td-name{grid-area:name;overflow-wrap:anywhere}\
.offers-table .td-store{grid-area:store;width:auto;font-size:13px;overflow-wrap:anywhere}\
.offers-table .td-action{grid-area:action;width:auto;margin-top:8px;padding-top:8px;border-top:1px solid #f1f5f9}\
.offers-table .td-action .row{width:100%;justify-content:flex-start}\
.offers-table .td-action input.w-qty{height:40px;min-width:34px;padding:8px 6px}\
.offers-table .td-action .btn-cart-add{flex:1;height:40px}\
.stores-filter-form{flex-wrap:wrap}\
.stores-filter-form .grow{flex:1 1 100%}\
.stores-table tbody{display:flex;flex-direction:column;gap:8px}\
.stores-table tr{display:grid;grid-template-columns:minmax(0,1fr) auto;grid-template-areas:\"name cap\" \"addr dist\";gap:4px 8px;padding:10px 12px;border:1px solid #e2e8f0;border-radius:10px;background:#fcfdff}\
.stores-table td{display:block;padding:0;border:0;min-width:0}\
.stores-table .st-name{grid-area:name;overflow-wrap:anywhere}\
.stores-table .st-cap{grid-area:cap;text-align:right}\
.stores-table .st-addr{grid-area:addr;font-size:13px;overflow-wrap:anywhere}\
.stores-table .st-dist{grid-area:dist;text-align:right;font-weight:600;color:#334155}\
.stores-table .st-dist::after{content:\" км\"}\
.cat-group{padding:8px 8px;margin-bottom:8px}\
.cart-thumb{width:44px;height:44px}\
.cart-del{width:28px;height:28px}\
.step-btn{width:30px;height:30px}\
.cart-qty{line-height:30px;min-width:28px;font-size:14px}\
#share .group .btn{flex:1 1 auto}\
}\
";

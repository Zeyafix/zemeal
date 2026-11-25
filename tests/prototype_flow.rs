use std::io::Write;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::Compression;
use flate2::write::DeflateEncoder;

use zemeal::cart::{Cart, ImportMode};
use zemeal::error::{Result, ZemealError};
use zemeal::geo::{Coordinates, DEFAULT_RADIUS_KM, LocationPin, haversine_distance_km};
use zemeal::model::{
    CatalogCapability, LocalFeed, LocalFeedOffer, ManualPrice, ProductCategory, ProductOffer,
    Store, StoreSource, format_kopecks, format_store_display_name, offer_name_matches_query,
    parse_rubles_to_kopecks,
};
use zemeal::providers::{
    OfferSort, compare_offers_by_store, filter_offers_by_query, finalize_offers, lenta_mcp,
    local_feed,
};
use zemeal::share::{decode_cart, encode_cart};
use zemeal::state::AppState;
use zemeal::web::map::{
    MAP_HEIGHT, MAP_WIDTH, MapCamera, build_viewport, click_to_coordinates, render_overlay_svg,
};
use zemeal::web::render::{OFFERS_PAGE_SIZE, ViewContext, escape_html, render_page};

fn sample_test_pin() -> Result<LocationPin> {
    let coords = Coordinates::new(59.847_993_4, 30.261_357_2)?;
    LocationPin::new(
        "Санкт-Петербург, улица Подводника Кузьмина, 12".to_owned(),
        "12, улица Подводника Кузьмина, округ Княжево, Санкт-Петербург".to_owned(),
        coords,
        DEFAULT_RADIUS_KM,
    )
}

fn sample_stores() -> Vec<Store> {
    vec![
        Store {
            id: "lenta:2337".to_owned(),
            name: "Лента (alco, ТК2337)".to_owned(),
            brand: Some("Лента".to_owned()),
            address: "Санкт-Петербург, бульвар Новаторов, 45".to_owned(),
            coords: Some(Coordinates {
                lat: 59.846_58,
                lon: 30.266_308,
            }),
            distance_km: 0.32,
            source: StoreSource::LentaMcp,
            external_id: "2337".to_owned(),
            osm_type: None,
            osm_id: None,
            format_tag: Some("alco".to_owned()),
            capability: CatalogCapability::LiveApi,
        },
        Store {
            id: "osm:node:1001".to_owned(),
            name: "Пятёрочка".to_owned(),
            brand: Some("Пятёрочка".to_owned()),
            address: "улица Подводника Кузьмина, 18".to_owned(),
            coords: Some(Coordinates {
                lat: 59.849_1,
                lon: 30.263_0,
            }),
            distance_km: 0.153,
            source: StoreSource::OsmOverpass,
            external_id: "1001".to_owned(),
            osm_type: Some("NODE".to_owned()),
            osm_id: Some(1001),
            format_tag: Some("supermarket".to_owned()),
            capability: CatalogCapability::LocalCatalog,
        },
        Store {
            id: "osm:node:1002".to_owned(),
            name: "Магнит".to_owned(),
            brand: Some("Магнит".to_owned()),
            address: "бульвар Новаторов, 38".to_owned(),
            coords: Some(Coordinates {
                lat: 59.846_0,
                lon: 30.258_0,
            }),
            distance_km: 0.291,
            source: StoreSource::OsmOverpass,
            external_id: "1002".to_owned(),
            osm_type: Some("NODE".to_owned()),
            osm_id: Some(1002),
            format_tag: Some("supermarket".to_owned()),
            capability: CatalogCapability::LocalCatalog,
        },
    ]
}

#[test]
fn haversine_matches_real_spb_store_distance() -> Result<()> {
    let pin = sample_test_pin()?;
    let lenta_novatorov = Coordinates::new(59.846_58, 30.266_308)?;
    let dist_km = haversine_distance_km(pin.coords, lenta_novatorov);
    assert!(dist_km > 0.25 && dist_km < 0.40);
    Ok(())
}

#[test]
fn multi_store_aggregation_and_cheapest_comparison() {
    let stores = sample_stores();
    let feed = LocalFeed {
        id: "spb-local".to_owned(),
        name: "SPb Test Feed".to_owned(),
        source_path: "temp/test-feed.json".to_owned(),
        stores: Vec::new(),
        offers: vec![
            LocalFeedOffer {
                store_id: None,
                match_brand: Some("Пятёрочка".to_owned()),
                product_id: "5ka-milk-1".to_owned(),
                name: "Молоко Вологжанка 2,5% 1л".to_owned(),
                unit: Some("1000мл".to_owned()),
                barcode: None,
                price_rub: 89.99,
                regular_price_rub: Some(104.99),
                image_url: None,
                category: None,
                is_weight: false,
            },
            LocalFeedOffer {
                store_id: None,
                match_brand: Some("Магнит".to_owned()),
                product_id: "magnit-milk-1".to_owned(),
                name: "Молоко Вологжанка 2,5% 1л".to_owned(),
                unit: Some("1000мл".to_owned()),
                barcode: None,
                price_rub: 79.90,
                regular_price_rub: Some(99.90),
                image_url: None,
                category: None,
                is_weight: false,
            },
        ],
    };

    let manual = vec![ManualPrice {
        id: "mp1".to_owned(),
        store_id: "lenta:2337".to_owned(),
        product_name: "Молоко Вологжанка 2,5% 1л".to_owned(),
        unit: Some("1000мл".to_owned()),
        barcode: None,
        price_kopecks: 8399,
        updated_at: "2026-11-25T12:00:00Z".to_owned(),
    }];

    let mut offers = local_feed::search_feeds_and_manual(&stores, &[feed], &manual, "молоко");
    finalize_offers(&mut offers, OfferSort::Price);

    assert_eq!(offers.len(), 3);
    assert_eq!(offers.first().map(|o| o.price_kopecks), Some(7990));
    assert_eq!(
        offers.first().map(|o| o.store_name.as_str()),
        Some("Магнит")
    );

    let comparison = compare_offers_by_store(&offers);
    assert_eq!(comparison.len(), 3);
    assert_eq!(
        comparison.first().map(|row| row.store_name.as_str()),
        Some("Магнит")
    );
    assert_eq!(
        comparison.get(1).map(|row| row.store_name.as_str()),
        Some("Лента (alco, ТК2337)")
    );
    assert_eq!(
        comparison.get(2).map(|row| row.store_name.as_str()),
        Some("Пятёрочка")
    );
}

#[test]
fn cart_reversibility_and_share_hash_roundtrip() -> Result<()> {
    let pin = sample_test_pin()?;
    let offer_lenta = ProductOffer {
        offer_id: "o1".to_owned(),
        store_id: "lenta:2337".to_owned(),
        store_name: "Лента (alco, ТК2337)".to_owned(),
        store_address: "бульвар Новаторов, 45".to_owned(),
        store_distance_km: 0.32,
        product_id: "lenta-sku:728652".to_owned(),
        name: "Молоко Вологжанка 2,5% 1000мл".to_owned(),
        unit: Some("1000мл".to_owned()),
        barcode: None,
        price_kopecks: 8399,
        regular_price_kopecks: Some(11099),
        discount_percent: Some(24),
        stock: Some(19.0),
        url: None,
        image_url: Some(
            "https://cdn.api.lenta.com/resample/webp/500x500/photo/728652.webp".to_owned(),
        ),
        category: None,
        is_weight: false,
        source: "lenta-mcp:locc".to_owned(),
    };
    let offer_magnit = ProductOffer {
        offer_id: "o2".to_owned(),
        store_id: "osm:node:1002".to_owned(),
        store_name: "Магнит".to_owned(),
        store_address: "бульвар Новаторов, 38".to_owned(),
        store_distance_km: 0.291,
        product_id: "magnit-bread".to_owned(),
        name: "Хлеб Дарницкий".to_owned(),
        unit: Some("400г".to_owned()),
        barcode: None,
        price_kopecks: 5490,
        regular_price_kopecks: None,
        discount_percent: None,
        stock: None,
        url: None,
        image_url: None,
        category: None,
        is_weight: false,
        source: "feed:spb-local".to_owned(),
    };

    let mut cart = Cart::default();
    let id1 = cart.add_offer(&offer_lenta, 2, Some("взять 2 пакета".to_owned()))?;
    let id2 = cart.add_offer(&offer_magnit, 1, None)?;

    cart.set_checked(&id1, true)?;
    assert_eq!(cart.summarize().checked_count, 1);
    cart.set_checked(&id1, false)?;
    assert_eq!(cart.summarize().checked_count, 0);

    let hash = encode_cart(&cart, Some(&pin))?;
    assert!(hash.starts_with("zm1."));

    let url_wrapped = format!("https://zeyafix.github.io/zemeal/#cart={hash}");
    let decoded = decode_cart(&url_wrapped)?;
    assert_eq!(decoded.items.len(), 2);
    assert_eq!(
        decoded
            .items
            .first()
            .and_then(|item| item.image_url.as_deref()),
        Some("https://cdn.api.lenta.com/resample/webp/500x500/photo/728652.webp")
    );
    assert_eq!(
        decoded.location.as_ref().map(|loc| loc.radius_km),
        Some(2.0)
    );

    let mut receiver_cart = Cart::default();
    let imported = receiver_cart.apply_import(decoded.items, ImportMode::Replace);
    assert_eq!(imported, 2);
    let summary = receiver_cart.summarize();
    assert_eq!(summary.store_count, 2);
    assert_eq!(summary.total_kopecks, 8399 * 2 + 5490);
    assert_eq!(format_kopecks(summary.total_kopecks), "222.88 RUB");

    receiver_cart.undo()?;
    assert_eq!(receiver_cart.items.len(), 0);

    let _removed = cart.remove_item(&id2)?;
    assert_eq!(cart.items.len(), 1);
    cart.undo()?;
    assert_eq!(cart.items.len(), 2);

    let cleared = cart.clear();
    assert_eq!(cleared, 2);
    cart.undo()?;
    assert_eq!(cart.items.len(), 2);
    Ok(())
}

#[test]
fn share_hash_rejects_tampering_and_zip_bombs() -> Result<()> {
    let mut cart = Cart::default();
    let offer = ProductOffer {
        offer_id: "o1".to_owned(),
        store_id: "lenta:2337".to_owned(),
        store_name: "Лента".to_owned(),
        store_address: "бульвар Новаторов, 45".to_owned(),
        store_distance_km: 0.32,
        product_id: "sku1".to_owned(),
        name: "Вода 1.5л".to_owned(),
        unit: None,
        barcode: None,
        price_kopecks: parse_rubles_to_kopecks("66.99")?,
        regular_price_kopecks: None,
        discount_percent: None,
        stock: None,
        url: None,
        image_url: None,
        category: None,
        is_weight: false,
        source: "lenta-mcp:locc".to_owned(),
    };
    let _id = cart.add_offer(&offer, 1, None)?;
    let hash = encode_cart(&cart, None)?;

    let mut corrupted = hash;
    if let Some(last) = corrupted.pop() {
        corrupted.push(if last == '0' { '1' } else { '0' });
    }
    assert!(matches!(
        decode_cart(&corrupted),
        Err(ZemealError::ShareChecksum)
    ));

    let huge = vec![b'A'; 400_000];
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&huge)?;
    let compressed = encoder.finish()?;
    let crc = crc32fast::hash(&compressed);
    let bomb = format!("zm1.{}.{crc:08x}", URL_SAFE_NO_PAD.encode(&compressed));
    assert!(matches!(
        decode_cart(&bomb),
        Err(ZemealError::SharePayloadTooLarge)
    ));
    Ok(())
}

#[test]
fn web_map_center_click_preserves_coordinates_and_html_escapes_scripts() -> Result<()> {
    let pin = sample_test_pin()?;
    let camera = MapCamera::for_pin(&pin);
    let viewport = build_viewport(camera);
    assert_ne!(viewport.tiles.len(), 0);

    let clicked = click_to_coordinates(
        camera,
        f64::from(MAP_WIDTH) * 0.5,
        f64::from(MAP_HEIGHT) * 0.5,
    )?;
    assert!((clicked.lat - pin.coords.lat).abs() < 0.000_1);
    assert!((clicked.lon - pin.coords.lon).abs() < 0.000_1);

    let zoomed = camera.zoom_by(2);
    assert_eq!(zoomed.zoom, camera.zoom + 2);
    let panned = zoomed.pan_by_px(100.0, 0.0)?;
    assert!(panned.center.lon > zoomed.center.lon);

    let escaped = escape_html("<script>alert(\"xss\" & '1')</script>");
    assert_eq!(
        escaped,
        "&lt;script&gt;alert(&quot;xss&quot; &amp; &#39;1&#39;)&lt;/script&gt;"
    );

    let (brand, title) = lenta_mcp::format_hub_title("dy", "ТК1507");
    assert_eq!(brand, "Дом Лента (DIY)");
    assert_eq!(title, "Дом Лента (DIY)");
    assert_eq!(
        format_store_display_name("Гипер Лента (ТК363)"),
        "Гипер Лента"
    );
    assert_eq!(
        format_store_display_name("Дом Лента (DIY) (ТК1507)"),
        "Дом Лента (DIY)"
    );
    assert_eq!(format_store_display_name("Лента (hyper, ТК363)"), "Лента");
    assert!(offer_name_matches_query("Молоко 2,5% 1л", "молоко"));
    assert!(!offer_name_matches_query("Сметана 15%", "молоко"));
    assert!(!offer_name_matches_query(
        "Капуста белокочанная, весовая",
        "овощи"
    ));
    assert!(offer_name_matches_query("Яблоко красное", "яблоки"));
    assert_eq!(
        lenta_mcp::normalize_address_for_geocode(
            "Санкт-Петербург, пр-кт Ветеранов, 55,лит.А,пом.1-Н"
        ),
        "Санкт-Петербург, проспект Ветеранов, 55"
    );
    Ok(())
}

#[test]
fn product_category_classification_handles_ambiguous_names() {
    assert_eq!(
        ProductCategory::classify_name("Напиток овсяный NEMOLOKO Шоколадный, 200мл"),
        ProductCategory::Drinks
    );
    assert_eq!(
        ProductCategory::classify_name("Каша овсяная ЛЕНТА LIFE Молочная с малиной"),
        ProductCategory::Grocery
    );
    assert_eq!(
        ProductCategory::classify_name("Яйцо куриное С1 10шт"),
        ProductCategory::Dairy
    );
    assert_eq!(
        ProductCategory::classify_name("Филе грудки куриное охлажденное"),
        ProductCategory::Meat
    );
    assert_eq!(
        ProductCategory::classify_name("Масло подсолнечное рафинированное"),
        ProductCategory::Grocery
    );
    assert_eq!(
        ProductCategory::classify_name("Масло сливочное 82,5%"),
        ProductCategory::Dairy
    );
    assert_eq!(
        ProductCategory::classify_name("Вафельные рулетики со вкусом сгущенного молока"),
        ProductCategory::Sweets
    );
}

fn sample_web_offers() -> Vec<ProductOffer> {
    vec![
        ProductOffer {
            offer_id: "o1".to_owned(),
            store_id: "lenta:2337".to_owned(),
            store_name: "Вингараж (ТК2337)".to_owned(),
            store_address: "бульвар Новаторов, 45".to_owned(),
            store_distance_km: 0.32,
            product_id: "lenta-sku:1".to_owned(),
            name: "Молоко Лента 2,5%".to_owned(),
            unit: None,
            barcode: None,
            price_kopecks: 8399,
            regular_price_kopecks: Some(11099),
            discount_percent: Some(24),
            stock: None,
            url: None,
            image_url: Some("https://cdn.api.lenta.com/sample-milk.webp".to_owned()),
            category: None,
            is_weight: false,
            source: "lenta-mcp:locc".to_owned(),
        },
        ProductOffer {
            offer_id: "o2".to_owned(),
            store_id: "osm:node:1002".to_owned(),
            store_name: "Магнит".to_owned(),
            store_address: "бульвар Новаторов, 38".to_owned(),
            store_distance_km: 0.291,
            product_id: "magnit:1".to_owned(),
            name: "Лук репчатый, весовой".to_owned(),
            unit: Some("кг".to_owned()),
            barcode: None,
            price_kopecks: 4479,
            regular_price_kopecks: Some(4715),
            discount_percent: Some(5),
            stock: None,
            url: None,
            image_url: Some("javascript:alert(1)".to_owned()),
            category: None,
            is_weight: true,
            source: "feed:local".to_owned(),
        },
    ]
}

#[test]
fn weighted_lenta_items_use_per_kg_pricing() {
    let info = lenta_mcp::LentaWeightInfo {
        is_weight: true,
        weight_grams: Some(500),
        price_per_kg: Some(44.79),
        price_per_kg_regular: Some(47.15),
    };
    let (price, regular, is_weight) =
        lenta_mcp::resolve_per_kg_pricing(22.4, Some(23.58), Some(info));
    assert!(is_weight);
    assert!((price - 44.79).abs() < 0.001);
    assert!(regular.is_some_and(|val| (val - 47.15).abs() < 0.001));

    let scaled_info = lenta_mcp::LentaWeightInfo {
        is_weight: true,
        weight_grams: Some(500),
        price_per_kg: None,
        price_per_kg_regular: None,
    };
    let (scaled_price, scaled_reg, scaled_weight) =
        lenta_mcp::resolve_per_kg_pricing(30.0, Some(36.0), Some(scaled_info));
    assert!(scaled_weight);
    assert!((scaled_price - 60.0).abs() < 0.001);
    assert!(scaled_reg.is_some_and(|val| (val - 72.0).abs() < 0.001));
}

fn extract_section<'a>(html: &'a str, start_marker: &str, end_marker: &str) -> &'a str {
    html.find(start_marker)
        .and_then(|start| {
            let tail = html.get(start..)?;
            let end = tail.find(end_marker)?;
            tail.get(..end)
        })
        .unwrap_or("")
}

#[test]
fn web_render_supports_store_filter_and_safe_product_thumbnails() -> Result<()> {
    let pin = sample_test_pin()?;
    let camera = MapCamera::for_pin(&pin);
    let offers = sample_web_offers();
    let mut state = AppState {
        location: Some(pin),
        stores: sample_stores(),
        last_query: Some("молоко".to_owned()),
        ..AppState::default()
    };
    for offer in &offers {
        let _id = state.cart.add_offer(offer, 2, None)?;
    }
    state.last_offers = offers;

    let all_ctx = ViewContext {
        camera,
        notice: None,
        error: None,
        reports: Vec::new(),
        store_filter: String::new(),
        category_filter: String::new(),
        offer_store_filter: String::new(),
        offer_category_filter: String::new(),
        cart_store_filter: String::new(),
        page: 1,
        selected_sort: "price".to_owned(),
        brand_filter: String::new(),
        inspected_hash: None,
        inspected_cart: None,
        origin_url: "http://127.0.0.1:8080".to_owned(),
    };
    let html_all = render_page(&state, &all_ctx);
    assert!(html_all.contains("name=\"viewport\""));
    assert!(html_all.contains("@media (max-width:768px)"));
    assert!(html_all.contains("id=\"mobile-dock\""));
    assert!(html_all.contains("<script src=\"/app.js\" defer></script>"));
    assert!(html_all.contains("data-partial=\"workspace\""));
    assert!(html_all.contains("<select class=\"w-cat\" name=\"category\""));
    assert!(html_all.contains("<select class=\"w-store\" name=\"store\""));
    assert!(!html_all.contains("<select class=\"w-sort\""));
    assert!(html_all.contains("class=\"sort-switch\""));
    assert!(html_all.contains("sort=price_desc"));
    assert!(!html_all.contains("offer_store=lenta%3A2337"));
    assert!(!html_all.contains("offer_category=dairy"));
    assert!(html_all.contains("44.79 RUB/кг"));
    assert!(!html_all.contains("Экономия"));
    assert!(!html_all.contains("Осталось"));
    assert!(!html_all.contains("Отменить"));
    assert!(!html_all.contains("store-group"));
    assert!(!html_all.contains("quick-row"));
    assert!(html_all.contains("https://cdn.api.lenta.com/sample-milk.webp"));
    assert!(!html_all.contains("javascript:alert(1)"));
    assert!(html_all.contains("prod-thumb-empty"));

    let all_table_slice = extract_section(
        &html_all,
        "<table class=\"data-table offers-table\">",
        "</table>",
    );
    let img_pos = all_table_slice.find("https://cdn.api.lenta.com/sample-milk.webp");
    let price_pos = all_table_slice.find("83.99 RUB");
    assert!(img_pos.is_some() && price_pos.is_some() && img_pos < price_pos);

    let cart_slice = extract_section(&html_all, "<div id=\"cart\"", "<div id=\"share\"");
    assert!(cart_slice.contains("class=\"cat-group\""));
    assert!(cart_slice.contains("Молочка и яйца"));
    assert!(cart_slice.contains("Овощи и фрукты"));
    assert!(cart_slice.contains("<select class=\"cart-store-select\" name=\"cart_store\""));
    assert!(cart_slice.contains("value=\"lenta:2337\""));
    assert!(!cart_slice.contains("cart-store-chips"));
    assert!(cart_slice.contains("class=\"cart-stepper\""));
    assert!(cart_slice.contains("class=\"cart-del\""));
    assert!(!cart_slice.contains("cart_category="));
    assert!(cart_slice.contains("<span class=\"cart-qty\">2 кг</span>"));
    let minus_pos = cart_slice.find(">−</button>");
    let qty_pos = cart_slice.find("<span class=\"cart-qty\">");
    let plus_pos = cart_slice.find(">+</button>");
    assert!(minus_pos < qty_pos && qty_pos < plus_pos);

    let first_cart_item = extract_section(cart_slice, "<li class=\"cart-item", "</li>");
    assert!(!first_cart_item.contains("class=\"tag\""));

    let filtered_ctx = ViewContext {
        offer_store_filter: "lenta:2337".to_owned(),
        offer_category_filter: "dairy".to_owned(),
        cart_store_filter: "lenta:2337".to_owned(),
        ..all_ctx
    };
    let html_filtered = render_page(&state, &filtered_ctx);
    let table_slice = extract_section(
        &html_filtered,
        "<table class=\"data-table offers-table\">",
        "</table>",
    );
    assert!(table_slice.contains("Молоко Лента 2,5%"));
    assert!(!table_slice.contains("Лук репчатый, весовой"));

    let filtered_cart = extract_section(&html_filtered, "<div id=\"cart\"", "<div id=\"share\"");
    assert!(filtered_cart.contains("Молоко Лента 2,5%"));
    assert!(!filtered_cart.contains("Лук репчатый, весовой"));
    Ok(())
}

#[test]
fn web_render_cart_item_uses_thumbnail_title_toggle_and_compact_price() -> Result<()> {
    let pin = sample_test_pin()?;
    let camera = MapCamera::for_pin(&pin);
    let offers = sample_web_offers();
    let mut state = AppState {
        location: Some(pin),
        stores: sample_stores(),
        ..AppState::default()
    };
    let mut ids = Vec::new();
    for offer in &offers {
        ids.push(state.cart.add_offer(offer, 2, None)?);
    }
    let milk_id = ids
        .first()
        .cloned()
        .ok_or_else(|| ZemealError::InvalidInput("missing milk cart item".to_owned()))?;
    let onion_id = ids
        .get(1)
        .cloned()
        .ok_or_else(|| ZemealError::InvalidInput("missing onion cart item".to_owned()))?;
    if let Some(first) = state.cart.items.first_mut() {
        first.image_url = None;
    }
    let backfilled = state.cart.backfill_images_from_offers(&offers);
    assert_eq!(backfilled, 1);
    assert_eq!(
        state
            .cart
            .items
            .first()
            .and_then(|item| item.image_url.as_deref()),
        Some("https://cdn.api.lenta.com/sample-milk.webp")
    );
    state.last_offers.clear();

    let ctx = ViewContext {
        camera,
        notice: None,
        error: None,
        reports: Vec::new(),
        store_filter: String::new(),
        category_filter: String::new(),
        offer_store_filter: String::new(),
        offer_category_filter: String::new(),
        cart_store_filter: String::new(),
        page: 1,
        selected_sort: "price".to_owned(),
        brand_filter: String::new(),
        inspected_hash: None,
        inspected_cart: None,
        origin_url: "http://127.0.0.1:8080".to_owned(),
    };

    let html_unchecked = render_page(&state, &ctx);
    assert!(html_unchecked.contains("max-width:1280px;margin:0 auto"));
    assert!(html_unchecked.contains(
        ".cart-title-btn::after{content:\"\";position:absolute;inset:0;z-index:1;border-radius:8px}"
    ));
    let cart_unchecked = extract_section(&html_unchecked, "<div id=\"cart\"", "<div id=\"share\"");
    assert!(cart_unchecked.contains("class=\"cart-thumb\""));
    assert!(cart_unchecked.contains("https://cdn.api.lenta.com/sample-milk.webp"));
    assert!(cart_unchecked.contains("cart-thumb-empty"));
    assert!(!cart_unchecked.contains("javascript:alert(1)"));
    assert!(!cart_unchecked.contains("class=\"check-btn\""));
    assert!(!cart_unchecked.contains("class=\"cart-item-store\""));
    assert!(!cart_unchecked.contains("class=\"cart-unit-price\""));
    assert!(cart_unchecked.contains("<strong>167.98 RUB</strong>"));
    assert!(!cart_unchecked.contains("83.99 RUB"));
    assert!(cart_unchecked.contains("class=\"cart-title-btn\""));
    assert!(cart_unchecked.contains("action=\"/cart/check\""));
    assert!(cart_unchecked.contains("aria-pressed=\"false\""));

    state.cart.set_checked(&milk_id, true)?;
    let html_checked = render_page(&state, &ctx);
    let cart_checked = extract_section(&html_checked, "<div id=\"cart\"", "<div id=\"share\"");
    assert!(cart_checked.contains("class=\"cart-item is-checked\""));
    assert!(cart_checked.contains("action=\"/cart/uncheck\""));
    assert!(cart_checked.contains("aria-pressed=\"true\""));

    state.cart.set_checked(&onion_id, false)?;
    state.cart.set_quantity(&milk_id, 0)?;
    assert_eq!(state.cart.items.len(), 2);
    assert_eq!(state.cart.items.first().map(|item| item.quantity), Some(0));
    let html_zero = render_page(&state, &ctx);
    let cart_zero = extract_section(&html_zero, "<div id=\"cart\"", "<div id=\"share\"");
    assert!(cart_zero.contains("Молоко Лента 2,5%"));
    assert!(cart_zero.contains("<span class=\"cart-qty\">0</span>"));
    assert!(cart_zero.contains("<strong>0.00 RUB</strong>"));
    assert!(cart_zero.contains("aria-label=\"Уменьшить\" disabled"));

    let encoded = encode_cart(&state.cart, state.location.as_ref())?;
    let decoded = decode_cart(&encoded)?;
    assert_eq!(decoded.items.first().map(|item| item.quantity), Some(0));
    assert_eq!(
        decoded
            .items
            .get(1)
            .and_then(|item| item.image_url.as_deref()),
        None
    );

    state.cart.set_quantity(&milk_id, 1)?;
    assert_eq!(state.cart.items.first().map(|item| item.quantity), Some(1));
    Ok(())
}

fn build_paginated_offers(count: usize) -> Vec<ProductOffer> {
    (1..=count)
        .map(|idx| {
            let price = 1000 + u64::try_from(idx).unwrap_or(0) * 100;
            ProductOffer {
                offer_id: format!("o{idx}"),
                store_id: "lenta:2337".to_owned(),
                store_name: "Гипер Лента (ТК363)".to_owned(),
                store_address: "бульвар Новаторов, 45".to_owned(),
                store_distance_km: 0.32,
                product_id: format!("lenta-sku:{idx}"),
                name: format!("Товар тестовый #{idx}"),
                unit: None,
                barcode: None,
                price_kopecks: price,
                regular_price_kopecks: Some(price + 300),
                discount_percent: Some(23),
                stock: None,
                url: None,
                image_url: None,
                category: Some(ProductCategory::Grocery),
                is_weight: false,
                source: "lenta-mcp:locc".to_owned(),
            }
        })
        .collect()
}

#[test]
fn web_render_pagination_50_hides_empty_stores_and_cleans_ui() -> Result<()> {
    let pin = sample_test_pin()?;
    let camera = MapCamera::for_pin(&pin);
    let mut stores = sample_stores();
    stores.push(Store {
        id: "osm:node:9999".to_owned(),
        name: "Пустой Магазин OSM".to_owned(),
        brand: None,
        address: "улица Тестовая, 1".to_owned(),
        coords: Some(pin.coords),
        distance_km: 0.1,
        source: StoreSource::OsmOverpass,
        external_id: "9999".to_owned(),
        osm_type: Some("NODE".to_owned()),
        osm_id: Some(9999),
        format_tag: Some("convenience".to_owned()),
        capability: CatalogCapability::DiscoveryOnly,
    });

    let state = AppState {
        location: Some(pin.clone()),
        stores: stores.clone(),
        last_offers: build_paginated_offers(OFFERS_PAGE_SIZE + 5),
        ..AppState::default()
    };
    let ctx_p1 = ViewContext {
        camera,
        notice: None,
        error: None,
        reports: Vec::new(),
        store_filter: String::new(),
        category_filter: String::new(),
        offer_store_filter: String::new(),
        offer_category_filter: String::new(),
        cart_store_filter: String::new(),
        page: 1,
        selected_sort: "price".to_owned(),
        brand_filter: String::new(),
        inspected_hash: None,
        inspected_cart: None,
        origin_url: "http://127.0.0.1:8080".to_owned(),
    };
    let html_p1 = render_page(&state, &ctx_p1);
    assert!(!html_p1.contains("Пустой Магазин OSM"));
    assert!(!html_p1.contains("(ТК363)"));
    assert!(html_p1.contains("Гипер Лента"));
    assert!(!html_p1.contains("Координаты"));
    assert!(!html_p1.contains("Добавить вручную"));
    assert!(!html_p1.contains("Свои цены"));
    assert!(!html_p1.contains("compare-grid"));
    assert!(!html_p1.contains("action=\"/map/pan\""));
    assert!(html_p1.contains(
        "<div id=\"map-hud\" class=\"map-overlay map-tl\"><strong class=\"brand\">ZeMeal</strong></div>"
    ));
    assert!(html_p1.contains(
        "id=\"radius-slider\" class=\"radius-slider\" type=\"range\" name=\"km\" min=\"0.5\" max=\"20\" step=\"0.1\""
    ));
    assert!(
        html_p1.contains("<details id=\"stores\" class=\"drawer\"><summary>Магазины (3)</summary>")
    );
    let offers_p1 = extract_section(
        &html_p1,
        "<table class=\"data-table offers-table\">",
        "</table>",
    );
    assert!(!offers_p1.contains("<th>Км</th>"));
    assert!(!offers_p1.contains("td-dist"));
    assert!(!offers_p1.contains("+ В корзину"));
    assert!(offers_p1.contains("class=\"btn btn-primary btn-cart-add\""));
    assert!(offers_p1.contains("class=\"cart-ico\""));
    assert!(offers_p1.contains("class=\"disc-badge\""));
    assert!(html_p1.contains("id=\"offers-top\""));
    assert!(html_p1.contains("data-scroll-target=\"offers-top\""));
    assert!(html_p1.contains("1–50 из 55"));
    assert!(html_p1.contains("page=2"));
    assert!(html_p1.contains("Товар тестовый #50"));
    assert!(!html_p1.contains("Товар тестовый #51"));

    let ctx_p2 = ViewContext {
        page: 2,
        ..ctx_p1.clone()
    };
    let html_p2 = render_page(&state, &ctx_p2);
    assert!(html_p2.contains("51–55 из 55"));
    assert!(html_p2.contains("Товар тестовый #51"));
    assert!(html_p2.contains("Товар тестовый #55"));
    assert!(!html_p2.contains("Товар тестовый #50"));

    let ctx_desc = ViewContext {
        selected_sort: "price_desc".to_owned(),
        ..ctx_p1
    };
    let html_desc = render_page(&state, &ctx_desc);
    let desc_offers = extract_section(
        &html_desc,
        "<table class=\"data-table offers-table\">",
        "</table>",
    );
    assert!(desc_offers.contains("Товар тестовый #55"));
    assert!(!desc_offers.contains("Товар тестовый #1<"));

    let svg = render_overlay_svg(camera, Some(&pin), &stores);
    assert!(!svg.contains("#475569"));
    Ok(())
}

#[test]
fn search_applies_category_filter_together_with_name_query() {
    let mut offers = sample_web_offers();
    offers.push(ProductOffer {
        offer_id: "o3".to_owned(),
        store_id: "lenta:2337".to_owned(),
        store_name: "Гипер Лента".to_owned(),
        store_address: "улица Руставели, 43".to_owned(),
        store_distance_km: 1.0,
        product_id: "lenta-sku:3".to_owned(),
        name: "Хлебцы с луком, 75г".to_owned(),
        unit: Some("75г".to_owned()),
        barcode: None,
        price_kopecks: 2699,
        regular_price_kopecks: None,
        discount_percent: None,
        stock: None,
        url: None,
        image_url: None,
        category: None,
        is_weight: false,
        source: "lenta-mcp:locc".to_owned(),
    });

    let mut by_name_and_cat = offers.clone();
    filter_offers_by_query(&mut by_name_and_cat, "лук", Some(ProductCategory::Produce));
    assert_eq!(by_name_and_cat.len(), 1);
    assert_eq!(
        by_name_and_cat.first().map(|item| item.name.as_str()),
        Some("Лук репчатый, весовой")
    );

    let mut by_name_only = offers.clone();
    filter_offers_by_query(&mut by_name_only, "лук", None);
    assert_eq!(by_name_only.len(), 2);

    let mut by_cat_only = offers;
    filter_offers_by_query(&mut by_cat_only, "", Some(ProductCategory::Dairy));
    assert_eq!(by_cat_only.len(), 1);
    assert_eq!(
        by_cat_only.first().map(|item| item.name.as_str()),
        Some("Молоко Лента 2,5%")
    );
}

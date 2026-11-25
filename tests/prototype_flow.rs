use std::io::Write;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::Compression;
use flate2::write::DeflateEncoder;

use zemeal::cart::{Cart, ImportMode};
use zemeal::error::{Result, ZemealError};
use zemeal::geo::{Coordinates, DEFAULT_RADIUS_KM, LocationPin, haversine_distance_km};
use zemeal::model::{
    CatalogCapability, LocalFeed, LocalFeedOffer, ManualPrice, ProductOffer, Store, StoreSource,
    format_kopecks, parse_rubles_to_kopecks,
};
use zemeal::providers::{
    OfferSort, compare_offers_by_store, finalize_offers, lenta_mcp, local_feed,
};
use zemeal::share::{decode_cart, encode_cart};
use zemeal::web::map::{MAP_HEIGHT, MAP_WIDTH, MapCamera, build_viewport, click_to_coordinates};
use zemeal::web::render::escape_html;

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
    assert_eq!(title, "Дом Лента (DIY) (ТК1507)");
    assert_eq!(
        lenta_mcp::normalize_address_for_geocode(
            "Санкт-Петербург, пр-кт Ветеранов, 55,лит.А,пом.1-Н"
        ),
        "Санкт-Петербург, проспект Ветеранов, 55"
    );
    Ok(())
}

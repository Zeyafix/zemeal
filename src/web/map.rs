use std::f64::consts::PI;
use std::fmt::Write as _;

use crate::error::Result;
use crate::geo::Coordinates;
use crate::model::{CatalogCapability, Store};

pub const MAP_WIDTH: u32 = 520;
pub const MAP_HEIGHT: u32 = 360;
const TILE_SIZE: f64 = 256.0;
const EARTH_CIRCUMFERENCE_M: f64 = 40_075_016.685_578_49;
const MAX_MERCATOR_LAT: f64 = 85.051_128_78;
const MIN_ZOOM: u8 = 10;
const MAX_ZOOM: u8 = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct TilePlacement {
    pub z: u8,
    pub x: u32,
    pub y: u32,
    pub left_px: f64,
    pub top_px: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MapViewport {
    pub center: Coordinates,
    pub radius_km: f64,
    pub zoom: u8,
    pub radius_px: f64,
    pub origin_x: f64,
    pub origin_y: f64,
    pub tiles: Vec<TilePlacement>,
}

#[must_use]
pub fn choose_zoom(lat: f64, radius_km: f64) -> u8 {
    let clamped_lat = lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    let max_radius_px = f64::from(MAP_HEIGHT) * 0.40;
    let meters = (radius_km * 1000.0).max(50.0);

    let mut chosen = MIN_ZOOM;
    for zoom in MIN_ZOOM..=MAX_ZOOM {
        let mpp = meters_per_pixel(zoom, clamped_lat);
        let px = meters / mpp;
        if px <= max_radius_px {
            chosen = zoom;
        }
    }
    chosen
}

#[must_use]
pub fn meters_per_pixel(zoom: u8, lat: f64) -> f64 {
    let scale = TILE_SIZE * 2_f64.powi(i32::from(zoom));
    (EARTH_CIRCUMFERENCE_M * lat.to_radians().cos().abs().max(0.01)) / scale
}

#[must_use]
pub fn project_global_px(coords: Coordinates, zoom: u8) -> (f64, f64) {
    let scale = TILE_SIZE * 2_f64.powi(i32::from(zoom));
    let clamped_lat = coords.lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    let x = ((coords.lon + 180.0) / 360.0) * scale;
    let lat_rad = clamped_lat.to_radians();
    let merc_y = (lat_rad.tan() + 1.0 / lat_rad.cos()).ln();
    let y = (1.0 - merc_y / PI) * 0.5 * scale;
    (x, y)
}

pub fn unproject_global_px(gx: f64, gy: f64, zoom: u8) -> Result<Coordinates> {
    let scale = TILE_SIZE * 2_f64.powi(i32::from(zoom));
    let lon = (gx / scale).mul_add(360.0, -180.0).clamp(-180.0, 180.0);
    let n = (2.0 * PI).mul_add(-(gy / scale), PI);
    let lat = n
        .sinh()
        .atan()
        .to_degrees()
        .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    Coordinates::new(lat, lon)
}

pub fn click_to_coordinates(
    center: Coordinates,
    zoom: u8,
    click_x: f64,
    click_y: f64,
) -> Result<Coordinates> {
    let (center_horiz, center_vert) = project_global_px(center, zoom);
    let clamped_x = click_x.clamp(0.0, f64::from(MAP_WIDTH));
    let clamped_y = click_y.clamp(0.0, f64::from(MAP_HEIGHT));
    let gx = f64::from(MAP_WIDTH).mul_add(-0.5, center_horiz) + clamped_x;
    let gy = f64::from(MAP_HEIGHT).mul_add(-0.5, center_vert) + clamped_y;
    unproject_global_px(gx, gy, zoom)
}

#[must_use]
pub fn build_viewport(center: Coordinates, radius_km: f64) -> MapViewport {
    let zoom = choose_zoom(center.lat, radius_km);
    let (center_horiz, center_vert) = project_global_px(center, zoom);
    let origin_x = f64::from(MAP_WIDTH).mul_add(-0.5, center_horiz);
    let origin_y = f64::from(MAP_HEIGHT).mul_add(-0.5, center_vert);
    let mpp = meters_per_pixel(zoom, center.lat);
    let radius_px = (radius_km * 1000.0) / mpp;

    let tiles = compute_tiles(zoom, origin_x, origin_y);
    MapViewport {
        center,
        radius_km,
        zoom,
        radius_px,
        origin_x,
        origin_y,
        tiles,
    }
}

fn compute_tiles(zoom: u8, origin_x: f64, origin_y: f64) -> Vec<TilePlacement> {
    let tile_count = 1u32.checked_shl(u32::from(zoom)).unwrap_or(1);
    let col_start = floor_div_tile(origin_x);
    let col_end = floor_div_tile(origin_x + f64::from(MAP_WIDTH));
    let row_start = floor_div_tile(origin_y);
    let row_end = floor_div_tile(origin_y + f64::from(MAP_HEIGHT));

    let mut tiles = Vec::new();
    for row in row_start..=row_end {
        let Ok(tile_row) = u32::try_from(row) else {
            continue;
        };
        if tile_row >= tile_count {
            continue;
        }
        for col in col_start..=col_end {
            let wrapped_col = col.rem_euclid(i64::from(tile_count));
            let Ok(tile_col) = u32::try_from(wrapped_col) else {
                continue;
            };
            let left_px = f64::from(i32::try_from(col).unwrap_or(0)).mul_add(TILE_SIZE, -origin_x);
            let top_px = f64::from(i32::try_from(row).unwrap_or(0)).mul_add(TILE_SIZE, -origin_y);
            tiles.push(TilePlacement {
                z: zoom,
                x: tile_col,
                y: tile_row,
                left_px,
                top_px,
            });
        }
    }
    tiles
}

fn floor_div_tile(px: f64) -> i64 {
    let raw = (px / TILE_SIZE).floor();
    let formatted = format!("{raw:.0}");
    formatted.parse::<i64>().unwrap_or(0)
}

#[must_use]
pub fn render_overlay_svg(center: Coordinates, radius_km: f64, stores: &[Store]) -> String {
    let viewport = build_viewport(center, radius_km);
    let cx = f64::from(MAP_WIDTH) * 0.5;
    let cy = f64::from(MAP_HEIGHT) * 0.5;

    let mut svg = String::with_capacity(4096);
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{MAP_WIDTH}\" height=\"{MAP_HEIGHT}\" viewBox=\"0 0 {MAP_WIDTH} {MAP_HEIGHT}\">"
    );
    let _ = write!(
        svg,
        "<circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{r:.1}\" fill=\"rgba(37,99,235,0.12)\" stroke=\"#2563eb\" stroke-width=\"2\" stroke-dasharray=\"6 4\"/>",
        r = viewport.radius_px
    );

    for store in stores {
        let Some(coords) = store.coords else {
            continue;
        };
        let (gx, gy) = project_global_px(coords, viewport.zoom);
        let sx = gx - viewport.origin_x;
        let sy = gy - viewport.origin_y;
        if sx < -8.0
            || sx > f64::from(MAP_WIDTH) + 8.0
            || sy < -8.0
            || sy > f64::from(MAP_HEIGHT) + 8.0
        {
            continue;
        }
        let (fill, radius) = match store.capability {
            CatalogCapability::LiveApi => ("#059669", "6"),
            CatalogCapability::LocalCatalog | CatalogCapability::OpenPrices => ("#d97706", "5.5"),
            CatalogCapability::DiscoveryOnly => ("#475569", "3.8"),
        };
        let _ = write!(
            svg,
            "<circle cx=\"{sx:.1}\" cy=\"{sy:.1}\" r=\"{radius}\" fill=\"{fill}\" stroke=\"#ffffff\" stroke-width=\"1.4\"/>"
        );
    }

    let _ = write!(
        svg,
        "<circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"12\" fill=\"rgba(220,38,38,0.20)\"/>"
    );
    let _ = write!(
        svg,
        "<circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"6\" fill=\"#dc2626\" stroke=\"#ffffff\" stroke-width=\"2.2\"/>"
    );
    let _ = write!(
        svg,
        "<rect x=\"10\" y=\"10\" width=\"124\" height=\"24\" rx=\"12\" fill=\"rgba(15,23,42,0.78)\"/>"
    );
    let _ = write!(
        svg,
        "<text x=\"72\" y=\"26\" text-anchor=\"middle\" font-family=\"system-ui,sans-serif\" font-size=\"12\" font-weight=\"600\" fill=\"#ffffff\">Радиус: {radius_km:.2} км</text>"
    );
    svg.push_str("</svg>");
    svg
}

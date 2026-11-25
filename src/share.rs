use std::io::{Read, Write};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};

use crate::cart::{Cart, CartItem};
use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, LocationPin, validate_radius_km};
use crate::model::{ProductCategory, sanitize_https_url, sanitize_text};

const SHARE_VERSION: u8 = 1;
const SHARE_PREFIX: &str = "zm1";
const MAX_HASH_LENGTH: usize = 65_536;
const MAX_DECOMPRESSED_BYTES: usize = 262_144;
const MAX_SHARED_ITEMS: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WireLocation {
    q: String,
    d: String,
    la: f64,
    lo: f64,
    r: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WireCartItem {
    sid: String,
    sn: String,
    sa: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sd: Option<f64>,
    pid: String,
    pn: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    u: Option<String>,
    p: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    rp: Option<u64>,
    q: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    c: Option<bool>,
    src: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    n: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cat: Option<ProductCategory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    w: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    img: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WirePayload {
    v: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    l: Option<WireLocation>,
    i: Vec<WireCartItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedSharedCart {
    pub version: u8,
    pub location: Option<LocationPin>,
    pub items: Vec<CartItem>,
}

pub fn encode_cart(cart: &Cart, location: Option<&LocationPin>) -> Result<String> {
    if cart.items.len() > MAX_SHARED_ITEMS {
        return Err(ZemealError::SharePayloadTooLarge);
    }

    let wire_location = location.map(|pin| WireLocation {
        q: sanitize_text(&pin.query),
        d: sanitize_text(&pin.display_name),
        la: pin.coords.lat,
        lo: pin.coords.lon,
        r: pin.radius_km,
    });

    let wire_items = cart
        .items
        .iter()
        .map(|item| WireCartItem {
            sid: sanitize_text(&item.store_id),
            sn: sanitize_text(&item.store_name),
            sa: sanitize_text(&item.store_address),
            sd: item.store_distance_km,
            pid: sanitize_text(&item.product_id),
            pn: sanitize_text(&item.product_name),
            u: item.unit.as_deref().map(sanitize_text),
            p: item.price_kopecks,
            rp: item.regular_price_kopecks,
            q: item.quantity,
            c: item.checked.then_some(true),
            src: sanitize_text(&item.source),
            n: item.note.as_deref().map(sanitize_text),
            cat: Some(item.effective_category()),
            w: item.is_weight.then_some(true),
            img: item.image_url.as_deref().and_then(sanitize_https_url),
        })
        .collect();

    let payload = WirePayload {
        v: SHARE_VERSION,
        l: wire_location,
        i: wire_items,
    };

    let json_bytes = serde_json::to_vec(&payload)?;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&json_bytes)?;
    let compressed = encoder.finish()?;
    let checksum = crc32fast::hash(&compressed);
    let b64_body = URL_SAFE_NO_PAD.encode(&compressed);

    let result = format!("{SHARE_PREFIX}.{b64_body}.{checksum:08x}");
    if result.len() > MAX_HASH_LENGTH {
        return Err(ZemealError::SharePayloadTooLarge);
    }
    Ok(result)
}

pub fn decode_cart(raw_input: &str) -> Result<DecodedSharedCart> {
    let token = extract_hash_token(raw_input);
    if token.len() > MAX_HASH_LENGTH {
        return Err(ZemealError::SharePayloadTooLarge);
    }

    let mut parts = token.split('.');
    let prefix = parts
        .next()
        .ok_or_else(|| ZemealError::ShareFormat("missing prefix".to_owned()))?;
    let body = parts
        .next()
        .ok_or_else(|| ZemealError::ShareFormat("missing payload".to_owned()))?;
    let crc_hex = parts
        .next()
        .ok_or_else(|| ZemealError::ShareFormat("missing checksum".to_owned()))?;
    if parts.next().is_some() {
        return Err(ZemealError::ShareFormat(
            "unexpected extra segments".to_owned(),
        ));
    }

    if prefix != SHARE_PREFIX {
        return Err(ZemealError::ShareFormat(format!(
            "unsupported format prefix `{prefix}`"
        )));
    }
    if crc_hex.len() != 8 {
        return Err(ZemealError::ShareFormat(
            "checksum must be 8 hex digits".to_owned(),
        ));
    }
    let expected_crc = u32::from_str_radix(crc_hex, 16)
        .map_err(|_| ZemealError::ShareFormat("invalid checksum hex".to_owned()))?;

    let compressed = URL_SAFE_NO_PAD
        .decode(body)
        .map_err(|err| ZemealError::ShareFormat(format!("invalid base64url: {err}")))?;

    let actual_crc = crc32fast::hash(&compressed);
    if actual_crc != expected_crc {
        return Err(ZemealError::ShareChecksum);
    }

    let limit = u64::try_from(MAX_DECOMPRESSED_BYTES)
        .map_err(|_| ZemealError::SharePayloadTooLarge)?
        .saturating_add(1);
    let mut decoder = DeflateDecoder::new(compressed.as_slice()).take(limit);
    let mut json_bytes = Vec::new();
    let _read = decoder.read_to_end(&mut json_bytes)?;
    if json_bytes.len() > MAX_DECOMPRESSED_BYTES {
        return Err(ZemealError::SharePayloadTooLarge);
    }

    let wire: WirePayload = serde_json::from_slice(&json_bytes)
        .map_err(|err| ZemealError::ShareFormat(format!("invalid payload JSON: {err}")))?;

    if wire.v != SHARE_VERSION {
        return Err(ZemealError::ShareFormat(format!(
            "unsupported payload version {}",
            wire.v
        )));
    }
    if wire.i.len() > MAX_SHARED_ITEMS {
        return Err(ZemealError::SharePayloadTooLarge);
    }

    let location = decode_wire_location(wire.l)?;
    let items = decode_wire_items(wire.i)?;

    Ok(DecodedSharedCart {
        version: wire.v,
        location,
        items,
    })
}

fn decode_wire_location(wire_loc: Option<WireLocation>) -> Result<Option<LocationPin>> {
    match wire_loc {
        Some(loc) => {
            let coords = Coordinates::new(loc.la, loc.lo)?;
            validate_radius_km(loc.r)?;
            Ok(Some(LocationPin {
                query: sanitize_text(&loc.q),
                display_name: sanitize_text(&loc.d),
                coords,
                radius_km: loc.r,
            }))
        }
        None => Ok(None),
    }
}

fn decode_wire_items(wire_items: Vec<WireCartItem>) -> Result<Vec<CartItem>> {
    let mut items = Vec::with_capacity(wire_items.len());
    for (idx, item) in wire_items.into_iter().enumerate() {
        if item.q == 0 {
            return Err(ZemealError::ShareFormat(
                "item quantity must be >= 1".to_owned(),
            ));
        }
        let store_id = sanitize_text(&item.sid);
        let store_name = sanitize_text(&item.sn);
        let product_name = sanitize_text(&item.pn);
        if store_id.is_empty() || store_name.is_empty() || product_name.is_empty() {
            return Err(ZemealError::ShareFormat(
                "store and product fields must not be empty".to_owned(),
            ));
        }
        items.push(CartItem {
            id: format!("preview-{}", idx + 1),
            store_id,
            store_name,
            store_address: sanitize_text(&item.sa),
            store_distance_km: item
                .sd
                .filter(|distance| distance.is_finite() && *distance >= 0.0),
            product_id: sanitize_text(&item.pid),
            product_name,
            unit: item
                .u
                .map(|val| sanitize_text(&val))
                .filter(|v| !v.is_empty()),
            price_kopecks: item.p,
            regular_price_kopecks: item.rp,
            quantity: item.q,
            checked: item.c.unwrap_or(false),
            source: sanitize_text(&item.src),
            note: item
                .n
                .map(|val| sanitize_text(&val))
                .filter(|v| !v.is_empty()),
            category: item.cat,
            is_weight: item.w.unwrap_or(false),
            image_url: item.img.as_deref().and_then(sanitize_https_url),
        });
    }
    Ok(items)
}

fn extract_hash_token(raw_input: &str) -> &str {
    let trimmed = raw_input.trim();
    if let Some((_, tail)) = trimmed.split_once("#cart=") {
        return tail.split('&').next().unwrap_or(tail);
    }
    if let Some((_, tail)) = trimmed.split_once("cart=") {
        return tail.split('&').next().unwrap_or(tail);
    }
    trimmed
}

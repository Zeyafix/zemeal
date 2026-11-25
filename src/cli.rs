use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;

use crate::cart::{CartSummary, CustomCartItem, ImportMode};
use crate::error::{Result, ZemealError};
use crate::geo::{Coordinates, DEFAULT_RADIUS_KM, LocationPin, validate_radius_km};
use crate::model::{
    CatalogCapability, ManualPrice, ProductCategory, ProductOffer, ProviderReport, Store,
    StoreComparisonRow, StoreSource, format_kopecks, format_price_label, format_store_display_name,
    parse_rubles_to_kopecks, sanitize_text,
};
use crate::providers::{
    OfferQuery, OfferSort, aggregate_offers, build_http_client, compare_offers_by_store,
    discover_nearby_stores, hydrate_cart_images, local_feed, nominatim,
};
use crate::share::{DecodedSharedCart, decode_cart, encode_cart};
use crate::state::AppState;
use crate::web;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SortArg {
    Price,
    PriceDesc,
    Distance,
    Store,
}

impl From<SortArg> for OfferSort {
    fn from(value: SortArg) -> Self {
        match value {
            SortArg::Price => Self::Price,
            SortArg::PriceDesc => Self::PriceDesc,
            SortArg::Distance => Self::Distance,
            SortArg::Store => Self::Store,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ImportModeArg {
    Replace,
    Merge,
}

impl From<ImportModeArg> for ImportMode {
    fn from(value: ImportModeArg) -> Self {
        match value {
            ImportModeArg::Replace => Self::Replace,
            ImportModeArg::Merge => Self::Merge,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum StoreSourceArg {
    LentaMcp,
    OsmOverpass,
    LocalFeed,
}

impl From<StoreSourceArg> for StoreSource {
    fn from(value: StoreSourceArg) -> Self {
        match value {
            StoreSourceArg::LentaMcp => Self::LentaMcp,
            StoreSourceArg::OsmOverpass => Self::OsmOverpass,
            StoreSourceArg::LocalFeed => Self::LocalFeed,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "zemeal",
    version,
    about = "Local nearby-store product aggregator prototype"
)]
pub struct Cli {
    #[arg(long, global = true)]
    pub state: Option<PathBuf>,

    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    Location {
        #[command(subcommand)]
        action: LocationAction,
    },
    Stores {
        #[command(subcommand)]
        action: StoresAction,
    },
    Products {
        #[command(subcommand)]
        action: ProductsAction,
    },
    Cart {
        #[command(subcommand)]
        action: CartAction,
    },
    Feed {
        #[command(subcommand)]
        action: FeedAction,
    },
    Price {
        #[command(subcommand)]
        action: PriceAction,
    },
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,

        #[arg(long, default_value_t = 8080)]
        port: u16,
    },
}

#[derive(Debug, Subcommand)]
pub enum LocationAction {
    Set(LocationSetArgs),
    Radius {
        #[arg(long)]
        km: f64,
    },
    Show,
    Clear,
}

#[derive(Debug, Args)]
pub struct LocationSetArgs {
    #[arg(long)]
    pub address: Option<String>,

    #[arg(long)]
    pub lat: Option<f64>,

    #[arg(long)]
    pub lon: Option<f64>,

    #[arg(long)]
    pub label: Option<String>,

    #[arg(long, default_value_t = DEFAULT_RADIUS_KM)]
    pub radius_km: f64,
}

#[derive(Debug, Subcommand)]
pub enum StoresAction {
    Refresh,
    List(StoresListArgs),
    Clear,
}

#[derive(Debug, Args)]
pub struct StoresListArgs {
    #[arg(long)]
    pub brand: Option<String>,

    #[arg(long, value_enum)]
    pub source: Option<StoreSourceArg>,

    #[arg(long)]
    pub catalog_only: bool,

    #[arg(long, default_value_t = 50)]
    pub limit: usize,
}

#[derive(Debug, Subcommand)]
pub enum ProductsAction {
    Search(ProductsSearchArgs),
    Compare(ProductsCompareArgs),
}

#[derive(Debug, Args)]
pub struct ProductsSearchArgs {
    #[arg(long, default_value = "")]
    pub query: String,

    #[arg(long)]
    pub store: Option<String>,

    #[arg(long)]
    pub category: Option<String>,

    #[arg(long, value_enum, default_value_t = SortArg::Price)]
    pub sort: SortArg,

    #[arg(long, default_value_t = 50)]
    pub limit: usize,

    #[arg(long, default_value_t = 1)]
    pub page: usize,
}

#[derive(Debug, Args)]
pub struct ProductsCompareArgs {
    #[arg(long)]
    pub query: String,
}

#[derive(Debug, Subcommand)]
pub enum CartAction {
    Add {
        #[arg(long)]
        offer: String,

        #[arg(long, default_value_t = 1)]
        qty: u32,

        #[arg(long)]
        note: Option<String>,
    },
    AddCustom(CartAddCustomArgs),
    SetQty {
        #[arg(long)]
        item: String,

        #[arg(long)]
        qty: u32,
    },
    Check {
        #[arg(long)]
        item: String,
    },
    Uncheck {
        #[arg(long)]
        item: String,
    },
    Remove {
        #[arg(long)]
        item: String,
    },
    Clear,
    Undo,
    Show {
        #[arg(long)]
        category: Option<String>,

        #[arg(long)]
        store: Option<String>,
    },
    ExportHash,
    InspectHash {
        hash: String,
    },
    ImportHash {
        hash: String,

        #[arg(long, value_enum, default_value_t = ImportModeArg::Replace)]
        mode: ImportModeArg,

        #[arg(long)]
        apply_location: bool,
    },
}

#[derive(Debug, Args)]
pub struct CartAddCustomArgs {
    #[arg(long)]
    pub store: String,

    #[arg(long)]
    pub name: String,

    #[arg(long)]
    pub price: String,

    #[arg(long, default_value_t = 1)]
    pub qty: u32,

    #[arg(long)]
    pub unit: Option<String>,

    #[arg(long)]
    pub note: Option<String>,

    #[arg(long)]
    pub category: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum FeedAction {
    Attach {
        #[arg(long)]
        path: PathBuf,
    },
    List,
    Detach {
        #[arg(long)]
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum PriceAction {
    Set {
        #[arg(long)]
        store: String,

        #[arg(long)]
        name: String,

        #[arg(long)]
        price: String,

        #[arg(long)]
        unit: Option<String>,

        #[arg(long)]
        barcode: Option<String>,
    },
    List,
    Remove {
        #[arg(long)]
        id: String,
    },
}

#[derive(Debug, Serialize)]
struct StoresRefreshOutput<'a> {
    location: &'a LocationPin,
    total_stores: usize,
    reports: &'a [ProviderReport],
    stores: &'a [Store],
}

#[derive(Debug, Serialize)]
struct ProductsSearchOutput<'a> {
    query: &'a str,
    total_offers: usize,
    reports: &'a [ProviderReport],
    offers: &'a [ProductOffer],
}

#[derive(Debug, Serialize)]
struct ProductsCompareOutput<'a> {
    query: &'a str,
    reports: &'a [ProviderReport],
    stores: &'a [StoreComparisonRow],
}

#[derive(Debug, Serialize)]
struct ExportHashOutput {
    hash: String,
    bytes: usize,
    item_count: usize,
}

#[derive(Debug, Serialize)]
struct ActionMessage {
    status: &'static str,
    message: String,
}

pub fn run(cli: Cli) -> Result<()> {
    let state_path = cli.state.unwrap_or_else(AppState::default_path);
    let mut state = AppState::load(&state_path)?;
    let format = cli.format;

    match cli.command {
        Command::Location { action } => handle_location(action, &mut state, &state_path, format),
        Command::Stores { action } => handle_stores(action, &mut state, &state_path, format),
        Command::Products { action } => handle_products(action, &mut state, &state_path, format),
        Command::Cart { action } => handle_cart(action, &mut state, &state_path, format),
        Command::Feed { action } => handle_feed(action, &mut state, &state_path, format),
        Command::Price { action } => handle_price(action, &mut state, &state_path, format),
        Command::Serve { host, port } => web::serve(&host, port, &state_path),
    }
}

fn handle_location(
    action: LocationAction,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    match action {
        LocationAction::Set(args) => {
            let pin = resolve_location_pin(args)?;
            state.location = Some(pin.clone());
            state.stores.clear();
            state.last_offers.clear();
            state.last_query = None;
            state.save(state_path)?;
            emit_location(Some(&pin), format)
        }
        LocationAction::Radius { km } => {
            validate_radius_km(km)?;
            let Some(pin) = state.location.as_mut() else {
                return Err(ZemealError::LocationNotSet);
            };
            pin.radius_km = km;
            let updated = pin.clone();
            state.stores.retain(|store| store.distance_km <= km);
            state.last_offers.clear();
            state.save(state_path)?;
            emit_location(Some(&updated), format)
        }
        LocationAction::Show => emit_location(state.location.as_ref(), format),
        LocationAction::Clear => {
            state.location = None;
            state.stores.clear();
            state.last_offers.clear();
            state.last_query = None;
            state.save(state_path)?;
            emit_action("cleared", "location pin and cached stores cleared", format)
        }
    }
}

fn resolve_location_pin(args: LocationSetArgs) -> Result<LocationPin> {
    validate_radius_km(args.radius_km)?;
    if let Some(address) = args.address {
        let client = build_http_client()?;
        return nominatim::geocode_address(&client, &address, args.radius_km);
    }
    match (args.lat, args.lon) {
        (Some(lat), Some(lon)) => {
            let coords = Coordinates::new(lat, lon)?;
            let label = args
                .label
                .as_deref()
                .map(sanitize_text)
                .filter(|val| !val.is_empty())
                .unwrap_or_else(|| format!("{lat:.6}, {lon:.6}"));
            LocationPin::new(label.clone(), label, coords, args.radius_km)
        }
        _ => Err(ZemealError::InvalidInput(
            "provide either --address or both --lat and --lon".to_owned(),
        )),
    }
}

fn handle_stores(
    action: StoresAction,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    match action {
        StoresAction::Refresh => {
            let pin = state.location.clone().ok_or(ZemealError::LocationNotSet)?;
            let client = build_http_client()?;
            let (stores, reports) = discover_nearby_stores(
                &client,
                &pin,
                &state.feeds,
                &state.manual_prices,
                &state.stores,
            );
            state.stores = stores;
            state.save(state_path)?;
            emit_stores_refresh(&pin, &state.stores, &reports, format)
        }
        StoresAction::List(args) => {
            let brand_filter = args.brand.as_deref().map(str::to_lowercase);
            let source_filter = args.source.map(StoreSource::from);
            let catalog_total = state.stores.iter().filter(|s| s.has_catalog()).count();
            let filtered: Vec<&Store> = state
                .stores
                .iter()
                .filter(|store| {
                    store.has_catalog()
                        && source_filter.is_none_or(|expected| store.source == expected)
                        && (!args.catalog_only || store.has_catalog())
                        && brand_filter.as_deref().is_none_or(|needle| {
                            store
                                .brand
                                .as_deref()
                                .is_some_and(|brand| brand.to_lowercase().contains(needle))
                                || format_store_display_name(&store.name)
                                    .to_lowercase()
                                    .contains(needle)
                        })
                })
                .take(args.limit)
                .collect();
            emit_stores_list(&filtered, catalog_total, format)
        }
        StoresAction::Clear => {
            let removed = state.stores.len();
            state.stores.clear();
            state.last_offers.clear();
            state.save(state_path)?;
            emit_action(
                "cleared",
                &format!("cleared {removed} cached stores"),
                format,
            )
        }
    }
}

fn handle_products(
    action: ProductsAction,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    let pin = state.location.clone().ok_or(ZemealError::LocationNotSet)?;
    let client = build_http_client()?;

    if state.stores.is_empty() {
        let (stores, _reports) =
            discover_nearby_stores(&client, &pin, &state.feeds, &state.manual_prices, &[]);
        state.stores = stores;
    }

    match action {
        ProductsAction::Search(args) => {
            let raw_query = sanitize_text(&args.query);
            let requested_category = parse_optional_category(args.category.as_deref())?;
            let effective_category = if raw_query.is_empty() {
                requested_category
            } else {
                None
            };
            let query = OfferQuery {
                text: &raw_query,
                store_filter: args.store.as_deref(),
                category_filter: effective_category,
                sort: OfferSort::from(args.sort),
            };
            let (offers, reports) = aggregate_offers(
                &client,
                &pin,
                &state.stores,
                &state.feeds,
                &state.manual_prices,
                query,
            );
            state.last_query = (!raw_query.is_empty()).then_some(raw_query.clone());
            state.last_offers = offers;
            let _backfilled = state.cart.backfill_images_from_offers(&state.last_offers);
            state.save(state_path)?;

            let page_size = args.limit.max(1);
            let start = args.page.saturating_sub(1).saturating_mul(page_size);
            let shown: Vec<ProductOffer> = state
                .last_offers
                .get(start..)
                .unwrap_or(&[])
                .iter()
                .take(page_size)
                .cloned()
                .collect();
            emit_products_search(
                &raw_query,
                state.last_offers.len(),
                &shown,
                &reports,
                format,
            )
        }
        ProductsAction::Compare(args) => {
            let query = OfferQuery {
                text: &args.query,
                store_filter: None,
                category_filter: None,
                sort: OfferSort::Price,
            };
            let (offers, reports) = aggregate_offers(
                &client,
                &pin,
                &state.stores,
                &state.feeds,
                &state.manual_prices,
                query,
            );
            state.last_query = Some(args.query.clone());
            state.last_offers = offers;
            let _backfilled = state.cart.backfill_images_from_offers(&state.last_offers);
            state.save(state_path)?;

            let comparison = compare_offers_by_store(&state.last_offers);
            emit_products_compare(&args.query, &comparison, &reports, format)
        }
    }
}

fn handle_cart(
    action: CartAction,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    match action {
        CartAction::Add { offer, qty, note } => {
            let found = state
                .last_offers
                .iter()
                .find(|entry| entry.offer_id == offer)
                .cloned()
                .ok_or(ZemealError::OfferNotFound(offer))?;
            let item_id = state.cart.add_offer(&found, qty, note)?;
            state.save(state_path)?;
            emit_action(
                "added",
                &format!("added `{}` as cart item `{item_id}`", found.name),
                format,
            )
        }
        CartAction::AddCustom(args) => handle_cart_add_custom(args, state, state_path, format),
        CartAction::SetQty { item, qty } => {
            state.cart.set_quantity(&item, qty)?;
            state.save(state_path)?;
            emit_action(
                "updated",
                &format!("updated `{item}` quantity to {qty}"),
                format,
            )
        }
        CartAction::Check { item } => {
            state.cart.set_checked(&item, true)?;
            state.save(state_path)?;
            emit_action("checked", &format!("marked `{item}` as picked up"), format)
        }
        CartAction::Uncheck { item } => {
            state.cart.set_checked(&item, false)?;
            state.save(state_path)?;
            emit_action("unchecked", &format!("unmarked `{item}`"), format)
        }
        CartAction::Remove { item } => {
            let removed = state.cart.remove_item(&item)?;
            state.save(state_path)?;
            emit_action(
                "removed",
                &format!("removed `{}` (`{}`)", removed.product_name, removed.id),
                format,
            )
        }
        CartAction::Clear => {
            let removed = state.cart.clear();
            state.save(state_path)?;
            emit_action(
                "cleared",
                &format!("cleared {removed} cart items (use `cart undo` to restore)"),
                format,
            )
        }
        CartAction::Undo => {
            state.cart.undo()?;
            state.save(state_path)?;
            emit_cart_summary(&state.cart.summarize(), None, None, format)
        }
        CartAction::Show { category, store } => {
            if hydrate_cart_images(state, &mut HashSet::new(), true) > 0 {
                state.save(state_path)?;
            }
            let parsed_cat = parse_optional_category(category.as_deref())?;
            emit_cart_summary(
                &state.cart.summarize(),
                parsed_cat,
                store.as_deref(),
                format,
            )
        }
        CartAction::ExportHash => handle_cart_export(state, state_path, format),
        CartAction::InspectHash { hash } => {
            let decoded = decode_cart(&hash)?;
            emit_decoded_cart(&decoded, format)
        }
        CartAction::ImportHash {
            hash,
            mode,
            apply_location,
        } => handle_cart_import(state, state_path, &hash, mode, apply_location, format),
    }
}

fn handle_cart_add_custom(
    args: CartAddCustomArgs,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    let store = state
        .stores
        .iter()
        .find(|store| store.id == args.store)
        .cloned()
        .ok_or(ZemealError::StoreNotFound(args.store))?;
    let price_kopecks = parse_rubles_to_kopecks(&args.price)?;
    let category = parse_optional_category(args.category.as_deref())?;
    let item_id = state.cart.add_custom(
        &store,
        CustomCartItem {
            product_name: &args.name,
            price_kopecks,
            quantity: args.qty,
            unit: args.unit,
            note: args.note,
            category,
        },
    )?;
    state.save(state_path)?;
    emit_action(
        "added",
        &format!("added custom item `{}` as `{item_id}`", args.name),
        format,
    )
}

fn handle_cart_export(state: &mut AppState, state_path: &Path, format: OutputFormat) -> Result<()> {
    if hydrate_cart_images(state, &mut HashSet::new(), true) > 0 {
        state.save(state_path)?;
    }
    let hash = encode_cart(&state.cart, state.location.as_ref())?;
    let payload = ExportHashOutput {
        bytes: hash.len(),
        item_count: state.cart.items.len(),
        hash,
    };
    emit_export_hash(&payload, format)
}

fn handle_cart_import(
    state: &mut AppState,
    state_path: &Path,
    hash: &str,
    mode: ImportModeArg,
    apply_location: bool,
    format: OutputFormat,
) -> Result<()> {
    let decoded = decode_cart(hash)?;
    let count = state
        .cart
        .apply_import(decoded.items, ImportMode::from(mode));
    if apply_location && let Some(pin) = decoded.location {
        state.location = Some(pin);
    }
    let _hydrated = hydrate_cart_images(state, &mut HashSet::new(), true);
    state.save(state_path)?;
    emit_action(
        "imported",
        &format!("imported {count} cart items (use `cart undo` to revert)"),
        format,
    )
}

fn handle_feed(
    action: FeedAction,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    match action {
        FeedAction::Attach { path } => {
            let feed = local_feed::load_feed_from_path(&path)?;
            let feed_id = feed.id.clone();
            let offers_count = feed.offers.len();
            state.feeds.retain(|existing| existing.id != feed_id);
            state.feeds.push(feed);
            refresh_local_capabilities(state);
            state.save(state_path)?;
            emit_action(
                "attached",
                &format!("attached feed `{feed_id}` with {offers_count} offers"),
                format,
            )
        }
        FeedAction::List => match format {
            OutputFormat::Json => write_json(&state.feeds),
            OutputFormat::Text => {
                let mut out = io::stdout().lock();
                if state.feeds.is_empty() {
                    writeln!(out, "No local feeds attached.")?;
                } else {
                    for feed in &state.feeds {
                        writeln!(
                            out,
                            "{} | {} | stores={} | offers={} | {}",
                            feed.id,
                            feed.name,
                            feed.stores.len(),
                            feed.offers.len(),
                            feed.source_path
                        )?;
                    }
                }
                Ok(())
            }
        },
        FeedAction::Detach { id } => {
            let before = state.feeds.len();
            state.feeds.retain(|feed| feed.id != id);
            if state.feeds.len() == before {
                return Err(ZemealError::FeedNotFound(id));
            }
            refresh_local_capabilities(state);
            state.save(state_path)?;
            emit_action("detached", &format!("detached feed `{id}`"), format)
        }
    }
}

fn handle_price(
    action: PriceAction,
    state: &mut AppState,
    state_path: &Path,
    format: OutputFormat,
) -> Result<()> {
    match action {
        PriceAction::Set {
            store,
            name,
            price,
            unit,
            barcode,
        } => {
            if !state.stores.iter().any(|candidate| candidate.id == store) {
                return Err(ZemealError::StoreNotFound(store));
            }
            let cleaned_name = sanitize_text(&name);
            if cleaned_name.is_empty() {
                return Err(ZemealError::InvalidInput(
                    "product name must not be empty".to_owned(),
                ));
            }
            let price_kopecks = parse_rubles_to_kopecks(&price)?;
            let next_id = format!("mp{}", state.manual_prices.len() + 1);
            let entry = ManualPrice {
                id: next_id.clone(),
                store_id: store,
                product_name: cleaned_name,
                unit: unit
                    .as_deref()
                    .map(sanitize_text)
                    .filter(|val| !val.is_empty()),
                barcode: barcode
                    .as_deref()
                    .map(sanitize_text)
                    .filter(|val| !val.is_empty()),
                price_kopecks,
                updated_at: Utc::now().to_rfc3339(),
            };
            state.manual_prices.push(entry);
            refresh_local_capabilities(state);
            state.save(state_path)?;
            emit_action("saved", &format!("saved manual price `{next_id}`"), format)
        }
        PriceAction::List => match format {
            OutputFormat::Json => write_json(&state.manual_prices),
            OutputFormat::Text => {
                let mut out = io::stdout().lock();
                if state.manual_prices.is_empty() {
                    writeln!(out, "No manual prices recorded.")?;
                } else {
                    for entry in &state.manual_prices {
                        writeln!(
                            out,
                            "{} | {} | {} | {}",
                            entry.id,
                            entry.store_id,
                            entry.product_name,
                            format_kopecks(entry.price_kopecks)
                        )?;
                    }
                }
                Ok(())
            }
        },
        PriceAction::Remove { id } => {
            let before = state.manual_prices.len();
            state.manual_prices.retain(|entry| entry.id != id);
            if state.manual_prices.len() == before {
                return Err(ZemealError::ManualPriceNotFound(id));
            }
            refresh_local_capabilities(state);
            state.save(state_path)?;
            emit_action("removed", &format!("removed manual price `{id}`"), format)
        }
    }
}

fn refresh_local_capabilities(state: &mut AppState) {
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

fn emit_location(pin: Option<&LocationPin>, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(&pin),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            match pin {
                Some(loc) => {
                    writeln!(out, "Location: {}", loc.display_name)?;
                    writeln!(out, "Query:    {}", loc.query)?;
                    writeln!(
                        out,
                        "Coords:   {:.6}, {:.6}",
                        loc.coords.lat, loc.coords.lon
                    )?;
                    writeln!(out, "Radius:   {:.2} km", loc.radius_km)?;
                }
                None => {
                    writeln!(out, "Location is not set.")?;
                }
            }
            Ok(())
        }
    }
}

fn emit_stores_refresh(
    pin: &LocationPin,
    stores: &[Store],
    reports: &[ProviderReport],
    format: OutputFormat,
) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(&StoresRefreshOutput {
            location: pin,
            total_stores: stores.len(),
            reports,
            stores,
        }),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(
                out,
                "Found {} stores within {:.2} km of {}",
                stores.len(),
                pin.radius_km,
                pin.display_name
            )?;
            write_provider_reports(&mut out, reports)?;
            for store in stores.iter().take(20) {
                writeln!(
                    out,
                    "  {:>5.2} km | {:<18} | {:<14} | {} | {}",
                    store.distance_km,
                    store.id,
                    store.capability.to_string(),
                    format_store_display_name(&store.name),
                    store.address
                )?;
            }
            if stores.len() > 20 {
                writeln!(
                    out,
                    "  ... and {} more (use `zemeal stores list --limit 150`)",
                    stores.len() - 20
                )?;
            }
            Ok(())
        }
    }
}

fn emit_stores_list(stores: &[&Store], total: usize, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(&stores),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(out, "Showing {} of {} cached stores:", stores.len(), total)?;
            for store in stores {
                writeln!(
                    out,
                    "  {:>5.2} km | {:<18} | {:<14} | {} | {}",
                    store.distance_km,
                    store.id,
                    store.capability.to_string(),
                    format_store_display_name(&store.name),
                    store.address
                )?;
            }
            Ok(())
        }
    }
}

fn emit_products_search(
    query: &str,
    total_offers: usize,
    offers: &[ProductOffer],
    reports: &[ProviderReport],
    format: OutputFormat,
) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(&ProductsSearchOutput {
            query,
            total_offers,
            reports,
            offers,
        }),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(
                out,
                "Query `{query}`: showing {} of {total_offers} offers",
                offers.len()
            )?;
            write_provider_reports(&mut out, reports)?;
            for offer in offers {
                let discount_tag = offer
                    .discount_percent
                    .filter(|pct| *pct > 0)
                    .map_or_else(String::new, |pct| format!(" (-{pct}%)"));
                writeln!(
                    out,
                    "  {:<4} | {:>14}{} | {:>5.2} km | {} | {} [{}]",
                    offer.offer_id,
                    format_price_label(offer.price_kopecks, offer.is_weight),
                    discount_tag,
                    offer.store_distance_km,
                    format_store_display_name(&offer.store_name),
                    offer.name,
                    offer.source
                )?;
            }
            Ok(())
        }
    }
}

fn emit_products_compare(
    query: &str,
    rows: &[StoreComparisonRow],
    reports: &[ProviderReport],
    format: OutputFormat,
) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(&ProductsCompareOutput {
            query,
            reports,
            stores: rows,
        }),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(out, "Price comparison across nearby stores for `{query}`:")?;
            write_provider_reports(&mut out, reports)?;
            if rows.is_empty() {
                writeln!(out, "  No matching offers found.")?;
                return Ok(());
            }
            for (idx, row) in rows.iter().enumerate() {
                let marker = if idx == 0 { "BEST" } else { "    " };
                writeln!(
                    out,
                    "  [{marker}] {:>14} | {:>5.2} km | {} ({}) | {} ({} offers, id={})",
                    format_price_label(row.cheapest_price_kopecks, row.cheapest_is_weight),
                    row.store_distance_km,
                    format_store_display_name(&row.store_name),
                    row.store_address,
                    row.cheapest_product_name,
                    row.matching_offers,
                    row.cheapest_offer_id
                )?;
            }
            Ok(())
        }
    }
}

fn parse_optional_category(raw: Option<&str>) -> Result<Option<ProductCategory>> {
    let Some(text) = raw.map(str::trim).filter(|val| !val.is_empty()) else {
        return Ok(None);
    };
    ProductCategory::parse_slug(text)
        .map(Some)
        .ok_or_else(|| ZemealError::InvalidInput(format!("unknown category `{text}`")))
}

fn emit_cart_summary(
    summary: &CartSummary,
    category_filter: Option<ProductCategory>,
    store_filter: Option<&str>,
    format: OutputFormat,
) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(summary),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            if summary.groups.is_empty() {
                writeln!(
                    out,
                    "Cart is empty. Undo steps available: {}",
                    summary.undo_available
                )?;
                return Ok(());
            }
            writeln!(
                out,
                "Cart notes: {} items (checked: {}/{})",
                summary.item_count, summary.checked_count, summary.item_count
            )?;
            for item in summary
                .groups
                .iter()
                .flat_map(|group| group.items.iter())
                .filter(|item| {
                    category_filter.is_none_or(|cat| item.effective_category() == cat)
                        && store_filter.is_none_or(|sid| item.store_id == sid)
                })
            {
                let check = if item.checked { "x" } else { " " };
                let note = item
                    .note
                    .as_deref()
                    .map_or_else(String::new, |text| format!(" | note: {text}"));
                writeln!(
                    out,
                    "  [{check}] {:<4} {} x {} = {} — {} [{} | {}]{}",
                    item.id,
                    item.quantity,
                    format_kopecks(item.price_kopecks),
                    format_kopecks(item.line_total_kopecks()),
                    item.product_name,
                    format_store_display_name(&item.store_name),
                    item.effective_category().label(),
                    note
                )?;
            }
            writeln!(
                out,
                "\nTotal: {} | Remaining: {} | Undo steps: {}",
                format_kopecks(summary.total_kopecks),
                format_kopecks(summary.remaining_kopecks),
                summary.undo_available
            )?;
            Ok(())
        }
    }
}

fn emit_export_hash(payload: &ExportHashOutput, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(payload),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(out, "{}", payload.hash)?;
            Ok(())
        }
    }
}

fn emit_decoded_cart(decoded: &DecodedSharedCart, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(decoded),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(
                out,
                "Shared cart v{}: {} items",
                decoded.version,
                decoded.items.len()
            )?;
            if let Some(loc) = &decoded.location {
                writeln!(
                    out,
                    "Location: {} (radius {:.2} km)",
                    loc.display_name, loc.radius_km
                )?;
            }
            for item in &decoded.items {
                writeln!(
                    out,
                    "  {} x {} | {} | {}",
                    item.quantity,
                    format_kopecks(item.price_kopecks),
                    format_store_display_name(&item.store_name),
                    item.product_name
                )?;
            }
            Ok(())
        }
    }
}

fn emit_action(status: &'static str, message: &str, format: OutputFormat) -> Result<()> {
    match format {
        OutputFormat::Json => write_json(&ActionMessage {
            status,
            message: message.to_owned(),
        }),
        OutputFormat::Text => {
            let mut out = io::stdout().lock();
            writeln!(out, "{message}")?;
            Ok(())
        }
    }
}

fn write_provider_reports(out: &mut impl Write, reports: &[ProviderReport]) -> io::Result<()> {
    for report in reports {
        let warn = report
            .warning
            .as_deref()
            .map_or_else(String::new, |msg| format!(" [warning: {msg}]"));
        writeln!(
            out,
            "  provider {:<13}: stores={}, offers={}{}",
            report.provider, report.stores_found, report.offers_found, warn
        )?;
    }
    Ok(())
}

fn write_json<T: Serialize>(value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    let mut out = io::stdout().lock();
    writeln!(out, "{text}")?;
    Ok(())
}

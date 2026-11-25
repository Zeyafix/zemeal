use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ZemealError};
use crate::model::{
    LocalFeed, ProductCategory, ProductOffer, Store, sanitize_https_url, sanitize_text,
};

const MAX_UNDO_HISTORY: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImportMode {
    Replace,
    Merge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CartItem {
    pub id: String,
    pub store_id: String,
    pub store_name: String,
    pub store_address: String,
    pub store_distance_km: Option<f64>,
    pub product_id: String,
    pub product_name: String,
    pub unit: Option<String>,
    pub price_kopecks: u64,
    pub regular_price_kopecks: Option<u64>,
    pub quantity: u32,
    pub checked: bool,
    pub source: String,
    pub note: Option<String>,
    #[serde(default)]
    pub category: Option<ProductCategory>,
    #[serde(default)]
    pub is_weight: bool,
    #[serde(default)]
    pub image_url: Option<String>,
}

impl CartItem {
    #[must_use]
    pub fn effective_category(&self) -> ProductCategory {
        self.category
            .unwrap_or_else(|| ProductCategory::classify_name(&self.product_name))
    }

    #[must_use]
    pub fn line_total_kopecks(&self) -> u64 {
        self.price_kopecks.saturating_mul(u64::from(self.quantity))
    }

    #[must_use]
    pub fn line_savings_kopecks(&self) -> u64 {
        self.regular_price_kopecks
            .map_or(0, |regular| regular.saturating_sub(self.price_kopecks))
            .saturating_mul(u64::from(self.quantity))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CartStoreGroup {
    pub store_id: String,
    pub store_name: String,
    pub store_address: String,
    pub store_distance_km: Option<f64>,
    pub subtotal_kopecks: u64,
    pub savings_kopecks: u64,
    pub items: Vec<CartItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CartSummary {
    pub store_count: usize,
    pub item_count: usize,
    pub checked_count: usize,
    pub total_kopecks: u64,
    pub remaining_kopecks: u64,
    pub total_savings_kopecks: u64,
    pub undo_available: usize,
    pub groups: Vec<CartStoreGroup>,
}

#[derive(Debug, Clone)]
pub struct CustomCartItem<'a> {
    pub product_name: &'a str,
    pub price_kopecks: u64,
    pub quantity: u32,
    pub unit: Option<String>,
    pub note: Option<String>,
    pub category: Option<ProductCategory>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cart {
    pub items: Vec<CartItem>,
    pub next_seq: u64,
    pub undo_stack: Vec<Vec<CartItem>>,
}

impl Cart {
    pub fn add_offer(
        &mut self,
        offer: &ProductOffer,
        quantity: u32,
        note: Option<String>,
    ) -> Result<String> {
        if quantity == 0 {
            return Err(ZemealError::InvalidQuantity(quantity));
        }
        self.push_undo_snapshot();

        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|item| item.store_id == offer.store_id && item.product_id == offer.product_id)
        {
            existing.quantity = existing.quantity.saturating_add(quantity);
            existing.price_kopecks = offer.price_kopecks;
            existing.regular_price_kopecks = offer.regular_price_kopecks;
            existing.is_weight = offer.is_weight;
            if existing.image_url.is_none() {
                existing.image_url = offer.image_url.as_deref().and_then(sanitize_https_url);
            }
            if existing.category.is_none() {
                existing.category = Some(offer.effective_category());
            }
            if let Some(new_note) = note {
                let cleaned = sanitize_text(&new_note);
                if !cleaned.is_empty() {
                    existing.note = Some(cleaned);
                }
            }
            return Ok(existing.id.clone());
        }

        let item_id = self.allocate_item_id();
        let cleaned_note = note
            .map(|value| sanitize_text(&value))
            .filter(|value| !value.is_empty());

        self.items.push(CartItem {
            id: item_id.clone(),
            store_id: offer.store_id.clone(),
            store_name: offer.store_name.clone(),
            store_address: offer.store_address.clone(),
            store_distance_km: Some(offer.store_distance_km),
            product_id: offer.product_id.clone(),
            product_name: offer.name.clone(),
            unit: offer.unit.clone(),
            price_kopecks: offer.price_kopecks,
            regular_price_kopecks: offer.regular_price_kopecks,
            quantity,
            checked: false,
            source: offer.source.clone(),
            note: cleaned_note,
            category: Some(offer.effective_category()),
            is_weight: offer.is_weight,
            image_url: offer.image_url.as_deref().and_then(sanitize_https_url),
        });

        Ok(item_id)
    }

    pub fn add_custom(&mut self, store: &Store, input: CustomCartItem<'_>) -> Result<String> {
        if input.quantity == 0 {
            return Err(ZemealError::InvalidQuantity(input.quantity));
        }
        let cleaned_name = sanitize_text(input.product_name);
        if cleaned_name.is_empty() {
            return Err(ZemealError::InvalidInput(
                "product name must not be empty".to_owned(),
            ));
        }

        self.push_undo_snapshot();
        let item_id = self.allocate_item_id();
        let product_id = format!("custom-{item_id}");
        let cleaned_unit = input
            .unit
            .map(|value| sanitize_text(&value))
            .filter(|value| !value.is_empty());
        let cleaned_note = input
            .note
            .map(|value| sanitize_text(&value))
            .filter(|value| !value.is_empty());
        let resolved_category = input
            .category
            .unwrap_or_else(|| ProductCategory::classify_name(&cleaned_name));

        self.items.push(CartItem {
            id: item_id.clone(),
            store_id: store.id.clone(),
            store_name: store.name.clone(),
            store_address: store.address.clone(),
            store_distance_km: Some(store.distance_km),
            product_id,
            product_name: cleaned_name,
            unit: cleaned_unit,
            price_kopecks: input.price_kopecks,
            regular_price_kopecks: None,
            quantity: input.quantity,
            checked: false,
            source: "manual-note".to_owned(),
            note: cleaned_note,
            category: Some(resolved_category),
            is_weight: false,
            image_url: None,
        });

        Ok(item_id)
    }

    pub fn set_quantity(&mut self, item_id: &str, quantity: u32) -> Result<()> {
        let Some(pos) = self.items.iter().position(|item| item.id == item_id) else {
            return Err(ZemealError::CartItemNotFound(item_id.to_owned()));
        };
        if self
            .items
            .get(pos)
            .is_some_and(|item| item.quantity == quantity)
        {
            return Ok(());
        }
        self.push_undo_snapshot();
        if let Some(item) = self.items.get_mut(pos) {
            item.quantity = quantity;
        }
        Ok(())
    }

    pub fn set_checked(&mut self, item_id: &str, checked: bool) -> Result<()> {
        let Some(pos) = self.items.iter().position(|item| item.id == item_id) else {
            return Err(ZemealError::CartItemNotFound(item_id.to_owned()));
        };
        self.push_undo_snapshot();
        if let Some(item) = self.items.get_mut(pos) {
            item.checked = checked;
        }
        Ok(())
    }

    pub fn remove_item(&mut self, item_id: &str) -> Result<CartItem> {
        let Some(pos) = self.items.iter().position(|item| item.id == item_id) else {
            return Err(ZemealError::CartItemNotFound(item_id.to_owned()));
        };
        self.push_undo_snapshot();
        Ok(self.items.remove(pos))
    }

    pub fn clear(&mut self) -> usize {
        if self.items.is_empty() {
            return 0;
        }
        self.push_undo_snapshot();
        let count = self.items.len();
        self.items.clear();
        count
    }

    pub fn apply_import(&mut self, imported: Vec<CartItem>, mode: ImportMode) -> usize {
        self.push_undo_snapshot();
        let count = imported.len();
        match mode {
            ImportMode::Replace => {
                self.items.clear();
                for mut item in imported {
                    item.id = self.allocate_item_id();
                    self.items.push(item);
                }
            }
            ImportMode::Merge => {
                for mut item in imported {
                    if let Some(existing) = self.items.iter_mut().find(|current| {
                        current.store_id == item.store_id
                            && current.product_id == item.product_id
                            && current.product_name == item.product_name
                    }) {
                        existing.quantity = existing.quantity.saturating_add(item.quantity);
                        existing.price_kopecks = item.price_kopecks;
                        existing.regular_price_kopecks = item.regular_price_kopecks;
                        if existing.image_url.is_none() {
                            existing.image_url =
                                item.image_url.as_deref().and_then(sanitize_https_url);
                        }
                    } else {
                        item.id = self.allocate_item_id();
                        self.items.push(item);
                    }
                }
            }
        }
        count
    }

    pub fn undo(&mut self) -> Result<()> {
        let previous = self.undo_stack.pop().ok_or(ZemealError::UndoEmpty)?;
        self.items = previous;
        Ok(())
    }

    pub fn backfill_images_from_offers(&mut self, offers: &[ProductOffer]) -> usize {
        let mut updated = 0usize;
        for item in &mut self.items {
            if item.image_url.is_some() {
                continue;
            }
            if let Some(url) = offers
                .iter()
                .find(|offer| offer.product_id == item.product_id)
                .and_then(|offer| offer.image_url.as_deref())
                .and_then(sanitize_https_url)
            {
                item.image_url = Some(url);
                updated += 1;
            }
        }
        updated
    }

    pub fn backfill_images_from_feeds(&mut self, feeds: &[LocalFeed]) -> usize {
        let mut updated = 0usize;
        for item in &mut self.items {
            if item.image_url.is_some() {
                continue;
            }
            if let Some(url) = feeds
                .iter()
                .flat_map(|feed| feed.offers.iter())
                .find(|offer| offer.product_id == item.product_id)
                .and_then(|offer| offer.image_url.as_deref())
                .and_then(sanitize_https_url)
            {
                item.image_url = Some(url);
                updated += 1;
            }
        }
        updated
    }

    #[must_use]
    pub fn summarize(&self) -> CartSummary {
        let mut grouped: BTreeMap<(String, String), Vec<CartItem>> = BTreeMap::new();
        let mut checked_count = 0usize;
        let mut total_kopecks = 0u64;
        let mut remaining_kopecks = 0u64;
        let mut total_savings_kopecks = 0u64;

        for item in &self.items {
            let line_total = item.line_total_kopecks();
            let line_savings = item.line_savings_kopecks();
            total_kopecks = total_kopecks.saturating_add(line_total);
            total_savings_kopecks = total_savings_kopecks.saturating_add(line_savings);
            if item.checked {
                checked_count += 1;
            } else {
                remaining_kopecks = remaining_kopecks.saturating_add(line_total);
            }
            grouped
                .entry((item.store_name.clone(), item.store_id.clone()))
                .or_default()
                .push(item.clone());
        }

        let mut groups = Vec::with_capacity(grouped.len());
        for ((_name, _id), group_items) in grouped {
            if let Some(first) = group_items.first() {
                let subtotal_kopecks = group_items.iter().fold(0u64, |acc, item| {
                    acc.saturating_add(item.line_total_kopecks())
                });
                let savings_kopecks = group_items.iter().fold(0u64, |acc, item| {
                    acc.saturating_add(item.line_savings_kopecks())
                });
                groups.push(CartStoreGroup {
                    store_id: first.store_id.clone(),
                    store_name: first.store_name.clone(),
                    store_address: first.store_address.clone(),
                    store_distance_km: first.store_distance_km,
                    subtotal_kopecks,
                    savings_kopecks,
                    items: group_items,
                });
            }
        }

        CartSummary {
            store_count: groups.len(),
            item_count: self.items.len(),
            checked_count,
            total_kopecks,
            remaining_kopecks,
            total_savings_kopecks,
            undo_available: self.undo_stack.len(),
            groups,
        }
    }

    fn push_undo_snapshot(&mut self) {
        self.undo_stack.push(self.items.clone());
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            let _oldest = self.undo_stack.remove(0);
        }
    }

    fn allocate_item_id(&mut self) -> String {
        self.next_seq = self.next_seq.saturating_add(1);
        format!("c{}", self.next_seq)
    }
}

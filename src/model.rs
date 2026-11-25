use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{Result, ZemealError};
use crate::geo::Coordinates;

const MAX_PRICE_RUBLES: f64 = 10_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StoreSource {
    LentaMcp,
    OsmOverpass,
    LocalFeed,
}

impl fmt::Display for StoreSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LentaMcp => f.write_str("lenta-mcp"),
            Self::OsmOverpass => f.write_str("osm-overpass"),
            Self::LocalFeed => f.write_str("local-feed"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CatalogCapability {
    LiveApi,
    OpenPrices,
    LocalCatalog,
    DiscoveryOnly,
}

impl fmt::Display for CatalogCapability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LiveApi => f.write_str("live-api"),
            Self::OpenPrices => f.write_str("open-prices"),
            Self::LocalCatalog => f.write_str("local-catalog"),
            Self::DiscoveryOnly => f.write_str("discovery-only"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub id: String,
    pub name: String,
    pub brand: Option<String>,
    pub address: String,
    pub coords: Option<Coordinates>,
    pub distance_km: f64,
    pub source: StoreSource,
    pub external_id: String,
    pub osm_type: Option<String>,
    pub osm_id: Option<u64>,
    pub format_tag: Option<String>,
    pub capability: CatalogCapability,
}

impl Store {
    #[must_use]
    pub const fn has_catalog(&self) -> bool {
        !matches!(self.capability, CatalogCapability::DiscoveryOnly)
    }
}

pub const BROAD_BROWSE_QUERIES: &[&str] = &[
    "молоко",
    "хлеб",
    "сыр",
    "овощи",
    "курица",
    "вода",
    "масло",
    "шоколад",
    "крупа",
    "чай",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProductCategory {
    Dairy,
    Bakery,
    Produce,
    Meat,
    Grocery,
    Drinks,
    Sweets,
    Household,
    Other,
}

impl ProductCategory {
    pub const ALL: [Self; 9] = [
        Self::Dairy,
        Self::Bakery,
        Self::Produce,
        Self::Meat,
        Self::Grocery,
        Self::Drinks,
        Self::Sweets,
        Self::Household,
        Self::Other,
    ];

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Dairy => "dairy",
            Self::Bakery => "bakery",
            Self::Produce => "produce",
            Self::Meat => "meat",
            Self::Grocery => "grocery",
            Self::Drinks => "drinks",
            Self::Sweets => "sweets",
            Self::Household => "household",
            Self::Other => "other",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dairy => "Молочка и яйца",
            Self::Bakery => "Хлеб и выпечка",
            Self::Produce => "Овощи и фрукты",
            Self::Meat => "Мясо и рыба",
            Self::Grocery => "Бакалея",
            Self::Drinks => "Напитки",
            Self::Sweets => "Сладости",
            Self::Household => "Быт и гигиена",
            Self::Other => "Другое",
        }
    }

    #[must_use]
    pub const fn default_query(self) -> &'static str {
        match self {
            Self::Dairy => "молоко",
            Self::Bakery => "хлеб",
            Self::Produce => "овощи",
            Self::Meat => "курица",
            Self::Grocery => "крупа",
            Self::Drinks => "вода",
            Self::Sweets => "шоколад",
            Self::Household => "мыло",
            Self::Other => "",
        }
    }

    #[must_use]
    pub const fn browse_queries(self) -> &'static [&'static str] {
        match self {
            Self::Dairy => &["молоко", "сыр", "творог", "йогурт", "сметана", "яйцо"],
            Self::Bakery => &["хлеб", "батон", "булочка", "лаваш", "торт", "слойка"],
            Self::Produce => &["овощи", "фрукты", "лук", "яблоки", "картофель", "томаты"],
            Self::Meat => &["курица", "мясо", "колбаса", "рыба", "фарш", "сосиски"],
            Self::Grocery => &["крупа", "макароны", "масло", "соус", "консервы", "сахар"],
            Self::Drinks => &["вода", "сок", "чай", "кофе", "лимонад", "напиток"],
            Self::Sweets => &[
                "шоколад",
                "конфеты",
                "печенье",
                "чипсы",
                "мороженое",
                "вафли",
            ],
            Self::Household => &["мыло", "шампунь", "бумага", "порошок", "салфетки", "гель"],
            Self::Other => &["г", "мл", "100", "500", "корм", "сыр"],
        }
    }

    #[must_use]
    pub fn parse_slug(raw: &str) -> Option<Self> {
        let needle = raw.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|cat| cat.slug() == needle || cat.label().to_lowercase() == needle)
    }

    #[must_use]
    pub fn classify_name(name: &str) -> Self {
        let normalized = normalize_for_category(name);
        if contains_any(&normalized, DRINKS_KEYWORDS) {
            return Self::Drinks;
        }
        if contains_any(&normalized, HOUSEHOLD_KEYWORDS) {
            return Self::Household;
        }
        if contains_any(&normalized, SWEETS_KEYWORDS) {
            return Self::Sweets;
        }
        if contains_any(&normalized, BAKERY_KEYWORDS) {
            return Self::Bakery;
        }
        if contains_any(&normalized, GROCERY_KEYWORDS) {
            return Self::Grocery;
        }
        if contains_any(&normalized, EGGS_KEYWORDS) {
            return Self::Dairy;
        }
        if contains_any(&normalized, MEAT_KEYWORDS) {
            return Self::Meat;
        }
        if contains_any(&normalized, DAIRY_KEYWORDS) {
            return Self::Dairy;
        }
        if contains_any(&normalized, PRODUCE_KEYWORDS) {
            return Self::Produce;
        }
        Self::Other
    }
}

const DRINKS_KEYWORDS: &[&str] = &[
    "напиток",
    "nemoloko",
    "вода",
    " сок ",
    "нектар",
    "морс",
    "компот",
    "лимонад",
    "газиров",
    "кола",
    "тоник",
    "квас",
    "энергетик",
    " чай ",
    "кофе",
    "какао",
    "цикор",
    "смузи",
    "пиво",
    " вино ",
    "шампанск",
    "сидр",
    "водк",
    "виски",
    "коньяк",
];

const HOUSEHOLD_KEYWORDS: &[&str] = &[
    "мыло",
    "шампун",
    "гель для",
    "зубн",
    "щетк",
    "щётк",
    "дезодорант",
    " крем ",
    "салфетк",
    "туалетн",
    "бумаг",
    "полотенц",
    "порошок",
    "стира",
    "моющ",
    "чистящ",
    "губк",
    "пакет",
    "фольг",
    "пергамент",
    "батарейк",
    "корм для",
    "наполнител",
];

const SWEETS_KEYWORDS: &[&str] = &[
    "вафел",
    "рулетик",
    "печенье",
    "печенья",
    "пряник",
    "шоколад",
    "конфет",
    "мармелад",
    "зефир",
    "пастил",
    "халва",
    "батончик",
    "карамел",
    "леденц",
    "ирис",
    "драже",
    "морожено",
    "чипс",
    "сухарик",
    "попкорн",
    "крекер",
    "снек",
    "паста шоколад",
];

const BAKERY_KEYWORDS: &[&str] = &[
    "хлеб",
    "батон",
    "булка",
    "булочк",
    "лаваш",
    "багет",
    "тост",
    "сухар",
    "сушк",
    "баранк",
    "лепешк",
    "лепёшк",
    "круассан",
    "донат",
    "пончик",
    "кекс",
    "пирог",
    "слойк",
    "корж",
    "пирожн",
    "торт",
    "блин",
    "оладь",
    "выпечк",
];

const GROCERY_KEYWORDS: &[&str] = &[
    "каша",
    "хлопь",
    "мюсли",
    "гранол",
    "круп",
    "гречк",
    "гречнев",
    " рис ",
    "пшен",
    "манк",
    "булгур",
    "кускус",
    "перлов",
    "макарон",
    "спагетти",
    "паста",
    "лапша",
    "мука",
    "сахар",
    "соль",
    "подсолнечн",
    "оливков",
    "растительн",
    "рапсов",
    "льнян",
    "соус",
    "кетчуп",
    "майонез",
    "горчиц",
    "уксус",
    "специ",
    "приправ",
    "горошек",
    "кукуруз",
    "фасол",
    "чечевиц",
    " нут ",
    "маслин",
    "оливк",
    "консерв",
    "тушенк",
    "шпрот",
    " суп ",
    "бульон",
    " мед ",
    " мёд ",
    "варень",
    "джем",
    "орех",
    "семечк",
    "сухофрукт",
    "изюм",
    "кураг",
    "чернослив",
];

const EGGS_KEYWORDS: &[&str] = &["яйц", "яич"];

const MEAT_KEYWORDS: &[&str] = &[
    "мяс",
    "говядин",
    "свинин",
    "барани",
    "куриц",
    "курин",
    "цыплен",
    "цыплён",
    "индейк",
    "утк",
    "фарш",
    "филе",
    "грудк",
    "бедро",
    "крыл",
    "стейк",
    "шашлык",
    "колбас",
    "сосиск",
    "сардельк",
    "ветчин",
    "бекон",
    "карбонад",
    "буженин",
    "паштет",
    "рыб",
    "лосос",
    "форел",
    "семг",
    "сёмг",
    "треск",
    "минтай",
    "сельд",
    "скумбри",
    "тунец",
    "креветк",
    "кальмар",
    "икра",
    "крабов",
    "пельмен",
    "котлет",
    "наггетс",
];

const DAIRY_KEYWORDS: &[&str] = &[
    "молок",
    "молоч",
    "кефир",
    "творог",
    "творож",
    "сыр",
    "йогурт",
    "сметан",
    "ряженк",
    "сливк",
    "сливочн",
    "масло",
    "маргарин",
    "брынз",
    "моцарелл",
    "пармезан",
    "чеддер",
    "маскарпоне",
    "рикотт",
    "простокваш",
    "айран",
    "сгущен",
    "сгущён",
    "снежок",
    "биолакт",
    "ацидофил",
];

const PRODUCE_KEYWORDS: &[&str] = &[
    "огурц",
    "огурец",
    "помидор",
    "томат",
    "картофел",
    "морков",
    " лук ",
    "чеснок",
    "капуст",
    "перец",
    "кабач",
    "баклажан",
    "свекл",
    "свёкл",
    "редис",
    "салат",
    "зелен",
    "укроп",
    "петрушк",
    "кинз",
    "яблок",
    "банан",
    "апельсин",
    "мандарин",
    "лимон",
    "лайм",
    "груш",
    "виноград",
    "киви",
    "манго",
    "авокадо",
    "ягод",
    "клубник",
    "малин",
    "черник",
    "голубик",
    "арбуз",
    "дын",
    "персик",
    "нектарин",
    "слив",
    "гриб",
    "шампиньон",
    "овощ",
    "фрукт",
];

impl fmt::Display for ProductCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

fn normalize_for_category(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push(' ');
    for ch in input.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
        } else {
            out.push(' ');
        }
    }
    out.push(' ');
    out
}

fn contains_any(haystack: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|pat| haystack.contains(pat))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductOffer {
    pub offer_id: String,
    pub store_id: String,
    pub store_name: String,
    pub store_address: String,
    pub store_distance_km: f64,
    pub product_id: String,
    pub name: String,
    pub unit: Option<String>,
    pub barcode: Option<String>,
    pub price_kopecks: u64,
    pub regular_price_kopecks: Option<u64>,
    pub discount_percent: Option<u32>,
    pub stock: Option<f64>,
    pub url: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub category: Option<ProductCategory>,
    #[serde(default)]
    pub is_weight: bool,
    pub source: String,
}

impl ProductOffer {
    #[must_use]
    pub fn effective_category(&self) -> ProductCategory {
        self.category
            .unwrap_or_else(|| ProductCategory::classify_name(&self.name))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderReport {
    pub provider: String,
    pub stores_found: usize,
    pub offers_found: usize,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreComparisonRow {
    pub store_id: String,
    pub store_name: String,
    pub store_address: String,
    pub store_distance_km: f64,
    pub matching_offers: usize,
    pub cheapest_offer_id: String,
    pub cheapest_product_name: String,
    pub cheapest_price_kopecks: u64,
    #[serde(default)]
    pub cheapest_is_weight: bool,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalFeedStore {
    pub id: String,
    pub name: String,
    pub brand: Option<String>,
    pub address: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalFeedOffer {
    pub store_id: Option<String>,
    pub match_brand: Option<String>,
    pub product_id: String,
    pub name: String,
    pub unit: Option<String>,
    pub barcode: Option<String>,
    pub price_rub: f64,
    pub regular_price_rub: Option<f64>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub category: Option<ProductCategory>,
    #[serde(default)]
    pub is_weight: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalFeed {
    pub id: String,
    pub name: String,
    pub source_path: String,
    #[serde(default)]
    pub stores: Vec<LocalFeedStore>,
    #[serde(default)]
    pub offers: Vec<LocalFeedOffer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualPrice {
    pub id: String,
    pub store_id: String,
    pub product_name: String,
    pub unit: Option<String>,
    pub barcode: Option<String>,
    pub price_kopecks: u64,
    pub updated_at: String,
}

pub fn parse_rubles_to_kopecks(raw: &str) -> Result<u64> {
    let trimmed = raw.trim().replace(',', ".");
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(ZemealError::InvalidPrice(raw.to_owned()));
    }

    let mut parts = trimmed.split('.');
    let whole_str = parts
        .next()
        .ok_or_else(|| ZemealError::InvalidPrice(raw.to_owned()))?;
    let frac_str = parts.next();
    if parts.next().is_some() {
        return Err(ZemealError::InvalidPrice(raw.to_owned()));
    }

    let whole: u64 = whole_str
        .parse()
        .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?;
    let frac: u64 = match frac_str {
        None | Some("") => 0,
        Some(digits) => {
            if !digits.chars().all(|ch| ch.is_ascii_digit()) {
                return Err(ZemealError::InvalidPrice(raw.to_owned()));
            }
            match digits.len() {
                1 => {
                    digits
                        .parse::<u64>()
                        .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?
                        * 10
                }
                2 => digits
                    .parse::<u64>()
                    .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?,
                _ => {
                    let first_two = digits
                        .get(..2)
                        .ok_or_else(|| ZemealError::InvalidPrice(raw.to_owned()))?;
                    let third = digits.as_bytes().get(2).copied().unwrap_or(b'0');
                    let base = first_two
                        .parse::<u64>()
                        .map_err(|_| ZemealError::InvalidPrice(raw.to_owned()))?;
                    if third >= b'5' { base + 1 } else { base }
                }
            }
        }
    };

    let kopecks = whole
        .checked_mul(100)
        .and_then(|value| value.checked_add(frac))
        .ok_or_else(|| ZemealError::InvalidPrice(raw.to_owned()))?;

    if kopecks == 0 {
        return Err(ZemealError::InvalidPrice(raw.to_owned()));
    }
    Ok(kopecks)
}

pub fn f64_rubles_to_kopecks(value: f64) -> Result<u64> {
    if !value.is_finite() || value <= 0.0 || value > MAX_PRICE_RUBLES {
        return Err(ZemealError::InvalidPrice(value.to_string()));
    }
    parse_rubles_to_kopecks(&format!("{value:.2}"))
}

#[must_use]
pub fn format_kopecks(kopecks: u64) -> String {
    format!("{}.{:02} RUB", kopecks / 100, kopecks % 100)
}

#[must_use]
pub fn format_price_label(kopecks: u64, is_weight: bool) -> String {
    if is_weight {
        format!("{}/кг", format_kopecks(kopecks))
    } else {
        format_kopecks(kopecks)
    }
}

#[must_use]
pub fn sanitize_text(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !ch.is_control() || *ch == ' ')
        .collect::<String>()
        .trim()
        .to_owned()
}

#[must_use]
pub fn sanitize_https_url(input: &str) -> Option<String> {
    let cleaned = sanitize_text(input);
    if cleaned.starts_with("https://")
        && cleaned.len() > "https://".len()
        && !cleaned.chars().any(char::is_whitespace)
    {
        Some(cleaned)
    } else {
        None
    }
}

#[must_use]
pub fn format_store_display_name(raw: &str) -> String {
    let mut text = raw.trim();
    while let Some(stripped) = text.strip_suffix(')') {
        let Some(open_idx) = stripped.rfind('(') else {
            break;
        };
        let Some(inside) = stripped.get(open_idx + 1..) else {
            break;
        };
        if !contains_store_identifier(inside) {
            break;
        }
        let Some(prefix) = stripped.get(..open_idx) else {
            break;
        };
        text = prefix.trim_end();
    }
    text.to_owned()
}

fn contains_store_identifier(segment: &str) -> bool {
    let upper = segment.to_uppercase();
    let has_tk = upper.split(|ch: char| !ch.is_alphanumeric()).any(|token| {
        token
            .strip_prefix("ТК")
            .or_else(|| token.strip_prefix("TK"))
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
    });
    let has_hash_num = segment.split_whitespace().any(|token| {
        token
            .strip_prefix('#')
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
    });
    has_tk || has_hash_num
}

#[must_use]
pub fn offer_name_matches_query(name: &str, query: &str) -> bool {
    let normalized_name = normalize_search_text(name);
    let normalized_query = normalize_search_text(query);
    let tokens: Vec<&str> = normalized_query.split_whitespace().collect();
    if tokens.is_empty() {
        return true;
    }
    tokens.into_iter().all(|token| {
        if normalized_name.contains(token) {
            return true;
        }
        let char_count = token.chars().count();
        if char_count >= 5
            && token.chars().all(char::is_alphabetic)
            && let Some((last_idx, _)) = token.char_indices().last()
            && let Some(stem) = token.get(..last_idx)
        {
            return normalized_name.contains(stem);
        }
        false
    })
}

fn normalize_search_text(input: &str) -> String {
    input.trim().to_lowercase().replace('ё', "е")
}

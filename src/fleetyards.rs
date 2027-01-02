use crate::config;
use image::{imageops, GenericImageView, RgbaImage};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FLEETYARDS_API_BASE: &str = "https://api.fleetyards.net/v1/models";
const INDEX_TTL_SECS: u64 = 7 * 24 * 60 * 60;
const FAILED_RETRY_COOLDOWN: Duration = Duration::from_secs(5 * 60);
const USER_AGENT: &str = "CitizenLink/0.8 (FleetYards Top-View Overlay Cache)";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetYardsModelEntry {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub sc_identifier: Option<String>,
    #[serde(default)]
    pub erkul_identifier: Option<String>,
    #[serde(default)]
    pub top_view_url: Option<String>,
    #[serde(default)]
    pub landed_top_view_url: Option<String>,
    #[serde(default)]
    pub top_view_colored_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedIndex {
    fetched_at_unix: u64,
    models: Vec<FleetYardsModelEntry>,
}

enum FetchJob {
    FetchIndex,
    FetchImage {
        cache_key: String,
        slug: String,
        variant: String,
        urls: Vec<String>,
    },
}

struct CacheInner {
    models: Vec<FleetYardsModelEntry>,
    by_sc_id: HashMap<String, usize>,
    by_norm_name: HashMap<String, usize>,
    index_requested: bool,
    index_loaded: bool,
    images: HashMap<String, Arc<RgbaImage>>,
    in_flight: HashSet<String>,
    failed_until: HashMap<String, Instant>,
    cache_root: PathBuf,
}

impl CacheInner {
    fn rebuild_lookup_maps(&mut self) {
        self.by_sc_id.clear();
        self.by_norm_name.clear();
        for (idx, m) in self.models.iter().enumerate() {
            if let Some(id) = m.sc_identifier.as_deref() {
                let key = normalize_identifier(id);
                if !key.is_empty() {
                    self.by_sc_id.entry(key).or_insert(idx);
                }
            }
            if let Some(id) = m.erkul_identifier.as_deref() {
                let key = normalize_identifier(id);
                if !key.is_empty() {
                    self.by_sc_id.entry(key).or_insert(idx);
                }
            }
            let norm_name = normalize_ship_name(&m.name);
            if !norm_name.is_empty() {
                self.by_norm_name.entry(norm_name).or_insert(idx);
            }
            let norm_slug = normalize_ship_name(&m.slug);
            if !norm_slug.is_empty() {
                self.by_norm_name.entry(norm_slug).or_insert(idx);
            }
        }
    }

    fn resolve_index(
        &self,
        class_name: Option<&str>,
        display_name: Option<&str>,
    ) -> Option<usize> {
        if let Some(raw_cls) = class_name.map(str::trim).filter(|s| !s.is_empty()) {
            let clean = normalize_identifier(raw_cls);
            if let Some(&idx) = self.by_sc_id.get(&clean) {
                return Some(idx);
            }
            if let Some(stripped) = strip_edition_suffix(&clean) {
                if let Some(&idx) = self.by_sc_id.get(&stripped) {
                    return Some(idx);
                }
            }
            let norm_cls = normalize_ship_name(&clean);
            if let Some(&idx) = self.by_norm_name.get(&norm_cls) {
                return Some(idx);
            }
            if let Some(stripped) = strip_edition_suffix(&clean) {
                let norm_stripped = normalize_ship_name(&stripped);
                if let Some(&idx) = self.by_norm_name.get(&norm_stripped) {
                    return Some(idx);
                }
            }
        }

        if let Some(raw_name) = display_name.map(str::trim).filter(|s| !s.is_empty()) {
            let norm = normalize_ship_name(raw_name);
            if let Some(&idx) = self.by_norm_name.get(&norm) {
                return Some(idx);
            }
            let norm_raw_id = normalize_identifier(raw_name);
            if let Some(stripped) = strip_edition_suffix(&norm_raw_id) {
                let norm_stripped = normalize_ship_name(&stripped);
                if let Some(&idx) = self.by_norm_name.get(&norm_stripped) {
                    return Some(idx);
                }
            }
        }

        None
    }

    fn image_disk_path(&self, slug: &str, variant: &str) -> PathBuf {
        self.cache_root
            .join("images")
            .join(format!("{slug}_{variant}.png"))
    }
}

#[derive(Clone)]
pub struct FleetYardsCache {
    inner: Arc<Mutex<CacheInner>>,
    asset_revision: Arc<AtomicU64>,
    tx: mpsc::Sender<FetchJob>,
}

impl Default for FleetYardsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FleetYardsCache {
    pub fn new() -> Self {
        let cache_root = config::cache_dir().join("fleetyards");
        let index_path = cache_root.join("models_index.json");

        let mut inner = CacheInner {
            models: Vec::new(),
            by_sc_id: HashMap::new(),
            by_norm_name: HashMap::new(),
            index_requested: false,
            index_loaded: false,
            images: HashMap::new(),
            in_flight: HashSet::new(),
            failed_until: HashMap::new(),
            cache_root: cache_root.clone(),
        };

        let mut needs_refresh = true;
        if let Ok(raw) = fs::read_to_string(&index_path) {
            if let Ok(persisted) = serde_json::from_str::<PersistedIndex>(&raw) {
                if !persisted.models.is_empty() {
                    inner.models = persisted.models;
                    inner.rebuild_lookup_maps();
                    inner.index_loaded = true;
                    let now = unix_now_secs();
                    needs_refresh = now.saturating_sub(persisted.fetched_at_unix) > INDEX_TTL_SECS;
                }
            }
        }

        let inner_arc = Arc::new(Mutex::new(inner));
        let asset_revision = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel::<FetchJob>();

        let worker_inner = Arc::clone(&inner_arc);
        let worker_rev = Arc::clone(&asset_revision);
        thread::spawn(move || run_worker(rx, worker_inner, worker_rev, cache_root));

        if needs_refresh {
            if let Ok(mut g) = inner_arc.lock() {
                g.index_requested = true;
            }
            let _ = tx.send(FetchJob::FetchIndex);
        }

        Self {
            inner: inner_arc,
            asset_revision,
            tx,
        }
    }

    pub fn asset_revision(&self) -> u64 {
        self.asset_revision.load(Ordering::Relaxed)
    }

    /// Non-blocking lookup for a preprocessed (90° CW rotated, alpha-cropped) FleetYards top-view image.
    /// Loads synchronously from local disk cache if already present; otherwise queues a background download.
    pub fn get_or_request_ship_image(
        &self,
        class_name: Option<&str>,
        display_name: Option<&str>,
        is_landed: bool,
    ) -> (Option<String>, Option<Arc<RgbaImage>>) {
        let now = Instant::now();
        let (resolved_slug, job_to_send, request_index) = {
            let Ok(mut g) = self.inner.lock() else {
                return (None, None);
            };

            if !g.index_loaded {
                let req = if !g.index_requested {
                    g.index_requested = true;
                    true
                } else {
                    false
                };
                (None, None, req)
            } else if let Some(idx) = g.resolve_index(class_name, display_name) {
                let model = &g.models[idx];
                let slug = model.slug.clone();
                let use_landed = is_landed && model.landed_top_view_url.is_some();
                let variant = if use_landed { "landed" } else { "flight" };
                let cache_key = format!("{slug}_{variant}");

                if let Some(img) = g.images.get(&cache_key) {
                    return (Some(slug), Some(Arc::clone(img)));
                }

                let disk_path = g.image_disk_path(&slug, variant);
                if disk_path.is_file() {
                    if let Ok(bytes) = fs::read(&disk_path) {
                        if let Ok(decoded) = image::load_from_memory(&bytes) {
                            let rgba = Arc::new(decoded.to_rgba8());
                            g.images.insert(cache_key, Arc::clone(&rgba));
                            return (Some(slug), Some(rgba));
                        }
                    }
                }

                let cooling_down = g
                    .failed_until
                    .get(&cache_key)
                    .is_some_and(|until| *until > now);
                if !cooling_down && !g.in_flight.contains(&cache_key) {
                    let mut urls = Vec::new();
                    if use_landed {
                        if let Some(u) = &model.landed_top_view_url {
                            urls.push(u.clone());
                        }
                        if let Some(u) = &model.top_view_url {
                            urls.push(u.clone());
                        }
                        if let Some(u) = &model.top_view_colored_url {
                            urls.push(u.clone());
                        }
                    } else {
                        if let Some(u) = &model.top_view_url {
                            urls.push(u.clone());
                        }
                        if let Some(u) = &model.top_view_colored_url {
                            urls.push(u.clone());
                        }
                        if let Some(u) = &model.landed_top_view_url {
                            urls.push(u.clone());
                        }
                    }
                    if !urls.is_empty() {
                        g.in_flight.insert(cache_key.clone());
                        (
                            Some(slug.clone()),
                            Some(FetchJob::FetchImage {
                                cache_key,
                                slug,
                                variant: variant.to_string(),
                                urls,
                            }),
                            false,
                        )
                    } else {
                        (Some(slug), None, false)
                    }
                } else {
                    (Some(slug), None, false)
                }
            } else {
                (None, None, false)
            }
        };

        if request_index {
            let _ = self.tx.send(FetchJob::FetchIndex);
        }
        if let Some(job) = job_to_send {
            let _ = self.tx.send(job);
        }

        (resolved_slug, None)
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn run_worker(
    rx: mpsc::Receiver<FetchJob>,
    inner: Arc<Mutex<CacheInner>>,
    asset_revision: Arc<AtomicU64>,
    cache_root: PathBuf,
) {
    while let Ok(job) = rx.recv() {
        match job {
            FetchJob::FetchIndex => {
                match fetch_models_index() {
                    Ok(models) if !models.is_empty() => {
                        let persisted = PersistedIndex {
                            fetched_at_unix: unix_now_secs(),
                            models: models.clone(),
                        };
                        let _ = fs::create_dir_all(&cache_root);
                        if let Ok(json) = serde_json::to_string(&persisted) {
                            let _ = fs::write(cache_root.join("models_index.json"), json);
                        }
                        if let Ok(mut g) = inner.lock() {
                            g.models = models;
                            g.rebuild_lookup_maps();
                            g.index_loaded = true;
                            g.index_requested = false;
                        }
                        asset_revision.fetch_add(1, Ordering::Release);
                    }
                    _ => {
                        if let Ok(mut g) = inner.lock() {
                            g.index_requested = false;
                        }
                    }
                }
            }
            FetchJob::FetchImage {
                cache_key,
                slug,
                variant,
                urls,
            } => {
                let mut loaded: Option<RgbaImage> = None;
                for url in urls {
                    if let Ok(bytes) = download_bytes(&url) {
                        if let Some(processed) = preprocess_top_view(&bytes) {
                            loaded = Some(processed);
                            break;
                        }
                    }
                }

                if let Some(img) = loaded {
                    let img_dir = cache_root.join("images");
                    let _ = fs::create_dir_all(&img_dir);
                    let disk_path = img_dir.join(format!("{slug}_{variant}.png"));
                    let _ = img.save(&disk_path);

                    if let Ok(mut g) = inner.lock() {
                        g.in_flight.remove(&cache_key);
                        g.failed_until.remove(&cache_key);
                        g.images.insert(cache_key, Arc::new(img));
                    }
                    asset_revision.fetch_add(1, Ordering::Release);
                } else if let Ok(mut g) = inner.lock() {
                    g.in_flight.remove(&cache_key);
                    g.failed_until
                        .insert(cache_key, Instant::now() + FAILED_RETRY_COOLDOWN);
                }
            }
        }
    }
}

fn fetch_models_index() -> Result<Vec<FleetYardsModelEntry>, String> {
    let mut all_models = Vec::new();
    let mut page = 1u32;
    let mut total_pages = 1u32;

    while page <= total_pages && page <= 10 {
        let url = format!("{FLEETYARDS_API_BASE}?perPage=240&page={page}");
        let resp = ureq::get(&url)
            .set("User-Agent", USER_AGENT)
            .set("Accept", "application/json")
            .timeout(Duration::from_secs(15))
            .call()
            .map_err(|e| format!("FleetYards index HTTP error: {e}"))?;

        let val: Value = resp
            .into_json()
            .map_err(|e| format!("FleetYards index JSON error: {e}"))?;

        if let Some(tp) = val
            .pointer("/meta/pagination/totalPages")
            .and_then(|v| v.as_u64())
        {
            total_pages = tp as u32;
        }

        if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
            for item in items {
                let Some(slug) = item
                    .get("slug")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(slug)
                    .trim()
                    .to_string();
                let sc_identifier = item
                    .get("scIdentifier")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let erkul_identifier = item
                    .get("erkulIdentifier")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);

                let pick_url = |key: &str| -> Option<String> {
                    let obj = item.pointer(&format!("/media/{key}"))?;
                    obj.get("smallUrl")
                        .or_else(|| obj.get("mediumSmallUrl"))
                        .or_else(|| obj.get("url"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                };

                all_models.push(FleetYardsModelEntry {
                    slug: slug.to_string(),
                    name,
                    sc_identifier,
                    erkul_identifier,
                    top_view_url: pick_url("topView"),
                    landed_top_view_url: pick_url("landedTopView"),
                    top_view_colored_url: pick_url("topViewColored"),
                });
            }
        }

        page += 1;
    }

    Ok(all_models)
}

fn download_bytes(url: &str) -> Result<Vec<u8>, String> {
    let resp = ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("Image download error: {e}"))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take(10 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Image read error: {e}"))?;
    Ok(bytes)
}

/// Decodes a FleetYards top-view image (WebP/PNG), rotates it 90° clockwise so the nose faces UP,
/// and trims outer transparent margins with a 2px safety pad.
pub fn preprocess_top_view(bytes: &[u8]) -> Option<RgbaImage> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let rotated = imageops::rotate90(&decoded.to_rgba8());
    Some(crop_transparent(&rotated, 8, 2))
}

fn crop_transparent(img: &RgbaImage, alpha_threshold: u8, pad: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > alpha_threshold {
            found = true;
            if x < min_x {
                min_x = x;
            }
            if y < min_y {
                min_y = y;
            }
            if x > max_x {
                max_x = x;
            }
            if y > max_y {
                max_y = y;
            }
        }
    }

    if !found {
        return img.clone();
    }

    let x0 = min_x.saturating_sub(pad);
    let y0 = min_y.saturating_sub(pad);
    let x1 = (max_x + pad + 1).min(w);
    let y1 = (max_y + pad + 1).min(h);
    img.view(x0, y0, x1 - x0, y1 - y0).to_image()
}

/// Normalizes a Star Citizen vehicle class name (e.g. `"RSI_Zeus_ES_1234567890"` -> `"rsi_zeus_es"`).
pub fn normalize_identifier(raw: &str) -> String {
    static TRAIL_ID_RE: OnceLock<Regex> = OnceLock::new();
    let re = TRAIL_ID_RE.get_or_init(|| Regex::new(r"_\d{4,}$").expect("valid trail id regex"));

    let mut s = raw.trim().to_ascii_lowercase().replace('-', "_");
    loop {
        let stripped = re.replace(&s, "").to_string();
        if stripped != s {
            s = stripped;
            continue;
        }
        let mut changed = false;
        for suffix in ["_pirate_ai", "_pu", "_ea", "_ai"] {
            if let Some(rest) = s.strip_suffix(suffix) {
                s = rest.to_string();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    s
}

/// Strips known special-edition/paint suffixes so variants fall back to their base hull render.
pub fn strip_edition_suffix(id: &str) -> Option<String> {
    static EDITION_RE: OnceLock<Regex> = OnceLock::new();
    let re = EDITION_RE.get_or_init(|| {
        Regex::new(
            r"_(bis29\d{2}|bestinshow|showdown|exec|emerald|collector|wikelo|pyam|citizencon|pirate_edition|foundation)$",
        )
        .expect("valid edition regex")
    });
    let stripped = re.replace(id, "").to_string();
    (stripped != id && !stripped.is_empty()).then_some(stripped)
}

/// Normalizes ship display names and slugs for fuzzy matching across manufacturer prefixes and Roman numerals.
pub fn normalize_ship_name(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    s = s.replace(['_', '-', '.'], " ");
    s = s.replace("mk ii", "mkii").replace("mk 2", "mkii");
    s = s.replace("mk i", "mki").replace("mk 1", "mki");

    let prefixes = [
        "roberts space industries ",
        "consolidated outland ",
        "aegis dynamics ",
        "anvil aerospace ",
        "drake interplanetary ",
        "crusader industries ",
        "origin jumpworks ",
        "argo astronautics ",
        "tumbril land systems ",
        "greycat industrial ",
        "kruger intergalactic ",
        "rsi ",
        "aegis ",
        "aegs ",
        "anvil ",
        "anvl ",
        "drake ",
        "drak ",
        "crusader ",
        "crus ",
        "misc ",
        "origin ",
        "orig ",
        "argo ",
        "banu ",
        "esperia ",
        "espr ",
        "gatac ",
        "gtc ",
        "greycat ",
        "grin ",
        "kruger ",
        "krig ",
        "mirai ",
        "tumbril ",
        "tmbl ",
        "vanduul ",
        "vndl ",
        "aopoa ",
        "xnaa ",
        "cnou ",
    ];
    for p in prefixes {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.to_string();
            break;
        }
    }

    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

#[cfg(test)]
pub fn resolve_model_from_list(
    models: &[FleetYardsModelEntry],
    class_name: Option<&str>,
    display_name: Option<&str>,
) -> Option<String> {
    let mut inner = CacheInner {
        models: models.to_vec(),
        by_sc_id: HashMap::new(),
        by_norm_name: HashMap::new(),
        index_requested: false,
        index_loaded: true,
        images: HashMap::new(),
        in_flight: HashSet::new(),
        failed_until: HashMap::new(),
        cache_root: PathBuf::new(),
    };
    inner.rebuild_lookup_maps();
    inner
        .resolve_index(class_name, display_name)
        .map(|i| inner.models[i].slug.clone())
}

#[allow(dead_code)]
fn _unused_path_ref(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};
    use std::io::Cursor;

    fn sample_models() -> Vec<FleetYardsModelEntry> {
        vec![
            FleetYardsModelEntry {
                slug: "rsi-zeus-mk-ii-es".into(),
                name: "Zeus Mk II ES".into(),
                sc_identifier: Some("rsi_zeus_es".into()),
                erkul_identifier: Some("rsi_zeus_es".into()),
                top_view_url: Some("https://example.com/zeus.webp".into()),
                landed_top_view_url: Some("https://example.com/zeus_landed.webp".into()),
                top_view_colored_url: None,
            },
            FleetYardsModelEntry {
                slug: "anvl-carrack".into(),
                name: "Carrack".into(),
                sc_identifier: Some("anvl_carrack".into()),
                erkul_identifier: Some("anvl_carrack".into()),
                top_view_url: Some("https://example.com/carrack.webp".into()),
                landed_top_view_url: None,
                top_view_colored_url: None,
            },
            FleetYardsModelEntry {
                slug: "rsi-ursa-medivac".into(),
                name: "Ursa Medivac".into(),
                sc_identifier: Some("rsi_ursa_medivac".into()),
                erkul_identifier: None,
                top_view_url: Some("https://example.com/ursa.webp".into()),
                landed_top_view_url: None,
                top_view_colored_url: None,
            },
            FleetYardsModelEntry {
                slug: "aegs-gladius".into(),
                name: "Gladius".into(),
                sc_identifier: Some("aegs_gladius".into()),
                erkul_identifier: None,
                top_view_url: Some("https://example.com/gladius.webp".into()),
                landed_top_view_url: None,
                top_view_colored_url: None,
            },
        ]
    }

    #[test]
    fn resolves_by_sc_id_instance_suffix_name_and_edition_fallback() {
        let models = sample_models();
        assert_eq!(
            resolve_model_from_list(&models, Some("RSI_Zeus_ES"), None).as_deref(),
            Some("rsi-zeus-mk-ii-es")
        );
        assert_eq!(
            resolve_model_from_list(&models, Some("RSI_Zeus_ES_1234567890"), None).as_deref(),
            Some("rsi-zeus-mk-ii-es")
        );
        assert_eq!(
            resolve_model_from_list(&models, Some("RSI_Zeus_ES_PU_987654"), None).as_deref(),
            Some("rsi-zeus-mk-ii-es")
        );
        assert_eq!(
            resolve_model_from_list(&models, None, Some("Zeus Mk II ES")).as_deref(),
            Some("rsi-zeus-mk-ii-es")
        );
        assert_eq!(
            resolve_model_from_list(&models, None, Some("Anvil Carrack")).as_deref(),
            Some("anvl-carrack")
        );
        assert_eq!(
            resolve_model_from_list(&models, None, Some("Ursa Medivac")).as_deref(),
            Some("rsi-ursa-medivac")
        );
        assert_eq!(
            resolve_model_from_list(&models, Some("AEGS_Gladius_BIS2954"), None).as_deref(),
            Some("aegs-gladius")
        );
    }

    #[test]
    fn preprocess_top_view_rotates_nose_up_and_trims_transparency() {
        // 40x20 image with opaque nose marker on the LEFT edge (x=6..10, y=8..12)
        // and body extending to the right (x=10..34, y=6..14).
        let mut src = RgbaImage::from_pixel(40, 20, Rgba([0, 0, 0, 0]));
        for y in 8..12 {
            for x in 6..10 {
                src.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            }
        }
        for y in 6..14 {
            for x in 10..34 {
                src.put_pixel(x, y, Rgba([180, 180, 180, 255]));
            }
        }

        let mut buf = Cursor::new(Vec::new());
        src.write_to(&mut buf, ImageFormat::Png).unwrap();

        let out = preprocess_top_view(buf.get_ref()).expect("preprocess succeeds");
        // After 90° CW rotation + crop, height > width and the red nose is at the TOP.
        assert!(out.height() > out.width(), "expected portrait after 90° CW rotation");
        let top_pixel = out.get_pixel(out.width() / 2, 3);
        assert_eq!(top_pixel[0], 255);
        assert_eq!(top_pixel[1], 0);
        // Tight trim: height ~ (34-6) + 2*2 pad = 32, width ~ (14-6) + 2*2 pad = 12
        assert!(out.width() <= 14 && out.height() <= 34);
    }
}

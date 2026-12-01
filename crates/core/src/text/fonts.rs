//! The process-wide font service: which font families exist and the shaping
//! machinery that uses them.
//!
//! Fonts come from three places, all merged into one list: the bundled
//! default family (Inter, always present), the fonts installed on the system,
//! and fonts registered at runtime (a project's `fonts/` folder, or bytes).
//! Text that asks for a family that is not available is laid out with Inter;
//! [`crate::TextData::missing_fonts`] reports those families.
//!
//! The system font list loads on first use. Call [`preload`] early (at app
//! start) to load it on a background thread so that the first layout does not
//! wait for it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use cosmic_text::FontSystem;
use cosmic_text::fontdb::{self, Database, Source};
use swash::scale::ScaleContext;

/// The family used when a requested family is not available.
pub const DEFAULT_FAMILY: &str = "Inter";

const BUNDLED_FONTS: [&[u8]; 8] = [
    include_bytes!("../../assets/fonts/inter/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-Italic.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-MediumItalic.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-SemiBoldItalic.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-Bold.ttf"),
    include_bytes!("../../assets/fonts/inter/Inter-BoldItalic.ttf"),
];

/// One face of a family, as offered in a font picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontFace {
    /// Weight from 1 to 1000; 400 is regular, 700 is bold.
    pub weight: u16,
    /// Whether the face is italic (or oblique).
    pub italic: bool,
}

/// A font family and the faces available for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFamily {
    /// The family name, as stored in [`crate::TextStyle::font_family`].
    pub name: String,
    /// The available faces, sorted by weight, upright before italic, without
    /// duplicates. Never empty.
    pub faces: Vec<FontFace>,
}

impl FontFamily {
    /// The face that text asking for `weight` and `italic` is drawn with,
    /// following CSS font matching: the italic preference is honored when the
    /// family has such faces, then the closest weight wins, preferring
    /// lighter faces for weights up to 500 and heavier ones above.
    pub fn nearest(&self, weight: u16, italic: bool) -> FontFace {
        let preferred: Vec<FontFace> = if self.faces.iter().any(|face| face.italic == italic) {
            self.faces
                .iter()
                .copied()
                .filter(|face| face.italic == italic)
                .collect()
        } else {
            self.faces.clone()
        };
        *preferred
            .iter()
            .min_by_key(|face| weight_distance(weight, face.weight))
            .unwrap_or(&FontFace {
                weight: 400,
                italic: false,
            })
    }
}

/// Orders candidate weights for a desired weight the way CSS does: exact
/// match first, then the side the desired weight leans to, then the other.
fn weight_distance(desired: u16, available: u16) -> (u8, u16) {
    let (desired, available) = (i32::from(desired), i32::from(available));
    let difference = (available - desired).unsigned_abs() as u16;
    let rank = if available == desired {
        0
    } else if (400..=500).contains(&desired) {
        // 400–500 look first between the desired weight and 500, then
        // lighter, then heavier.
        if available > desired && available <= 500 {
            1
        } else if available < desired {
            2
        } else {
            3
        }
    } else if desired < 400 {
        if available < desired { 1 } else { 2 }
    } else if available > desired {
        1
    } else {
        2
    };
    (rank, difference)
}

/// A font file that could not be registered.
#[derive(Debug, thiserror::Error)]
pub enum FontError {
    /// The bytes are not a font format the shaper understands.
    #[error("not a readable font file")]
    Unreadable,
    /// The file or folder could not be read.
    #[error("could not read {path}: {source}")]
    Io {
        /// The path that failed.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
}

/// Starts loading the system font list on a background thread, so that the
/// first layout does not wait for it. Calling it again does nothing.
pub fn preload() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("misketch-fonts".to_owned())
            .spawn(|| {
                service();
            })
            .ok();
    });
}

/// Every available family, sorted by name (case-insensitively) and without
/// duplicates. Cheap to call repeatedly: the list is rebuilt only when fonts
/// are registered.
pub fn families() -> Arc<[FontFamily]> {
    service().read().families.clone()
}

/// The family named `name` (compared case-insensitively), if available.
pub fn family(name: &str) -> Option<FontFamily> {
    let catalog = service().read();
    catalog
        .find_family(name)
        .map(|index| catalog.families[index].clone())
}

/// Whether a family named `name` (compared case-insensitively) is available.
pub fn is_available(name: &str) -> bool {
    service().read().find_family(name).is_some()
}

/// A number that changes whenever the set of fonts changes. Anything derived
/// from fonts (rasterized text, measured sizes) is stale when it differs from
/// the value seen when it was made.
pub fn revision() -> u64 {
    service().read().revision
}

/// Registers the fonts in `bytes` (a TTF, OTF or collection file) for this
/// process and returns the names of the families they belong to. Registering
/// the same bytes again does nothing and returns the same families.
///
/// # Errors
///
/// [`FontError::Unreadable`] if the bytes contain no font.
pub fn register_bytes(bytes: Vec<u8>) -> Result<Vec<String>, FontError> {
    let key = blake3::hash(&bytes);
    let mut catalog = service().write();
    if let Some(families) = catalog.registered_bytes.get(&key) {
        return Ok(families.clone());
    }
    let ids = catalog
        .database
        .load_font_source(Source::Binary(Arc::new(bytes)));
    if ids.is_empty() {
        return Err(FontError::Unreadable);
    }
    let families = catalog.family_names_of(&ids);
    catalog.registered_bytes.insert(key, families.clone());
    catalog.rebuild();
    Ok(families)
}

/// Registers every font file (`.ttf`, `.otf`, `.ttc`, `.otc`) in `folder`
/// and its subfolders, such as a project's `fonts/` folder, and returns the
/// names of the families found there. Files that are not fonts are skipped;
/// files registered before are not loaded twice, so calling this again after
/// the folder changed picks up only the new files. A missing folder has no
/// fonts.
pub fn register_folder(folder: &Path) -> Vec<String> {
    let mut families = Vec::new();
    for path in font_files(folder) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if let Ok(found) = register_bytes(bytes) {
            families.extend(found);
        }
    }
    families.sort();
    families.dedup();
    families
}

fn font_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if is_font_file(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["ttf", "otf", "ttc", "otc"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// The family name text asking for `requested` is laid out with: the
/// available family's own spelling, or [`DEFAULT_FAMILY`].
pub(super) fn resolve_family(requested: &str) -> String {
    let catalog = service().read();
    match catalog.find_family(requested) {
        Some(index) => catalog.families[index].name.clone(),
        None => DEFAULT_FAMILY.to_owned(),
    }
}

/// The shaping state one thread uses at a time.
pub(super) struct Worker {
    pub fonts: FontSystem,
    pub scaler: ScaleContext,
    revision: u64,
}

/// Runs `work` with a shaping worker whose font database is current. Workers
/// are pooled so that threads laying out text concurrently do not wait for
/// each other, and so that each keeps its caches of loaded fonts.
pub(super) fn with_worker<R>(work: impl FnOnce(&mut Worker) -> R) -> R {
    let service = service();
    let revision = service.read().revision;
    let pooled = {
        let mut pool = lock(&service.pool);
        pool.retain(|worker| worker.revision == revision);
        pool.pop()
    };
    let mut worker = pooled.unwrap_or_else(|| service.new_worker());
    let result = work(&mut worker);
    let mut pool = lock(&service.pool);
    if worker.revision == service.read().revision && pool.len() < max_pooled_workers() {
        pool.push(worker);
    }
    result
}

fn max_pooled_workers() -> usize {
    std::thread::available_parallelism().map_or(4, |count| count.get())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Service {
    catalog: RwLock<Catalog>,
    pool: Mutex<Vec<Worker>>,
}

impl Service {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, Catalog> {
        self.catalog
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Catalog> {
        self.catalog
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn new_worker(&self) -> Worker {
        let catalog = self.read();
        Worker {
            fonts: FontSystem::new_with_locale_and_db(
                catalog.locale.clone(),
                catalog.database.clone(),
            ),
            scaler: ScaleContext::new(),
            revision: catalog.revision,
        }
    }
}

fn service() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(|| {
        let mut database = Database::new();
        for bytes in BUNDLED_FONTS {
            database.load_font_source(Source::Binary(Arc::new(bytes)));
        }
        database.load_system_fonts();
        database.set_sans_serif_family(DEFAULT_FAMILY);
        let mut catalog = Catalog {
            database,
            locale: system_locale(),
            families: Arc::from([]),
            family_index: HashMap::new(),
            revision: 0,
            registered_bytes: HashMap::new(),
        };
        catalog.rebuild();
        Service {
            catalog: RwLock::new(catalog),
            pool: Mutex::new(Vec::new()),
        }
    })
}

fn system_locale() -> String {
    std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .ok()
        .and_then(|value| value.split(['.', '@']).next().map(str::to_owned))
        .filter(|value| !value.is_empty() && value != "C" && value != "POSIX")
        .map_or_else(|| "en-US".to_owned(), |value| value.replace('_', "-"))
}

/// The font database and what is derived from it.
struct Catalog {
    database: Database,
    locale: String,
    families: Arc<[FontFamily]>,
    /// Lowercased family name → index into `families`.
    family_index: HashMap<String, usize>,
    revision: u64,
    registered_bytes: HashMap<blake3::Hash, Vec<String>>,
}

impl Catalog {
    fn find_family(&self, name: &str) -> Option<usize> {
        self.family_index.get(&name.to_lowercase()).copied()
    }

    fn family_names_of(&self, ids: &[fontdb::ID]) -> Vec<String> {
        let mut names: Vec<String> = ids
            .iter()
            .filter_map(|id| self.database.face(*id))
            .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    fn rebuild(&mut self) {
        let mut faces_by_family: HashMap<String, (String, HashSet<FontFace>)> = HashMap::new();
        for face in self.database.faces() {
            let Some((name, _)) = face.families.first() else {
                continue;
            };
            let entry = faces_by_family
                .entry(name.to_lowercase())
                .or_insert_with(|| (name.clone(), HashSet::new()));
            entry.1.insert(FontFace {
                weight: face.weight.0,
                italic: face.style != fontdb::Style::Normal,
            });
        }
        let mut families: Vec<FontFamily> = faces_by_family
            .into_values()
            .map(|(name, faces)| {
                let mut faces: Vec<FontFace> = faces.into_iter().collect();
                faces.sort();
                FontFamily { name, faces }
            })
            .collect();
        families.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        self.family_index = families
            .iter()
            .enumerate()
            .map(|(index, family)| (family.name.to_lowercase(), index))
            .collect();
        self.families = families.into();
        self.revision += 1;
    }
}

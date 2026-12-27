//! File summary, dimension members, geographies, footnotes.

use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;

use crate::bytes::{latin1, u16, u32};
use crate::descriptor::{parse_descriptor, Descriptor, DimDesc};
use crate::error::{Context, IvtError};
use crate::header::{
    dim_slots, read_header, read_header_ex, HeaderLayout, DIM_SLOT_STRIDE, HDR_DESCRIPTOR_PTR,
    HDR_DIM_SLOT0, HDR_MASTER_PTR, HDR_STATUS_LEGEND,
};
use crate::io::{ByteRange, IvtSource, PlannedReader, ReadAt, METADATA_MERGE_GAP};
use crate::metadata_directory::MetadataDirectory;

static PID_FIRST: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\w.-]+$").unwrap());
static PID_FULL: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\dA-Za-z][\w./-]*$").unwrap());
static GEO_INLINE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(.*)\s+\(([0-9A-Za-z.]+)\)(?:,\s*|\s+)(?:([^0-9\s]\S*)\s+)?([0-9]+)(?:\s*\(([^)]*)\))?\s*$",
    )
    .unwrap()
});
static GEO_SIMPLE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(.*?)\s*\(([0-9A-Za-z.]+)\)\s*$").unwrap());
static TNR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*([0-9]+(?:[.,][0-9]+)?)\s*%\s*$").unwrap());
static PRODUCT_ID_HEAD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"Product ID:\s*([^\r\n]+)").unwrap());
static TITLE_EN_HEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"Title:\s*([^\r\n]+)").unwrap());
static TITLE_FR_HEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"Titre\s*:\s*([^\r\n]+)").unwrap());
static VARIABLE_LIST_EN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^Variable List\s*:[ \t]*([^\r\n]+)").unwrap());
static VARIABLE_LIST_FR: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?m)^Liste de variables\s*:[ \t]*([^\r\n]+)").unwrap());
/// A list item ends with its member-count token, such as `(128)` or `(3a)`.
static COUNT_TOKEN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\(\d+[A-Za-z]*\)").unwrap());
static UNIVERSE_HEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"Universe:\s*([^\r\n]+)").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimensionType {
    Geographic,
    Normal,
    TimeSeries,
}

impl DimensionType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Geographic => "geographic",
            Self::Normal => "normal",
            Self::TimeSeries => "time_series",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    Monthly,
    Quarterly,
    SemiAnnual,
    Annual,
}

impl Frequency {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Monthly => "monthly",
            Self::Quarterly => "quarterly",
            Self::SemiAnnual => "semi_annual",
            Self::Annual => "annual",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Dimension {
    pub name_en: String,
    pub name_fr: Option<String>,
    /// Beyond File Summary "Items": the declared dimension member count.
    pub count: i64,
    pub dimension_type: DimensionType,
    pub description_en: Option<String>,
    pub description_fr: Option<String>,
    pub members_en: Option<Vec<String>>,
    pub members_fr: Option<Vec<String>>,
    /// Dimension-level notes referenced by the summary language rows.
    pub notes_en: Option<String>,
    pub notes_fr: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Footnote {
    /// Beyond File Summary marker, e.g. `(1)` or `(§)`.
    pub symbol: String,
    pub number: i64,
    pub description: LocalizedText,
}

#[derive(Debug, Clone, Default)]
pub struct LocalizedText {
    pub en: Option<String>,
    pub fr: Option<String>,
}

/// Parse intermediate for time-series bounds (flattened onto `IvtMetadata`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TimeSeriesInfo {
    frequency: Option<Frequency>,
    start: Option<String>,
    end: Option<String>,
}

impl TimeSeriesInfo {
    fn into_fields(self) -> (Option<Frequency>, Option<String>, Option<String>) {
        (self.frequency, self.start, self.end)
    }
}

/// Legend code of the default missing value. Beyond displays a cell whose
/// reason is not stated as this entry.
pub const DEFAULT_STATUS_CODE: i64 = 1;

#[derive(Debug, Clone)]
pub struct MissingValue {
    pub symbol: String,
    pub description: LocalizedText,
    pub code: Option<i64>,
    /// False for Beyond's built-in entry, which is not in the file.
    pub stored: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Geographies {
    pub member_id: Vec<i64>,
    pub geo_label: Option<Vec<String>>,
    pub geo_name: Option<Vec<Option<String>>>,
    pub geo_uid: Option<Vec<Option<String>>>,
    pub geo_label_fr: Option<Vec<String>>,
    pub dqf_code: Option<Vec<Option<String>>>,
    pub tnr_short_form: Option<Vec<Option<String>>>,
}

pub struct IvtMetadata {
    pub product_id: Option<String>,
    pub title: LocalizedText,
    pub universe: Option<String>,
    pub notes: LocalizedText,
    pub version: String,
    pub signature: String,
    pub author: LocalizedText,
    pub category: LocalizedText,
    pub keywords: LocalizedText,
    pub number_of_datapoints: Option<i64>,
    pub frequency: Option<Frequency>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub read_only: Option<bool>,
    source: IvtSource,
    metadata_image: Option<Vec<u8>>,
    desc: Descriptor,
    dimensions: Option<Vec<Dimension>>,
    geographies: Option<Geographies>,
    footnotes: Option<Vec<Footnote>>,
    missing_values: Option<Vec<MissingValue>>,
}

impl IvtMetadata {
    pub fn dimensions(&mut self) -> Result<&Vec<Dimension>, IvtError> {
        self.ensure_dimensions()?;
        Ok(self.dimensions.as_ref().unwrap())
    }

    pub fn geographies(&mut self) -> Result<&Geographies, IvtError> {
        self.ensure_geographies()?;
        Ok(self.geographies.as_ref().unwrap())
    }

    pub fn footnotes(&mut self) -> Result<&Vec<Footnote>, IvtError> {
        if self.footnotes.is_none() {
            self.footnotes = Some(if let Some(data) = &self.metadata_image {
                footnotes(data)
            } else {
                footnotes_from_source(&self.source)?
            });
        }
        Ok(self.footnotes.as_ref().unwrap())
    }

    pub fn missing_values(&mut self) -> Result<&Vec<MissingValue>, IvtError> {
        if self.missing_values.is_none() {
            self.missing_values = Some(if let Some(data) = &self.metadata_image {
                missing_values(data)
            } else {
                missing_values_from_source(&self.source)?
            });
        }
        Ok(self.missing_values.as_ref().unwrap())
    }

    fn ensure_dimensions(&mut self) -> Result<(), IvtError> {
        if self.dimensions.is_some() {
            return Ok(());
        }
        let dims = if let Some(data) = &self.metadata_image {
            build_dimensions(data, &self.desc)
        } else {
            build_dimensions_from_source(&self.source, &self.desc)?
        };
        self.dimensions = Some(dims);
        Ok(())
    }

    fn ensure_geographies(&mut self) -> Result<(), IvtError> {
        if self.geographies.is_some() {
            return Ok(());
        }
        let Some(gd) = self.desc.geo_dim else {
            self.geographies = Some(Geographies::default());
            return Ok(());
        };
        let geos = if let Some(data) = &self.metadata_image {
            geo_from_dir(data, &self.desc.dims[gd - 1], gd - 1)
        } else {
            geo_from_source(&self.source, &self.desc.dims[gd - 1], gd - 1)?
        };
        self.geographies = Some(geos);
        Ok(())
    }

    pub fn loaded(&self, name: &str) -> bool {
        match name {
            "dimensions" => self.dimensions.is_some(),
            "geographies" => self.geographies.is_some(),
            "footnotes" => self.footnotes.is_some(),
            "missing_values" => self.missing_values.is_some(),
            _ => false,
        }
    }

    pub fn desc(&self) -> &Descriptor {
        &self.desc
    }

    /// Length of the source the metadata was parsed from.
    pub fn source_len(&self) -> Result<u64, IvtError> {
        self.source.len()
    }

    pub fn io_metrics(&self) -> crate::io::IoMetrics {
        self.source.metrics()
    }

    /// Relocated image of the metadata directories and records selected at
    /// open. Member parsers accept it in place of the complete file.
    pub fn catalog(&self) -> Result<&[u8], IvtError> {
        self.metadata_image
            .as_deref()
            .ok_or(IvtError::InvalidDirectory("metadata catalog"))
    }

    /// Hex SHA-256 identifying the source table without reading value pages.
    ///
    /// It covers the file length, the metadata catalog (header, slot table,
    /// every metadata directory and record) and the value page directory, so
    /// it changes when members, labels, notes or the page layout change. Path
    /// and in-memory opens of the same bytes produce the same identity.
    pub fn table_identity(&self) -> Result<String, IvtError> {
        use sha2::{Digest, Sha256};
        let catalog = self.catalog()?;
        // A malformed value directory still identifies the file consistently.
        let (status, values) = match value_directory(&self.source) {
            Ok(values) => (0u8, values),
            Err(_) => (1u8, Vec::new()),
        };
        let mut hasher = Sha256::new();
        hasher.update(b"pyivt.table_id/2;");
        hasher.update(self.source.len()?.to_le_bytes());
        for part in [catalog, &values] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        hasher.update([status]);
        Ok(hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}

/// Flattened value page directory entries (offset, length and flags per page),
/// read without touching the pages themselves.
fn value_directory(source: &IvtSource) -> Result<Vec<u8>, IvtError> {
    let mut planned = planned_reader(source);
    let header = slot_header(&planned, header_prefix(&planned)?)?;
    plan_directories(&mut planned, &header, &[crate::header::HDR_DIR_PTR]);
    MetadataDirectory::new(&header, crate::header::HDR_DIR_PTR)?.read(&planned)
}

/// Bytes loaded with the 576-byte header so the slot table, which usually
/// follows it, arrives in the same read.
const HEADER_READ_AHEAD: u64 = 4096;

/// A reader that batches metadata reads for one parse. In-memory sources read
/// directly; batching them would only add copies.
fn planned_reader(source: &IvtSource) -> PlannedReader<'_, IvtSource> {
    let mut planned = PlannedReader::new(source, source.as_memory_slice().is_none());
    if let Ok(len) = source.len() {
        let length = HEADER_READ_AHEAD.min(len) as usize;
        planned.prefetch(&[ByteRange::new(0, length)], 0);
    }
    planned
}

fn header_prefix(reader: &impl ReadAt) -> Result<Vec<u8>, IvtError> {
    let length = reader.len()?.min(576) as usize;
    reader.read_range(0, length)
}

/// The header with the slot table copied to its conventional position, so
/// slots are addressed the same way wherever the source stores the table.
/// Record offsets inside the copied slots still refer to the source.
fn slot_header(reader: &impl ReadAt, prefix: Vec<u8>) -> Result<Vec<u8>, IvtError> {
    let table = crate::header::slot_table_range(&prefix)
        .ok_or(IvtError::InvalidDirectory("metadata slot table"))?;
    let slots = reader.read_range(table.start as u64, table.len())?;
    let mut header = prefix;
    header.resize(HDR_MASTER_PTR + slots.len(), 0);
    header[HDR_MASTER_PTR..].copy_from_slice(&slots);
    header[12..16].copy_from_slice(&(HDR_MASTER_PTR as u32).to_le_bytes());
    Ok(header)
}

/// Load the directories of `slots` in two coalesced rounds: flat entries and
/// page indexes first, then the entry pages those indexes point to.
fn plan_directories(planned: &mut PlannedReader<'_, IvtSource>, header: &[u8], slots: &[usize]) {
    let Ok(file_len) = planned.len() else {
        return;
    };
    let directories: Vec<MetadataDirectory> = slots
        .iter()
        .filter_map(|&slot| MetadataDirectory::new(header, slot).ok())
        .collect();
    let indexes: Vec<ByteRange> = directories
        .iter()
        .filter_map(|directory| directory.index_range(file_len))
        .collect();
    planned.prefetch(&indexes, METADATA_MERGE_GAP);
    let pages: Vec<ByteRange> = directories
        .iter()
        .flat_map(|directory| directory.page_ranges(&*planned))
        .collect();
    planned.prefetch(&pages, METADATA_MERGE_GAP);
}

/// Indexed master entries retain holes: language references are entry ordinals.
fn master_record(data: &[u8], index: usize) -> Option<&[u8]> {
    let slot = crate::header::slot_offset(data, HDR_MASTER_PTR)?;
    crate::metadata_directory::record(data, slot, index)
}

/// Language matrix rows: language ID, FACET index, notes index, keywords index.
fn summary_language_record(data: &[u8], language: u32, column: usize) -> Option<&[u8]> {
    if let Some(raw) = master_record(data, 7) {
        let decoded = crate::decode::decompress_component(raw).ok()?;
        if decoded.get(..2) != Some(&[1, 2]) || decoded.len() < 6 || u16(&decoded, 4) != 32 {
            return None;
        }
        for row in decoded[6..].as_chunks::<32>().0 {
            if u32(row, 0) == language {
                let index = u32(row, column) as usize;
                // Zero is the default FACET record, but means absent for notes/keywords.
                return if column != 4 && index == 0 {
                    None
                } else {
                    master_record(data, index)
                };
            }
        }
        return None;
    }
    if language == 1 {
        master_record(
            data,
            match column {
                4 => 0,
                8 => 3,
                12 => 4,
                _ => return None,
            },
        )
    } else {
        None
    }
}

fn parse_facet_summary(data: &[u8]) -> HashMap<&'static str, Option<String>> {
    let mut out = HashMap::new();
    for (language, keys) in [
        (1, ["title_en", "author_en", "category_en"]),
        (2, ["title_fr", "author_fr", "category_fr"]),
    ] {
        let fields = summary_language_record(data, language, 4).and_then(|raw| {
            let decoded = crate::decode::decompress_component(raw).ok()?;
            if decoded.get(4..9) != Some(b"FACET") {
                return None;
            }
            let layout = match u16(&decoded, 2) {
                0x304 | 0x3cc => [(11, 255), (266, 255), (521, 255)],
                0xc3 => [(11, 60), (71, 64), (135, 64)],
                _ => return None,
            };
            let mut fields = Vec::with_capacity(layout.len());
            for (offset, length) in layout {
                let raw = decoded.get(offset..offset + length)?;
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                let text = latin1(&raw[..end]).trim().to_string();
                fields.push((!text.is_empty()).then_some(text));
            }
            Some(fields)
        });
        for (i, key) in keys.into_iter().enumerate() {
            out.insert(key, fields.as_ref().and_then(|fields| fields[i].clone()));
        }
    }
    out
}

fn summary_text(data: &[u8], language: u32, column: usize) -> Option<String> {
    let decoded =
        crate::decode::decompress_component(summary_language_record(data, language, column)?)
            .ok()?;
    if decoded.get(..2) != Some(&[1, 1]) {
        return None;
    }
    let raw = decoded.get(4..)?;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    normalize_notes_text(&latin1(&raw[..end]))
}

fn identity_from_blob(text: &str) -> (Option<String>, Option<String>) {
    let text = text.trim_start();
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = normalized.splitn(2, '\n');
    let pid = lines
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let title = lines
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref p) = pid {
        let first = p.split_whitespace().next().unwrap_or("");
        if !PID_FIRST.is_match(first) {
            return (None, Some(text.trim().to_string()));
        }
    }
    (pid, title)
}

fn parse_identity_notes(data: &[u8]) -> (Option<String>, Option<String>, Option<String>) {
    let en = summary_text(data, 1, 8);
    let fr = summary_text(data, 2, 8);
    let product_id = en.as_deref().and_then(|text| {
        PRODUCT_ID_HEAD
            .captures(text)
            .map(|m| m[1].trim().to_string())
            .or_else(|| {
                let (pid, _) = identity_from_blob(text);
                pid.filter(|p| PID_FULL.is_match(p))
            })
    });
    (en, fr, product_id)
}

fn keyword_text(data: &[u8], language: u32) -> Option<String> {
    let decoded =
        crate::decode::decompress_component(summary_language_record(data, language, 12)?).ok()?;
    if decoded.get(..2) != Some(&[1, 1]) {
        return None;
    }
    // Brwpro.exe 0x140231510 / 0x140232d60: a byte vector containing an
    // i16 keyword count, then u8 byte length + text + NUL for each keyword.
    // The count and lengths are framing, not NUL-separated keyword text.
    let body = decoded.get(4..)?;
    let count = i16::from_le_bytes(body.get(..2)?.try_into().ok()?);
    let mut keywords = Vec::new();
    let mut pos = 2usize;
    for _ in 0..usize::try_from(count).ok()? {
        let length = *body.get(pos)? as usize;
        pos += 1;
        let word = body.get(pos..pos + length)?;
        if word.contains(&0) || body.get(pos + length) != Some(&0) {
            return None;
        }
        keywords.push(latin1(word));
        pos += length + 1;
    }
    // The native validator tolerates trailing bytes after the counted entries.
    // They cannot introduce additional keywords.
    let text = keywords
        .iter()
        .map(|word| word.trim())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    (!text.is_empty()).then_some(text)
}

fn parse_keywords(data: &[u8]) -> LocalizedText {
    LocalizedText {
        en: keyword_text(data, 1),
        fr: keyword_text(data, 2),
    }
}

/// Normalize identity notes toward Beyond HTML (CRLF→LF, trim line tails/indents).
fn normalize_notes_text(text: &str) -> Option<String> {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<String> = unified
        .lines()
        .map(|line| {
            // Beyond File Summary HTML collapses leading indentation on note lines.
            line.trim_end().trim_start().to_string()
        })
        .collect();
    let text = lines.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Whether the table supports missing values, or `None` without usable settings.
///
/// Mode 0 is Beyond's "Missing Values Not Enabled". Modes 1 and 3 enable them.
fn missing_values_enabled(data: &[u8]) -> Option<bool> {
    match u16(&table_settings(data)?, 6) {
        0 => Some(false),
        1 | 3 => Some(true),
        _ => None,
    }
}

/// Decoded table settings: a 4-byte component header and 32 payload bytes.
fn table_settings(data: &[u8]) -> Option<Vec<u8>> {
    let decoded = crate::decode::decompress_component(master_record(data, 2)?).ok()?;
    (decoded.get(..4) == Some(&[1, 1, 32, 0])).then_some(decoded)
}

fn parse_time_series(data: &[u8]) -> Option<TimeSeriesInfo> {
    let decoded = table_settings(data)?;
    let rate = u16(&decoded, 10);
    let frequency = match rate {
        1 => Some(Frequency::Annual),
        2 => Some(Frequency::SemiAnnual),
        4 => Some(Frequency::Quarterly),
        12 => Some(Frequency::Monthly),
        _ => None,
    };
    let date = |offset| {
        let serial = u32(&decoded, offset);
        (rate != 0 && serial != 0).then(|| crate::members::iso_date(serial as i64 - 719_469))
    };
    Some(TimeSeriesInfo {
        frequency,
        start: date(12),
        end: date(16),
    })
}

fn dimension_type_for(d: &DimDesc) -> DimensionType {
    if d.type_code == 6 {
        return DimensionType::TimeSeries;
    }
    if d.double01 || d.type_code == 0x12 {
        return DimensionType::Geographic;
    }
    DimensionType::Normal
}

/// Beyond's table lock, or `None` without a usable table settings record.
///
/// Brwpro.exe 0x1402328bc reads the table flags word at payload +0x18. Bit 0
/// is the lock; bits 1..=3 are other flags, and the rest are reserved. The
/// missing-value mode is a separate word at payload +2. See
/// docs/investigations/read-only-flag.md.
fn read_only_flag(data: &[u8]) -> Option<bool> {
    const TABLE_FLAGS: usize = 4 + 0x18;
    const LOCKED: u16 = 1;
    Some(u16(&table_settings(data)?, TABLE_FLAGS) & LOCKED != 0)
}

fn parse_table_identity(data: &[u8]) -> HashMap<&'static str, Option<String>> {
    let mut info = parse_facet_summary(data);
    // Use native language references, never unrelated header bytes or word counts.
    let en = summary_text(data, 1, 8);
    let fr = summary_text(data, 2, 8);
    let grab = |text: Option<&str>, pattern: &Regex| {
        text.and_then(|s| pattern.captures(s))
            .map(|m| m[1].trim().to_string())
    };
    info.insert(
        "product_id",
        grab(en.as_deref(), &PRODUCT_ID_HEAD).or_else(|| grab(fr.as_deref(), &PRODUCT_ID_HEAD)),
    );
    info.insert("universe", grab(en.as_deref(), &UNIVERSE_HEAD));
    for (key, text, pattern) in [
        ("title_en", en.as_deref(), &*TITLE_EN_HEAD),
        ("title_fr", fr.as_deref(), &*TITLE_FR_HEAD),
    ] {
        if info.get(key).is_none_or(|v| v.is_none()) {
            info.insert(key, grab(text, pattern));
        }
    }
    info
}

fn dimension_record(data: &[u8], slot_index: usize, entry_index: usize) -> Option<&[u8]> {
    let base = HDR_DIM_SLOT0.checked_add(DIM_SLOT_STRIDE.checked_mul(slot_index)?)?;
    let base = crate::header::slot_offset(data, base)?;
    crate::metadata_directory::record(data, base, entry_index)
}

fn dimension_summary_rows(data: &[u8], slot_index: usize) -> Option<Vec<u8>> {
    let summary = |index| {
        let decoded =
            crate::decode::decompress_component(dimension_record(data, slot_index, index)?).ok()?;
        (decoded.get(..2) == Some(&[1, 2])
            && decoded.len() >= 6
            && u16(&decoded, 4) == 86
            && (1..=32).contains(&u16(&decoded, 2))
            && decoded.len() == 6 + 86 * u16(&decoded, 2) as usize)
            .then_some(decoded)
    };
    if let Some(rows) = summary(3) {
        return Some(rows);
    }
    if data.first() != Some(&2) {
        return None;
    }
    let slot = HDR_DIM_SLOT0.checked_add(DIM_SLOT_STRIDE.checked_mul(slot_index)?)?;
    let slot = crate::header::slot_offset(data, slot)?;
    let directory = crate::metadata_directory::MetadataDirectory::new(data, slot).ok()?;
    let mut matches = (0..directory.count).filter_map(summary);
    let rows = matches.next()?;
    matches.next().is_none().then_some(rows)
}

fn dim_title(
    data: &[u8],
    slot_index: usize,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let Some(decoded) = dimension_summary_rows(data, slot_index) else {
        return (None, None, None, None);
    };
    let field = |raw: &[u8]| {
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        Some(latin1(&raw[..end]).trim().to_string())
    };
    let row = &decoded[6..92];
    let (name_en, description_en) = (field(&row[..18]), field(&row[34..]));
    let (name_fr, description_fr) = if u16(&decoded, 2) >= 2 {
        let row = &decoded[92..178];
        (field(&row[..18]), field(&row[34..]))
    } else {
        (None, None)
    };
    (name_en, name_fr, description_en, description_fr)
}

/// Resolve full dimension titles from a notes `Variable List` line.
///
/// Axis names are stored truncated (15 characters in StatCan tables). The
/// table notes list each full title followed by its member-count token, as in
/// `Age (in single years), average age and median age (128), Gender (3a)`.
/// Titles themselves may contain `", "`, so an item is the shortest text that
/// starts at an item boundary with the stored short name and ends with a count
/// token. Ambiguous or absent matches yield `None`; callers keep the short name.
fn variable_list_titles(list: &str, keys: &[Option<&str>]) -> Vec<Option<String>> {
    let list = list.trim();
    let starts: Vec<usize> = std::iter::once(0)
        .chain(list.match_indices(", ").map(|(at, sep)| at + sep.len()))
        .collect();
    let ends: Vec<usize> = COUNT_TOKEN
        .find_iter(list)
        .map(|m| m.end())
        .filter(|&end| end == list.len() || list[end..].starts_with(", "))
        .collect();
    let mut titles: Vec<Option<String>> = keys
        .iter()
        .map(|key| {
            let key = key.map(str::trim).filter(|key| !key.is_empty())?;
            let mut found = starts.iter().filter_map(|&start| {
                list[start..].starts_with(key).then(|| {
                    let end = ends.iter().find(|&&end| end >= start + key.len())?;
                    Some(list[start..*end].trim().to_string())
                })?
            });
            let title = found.next()?;
            found.next().is_none().then_some(title)
        })
        .collect();
    // Two axes resolving to one item cannot both be right.
    let duplicate: Vec<bool> = titles
        .iter()
        .map(|title| {
            title
                .as_ref()
                .is_some_and(|title| titles.iter().flatten().filter(|t| *t == title).count() > 1)
        })
        .collect();
    for (title, duplicate) in titles.iter_mut().zip(duplicate) {
        if duplicate {
            *title = None;
        }
    }
    titles
}

/// Full English and French dimension titles from the table notes, per axis.
pub(crate) fn full_dimension_titles(data: &[u8], dims: &[DimDesc]) -> Vec<[Option<String>; 2]> {
    let mut out = vec![[None, None]; dims.len()];
    let names: Vec<_> = (0..dims.len()).map(|axis| dim_title(data, axis)).collect();
    for (lang, (pattern, language)) in [(&*VARIABLE_LIST_EN, 1), (&*VARIABLE_LIST_FR, 2)]
        .into_iter()
        .enumerate()
    {
        let Some(notes) = summary_text(data, language, 8) else {
            continue;
        };
        let Some(list) = pattern.captures(&notes).map(|m| m[1].to_string()) else {
            continue;
        };
        let keys: Vec<Option<&str>> = names
            .iter()
            .zip(dims)
            .map(|((en, fr, _, _), dim)| {
                if lang == 0 {
                    en.as_deref()
                        .filter(|name| !name.is_empty())
                        .or(Some(&dim.name))
                } else {
                    fr.as_deref().filter(|name| !name.is_empty())
                }
            })
            .collect();
        for (axis, title) in variable_list_titles(&list, &keys).into_iter().enumerate() {
            out[axis][lang] = title;
        }
    }
    out
}

/// The native summary rows supply the localized dimension titles and display
/// field references. Field indices refer to the original member definitions.
pub(crate) fn member_display(
    data: &[u8],
    axis: usize,
    positions: &[usize],
) -> ([Option<String>; 2], [Option<usize>; 2]) {
    let (en, fr, _, _) = dim_title(data, axis);
    let references = dimension_summary_rows(data, axis).map_or([None, None], |rows| {
        std::array::from_fn(|lang| {
            let start = 6 + 86 * lang;
            let row = rows.get(start..start + 86)?;
            positions.get(u16(row, 18) as usize).copied()
        })
    });
    (
        [
            en.filter(|name| !name.is_empty()),
            fr.filter(|name| !name.is_empty()),
        ],
        references,
    )
}

fn dim_dir_labels(
    data: &[u8],
    dim: &DimDesc,
    slot_index: usize,
    _geography: bool,
) -> (Option<Vec<String>>, Option<Vec<String>>) {
    let Some(rows) = dimension_summary_rows(data, slot_index) else {
        return (None, None);
    };
    // Summary row +18 identifies its display member field. Do not choose a
    // field by English/French-looking labels or by the longest text array.
    // Time axes have native Date32 records rather than description strings.
    if dim.type_code == 6 {
        return (None, None);
    }
    let Ok(fields) = crate::members::read_members(data, slot_index, dim.count as usize) else {
        return (None, None);
    };
    let labels = |row: &[u8]| {
        let index = u16(row, 18) as usize;
        fields.get(index).map(|(_, values)| {
            values
                .iter()
                .map(|value| value.clone().unwrap_or_default())
                .collect()
        })
    };
    let en = labels(&rows[6..92]);
    let fr = if u16(&rows, 2) >= 2 {
        labels(&rows[92..178])
    } else {
        None
    };
    (en, fr)
}

fn dim_slot_notes(data: &[u8], slot_index: usize) -> (Option<String>, Option<String>) {
    let Some(decoded) = dimension_summary_rows(data, slot_index) else {
        return (None, None);
    };
    let note = |row: &[u8]| {
        let index = u16(row, 22) as usize;
        if index == 0 {
            return None;
        }
        let raw = dimension_record(data, slot_index, index)?;
        let decoded = crate::decode::decompress_component(raw).ok()?;
        if decoded.get(..2) != Some(&[1, 1]) {
            return None;
        }
        let raw = &decoded[4..];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        normalize_notes_text(&latin1(&raw[..end]))
    };
    let en = note(&decoded[6..92]);
    let fr = if u16(&decoded, 2) >= 2 {
        note(&decoded[92..178])
    } else {
        None
    };
    (en, fr)
}

struct InlineGeo {
    geo_name: Option<String>,
    geo_uid: Option<String>,
    dqf_code: Option<String>,
    tnr_short_form: Option<String>,
}

fn parse_inline_geo(label: &str) -> InlineGeo {
    let mut out = InlineGeo {
        geo_name: None,
        geo_uid: None,
        dqf_code: None,
        tnr_short_form: None,
    };
    if let Some(m) = GEO_INLINE_RE.captures(label) {
        out.geo_name = Some(m.get(1).unwrap().as_str().trim_end().to_string());
        out.geo_uid = Some(m.get(2).unwrap().as_str().to_string());
        out.dqf_code = Some(m.get(4).unwrap().as_str().to_string());
        if let Some(g5) = m.get(5) {
            if let Some(tm) = TNR_RE.captures(g5.as_str()) {
                out.tnr_short_form = Some(tm.get(1).unwrap().as_str().replace(',', "."));
            }
        }
        return out;
    }
    if let Some(m2) = GEO_SIMPLE_RE.captures(label) {
        out.geo_name = Some(m2.get(1).unwrap().as_str().trim_end().to_string());
        out.geo_uid = Some(m2.get(2).unwrap().as_str().to_string());
    } else {
        out.geo_name = Some(label.trim().to_string());
    }
    out
}

fn geo_from_dir(data: &[u8], dim: &DimDesc, slot_index: usize) -> Geographies {
    let (en, fr) = dim_dir_labels(data, dim, slot_index, true);
    let n = dim.count as usize;
    let mut geo = Geographies {
        member_id: (1..=dim.count).collect(),
        ..Default::default()
    };
    if let Some(mut en) = en {
        if en.len() >= n {
            en.truncate(n);
            let parsed: Vec<_> = en.iter().map(|x| parse_inline_geo(x)).collect();
            geo.geo_label = Some(en);
            geo.geo_name = Some(parsed.iter().map(|p| p.geo_name.clone()).collect());
            geo.geo_uid = Some(parsed.iter().map(|p| p.geo_uid.clone()).collect());
            if parsed.iter().any(|p| p.dqf_code.is_some()) {
                geo.dqf_code = Some(parsed.iter().map(|p| p.dqf_code.clone()).collect());
            }
            if parsed.iter().any(|p| p.tnr_short_form.is_some()) {
                geo.tnr_short_form =
                    Some(parsed.iter().map(|p| p.tnr_short_form.clone()).collect());
            }
        }
    }
    if let Some(mut fr) = fr {
        if fr.len() >= n {
            fr.truncate(n);
            geo.geo_label_fr = Some(fr);
        }
    }
    if let Ok(fields) = crate::members::read_members(data, slot_index, n) {
        for name in ["DGUID_EN", "DGUID", "GEOUID", "GEO_UID", "DGUID_FR"] {
            if let Some((_, values)) = fields
                .iter()
                .find(|(field, _)| field.eq_ignore_ascii_case(name))
            {
                geo.geo_uid = Some(values.clone());
                break;
            }
        }
    }
    geo
}

fn footnotes(data: &[u8]) -> Vec<Footnote> {
    // The table annotation legend follows the missing-value legend in the
    // fixed header. Its index specifies display order and language columns.
    // Numbered footnotes embedded in table/dimension notes are separate data.
    let mut out = Vec::new();
    for row in legend_values(data, HDR_STATUS_LEGEND + DIM_SLOT_STRIDE, false) {
        let Some(symbol) = beyond_footnote_symbol(&row.symbol) else {
            continue;
        };
        out.push(Footnote {
            symbol,
            number: row.code.unwrap_or(0),
            description: row.description,
        });
    }
    out
}

fn symbol_chars_ok(symbol: &str) -> bool {
    !symbol.is_empty()
        && symbol.chars().all(|c| {
            let u = c as u32;
            // ASCII graphic + space (Beyond `- - -`) + Latin-1 § etc.
            (32..127).contains(&u) || (160..256).contains(&u)
        })
}

fn parse_status_legend_record(blob: &[u8]) -> Option<(String, String)> {
    if blob.len() < 4 || !matches!(blob[0], 2 | 0x82) || blob[1] != 1 {
        return None;
    }
    let decoded = crate::decode::decompress_component(blob).ok()?;
    let body = decoded.get(4..)?;
    // Reserved byte, symbol byte length, symbol (including NUL), then a
    // little-endian word length and description (including NUL).
    let n = *body.get(1)? as usize;
    if n < 1 {
        return None;
    }
    let symbol = body.get(2..2 + n)?;
    if symbol.last() != Some(&0) || body.len() < 4 + n {
        return None;
    }
    let text_len = u16(body, 2 + n) as usize;
    let text = body.get(4 + n..4 + n + text_len)?;
    let symbol = latin1(&symbol[..n - 1]);
    if !symbol_chars_ok(&symbol) {
        return None;
    }
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    Some((symbol, latin1(&text[..end]).trim().to_string()))
}

fn beyond_footnote_symbol(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.starts_with('(') && s.ends_with(')') {
        return Some(s.to_string());
    }
    Some(format!("({})", s))
}

fn status_legend_dir(data: &[u8], slot: usize) -> Vec<(u32, u16)> {
    let mut entries = Vec::new();
    let Ok(directory) = crate::metadata_directory::MetadataDirectory::new(data, slot) else {
        return entries;
    };
    for index in 0..directory.count {
        let Ok(raw) = directory.entry(data, index) else {
            break;
        };
        let off = u32(raw, 0);
        let s1 = u16(raw, 4);
        let s2 = u16(raw, 6);
        if off == 0 && s1 == 0 {
            entries.push((0, 0));
            continue;
        }
        let ok = s1 == s2 || s2 == 4 * s1.div_ceil(4) || s2 >= s1;
        if !ok || s1 == 0 || (off as usize) + (s1 as usize) > data.len() {
            break;
        }
        entries.push((off, s1));
    }
    entries
}

/// The File Summary "Missing Values" table.
///
/// Beyond leaves the table out when missing values are not enabled. Without
/// usable settings, only a legend stored in the file is reported.
fn missing_values(data: &[u8]) -> Vec<MissingValue> {
    match missing_values_enabled(data) {
        Some(true) => status_legend(data),
        Some(false) => Vec::new(),
        None => legend_values(data, HDR_STATUS_LEGEND, true),
    }
}

/// The legend that cell statuses refer to: status `n` is the entry with code
/// `n`. Unlike `missing_values`, it does not depend on the table settings,
/// because Beyond labels missing cells even when its File Summary has no table.
///
/// A file without a stored legend gets Beyond's built-in default entry, string
/// 5597 in Bres.ini. See docs/investigations/missing-values.md.
pub fn status_legend(data: &[u8]) -> Vec<MissingValue> {
    let stored = crate::header::slot_offset(data, HDR_STATUS_LEGEND)
        .is_some_and(|slot| u32(data, slot) != 0 && u32(data, slot + 8) != 0);
    if stored {
        return legend_values(data, HDR_STATUS_LEGEND, true);
    }
    vec![MissingValue {
        symbol: "-".into(),
        description: LocalizedText {
            en: Some("Default Missing Value".into()),
            fr: Some("Valeur manquante par défaut".into()),
        },
        code: Some(DEFAULT_STATUS_CODE),
        stored: false,
    }]
}

fn legend_values(data: &[u8], slot: usize, trim_short_period: bool) -> Vec<MissingValue> {
    let Some(slot) = crate::header::slot_offset(data, slot) else {
        return Vec::new();
    };
    let dir_ptr = u32(data, slot);
    let n_entries = u32(data, slot + 8);
    if dir_ptr == 0 || n_entries < 1 {
        return Vec::new();
    }
    let entries = status_legend_dir(data, slot);
    if entries.is_empty() {
        return Vec::new();
    }
    let (idx_off, idx_len) = entries[0];
    if idx_off == 0 || idx_len < 6 {
        return Vec::new();
    }
    let index = &data[idx_off as usize..idx_off as usize + idx_len as usize];
    if index[..2] != *b"\x04\x02" {
        return Vec::new();
    }
    let n_codes = u16(index, 2) as usize;
    let per_code = u16(index, 4) as usize;
    if n_codes < 1 || per_code < 1 {
        return Vec::new();
    }
    let need = 6 + n_codes * per_code * 4;
    if index.len() < need {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 6;
    for code in 1..=n_codes {
        let mut eidxs = Vec::new();
        for j in 0..per_code {
            eidxs.push(u32(index, pos + 4 * j) as usize);
        }
        pos += 4 * per_code;
        let mut labels: Vec<Option<String>> = Vec::new();
        let mut symbol = None;
        for ei in eidxs {
            if ei >= entries.len() {
                labels.push(None);
                continue;
            }
            let (off, length) = entries[ei];
            if off == 0 || length < 1 {
                labels.push(None);
                continue;
            }
            match parse_status_legend_record(&data[off as usize..off as usize + length as usize]) {
                Some((sym, text)) => {
                    if symbol.is_none() {
                        symbol = Some(sym);
                    }
                    labels.push(Some(text));
                }
                None => labels.push(None),
            }
        }
        if symbol.is_none() || !labels.iter().any(|l| l.is_some()) {
            continue;
        }
        let en = labels.first().cloned().flatten();
        let fr = if labels.len() > 1 {
            labels[1].clone()
        } else {
            None
        };
        // Beyond short EN legend labels omit a trailing period; longer prose keeps it.
        let en = en.map(|mut t| {
            if trim_short_period
                && t.ends_with('.')
                && !t.ends_with("...")
                && t.chars().count() < 40
            {
                t.pop();
            }
            t
        });
        out.push(MissingValue {
            symbol: symbol.unwrap(),
            description: LocalizedText { en, fr },
            code: Some(code as i64),
            stored: true,
        });
    }
    out
}

fn signature_hex(sig: &[u8; 4]) -> String {
    format!("{:02x}{:02x}{:02x}{:02x}", sig[0], sig[1], sig[2], sig[3])
}

pub fn build_dimensions(data: &[u8], desc: &Descriptor) -> Vec<Dimension> {
    let gd = desc.geo_dim;
    let mut dims = Vec::new();
    for (i, d) in desc.dims.iter().enumerate() {
        let is_geo = Some(i + 1) == gd;
        let (members_en, members_fr) = dim_dir_labels(data, d, i, is_geo);
        let items = d.count;
        let (short, title_name_fr, description_en, description_fr) = dim_title(data, i);
        let [full_en, full_fr] = desc.titles.get(i).cloned().unwrap_or_default();
        // A stored description that is only a prefix of the full title is the
        // same truncated text; the full title replaces it.
        let widen = |description: Option<String>, full: &Option<String>| match full {
            Some(full)
                if description
                    .as_deref()
                    .is_none_or(|text| full.starts_with(text.trim())) =>
            {
                Some(full.clone())
            }
            _ => description,
        };
        // Prefer dim-title code (COOKIE TYPE) over descriptor name when present.
        let name_en = full_en.clone().unwrap_or_else(|| {
            short
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| d.name.clone())
        });
        let description_en = widen(description_en, &full_en).or_else(|| Some(name_en.clone()));
        let description_fr = widen(description_fr, &full_fr);
        let mut name_fr = full_fr.or(title_name_fr).or_else(|| description_fr.clone());
        if is_geo && name_en.eq_ignore_ascii_case("Geography") && name_fr.is_none() {
            name_fr = Some("Géographie".into());
        }
        let (notes_en, notes_fr) = dim_slot_notes(data, i);
        dims.push(Dimension {
            name_en,
            name_fr,
            count: items,
            dimension_type: dimension_type_for(d),
            description_en,
            description_fr,
            members_en,
            members_fr,
            notes_en,
            notes_fr,
        });
    }
    dims
}

/// File Summary datapoints are the product of the declared axis item counts.
fn summary_datapoints(desc: &Descriptor) -> i64 {
    if desc.dims.is_empty() {
        return 0;
    }
    desc.dims
        .iter()
        .fold(1i64, |acc, d| acc.saturating_mul(d.count))
}

/// Oracle / bytes path: build metadata from a complete in-memory IVT.
pub fn build_metadata(
    data: impl Into<crate::io::SharedBytes>,
    desc: Option<Descriptor>,
    hdr: Option<HeaderLayout>,
) -> Result<IvtMetadata, IvtError> {
    let source = IvtSource::from_bytes(data);
    build_metadata_from_source(source, desc, hdr)
}

/// Path-based entry: open a file without reading it entirely for summary metadata.
pub fn open_metadata_path(path: &Path) -> Result<IvtMetadata, IvtError> {
    let source = IvtSource::open_file(path)?;
    build_metadata_from_source(source, None, None)
}

pub fn build_metadata_from_source(
    source: IvtSource,
    desc: Option<Descriptor>,
    hdr: Option<HeaderLayout>,
) -> Result<IvtMetadata, IvtError> {
    build_metadata_selective(source, desc, hdr)
}

fn build_metadata_memory(
    data: &[u8],
    source: IvtSource,
    desc: Option<Descriptor>,
    hdr: Option<HeaderLayout>,
) -> Result<IvtMetadata, IvtError> {
    let hdr = match hdr {
        Some(h) => h,
        None => read_header(data)?,
    };
    let desc = match desc {
        Some(d) => d,
        None => parse_descriptor(data)?,
    };
    let info = parse_table_identity(data);
    let (notes_en, notes_fr, notes_pid) = parse_identity_notes(data);
    let product_id = info.get("product_id").cloned().flatten().or(notes_pid);
    let keywords = parse_keywords(data);
    let number_of_datapoints = summary_datapoints(&desc);
    let (frequency, start_date, end_date) = parse_time_series(data)
        .map(TimeSeriesInfo::into_fields)
        .unwrap_or((None, None, None));
    Ok(IvtMetadata {
        product_id,
        title: LocalizedText {
            en: info.get("title_en").cloned().flatten(),
            fr: info.get("title_fr").cloned().flatten(),
        },
        universe: info.get("universe").cloned().flatten(),
        notes: LocalizedText {
            en: notes_en,
            fr: notes_fr,
        },
        version: hdr.version,
        signature: signature_hex(&hdr.signature),
        author: LocalizedText {
            en: info.get("author_en").cloned().flatten(),
            fr: info.get("author_fr").cloned().flatten(),
        },
        category: LocalizedText {
            en: info.get("category_en").cloned().flatten(),
            fr: info.get("category_fr").cloned().flatten(),
        },
        keywords,
        number_of_datapoints: Some(number_of_datapoints),
        frequency,
        start_date,
        end_date,
        read_only: read_only_flag(data),
        source,
        desc,
        metadata_image: None,
        dimensions: None,
        geographies: None,
        footnotes: None,
        missing_values: None,
    })
}

/// Name a header slot by its conventional position for error messages.
fn slot_name(slot: usize) -> String {
    match slot {
        HDR_MASTER_PTR => "master (axis matrix)".into(),
        HDR_STATUS_LEGEND => "status legend".into(),
        s if s == HDR_STATUS_LEGEND + DIM_SLOT_STRIDE => "footnote".into(),
        s if s >= HDR_DIM_SLOT0 && (s - HDR_DIM_SLOT0).is_multiple_of(DIM_SLOT_STRIDE) => {
            format!(
                "dimension {} member",
                (s - HDR_DIM_SLOT0) / DIM_SLOT_STRIDE + 1
            )
        }
        s => format!("header slot {s}"),
    }
}

/// Explain a failed directory read with the slot's declared geometry.
fn directory_context(error: IvtError, header: &[u8], slot: usize, file_len: usize) -> IvtError {
    let IvtError::InvalidDirectory(what) = error else {
        return error;
    };
    let (offset, count, paged) = (
        u32(header, slot),
        u32(header, slot + 8),
        u16(header, slot + 12) & 1 != 0,
    );
    let layout = if paged { "paged" } else { "flat" };
    IvtError::corrupt(
        format!(
            "the {} directory points outside the file: it declares {count} entries ({layout}) at byte {offset}, but the file is {file_len} bytes",
            slot_name(slot)
        ),
        format!("invalid directory: {what}; slot={slot} offset={offset} count={count} paged={paged} file_len={file_len}"),
    )
    .with(Context::offset(offset).and_file_len(file_len).and_slot(slot))
}

/// Materialize only metadata directories and their declared records. Relocating
/// their offsets keeps the bytes and path parsers identical without allocating
/// a buffer as large as the source file or touching the cube's value pages.
fn metadata_catalog(
    source: &IvtSource,
    master: bool,
    dimensions: bool,
    legends: &[usize],
    descriptor: bool,
) -> Result<Vec<u8>, IvtError> {
    let file_len = source.len()? as usize;
    // Reads are planned one pointer level at a time (header, directories,
    // records) and coalesced, so a path open costs a few large reads instead
    // of one round trip per record.
    let mut planned = planned_reader(source);
    let prefix = header_prefix(&planned)?;
    read_header_ex(&prefix, file_len)?;
    // Keep the catalog compact even if the source stores its slot table at EOF.
    let mut catalog = slot_header(&planned, prefix)?;
    let header = catalog.clone();
    let mut copied = HashMap::<(u32, u16), u32>::new();
    let mut slots = Vec::new();
    if master {
        slots.push((HDR_MASTER_PTR, u32(&header, HDR_MASTER_PTR + 8) as usize));
    }
    if dimensions {
        for slot in dim_slots(&header, 32) {
            slots.push((
                HDR_DIM_SLOT0 + slot.index * DIM_SLOT_STRIDE,
                slot.n_entries as usize,
            ));
        }
    }
    for &slot in legends {
        if slot + 14 <= header.len() {
            slots.push((slot, u32(&header, slot + 8) as usize));
        }
    }
    slots.retain(|&(slot, count)| u32(&header, slot) != 0 && count != 0);
    let slot_offsets: Vec<usize> = slots.iter().map(|&(slot, _)| slot).collect();
    plan_directories(&mut planned, &header, &slot_offsets);
    // Errors surface below in slot order, exactly as an unplanned read would.
    let directories: Vec<Result<Vec<u8>, IvtError>> = slot_offsets
        .iter()
        .map(|&slot| MetadataDirectory::new(&header, slot).and_then(|d| d.read(&planned)))
        .collect();
    let records: Vec<ByteRange> = directories
        .iter()
        .flatten()
        .flat_map(|directory| directory.as_chunks::<8>().0.iter())
        .map(|entry| (u64::from(u32(entry, 0)), usize::from(u16(entry, 4))))
        .filter(|&(off, length)| off != 0 && length != 0 && off + length as u64 <= file_len as u64)
        .map(|(off, length)| ByteRange::new(off, length))
        .collect();
    planned.prefetch(&records, METADATA_MERGE_GAP);
    for ((slot, _), directory) in slots.into_iter().zip(directories) {
        let mut directory =
            directory.map_err(|error| directory_context(error, &header, slot, file_len))?;
        for i in (0..directory.len().saturating_sub(7)).step_by(8) {
            let off = u32(&directory, i);
            let length = u16(&directory, i + 4);
            if off == 0 || length == 0 {
                continue;
            }
            if off as usize + length as usize > file_len {
                let end = off as u64 + u64::from(length);
                return Err(IvtError::corrupt(
                    format!(
                        "the file appears truncated: the {} record at entry {} needs at least {end} bytes but the file is {file_len} bytes (likely an incomplete copy)",
                        slot_name(slot),
                        i / 8,
                    ),
                    format!(
                        "IVT metadata record extends past EOF: slot={slot} ordinal={} offset={off} content_len={length} allocation_len={} expected_end={end} file_len={file_len}",
                        i / 8,
                        u16(&directory, i + 6),
                    ),
                )
                .with(
                    Context::offset(off)
                        .and_length(length)
                        .and_file_len(file_len)
                        .and_slot(slot)
                        .and_entry(i / 8),
                ));
            }
            let relocated = if let Some(&at) = copied.get(&(off, length)) {
                at
            } else {
                let at = u32::try_from(catalog.len())
                    .map_err(|_| IvtError::InvalidDirectory("metadata catalog size"))?;
                catalog.extend_from_slice(&planned.read_range(off as u64, length as usize)?);
                copied.insert((off, length), at);
                at
            };
            directory[i..i + 4].copy_from_slice(&relocated.to_le_bytes());
        }
        let at = u32::try_from(catalog.len())
            .map_err(|_| IvtError::InvalidDirectory("metadata catalog size"))?;
        catalog.extend_from_slice(&directory);
        // Old directory readers allow up to eight trailing blank entries.
        catalog.resize(catalog.len() + 64, 0);
        catalog[slot..slot + 4].copy_from_slice(&at.to_le_bytes());
        // The relocated catalog stores a flat directory, even when the source
        // uses a page-pointer table. Preserve unrelated native flag bits.
        let flags = u16(&header, slot + 12) & !1;
        catalog[slot + 12..slot + 14].copy_from_slice(&flags.to_le_bytes());
    }
    if descriptor {
        crate::descriptor::structured_descriptor(&catalog)?;
        catalog[HDR_DESCRIPTOR_PTR..HDR_DESCRIPTOR_PTR + 4].fill(0);
    }
    // Value-directory offsets do not apply to this relocated metadata image.
    catalog[crate::header::HDR_DIR_PTR..crate::header::HDR_DIR_PTR + 4].fill(0);
    Ok(catalog)
}

fn build_metadata_selective(
    source: IvtSource,
    desc: Option<Descriptor>,
    hdr: Option<HeaderLayout>,
) -> Result<IvtMetadata, IvtError> {
    let catalog = metadata_catalog(
        &source,
        true,
        true,
        &[HDR_STATUS_LEGEND, HDR_STATUS_LEGEND + 14],
        true,
    )?;
    // Header identity uses the actual file length even though the parser sees
    // only the selected metadata records.
    let hdr = match hdr {
        Some(hdr) => hdr,
        None => read_header_ex(&catalog, source.len()? as usize)?,
    };
    let mut metadata = build_metadata_memory(&catalog, source, desc, Some(hdr))?;
    metadata.metadata_image = Some(catalog);
    Ok(metadata)
}

fn footnotes_from_source(source: &IvtSource) -> Result<Vec<Footnote>, IvtError> {
    if let Some(data) = source.as_memory_slice() {
        return Ok(footnotes(data));
    }
    let catalog = metadata_catalog(source, false, false, &[HDR_STATUS_LEGEND + 14], false)?;
    Ok(footnotes(&catalog))
}

fn missing_values_from_source(source: &IvtSource) -> Result<Vec<MissingValue>, IvtError> {
    if let Some(data) = source.as_memory_slice() {
        return Ok(missing_values(data));
    }
    let catalog = metadata_catalog(source, true, false, &[HDR_STATUS_LEGEND], false)?;
    Ok(missing_values(&catalog))
}

fn build_dimensions_from_source(
    source: &IvtSource,
    desc: &Descriptor,
) -> Result<Vec<Dimension>, IvtError> {
    if let Some(data) = source.as_memory_slice() {
        return Ok(build_dimensions(data, desc));
    }
    let catalog = metadata_catalog(source, false, true, &[], false)?;
    Ok(build_dimensions(&catalog, desc))
}

fn geo_from_source(
    source: &IvtSource,
    dim: &DimDesc,
    slot_index: usize,
) -> Result<Geographies, IvtError> {
    if let Some(data) = source.as_memory_slice() {
        return Ok(geo_from_dir(data, dim, slot_index));
    }
    let catalog = metadata_catalog(source, false, true, &[], false)?;
    Ok(geo_from_dir(&catalog, dim, slot_index))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn master_fixture(records: &[(usize, Vec<u8>)]) -> Vec<u8> {
        let count = records.iter().map(|(i, _)| i + 1).max().unwrap_or(0);
        let mut data = vec![0; 1024 + count * 8];
        data[12..16].copy_from_slice(&544u32.to_le_bytes());
        data[16..18].copy_from_slice(&32u16.to_le_bytes());
        data[HDR_MASTER_PTR..HDR_MASTER_PTR + 4].copy_from_slice(&1024u32.to_le_bytes());
        data[HDR_MASTER_PTR + 8..HDR_MASTER_PTR + 12]
            .copy_from_slice(&(count as u32).to_le_bytes());
        for (index, record) in records {
            let at = 1024 + index * 8;
            let offset = data.len() as u32;
            data[at..at + 4].copy_from_slice(&offset.to_le_bytes());
            data[at + 4..at + 6].copy_from_slice(&(record.len() as u16).to_le_bytes());
            data.extend_from_slice(record);
        }
        data
    }

    fn text_record(text: &[u8]) -> Vec<u8> {
        let mut record = vec![1, 1];
        record.extend_from_slice(&(text.len() as u16).to_le_bytes());
        record.extend_from_slice(text);
        record
    }

    #[test]
    fn keywords_preserve_all_terms_and_follow_language_references() {
        let mut matrix = vec![1, 2, 2, 0, 32, 0];
        for (language, keywords) in [(2u32, 11u32), (1, 4)] {
            let mut row = [0; 32];
            row[..4].copy_from_slice(&language.to_le_bytes());
            row[12..16].copy_from_slice(&keywords.to_le_bytes());
            matrix.extend_from_slice(&row);
        }
        let data = master_fixture(&[
            (4, text_record(b"\x02\0\x0b population\0\x06census\0")),
            (7, matrix),
            (11, text_record(b"\x02\0\x0apopulation\0\x0brecensement\0")),
        ]);
        let keywords = parse_keywords(&data);
        assert_eq!(keywords.en.as_deref(), Some("population, census"));
        assert_eq!(keywords.fr.as_deref(), Some("population, recensement"));
    }

    #[test]
    fn keywords_absent_blank_or_malformed_are_none() {
        for record in [
            Vec::new(),
            text_record(b"\0\0"),
            text_record(b"\x01\0\x03 \t \0"),
            text_record(b"\xff\xff"),
            text_record(b"\x02\0\x01A\0"),
            text_record(b"\x01\0\x05short"),
            text_record(b"\x01\0\x03A\0B\0"),
            text_record(b"\x01\0\xffshort\0"),
            vec![1, 2, 0, 0, 0, 0],
            vec![1, 2, 2, 0, 12, 0, b'A'],
            vec![4, 1, 1, 0, 1, 0, 0, 0],
        ] {
            let keywords = parse_keywords(&master_fixture(&[(4, record)]));
            assert!(keywords.en.is_none());
            assert!(keywords.fr.is_none());
        }
    }

    #[test]
    fn keywords_decode_observed_counted_record_and_ignore_trailing_bytes() {
        // Decompressed keyword payload from 98-400-X2016112.IVT. The 01 00
        // count and 0f byte length must never become keyword text.
        for payload in [
            &b"\x01\0\x0f98-400-X2016112\0"[..],
            &b"\x01\0\x0f98-400-X2016112\0ignored"[..],
        ] {
            let keywords = parse_keywords(&master_fixture(&[(4, text_record(payload))]));
            assert_eq!(keywords.en.as_deref(), Some("98-400-X2016112"));
        }
    }

    #[test]
    fn keywords_use_unsigned_byte_lengths() {
        let mut payload = vec![1, 0, 255];
        payload.extend_from_slice(&[b'A'; 255]);
        payload.push(0);
        let keywords = parse_keywords(&master_fixture(&[(4, text_record(&payload))]));
        assert_eq!(keywords.en.as_deref(), Some("A".repeat(255).as_str()));
    }

    #[test]
    fn facet_blank_fields_are_none_and_truncated_fields_do_not_panic() {
        let mut facet = text_record(&vec![0; 0x304]);
        facet[4..11].copy_from_slice(b"FACET04");
        facet[11..16].copy_from_slice(b"Title");
        facet[266..269].copy_from_slice(b" \t ");
        let parsed = parse_facet_summary(&master_fixture(&[(0, facet)]));
        assert_eq!(parsed["title_en"].as_deref(), Some("Title"));
        assert!(parsed["author_en"].is_none());
        assert!(parsed["category_en"].is_none());
        let truncated = text_record(b"FACET04");
        let parsed = parse_facet_summary(&master_fixture(&[(0, truncated)]));
        assert!(parsed["author_en"].is_none());
    }

    #[test]
    fn native_language_ids_override_text_vocabulary() {
        let facet = |title: &[u8]| {
            let mut record = text_record(&vec![0; 0x304]);
            record[4..11].copy_from_slice(b"FACET04");
            record[11..11 + title.len()].copy_from_slice(title);
            record
        };
        let mut languages = vec![1, 2, 2, 0, 32, 0];
        for (language, index) in [(2u32, 9u32), (1, 0)] {
            let mut row = [0; 32];
            row[..4].copy_from_slice(&language.to_le_bytes());
            row[4..8].copy_from_slice(&index.to_le_bytes());
            languages.extend_from_slice(&row);
        }
        let data = master_fixture(&[
            (0, facet(b"les donnees de la population")),
            (7, languages),
            (9, facet(b"Plain English words")),
        ]);
        let info = parse_table_identity(&data);
        assert_eq!(
            info["title_en"].as_deref(),
            Some("les donnees de la population")
        );
        assert_eq!(info["title_fr"].as_deref(), Some("Plain English words"));
    }

    #[test]
    fn dimension_types_are_a_closed_set() {
        for (name, type_code, double01, expected) in [
            ("Region", 0x12, false, "geographic"),
            ("Region", 0, true, "geographic"),
            ("Items", 0, false, "normal"),
            ("TIME", 6, false, "time_series"),
            ("Time Period", 0, false, "normal"),
        ] {
            let dim = DimDesc {
                name: name.into(),
                count: 2,
                type_code,
                double01,
            };
            assert_eq!(dimension_type_for(&dim).as_str(), expected);
        }
    }

    #[test]
    fn variable_list_titles_extend_truncated_names() {
        let list =
            "Age (in single years), average age and median age (128), Census year (2), Gender (3a)";
        let titles = variable_list_titles(
            list,
            &[
                Some("Geography"),
                Some("Census year (2)"),
                Some("Age (in single"),
                Some("Gender (3a)"),
            ],
        );
        assert_eq!(
            titles,
            [
                None,
                Some("Census year (2)".into()),
                Some("Age (in single years), average age and median age (128)".into()),
                Some("Gender (3a)".into()),
            ]
        );
    }

    #[test]
    fn variable_list_titles_reject_unsafe_matches() {
        // An unlisted axis keeps its own name; a listed neighbour is not absorbed.
        assert_eq!(
            variable_list_titles("Population counts (6)", &[Some("Population cent")]),
            [None]
        );
        assert_eq!(
            variable_list_titles("A (2), B (3)", &[Some("A")]),
            [Some("A (2)".into())]
        );
        // Without a count token there is no reliable item end.
        assert_eq!(variable_list_titles("Age, Sex", &[Some("Age")]), [None]);
        // A short name at two item boundaries is ambiguous.
        assert_eq!(
            variable_list_titles("Income (5), Income groups (7)", &[Some("Income")]),
            [None]
        );
        // Two axes resolving to the same item cannot both be right.
        assert_eq!(
            variable_list_titles("Statistics (3)", &[Some("Statistics"), Some("Stat")]),
            [None, None]
        );
        // A name only matches at an item boundary.
        assert_eq!(
            variable_list_titles("Total age (2)", &[Some("age")]),
            [None]
        );
        assert_eq!(
            variable_list_titles("Age (2)", &[None, Some("  ")]),
            [None, None]
        );
    }
}

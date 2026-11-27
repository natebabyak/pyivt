//! Structured dimension fields, including chunked member arrays.
//!
//! Dimension-directory entry zero is a matrix of 34-byte field definitions.
//! Each definition supplies its storage type and the directory entry containing
//! its chunk index. Field names do not determine how values are decoded.

use crate::bytes::{latin1, u16, u32};
use crate::error::{corrupt_record, unsupported_record, Context, IvtError};
use crate::header::{DIM_SLOT_STRIDE, HDR_DIM_SLOT0};
use crate::metadata_directory::MetadataDirectory;

pub use crate::decode::decompress_component as decompress_record;
const MAX_MEMBER_MEMORY: usize = 256 * 1024 * 1024;

/// Native member-attribute storage types. Codes always remain strings, including
/// codes containing only digits; numeric attributes retain their storage type.
#[derive(Debug, Clone)]
pub enum MemberValues {
    Utf8(Vec<Option<String>>),
    Int64(Vec<Option<i64>>),
    Float64(Vec<Option<f64>>),
    Date32(Vec<Option<i32>>),
}

impl MemberValues {
    fn select(&mut self, slots: &[usize]) {
        macro_rules! select {
            ($values:expr) => {
                *$values = slots.iter().map(|&slot| $values[slot].clone()).collect()
            };
        }
        match self {
            Self::Utf8(v) => select!(v),
            Self::Int64(v) => select!(v),
            Self::Float64(v) => select!(v),
            Self::Date32(v) => select!(v),
        }
    }
    fn memory_bytes(&self) -> usize {
        match self {
            Self::Utf8(v) => v
                .iter()
                .fold(v.capacity().saturating_mul(24), |sum, value| {
                    sum.saturating_add(value.as_ref().map_or(0, String::len))
                }),
            Self::Int64(v) => v.capacity().saturating_mul(16),
            Self::Float64(v) => v.capacity().saturating_mul(16),
            Self::Date32(v) => v.capacity().saturating_mul(8),
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Utf8(v) => v.len(),
            Self::Int64(v) => v.len(),
            Self::Float64(v) => v.len(),
            Self::Date32(v) => v.len(),
        }
    }

    fn append(&mut self, other: Self) -> Result<(), IvtError> {
        match (self, other) {
            (Self::Utf8(a), Self::Utf8(b)) => a.extend(b),
            (Self::Int64(a), Self::Int64(b)) => a.extend(b),
            (Self::Float64(a), Self::Float64(b)) => a.extend(b),
            (Self::Date32(a), Self::Date32(b)) => a.extend(b),
            _ => {
                return Err(corrupt_record(
                    "member field changes storage type between chunks",
                ))
            }
        }
        Ok(())
    }

    fn truncate(&mut self, count: usize) {
        match self {
            Self::Utf8(v) => v.truncate(count),
            Self::Int64(v) => v.truncate(count),
            Self::Float64(v) => v.truncate(count),
            Self::Date32(v) => v.truncate(count),
        }
    }

    fn into_strings(self) -> Vec<Option<String>> {
        match self {
            Self::Utf8(v) => v,
            Self::Int64(v) => v.into_iter().map(|v| v.map(|x| x.to_string())).collect(),
            Self::Float64(v) => v.into_iter().map(|v| v.map(|x| x.to_string())).collect(),
            Self::Date32(v) => v
                .into_iter()
                .map(|v| v.map(|x| iso_date(x as i64)))
                .collect(),
        }
    }
}

struct Directory<'a> {
    data: &'a [u8],
    directory: MetadataDirectory,
    entries: usize,
    dimension: usize,
    slot: usize,
}

impl<'a> Directory<'a> {
    fn new(data: &'a [u8], dimension: usize) -> Result<Self, IvtError> {
        let slot = dimension
            .checked_mul(DIM_SLOT_STRIDE)
            .and_then(|n| HDR_DIM_SLOT0.checked_add(n))
            .ok_or_else(|| corrupt_record("dimension slot overflow"))?;
        let slot = crate::header::slot_offset(data, slot).ok_or_else(|| {
            corrupt_record(format!("missing directory for dimension {dimension}"))
                .with(Context::dimension(dimension))
        })?;
        let at = Context::dimension(dimension)
            .and_file_len(data.len())
            .and_slot(slot);
        let directory = MetadataDirectory::new(data, slot).map_err(|e| e.with(at))?;
        let entries = directory.count;
        if entries == 0 {
            return Err(
                corrupt_record(format!("invalid directory for dimension {dimension}")).with(at),
            );
        }
        directory
            .entry(data, entries - 1)
            .map_err(|e| e.with(at.and_entry(entries - 1)))?;
        Ok(Self {
            data,
            directory,
            entries,
            dimension,
            slot,
        })
    }

    fn block(&self, index: usize) -> Result<Option<&'a [u8]>, IvtError> {
        if index >= self.entries {
            return Err(corrupt_record(format!(
                "member directory index {index} exceeds {} entries",
                self.entries
            ))
            .with(self.at(index)));
        }
        let entry = self
            .directory
            .entry(self.data, index)
            .map_err(|e| e.with(self.at(index)))?;
        let offset = u32(entry, 0) as usize;
        let length = u16(entry, 4) as usize;
        if offset == 0 && length == 0 {
            return Ok(None);
        }
        let at = self.at(index).and_offset(offset).and_length(length);
        self.data
            .get(
                offset
                    ..offset
                        .checked_add(length)
                        .ok_or_else(|| corrupt_record("member block size overflow").with(at))?,
            )
            .map(Some)
            .ok_or_else(|| {
                corrupt_record(format!("member block {index} is outside the IVT")).with(at)
            })
    }

    fn at(&self, index: usize) -> Context {
        Context::dimension(self.dimension)
            .and_entry(index)
            .and_file_len(self.data.len())
            .and_slot(self.slot)
    }

    fn record(&self, index: usize) -> Result<Option<Vec<u8>>, IvtError> {
        self.block(index)?
            .map(|block| decompress_record(block).map_err(|e| e.with(self.at(index))))
            .transpose()
    }

    fn chunks(&self, index: usize) -> Result<Vec<usize>, IvtError> {
        let Some(record) = self.record(index)? else {
            return Ok(Vec::new());
        };
        if record[0] & 15 != 4 || record[1] != 1 {
            return Err(unsupported_record(format!(
                "member chunk index {index} is not an integer vector"
            ))
            .with(self.at(index)));
        }
        Ok(record[4..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| u32(v, 0) as usize)
            .collect())
    }
}

fn optional_text(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        None
    } else {
        Some(latin1(bytes))
    }
}

fn fixed_strings(record: &[u8]) -> Result<Vec<Option<String>>, IvtError> {
    if record[0] & 15 != 1 || record[1] != 2 {
        return Err(unsupported_record(
            "member code storage is not a byte matrix",
        ));
    }
    let stride = u16(record, 4) as usize;
    if stride == 0 {
        return Err(corrupt_record("zero-width member code"));
    }
    record[6..]
        .chunks_exact(stride)
        .map(|row| {
            // Brwpro.exe 0x140206468..0x140206614 treats row[0] as signed:
            // >0 is a live code length, 0 is an empty slot, <0 is a deleted tombstone.
            let signed_len = row[0] as i8;
            if signed_len <= 0 {
                return Ok(None);
            }
            let length = signed_len as usize;
            row.get(1..1 + length)
                .map(optional_text)
                .ok_or_else(|| corrupt_record("member code exceeds its row"))
        })
        .collect()
}

fn variable_strings(record: &[u8]) -> Result<Vec<Option<String>>, IvtError> {
    if record[0] & 15 != 1 || record[1] != 1 || record.len() < 6 {
        return Err(unsupported_record(
            "member text storage is not a byte vector",
        ));
    }
    let count = u16(record, 4) as usize;
    let mut cursor = 6;
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let length = *record
            .get(cursor)
            .ok_or_else(|| corrupt_record("truncated member text length"))?
            as usize;
        cursor += 1;
        let bytes = record
            .get(cursor..cursor + length)
            .ok_or_else(|| corrupt_record("truncated member text"))?;
        values.push(optional_text(bytes));
        cursor += length;
        if record.get(cursor) != Some(&0) {
            return Err(corrupt_record("missing member text terminator"));
        }
        cursor += 1;
    }
    Ok(values)
}

fn numeric_members(record: &[u8], signed: bool) -> Result<MemberValues, IvtError> {
    let width = (record[0] & 15) as usize;
    if record[1] != 1 {
        return Err(unsupported_record("member numeric storage is not a vector"));
    }
    if signed && width == 8 {
        return Ok(MemberValues::Float64(
            record[4..]
                .chunks_exact(width)
                .map(|v| Some(f64::from_le_bytes(v.try_into().unwrap())))
                .collect(),
        ));
    }
    let values = record[4..]
        .chunks_exact(width)
        .map(|scalar| {
            let value = match (signed, width) {
                (true, 1) => i64::from(scalar[0] as i8),
                (true, 2) => i64::from(i16::from_le_bytes(scalar.try_into().unwrap())),
                (true, 4) => i64::from(i32::from_le_bytes(scalar.try_into().unwrap())),
                (false, 1) => i64::from(scalar[0]),
                (false, 2) => i64::from(u16(scalar, 0)),
                (false, 4) => i64::from(u32(scalar, 0)),
                _ => return Err(unsupported_record("unsupported member numeric width")),
            };
            Ok(Some(value))
        })
        .collect::<Result<Vec<_>, IvtError>>()?;
    Ok(MemberValues::Int64(values))
}

fn reference_ordinals(record: &[u8]) -> Result<MemberValues, IvtError> {
    if record[0] & 15 != 4 || record[1] != 1 {
        return Err(unsupported_record(
            "member text references are not an integer vector",
        ));
    }
    Ok(MemberValues::Int64(
        record[4..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|scalar| match u32(scalar, 0) {
                0 => None,
                index => Some(i64::from(index)),
            })
            .collect(),
    ))
}

/// Legacy 0x0304 fields can store member ordinals or note references. Resolve
/// the whole field before choosing a type, since some ordinals may happen to
/// point at note records. None means to keep the original integer values.
fn referenced_strings(
    dir: &Directory<'_>,
    ordinals: &[Option<i64>],
) -> Result<Option<MemberValues>, IvtError> {
    let mut values = Vec::with_capacity(ordinals.len());
    let mut expanded_bytes = values.capacity().saturating_mul(24);
    for ordinal in ordinals {
        let Some(index) = ordinal.map(|index| index as usize) else {
            values.push(None);
            continue;
        };
        if index >= dir.entries {
            return Ok(None);
        }
        let Some(block) = dir.block(index)? else {
            values.push(None);
            continue;
        };
        if block.len() >= 2 && (block[0] & 15 != 1 || block[1] != 1) {
            return Ok(None);
        }
        let text = decompress_record(block)?;
        // Individual note records begin with the native text-format byte.
        let Some(bytes) = text.get(5..) else {
            return Ok(None);
        };
        let value = optional_text(bytes);
        expanded_bytes = expanded_bytes.saturating_add(value.as_ref().map_or(0, String::len));
        if expanded_bytes > MAX_MEMBER_MEMORY {
            return Err(IvtError::resource_limit(
                "referenced member text exceeds the 256 MiB memory safety limit",
                None,
                Some(MAX_MEMBER_MEMORY as u64),
            ));
        }
        values.push(value);
    }
    Ok(Some(MemberValues::Utf8(values)))
}

fn time_members(record: &[u8]) -> Result<MemberValues, IvtError> {
    if record[0] & 15 != 1 || record[1] != 2 || u16(record, 4) != 8 {
        return Err(unsupported_record(
            "time-series members are not eight-byte records",
        ));
    }
    let dates = record[6..]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|row| {
            // Brwpro.exe 0x140206630..0x140206646 treats serial as signed i32:
            // >0 is a live date, 0 is empty, <0 is a deleted tombstone.
            let serial = i32::from_le_bytes(row[0..4].try_into().unwrap());
            if serial <= 0 {
                return Ok(None);
            }
            // Beyond's Gregorian day number is ordinal day + 306.
            i32::try_from(serial as i64 - 719_469)
                .map(Some)
                .map_err(|_| corrupt_record("time member exceeds Arrow Date32 range"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MemberValues::Date32(dates))
}

/// Public member positions omit unallocated and deleted physical slots.
///
/// Brwpro.exe 0x140206320 builds each axis's live-slot map from field 0
/// (Code `0x0140` or Time `0x0180`) for every container version.
pub(crate) fn member_slots(
    data: &[u8],
    dimension: usize,
    count: usize,
) -> Result<Option<Vec<usize>>, IvtError> {
    let slot = dimension
        .checked_mul(DIM_SLOT_STRIDE)
        .and_then(|offset| HDR_DIM_SLOT0.checked_add(offset))
        .ok_or_else(|| corrupt_record("dimension slot overflow"))?;
    let Some(slot) = crate::header::slot_offset(data, slot) else {
        return Ok(None);
    };
    if data
        .get(slot..slot + DIM_SLOT_STRIDE)
        .is_some_and(|raw| raw.iter().all(|&byte| byte == 0))
    {
        return Ok(None);
    }
    let dir = Directory::new(data, dimension)?;
    let Some(definitions) = dir.record(0)? else {
        return Err(corrupt_record("missing member field definitions"));
    };
    if definitions.get(..2) != Some(&[1, 2]) || definitions.len() < 6 || u16(&definitions, 4) != 34
    {
        return Err(unsupported_record(
            "unsupported member field definition layout",
        ));
    }
    let Some(field) = definitions[6..].as_chunks::<34>().0.first() else {
        return Ok(None);
    };
    let kind = u16(field, 18);
    if kind != 0x0140 && kind != 0x0180 {
        return Ok(None);
    }
    let mut slots = Vec::new();
    let mut base = 0usize;
    let mut has_tombstone = false;
    for index in dir.chunks(u32(field, 26) as usize)? {
        if index == 0 {
            return Err(corrupt_record("missing member key chunk"));
        }
        let record = dir
            .record(index)?
            .ok_or_else(|| corrupt_record("missing member key chunk"))?;
        let chunk_len = if kind == 0x0180 {
            if record.len() >= 6 {
                has_tombstone |= record[6..]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .any(|row| i32::from_le_bytes(row[0..4].try_into().unwrap()) < 0);
            }
            let MemberValues::Date32(dates) = time_members(&record)? else {
                unreachable!()
            };
            slots.extend(
                dates
                    .iter()
                    .enumerate()
                    .filter_map(|(i, date)| date.map(|_| base + i)),
            );
            dates.len()
        } else {
            let stride = if record.len() >= 6 {
                u16(&record, 4) as usize
            } else {
                0
            };
            if stride > 0 {
                has_tombstone |= record[6..]
                    .chunks_exact(stride)
                    .any(|row| (row[0] as i8) < 0);
            }
            let values = fixed_strings(&record)?;
            slots.extend(
                values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, value)| value.as_ref().map(|_| base + i)),
            );
            values.len()
        };
        base = base
            .checked_add(chunk_len)
            .ok_or_else(|| corrupt_record("member slot overflow"))?;
        if slots.len() > MAX_MEMBER_MEMORY / std::mem::size_of::<usize>() {
            return Err(IvtError::resource_limit(
                "member slots exceed the 256 MiB memory safety limit",
                None,
                Some(MAX_MEMBER_MEMORY as u64),
            ));
        }
    }
    if slots.len() != count {
        // Dense code tables with exact row count and no tombstones (e.g. blank
        // code text on an unpadded member list) map 1-to-1 to slots 0..count.
        if kind == 0x0140 && base == count && !has_tombstone {
            return Ok(None);
        }
        let label = if kind == 0x0180 { "time" } else { "code" };
        return Err(corrupt_record(format!(
            "{label} member count {} differs from the axis matrix {count}",
            slots.len()
        ))
        .with(Context::dimension(dimension)));
    }
    Ok((slots.iter().copied().ne(0..count)).then_some(slots))
}

/// Gregorian civil date from days since 1970-01-01 (400-year cycle arithmetic).
pub(crate) fn iso_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub type MemberField = (String, Vec<Option<String>>);

/// Geographic UID attributes identify a role even with a Normal axis kind.
pub(crate) fn has_geo_uid_field(data: &[u8], dimension: usize) -> bool {
    let Ok(dir) = Directory::new(data, dimension) else {
        return false;
    };
    let Ok(Some(definitions)) = dir.record(0) else {
        return false;
    };
    if definitions.get(..2) != Some(&[1, 2]) || u16(&definitions, 4) != 34 {
        return false;
    }
    definitions[6..].as_chunks::<34>().0.iter().any(|field| {
        let length = field[0] as usize;
        length <= 17
            && ["DGUID", "DGUID_EN", "DGUID_FR", "GEOUID", "GEO_UID"]
                .iter()
                .any(|name| latin1(&field[1..1 + length]).eq_ignore_ascii_case(name))
    })
}

/// Read every declared field for an axis, in native member ordinal order.
///
/// Field names are the names recorded in the IVT, without label-based guessing.
/// Callers can qualify them with the dimension name to avoid name collisions.
/// Empty strings and absent member-note references become nulls. Numeric member
/// attributes are returned as text here; datapoint typing is handled separately.
pub fn read_members(
    data: &[u8],
    dimension: usize,
    count: usize,
) -> Result<Vec<MemberField>, IvtError> {
    Ok(read_typed_members(data, dimension, count)?
        .into_iter()
        .map(|(name, values)| (name, values.into_strings()))
        .collect())
}

/// Typed counterpart to [`read_members`], used for Arrow construction.
/// Time-series fields additionally expose their original serial and auxiliary
/// word, so conversion to an Arrow date does not discard the native record.
pub fn read_typed_members(
    data: &[u8],
    dimension: usize,
    count: usize,
) -> Result<Vec<(String, MemberValues)>, IvtError> {
    read_typed_members_with_positions(data, dimension, count).map(|(fields, _)| fields)
}

type TypedFields = Vec<(String, MemberValues)>;

/// Track the original field positions alongside the additional date attributes.
pub(crate) fn read_typed_members_with_positions(
    data: &[u8],
    dimension: usize,
    count: usize,
) -> Result<(TypedFields, Vec<usize>), IvtError> {
    let slots = member_slots(data, dimension, count)?;
    if slots.as_ref().is_some_and(|slots| slots.len() != count) {
        return Err(corrupt_record(
            "member slot count differs from the axis matrix",
        ));
    }
    let stored_count = slots
        .as_ref()
        .and_then(|s| s.last())
        .map_or(count, |s| s + 1);
    let slot = dimension
        .checked_mul(DIM_SLOT_STRIDE)
        .and_then(|offset| HDR_DIM_SLOT0.checked_add(offset))
        .ok_or_else(|| corrupt_record("dimension slot overflow"))?;
    let slot = crate::header::slot_offset(data, slot)
        .ok_or_else(|| corrupt_record("missing dimension slot"))?;
    if data
        .get(slot..slot + DIM_SLOT_STRIDE)
        .is_some_and(|slot| slot.iter().all(|&byte| byte == 0))
    {
        return Ok((Vec::new(), Vec::new()));
    }
    let dir = Directory::new(data, dimension)?;
    let definitions = dir
        .record(0)?
        .ok_or_else(|| corrupt_record("missing member field definitions"))?;
    if definitions[0] & 15 != 1 || definitions[1] != 2 || u16(&definitions, 4) != 34 {
        return Err(unsupported_record(
            "unsupported member field definition layout",
        ));
    }
    let field_count = definitions[6..].len() / 34;
    if stored_count
        .checked_mul(field_count)
        .and_then(|n| n.checked_mul(32))
        .is_none_or(|n| n > MAX_MEMBER_MEMORY)
    {
        return Err(IvtError::resource_limit(
            "member map estimate exceeds the 256 MiB memory safety limit",
            stored_count
                .checked_mul(field_count)
                .and_then(|n| n.checked_mul(32))
                .map(|n| n as u64),
            Some(MAX_MEMBER_MEMORY as u64),
        ));
    }
    let mut fields = Vec::new();
    let mut positions = Vec::with_capacity(field_count);
    let mut expanded_bytes = 0usize;
    for field in definitions[6..].as_chunks::<34>().0 {
        let name_len = field[0] as usize;
        if name_len > 17 {
            return Err(corrupt_record("member field name exceeds its definition"));
        }
        let name = latin1(&field[1..1 + name_len]);
        let kind = u16(field, 18);
        let entry = u32(field, 26) as usize;
        let mut values: Option<MemberValues> = None;
        let mut time_serials = Vec::new();
        let mut time_aux = Vec::new();
        for index in dir.chunks(entry)? {
            if values.as_ref().is_some_and(|v| v.len() >= stored_count) {
                break;
            }
            if index == 0 {
                return Err(corrupt_record(format!(
                    "missing chunk for member field {name}"
                )));
            }
            let record = dir.record(index)?.ok_or_else(|| {
                corrupt_record(format!("empty chunk for member field {name}")).with(dir.at(index))
            })?;
            let chunk = match kind {
                0x0140 => fixed_strings(&record).map(MemberValues::Utf8),
                0x0180 => time_members(&record),
                0x0001 => variable_strings(&record).map(MemberValues::Utf8),
                0x0304 => reference_ordinals(&record),
                0x0002 | 0x0302 => numeric_members(&record, kind == 0x0302),
                _ => Err(unsupported_record(format!(
                    "unsupported member field type 0x{kind:04x}"
                ))),
            }
            .map_err(|e| {
                e.reword(|e| format!("dimension {dimension}, field {name}: {e}"))
                    .with(dir.at(index))
            })?;
            if kind == 0x0180 {
                for row in record[6..].as_chunks::<8>().0 {
                    time_serials.push(Some(u32(row, 0) as i64));
                    time_aux.push(Some(u32(row, 4) as i64));
                }
            }
            if let Some(ref mut values) = values {
                values.append(chunk)?;
            } else {
                values = Some(chunk);
            }
            if values.as_ref().unwrap().memory_bytes() > MAX_MEMBER_MEMORY {
                return Err(IvtError::resource_limit(
                    "member field exceeds the 256 MiB memory safety limit",
                    None,
                    Some(MAX_MEMBER_MEMORY as u64),
                ));
            }
        }
        let mut values = match values {
            Some(v) => v,
            None => match kind {
                0x0140 | 0x0001 | 0x0304 => MemberValues::Utf8(vec![None; stored_count]),
                0x0180 => MemberValues::Date32(vec![None; stored_count]),
                0x0002 | 0x0302 => MemberValues::Int64(vec![None; stored_count]),
                _ => {
                    return Err(unsupported_record(format!(
                        "unsupported member field type 0x{kind:04x}"
                    )))
                }
            },
        };
        if values.len() < stored_count {
            return Err(corrupt_record(format!(
                "dimension {dimension}, field {name}: only {} of {count} members",
                values.len()
            ))
            .with(Context::dimension(dimension)));
        }
        if let Some(slots) = &slots {
            values.select(slots);
        } else {
            values.truncate(count);
        }
        if kind == 0x0304 {
            if let MemberValues::Int64(ordinals) = &values {
                if let Some(text) = referenced_strings(&dir, ordinals).map_err(|e| {
                    e.reword(|e| format!("dimension {dimension}, field {name}: {e}"))
                        .with(Context::dimension(dimension))
                })? {
                    values = text;
                }
            }
        }
        if name.eq_ignore_ascii_case("code") {
            values = MemberValues::Utf8(values.into_strings());
        }
        expanded_bytes = expanded_bytes
            .saturating_add(values.memory_bytes())
            .saturating_add(time_serials.capacity().saturating_mul(16))
            .saturating_add(time_aux.capacity().saturating_mul(16));
        if expanded_bytes > MAX_MEMBER_MEMORY {
            return Err(IvtError::resource_limit(
                "member maps exceed the 256 MiB memory safety limit",
                None,
                Some(MAX_MEMBER_MEMORY as u64),
            ));
        }
        if kind == 0x0180 {
            if let Some(slots) = &slots {
                time_serials = slots.iter().map(|&slot| time_serials[slot]).collect();
                time_aux = slots.iter().map(|&slot| time_aux[slot]).collect();
            } else {
                time_serials.resize(count, None);
                time_aux.resize(count, None);
            }
            fields.push((format!("{name}_serial"), MemberValues::Int64(time_serials)));
            fields.push((format!("{name}_aux"), MemberValues::Int64(time_aux)));
        }
        positions.push(fields.len());
        fields.push((name, values));
    }
    Ok((fields, positions))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_expansion_uses_word_msb_first_and_scalar_width() {
        let record = [0x82, 1, 3, 0, 0, 0xa0, 0x34, 0x12, 0x78, 0x56];
        assert_eq!(
            decompress_record(&record).unwrap(),
            [2, 1, 3, 0, 0x34, 0x12, 0, 0, 0x78, 0x56]
        );
        assert!(decompress_record(&record[..9]).is_err());
    }

    #[test]
    fn member_strings_keep_spaces_and_null_ordinals() {
        let record = [1, 1, 11, 0, 3, 0, 1, b'A', 0, 0, 0, 2, b' ', b'B', 0];
        assert_eq!(
            variable_strings(&record).unwrap(),
            vec![Some("A".into()), None, Some(" B".into())]
        );
    }

    #[test]
    fn time_serials_cover_leap_days_and_epoch() {
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(727_139 - 719_469), "1991-01-01");
        assert_eq!(iso_date(11_016), "2000-02-29");
        let mut record = vec![1, 2, 1, 0, 8, 0];
        record.extend_from_slice(&727_139u32.to_le_bytes());
        record.extend_from_slice(&0u32.to_le_bytes());
        let MemberValues::Date32(dates) = time_members(&record).unwrap() else {
            panic!()
        };
        assert_eq!(dates, [Some(7_670)]);
    }

    #[test]
    fn fixed_strings_and_time_members_treat_tombstones_as_empty_slots() {
        // 22-byte code rows: live "A", empty (len 0), deleted tombstone (len -2 / 0xfe), live "BC".
        let mut code_rec = vec![1, 2, 4, 0, 22, 0];
        let mut r0 = [0u8; 22];
        r0[0] = 1;
        r0[1] = b'A';
        let r1 = [0u8; 22];
        let mut r2 = [0u8; 22];
        r2[0] = 0xfe; // i8 == -2 (deleted slot)
        r2[1] = b'X';
        let mut r3 = [0u8; 22];
        r3[0] = 2;
        r3[1..3].copy_from_slice(b"BC");
        for row in [r0, r1, r2, r3] {
            code_rec.extend_from_slice(&row);
        }
        assert_eq!(
            fixed_strings(&code_rec).unwrap(),
            vec![Some("A".into()), None, None, Some("BC".into())]
        );

        // 8-byte time rows: live date, zero date, negative tombstone date, live date.
        let mut time_rec = vec![1, 2, 4, 0, 8, 0];
        for serial in [727_139i32, 0, -727_139, 727_504] {
            time_rec.extend_from_slice(&serial.to_le_bytes());
            time_rec.extend_from_slice(&0u32.to_le_bytes());
        }
        let MemberValues::Date32(dates) = time_members(&time_rec).unwrap() else {
            panic!()
        };
        assert_eq!(dates, vec![Some(7670), None, None, Some(8035)]);
    }

    #[test]
    fn numeric_attributes_do_not_pass_through_text() {
        let integer = [2, 1, 2, 0, 0xfe, 0xff, 42, 0];
        let MemberValues::Int64(values) = numeric_members(&integer, true).unwrap() else {
            panic!()
        };
        assert_eq!(values, [Some(-2), Some(42)]);
        let mut float = vec![8, 1, 1, 0];
        float.extend_from_slice(&1.25f64.to_le_bytes());
        let MemberValues::Float64(values) = numeric_members(&float, true).unwrap() else {
            panic!()
        };
        assert_eq!(values, [Some(1.25)]);
    }

    #[test]
    fn installed_fixture_members_are_complete_when_available() {
        let cases = [
            ("0d9e", 1159, 13),
            ("4076", 5468, 13),
            ("4891", 7203, 7),
            ("5678", 307, 13),
            ("625f", 14, 11),
            ("9992", 307, 6),
            ("cf698", 63404, 5),
            ("d614", 352, 7),
            ("e506", 174, 13),
            ("f203", 90, 7),
        ];
        for (prefix, geographies, measures) in cases {
            let Some(path) = crate::test_data::find(prefix) else {
                continue;
            };
            let data = std::fs::read(path).unwrap();
            for (axis, count) in [(0, geographies), (1, measures)] {
                let fields = read_members(&data, axis, count).unwrap();
                assert!(fields.len() >= 3);
                assert!(fields.iter().all(|(_, v)| v.len() == count));
                assert!(fields
                    .iter()
                    .find(|(k, _)| k == "Code")
                    .unwrap()
                    .1
                    .iter()
                    .all(Option::is_some));
                if axis == 0 && prefix != "cf698" {
                    let uids = &fields.iter().find(|(k, _)| k == "DGUID_EN").unwrap().1;
                    assert!(uids.iter().all(Option::is_some));
                    if prefix == "0d9e" {
                        assert_eq!(uids[0].as_deref(), Some("2021S0503932"));
                    }
                    if prefix == "625f" {
                        assert_eq!(uids[13].as_deref(), Some("2021A000262"));
                    }
                }
            }
        }
    }

    #[test]
    fn three_dimensional_fixture_keeps_the_singleton_axis() {
        let Some(path) = crate::test_data::find("941238") else {
            return;
        };
        let data = std::fs::read(path).unwrap();
        for (axis, count) in [(0, 1), (1, 718), (2, 2)] {
            let fields = read_typed_members(&data, axis, count).unwrap();
            assert!(fields.iter().all(|(_, v)| v.len() == count));
            if axis == 0 {
                let MemberValues::Utf8(uids) =
                    &fields.iter().find(|(k, _)| k == "DGUID_EN").unwrap().1
                else {
                    panic!()
                };
                assert_eq!(uids[0].as_deref(), Some("2021A000011124"));
            }
        }
    }

    #[test]
    #[ignore = "optional Beyond demo data; run explicitly with --ignored when installed"]
    fn demo_member_fields_and_dates_when_inputs_are_available() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        let cases: [(&str, &str, &[usize]); 4] = [
            ("3c69fe", "People.ivt", &[2, 12, 18, 39]),
            ("6268c7", "Sample.ivt", &[2, 12, 18, 39]),
            ("ba4e61", "Products.ivt", &[3, 6, 15, 39]),
            ("ed23e0", "Oecd.ivt", &[30, 19, 26]),
        ];
        for (prefix, filename, counts) in cases {
            let path = std::fs::read_dir(&root)
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
                .or_else(|| {
                    std::env::var_os("ProgramFiles")
                        .map(std::path::PathBuf::from)
                        .map(|p| {
                            p.join("Beyond 2020/Professional Browser/Data")
                                .join(filename)
                        })
                        .filter(|p| p.is_file())
                });
            let path = path
                .unwrap_or_else(|| panic!("missing explicitly requested demo fixture {filename}"));
            let data = std::fs::read(path).unwrap();
            for (axis, &count) in counts.iter().enumerate() {
                let fields = read_typed_members(&data, axis, count).unwrap();
                assert!(fields.iter().all(|(_, v)| v.len() == count));
                if axis == counts.len() - 1 {
                    let MemberValues::Date32(dates) =
                        &fields.iter().find(|(k, _)| k == "Timeseries").unwrap().1
                    else {
                        panic!()
                    };
                    assert!(dates.iter().all(Option::is_some));
                    assert_eq!(
                        iso_date(dates[0].unwrap() as i64),
                        if prefix == "6268c7" {
                            "1997-01-01"
                        } else if prefix == "ed23e0" {
                            "1980-01-01"
                        } else {
                            "1991-01-01"
                        }
                    );
                }
            }
        }
    }
}

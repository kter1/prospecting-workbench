//! Decode selected GeoParquet columns only. The release manifest fixes all
//! hosts and file lengths. The bounded index cache contains no business rows.
use super::{
    files::File,
    geography::Bounds,
    invalid,
    ranges::{Transfer, CHUNK},
    AppResult,
};
use bytes::Bytes;
use parquet::{
    column::reader::ColumnReaderImpl,
    data_type::{ByteArray, DataType},
    file::{
        metadata::{ColumnChunkMetaData, ParquetMetaDataReader, RowGroupMetaData},
        serialized_reader::SerializedPageReader,
        statistics::Statistics,
    },
};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

pub(super) struct Group {
    pub id: usize,
    pub bounds: Bounds,
    pub domestic: bool,
    pub count: usize,
    columns: HashMap<String, ColumnChunkMetaData>,
}

const SELECT: &[&str] = &[
    "id",
    "confidence",
    "websites.list.element",
    "addresses.list.element.locality",
    "addresses.list.element.region",
    "addresses.list.element.country",
    "names.primary",
    "sources.list.element.dataset",
    "sources.list.element.license",
    "operating_status",
    "taxonomy.primary",
    "taxonomy.hierarchy.list.element",
    "bbox.xmin",
    "bbox.ymin",
];
// Older releases may have no brand, contact details or source property
// selectors. Missing optional columns leave the original candidate intact.
const OPTIONAL_TEXT: &[&str] = &[
    "phones.list.element",
    "brand.wikidata",
    "brand.names.primary",
    "addresses.list.element.freeform",
    "addresses.list.element.postcode",
    "sources.list.element.property",
    "sources.list.element.provider",
];

impl Group {
    fn from(id: usize, rg: &RowGroupMetaData) -> AppResult<Option<Self>> {
        let mut columns = HashMap::new();
        for col in rg.columns() {
            let path = col.column_path().string();
            if SELECT.contains(&path.as_str())
                || (OPTIONAL_TEXT.contains(&path.as_str())
                    && col.column_type() == parquet::basic::Type::BYTE_ARRAY)
            {
                columns.insert(path, col.clone());
            }
        }
        if SELECT.iter().any(|k| !columns.contains_key(*k))
            || !(1..=100_000).contains(&rg.num_rows())
        {
            return Err(invalid("Unexpected Places schema or row count."));
        }
        let mut domestic = false;
        if let Some(Statistics::ByteArray(c)) =
            columns["addresses.list.element.country"].statistics()
        {
            if let (Some(min), Some(max)) = (c.min_opt(), c.max_opt()) {
                if min.data() > b"US".as_slice() || max.data() < b"US".as_slice() {
                    return Ok(None);
                }
                domestic = min.data() == b"US" && max.data() == b"US";
            }
        }
        let limits = |name: &str| {
            if let Some(Statistics::Double(s)) = columns[name].statistics() {
                if let (Some(min), Some(max)) = (s.min_opt(), s.max_opt()) {
                    return (*min, *max);
                }
            }
            (-180., 180.)
        };
        let (west, east) = limits("bbox.xmin");
        let (south, north) = limits("bbox.ymin");
        Ok(Some(Self {
            id,
            count: rg.num_rows() as usize,
            columns,
            domestic,
            bounds: Bounds([west, south, east, north]),
        }))
    }
    pub fn spans(&self) -> AppResult<Vec<Range<u64>>> {
        let mut spans: Vec<Range<u64>> = Vec::new();
        let mut columns = self.columns.values().collect::<Vec<_>>();
        columns.sort_by_key(|c| c.dictionary_page_offset().unwrap_or(c.data_page_offset()));
        for col in columns {
            if col
                .dictionary_page_offset()
                .unwrap_or(col.data_page_offset())
                < 0
                || !(1..=4 * 1024 * 1024).contains(&col.compressed_size())
                || !(1..=24 * 1024 * 1024).contains(&col.uncompressed_size())
                || !(1..=1_000_000).contains(&col.num_values())
            {
                return Err(invalid("Unexpected Places column size."));
            }
            let (a, n) = col.byte_range();
            if n > CHUNK {
                // Some large row groups have >512 KiB of IDs or names.
                spans.extend(
                    (a..a + n)
                        .step_by(CHUNK as usize)
                        .map(|p| p..(p + CHUNK).min(a + n)),
                );
            } else if let Some(last) = spans
                .last_mut()
                .filter(|r| a >= r.end && a - r.end <= 32 * 1024 && a + n - r.start <= CHUNK)
            {
                last.end = a + n;
            } else {
                spans.push(a..a + n);
            }
        }
        Ok(spans)
    }
}

type Index = Arc<Vec<Group>>;
static CACHE: LazyLock<Mutex<HashMap<u8, Index>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) async fn index(reader: &Transfer, file: &'static File) -> AppResult<Index> {
    if let Some(groups) = CACHE.lock().map_err(invalid)?.get(&file.id).cloned() {
        return Ok(groups);
    }
    let end = file.size - 8;
    let tail = reader
        .read(file, std::slice::from_ref(&(end..file.size)))
        .await?
        .pop()
        .ok_or_else(|| invalid("Missing footer."))?;
    if tail.len() != 8 || &tail[4..] != b"PAR1" {
        return Err(invalid("Invalid Places footer."));
    }
    let size = u32::from_le_bytes(tail[..4].try_into().map_err(invalid)?) as u64;
    if !(1..=8 * 1024 * 1024).contains(&size) || size >= end {
        return Err(invalid("Unexpected footer size."));
    }
    let spans = (end - size..end)
        .step_by(CHUNK as usize)
        .map(|a| a..(a + CHUNK).min(end))
        .collect::<Vec<_>>();
    let buf = reader.read(file, &spans).await?.concat();
    let groups = tokio::task::spawn_blocking(move || {
        let metadata = ParquetMetaDataReader::decode_metadata(&buf).map_err(invalid)?;
        if !(1..=2048).contains(&metadata.num_row_groups()) {
            return Err(invalid("Unexpected row group count."));
        }
        let mut groups = Vec::new();
        for (i, group) in metadata.row_groups().iter().enumerate() {
            if let Some(part) = Group::from(i, group)? {
                groups.push(part);
            }
        }
        Ok::<_, crate::error::AppError>(Arc::new(groups))
    })
    .await
    .map_err(invalid)??;
    CACHE
        .lock()
        .map_err(invalid)?
        .insert(file.id, groups.clone());
    Ok(groups)
}

pub(super) struct Data<'a> {
    pub group: &'a Group,
    pub spans: &'a [Range<u64>],
    pub bytes: &'a [Bytes],
}

impl Data<'_> {
    pub fn optional_text(&self, key: &str) -> AppResult<Column<ByteArray>> {
        if self.group.columns.contains_key(key) {
            self.column::<parquet::data_type::ByteArrayType>(key)
        } else {
            Ok(Column {
                values: Vec::new(),
                starts: vec![0; self.group.count + 1],
            })
        }
    }

    fn column_bytes(&self, col: &ColumnChunkMetaData) -> AppResult<Bytes> {
        let (start, len) = col.byte_range();
        let mut part = Vec::new();
        for (r, bytes) in self.spans.iter().zip(self.bytes) {
            let a = r.start.max(start);
            let b = r.end.min(start + len);
            if a >= b {
                continue;
            }
            let range = (a - r.start) as usize..(b - r.start) as usize;
            if b - a == len {
                return Ok(bytes.slice(range));
            }
            part.extend_from_slice(&bytes[range]);
        }
        if part.len() as u64 != len {
            return Err(invalid("Incomplete Places column."));
        }
        Ok(part.into())
    }

    pub fn column<T: DataType>(&self, key: &str) -> AppResult<Column<T::T>> {
        let col = &self.group.columns[key];
        if col.column_type() != T::get_physical_type() {
            return Err(invalid(format!("Unexpected Places data type for {key}.")));
        }
        let count = self.group.count;
        let bytes = self.column_bytes(col)?;
        // The local bytes start at the first page of this column.
        let offset = col.byte_range().0 as i64;
        let meta = col
            .clone()
            .into_builder()
            .set_data_page_offset(col.data_page_offset() - offset)
            .set_dictionary_page_offset(col.dictionary_page_offset().map(|_| 0))
            .build()
            .map_err(invalid)?;
        let pages =
            SerializedPageReader::new(Arc::new(bytes), &meta, count, None).map_err(invalid)?;
        let mut decoder = ColumnReaderImpl::<T>::new(col.column_descr_ptr(), Box::new(pages));
        let max_def = col.column_descr().max_def_level();
        let mut defs = Vec::new();
        let mut reps = Vec::new();
        let mut values = Vec::new();
        let (read, _, levels) = decoder
            .read_records(count, Some(&mut defs), Some(&mut reps), &mut values)
            .map_err(invalid)?;
        if read != count
            || (!defs.is_empty() && defs.len() != levels)
            || (!reps.is_empty() && reps.len() != levels)
        {
            return Err(invalid("Mismatched Places column levels."));
        }
        let mut starts = Vec::with_capacity(count + 1);
        let mut pos = 0;
        for i in 0..levels {
            if reps.is_empty() || reps[i] == 0 {
                starts.push(pos);
            }
            if defs.is_empty() || defs[i] == max_def {
                pos += 1;
            }
        }
        if pos != values.len() || starts.len() != count {
            return Err(invalid("Mismatched Places rows."));
        }
        starts.push(pos);
        Ok(Column { values, starts })
    }
}

pub(super) struct Column<T> {
    values: Vec<T>,
    starts: Vec<usize>,
}
impl<T> Column<T> {
    pub fn items(&self, i: usize) -> &[T] {
        &self.values[self.starts[i]..self.starts[i + 1]]
    }
}
impl Column<ByteArray> {
    pub fn text(&self, i: usize) -> &str {
        self.strings(i).next().unwrap_or("")
    }
    pub fn strings(&self, i: usize) -> impl Iterator<Item = &str> {
        self.items(i).iter().filter_map(|s| s.as_utf8().ok())
    }
}
impl Column<f64> {
    pub fn number(&self, i: usize) -> f64 {
        self.items(i).first().copied().unwrap_or(f64::NAN)
    }
}

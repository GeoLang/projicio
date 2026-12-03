// a read-only reader of SQLite database files, written from https://www.sqlite.org/fileformat2.html

mod create_table;

use create_table::{TableColumn, table_columns};

const HEADER_SIZE: usize = 100;
const TABLE_INTERIOR_PAGE: u8 = 5;
const TABLE_LEAF_PAGE: u8 = 13;
// fileformat2.html: page 1 is the root of sqlite_schema
const SCHEMA_ROOT_PAGE: u32 = 1;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

fn slice(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], String> {
    offset
        .checked_add(length)
        .and_then(|end| bytes.get(offset..end))
        .ok_or_else(|| {
            format!(
                "{length} bytes at offset {offset} run past the {} bytes available",
                bytes.len()
            )
        })
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let field = slice(bytes, offset, 2)?;
    Ok(u16::from_be_bytes([field[0], field[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let field = slice(bytes, offset, 4)?;
    Ok(u32::from_be_bytes([field[0], field[1], field[2], field[3]]))
}

fn varint(bytes: &[u8], offset: usize) -> Result<(u64, usize), String> {
    // fileformat2.html: the first eight bytes give seven bits each until one has its high bit clear, and a ninth byte gives all eight
    let byte_at = |index: usize| {
        bytes.get(offset + index).copied().ok_or_else(|| {
            format!(
                "varint at offset {offset} runs past the {} bytes available",
                bytes.len()
            )
        })
    };
    let mut value = 0u64;
    for index in 0..8 {
        let byte = byte_at(index)?;
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
    }
    Ok(((value << 8) | u64::from(byte_at(8)?), 9))
}

fn big_endian_signed(content: &[u8]) -> i64 {
    let sign_fill = if content.first().is_some_and(|byte| byte & 0x80 != 0) {
        -1
    } else {
        0
    };
    content
        .iter()
        .fold(sign_fill, |value, byte| (value << 8) | i64::from(*byte))
}

fn record_values(payload: &[u8]) -> Result<Vec<Value>, String> {
    // fileformat2.html record format: a header of serial types, then the body of their values in the same order
    let (header_size, mut header_offset) = varint(payload, 0)?;
    let header_size = usize::try_from(header_size)
        .ok()
        .filter(|&size| size <= payload.len())
        .ok_or_else(|| {
            format!(
                "record header of {header_size} bytes is longer than its {}-byte record",
                payload.len()
            )
        })?;
    let header = &payload[..header_size];
    let mut body_offset = header_size;
    let mut values = Vec::new();
    while header_offset < header_size {
        let (serial_type, length) = varint(header, header_offset)?;
        header_offset += length;
        let size = match serial_type {
            0 | 8 | 9 => 0,
            1..=4 => serial_type as usize,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => {
                return Err(format!(
                    "serial type {serial_type} is reserved for SQLite's internal use"
                ));
            }
            _ => usize::try_from((serial_type - 12) / 2)
                .map_err(|_| format!("serial type {serial_type} does not fit in memory"))?,
        };
        let content = slice(payload, body_offset, size)?;
        body_offset += size;
        values.push(match serial_type {
            0 => Value::Null,
            1..=6 => Value::Integer(big_endian_signed(content)),
            7 => {
                let mut bytes = [0; 8];
                bytes.copy_from_slice(content);
                Value::Real(f64::from_be_bytes(bytes))
            }
            8 => Value::Integer(0),
            9 => Value::Integer(1),
            even if even % 2 == 0 => Value::Blob(content.to_vec()),
            _ => Value::Text(
                String::from_utf8(content.to_vec())
                    .map_err(|error| format!("text value is not UTF-8: {error}"))?,
            ),
        });
    }
    Ok(values)
}

struct TablePage<'a> {
    page: &'a [u8],
    cell_pointers: &'a [u8],
    right_most_child: Option<u32>,
}

impl<'a> TablePage<'a> {
    fn cell_count(&self) -> usize {
        self.cell_pointers.len() / 2
    }

    fn cell(&self, index: usize) -> Result<&'a [u8], String> {
        // fileformat2.html: cell pointers are offsets from the start of the page
        let offset = usize::from(u16_at(self.cell_pointers, 2 * index)?);
        self.page
            .get(offset..)
            .ok_or_else(|| format!("cell offset {offset} is past the end of its page"))
    }

    fn left_child(&self, index: usize) -> Result<u32, String> {
        u32_at(self.cell(index)?, 0)
    }

    fn key(&self, index: usize) -> Result<i64, String> {
        let cell = self.cell(index)?;
        // fileformat2.html: an interior cell opens with its 4-byte left child page, a leaf cell with its payload size
        let key_offset = match self.right_most_child {
            Some(_) => 4,
            None => varint(cell, 0)?.1,
        };
        Ok(varint(cell, key_offset)?.0 as i64)
    }

    fn first_key_at_least(&self, rowid: i64) -> Result<usize, String> {
        // fileformat2.html: cells are in ascending key order
        let (mut low, mut high) = (0, self.cell_count());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.key(middle)? < rowid {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }
}

struct SchemaEntry {
    object_type: String,
    name: String,
    root_page: i64,
    sql: Option<String>,
}

pub(crate) struct Database<'a> {
    bytes: &'a [u8],
    page_size: usize,
    usable_size: usize,
    page_count: usize,
}

impl<'a> Database<'a> {
    pub(crate) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        // sqlite opens a zero-length file as a database with no tables
        if bytes.is_empty() {
            return Ok(Database {
                bytes,
                page_size: 0,
                usable_size: 0,
                page_count: 0,
            });
        }
        if bytes.len() < HEADER_SIZE || !bytes.starts_with(b"SQLite format 3\0") {
            return Err("file is not a database".into());
        }
        let page_size = match u16_at(bytes, 16)? {
            1 => 65536,
            size if size.is_power_of_two() && (512..=32768).contains(&size) => usize::from(size),
            size => {
                return Err(format!(
                    "page size {size} is neither a power of two from 512 to 32768 nor 1 for 65536"
                ));
            }
        };
        let (write_version, read_version) = (bytes[18], bytes[19]);
        if read_version > 2 {
            return Err(format!(
                "file format read version {read_version} is newer than 2"
            ));
        }
        // fileformat2.html: in WAL mode committed pages can sit in the -wal file, which these bytes do not include
        if write_version == 2 || read_version == 2 {
            return Err("the database is in WAL mode, and its -wal file is not read".into());
        }
        let usable_size = page_size - usize::from(bytes[20]);
        if usable_size < 480 {
            return Err(format!(
                "usable page size {usable_size} is less than 480 bytes"
            ));
        }
        if bytes[21..24] != [64, 32, 32] {
            return Err("payload fractions are not 64, 32 and 32".into());
        }
        match u32_at(bytes, 56)? {
            1 => {}
            2 | 3 => return Err("text is UTF-16, and only UTF-8 text is read".into()),
            encoding => return Err(format!("text encoding {encoding} is not 1, 2 or 3")),
        }
        if bytes.len() < page_size {
            return Err(format!(
                "file is {} bytes, shorter than its first {page_size}-byte page",
                bytes.len()
            ));
        }
        Ok(Database {
            bytes,
            page_size,
            usable_size,
            page_count: bytes.len() / page_size,
        })
    }

    fn page(&self, number: u32) -> Result<&'a [u8], String> {
        let index = (number as usize)
            .checked_sub(1)
            .filter(|&index| index < self.page_count)
            .ok_or_else(|| {
                format!(
                    "page {number} is not among the file's {} pages",
                    self.page_count
                )
            })?;
        let start = index * self.page_size;
        // fileformat2.html: the reserved bytes at the end of each page hold no b-tree content
        Ok(&self.bytes[start..start + self.usable_size])
    }

    fn table_page(&self, number: u32) -> Result<TablePage<'a>, String> {
        let page = self.page(number)?;
        // fileformat2.html: page 1 opens with the 100-byte database header
        let header = if number == 1 { HEADER_SIZE } else { 0 };
        let cell_count = usize::from(u16_at(page, header + 3)?);
        let (right_most_child, cell_pointers_start) = match page[header] {
            TABLE_INTERIOR_PAGE => (Some(u32_at(page, header + 8)?), header + 12),
            TABLE_LEAF_PAGE => (None, header + 8),
            other => {
                return Err(format!(
                    "page {number} has b-tree page type {other} where a table b-tree page belongs"
                ));
            }
        };
        Ok(TablePage {
            page,
            cell_pointers: slice(page, cell_pointers_start, 2 * cell_count)?,
            right_most_child,
        })
    }

    fn local_payload_size(&self, payload_size: usize) -> usize {
        // fileformat2.html table b-tree leaf cell: X is U-35, M is ((U-12)*32/255)-23 and K is M+((P-M)%(U-4))
        let maximum = self.usable_size - 35;
        if payload_size <= maximum {
            return payload_size;
        }
        let minimum = (self.usable_size - 12) * 32 / 255 - 23;
        let spilled = minimum + (payload_size - minimum) % (self.usable_size - 4);
        if spilled <= maximum { spilled } else { minimum }
    }

    fn leaf_payload(&self, page: &TablePage<'a>, index: usize) -> Result<(i64, Vec<u8>), String> {
        let cell = page.cell(index)?;
        let (payload_size, size_length) = varint(cell, 0)?;
        let (rowid, rowid_length) = varint(cell, size_length)?;
        let rowid = rowid as i64;
        let payload_size = usize::try_from(payload_size)
            .map_err(|_| format!("rowid {rowid} has a payload of {payload_size} bytes"))?;
        let start = size_length + rowid_length;
        let local_size = self.local_payload_size(payload_size);
        let mut payload = slice(cell, start, local_size)?.to_vec();
        let mut overflow_page = if local_size < payload_size {
            u32_at(cell, start + local_size)?
        } else {
            0
        };
        let mut overflow_pages_read = 0;
        while payload.len() < payload_size {
            overflow_pages_read += 1;
            if overflow_page == 0 || overflow_pages_read > self.page_count {
                return Err(format!(
                    "the overflow pages of rowid {rowid} hold {} of its {payload_size} payload bytes",
                    payload.len()
                ));
            }
            let page = self.page(overflow_page)?;
            // fileformat2.html: an overflow page opens with the next overflow page's number, 0 on the last
            let content_size = (payload_size - payload.len()).min(self.usable_size - 4);
            payload.extend_from_slice(&page[4..4 + content_size]);
            overflow_page = u32_at(page, 0)?;
        }
        Ok((rowid, payload))
    }

    fn table_payloads(&self, root: u32) -> Result<Vec<(i64, Vec<u8>)>, String> {
        let mut payloads = Vec::new();
        let mut pending_pages = vec![root];
        let mut pages_read = 0;
        while let Some(number) = pending_pages.pop() {
            pages_read += 1;
            if pages_read > self.page_count {
                return Err(format!(
                    "the b-tree rooted at page {root} has more pages than the file's {}",
                    self.page_count
                ));
            }
            let page = self.table_page(number)?;
            match page.right_most_child {
                None => {
                    for index in 0..page.cell_count() {
                        payloads.push(self.leaf_payload(&page, index)?);
                    }
                }
                Some(right_most_child) => {
                    // pushed right to left, the children pop in ascending key order
                    pending_pages.push(right_most_child);
                    for index in (0..page.cell_count()).rev() {
                        pending_pages.push(page.left_child(index)?);
                    }
                }
            }
        }
        Ok(payloads)
    }

    fn table_payload(&self, root: u32, rowid: i64) -> Result<Option<Vec<u8>>, String> {
        let mut number = root;
        for _ in 0..self.page_count {
            let page = self.table_page(number)?;
            let index = page.first_key_at_least(rowid)?;
            let Some(right_most_child) = page.right_most_child else {
                if index == page.cell_count() || page.key(index)? != rowid {
                    return Ok(None);
                }
                return self
                    .leaf_payload(&page, index)
                    .map(|(_, payload)| Some(payload));
            };
            // fileformat2.html: a left child holds the keys up to its cell's key, the right-most child the keys above every cell's
            number = if index < page.cell_count() {
                page.left_child(index)?
            } else {
                right_most_child
            };
        }
        Err(format!(
            "the b-tree rooted at page {root} is deeper than the file's {} pages",
            self.page_count
        ))
    }

    fn schema(&self) -> Result<Vec<SchemaEntry>, String> {
        if self.page_count == 0 {
            return Ok(Vec::new());
        }
        self.table_payloads(SCHEMA_ROOT_PAGE)?
            .into_iter()
            .map(|(rowid, payload)| {
                // fileformat2.html: sqlite_schema's columns are type, name, tbl_name, rootpage and sql
                match record_values(&payload)?.as_slice() {
                    [
                        Value::Text(object_type),
                        Value::Text(name),
                        _,
                        root_page,
                        sql,
                    ] => Ok(SchemaEntry {
                        object_type: object_type.clone(),
                        name: name.clone(),
                        root_page: match root_page {
                            Value::Integer(page) => *page,
                            // fileformat2.html: views, triggers and virtual tables have a rootpage of 0 or NULL
                            Value::Null => 0,
                            other => {
                                return Err(format!(
                                    "sqlite_schema row {rowid} has rootpage {other:?}"
                                ));
                            }
                        },
                        sql: match sql {
                            Value::Text(sql) => Some(sql.clone()),
                            _ => None,
                        },
                    }),
                    _ => Err(format!(
                        "sqlite_schema row {rowid} is not a type, name, tbl_name, rootpage and sql"
                    )),
                }
            })
            .collect()
    }

    pub(crate) fn table(&self, name: &str) -> Result<Table<'_>, String> {
        let entry = self
            .schema()?
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("no such table: {name}"))?;
        if entry.object_type != "table" {
            return Err(format!(
                "{name} is a {}, and only tables are read",
                entry.object_type
            ));
        }
        let root_page = u32::try_from(entry.root_page)
            .ok()
            .filter(|&page| page != 0)
            .ok_or_else(|| {
                format!(
                    "{name} has root page {}, and virtual tables are not read",
                    entry.root_page
                )
            })?;
        let sql = entry
            .sql
            .ok_or_else(|| format!("{name} has no CREATE TABLE statement"))?;
        Ok(Table {
            database: self,
            columns: table_columns(&sql).map_err(|reason| format!("table {name}: {reason}"))?,
            name: entry.name,
            root_page,
        })
    }

    pub(crate) fn has_table(&self, name: &str) -> Result<bool, String> {
        Ok(self
            .schema()?
            .iter()
            .any(|entry| entry.object_type == "table" && entry.name.eq_ignore_ascii_case(name)))
    }
}

pub(crate) struct Table<'a> {
    database: &'a Database<'a>,
    name: String,
    root_page: u32,
    columns: Vec<TableColumn>,
}

impl Table<'_> {
    pub(crate) fn column_names(&self) -> impl Iterator<Item = &str> {
        self.columns.iter().map(|column| column.name.as_str())
    }

    pub(crate) fn column_index(&self, name: &str) -> Result<usize, String> {
        self.columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("no such column: {name}"))
    }

    pub(crate) fn is_rowid_alias(&self, column: usize) -> bool {
        self.columns[column].is_rowid_alias
    }

    fn row_from(&self, rowid: i64, payload: &[u8]) -> Result<Row, String> {
        let mut values = record_values(payload)?;
        if values.len() != self.columns.len() {
            return Err(format!(
                "row {rowid} of {} has {} values for {} columns",
                self.name,
                values.len(),
                self.columns.len()
            ));
        }
        // fileformat2.html: an INTEGER PRIMARY KEY column is stored as NULL, and the rowid is its value
        if let Some(alias) = self.columns.iter().position(|column| column.is_rowid_alias) {
            values[alias] = Value::Integer(rowid);
        }
        Ok(Row { rowid, values })
    }

    pub(crate) fn rows(&self) -> Result<Vec<Row>, String> {
        self.database
            .table_payloads(self.root_page)?
            .into_iter()
            .map(|(rowid, payload)| self.row_from(rowid, &payload))
            .collect()
    }

    pub(crate) fn row(&self, rowid: i64) -> Result<Option<Row>, String> {
        self.database
            .table_payload(self.root_page, rowid)?
            .map(|payload| self.row_from(rowid, &payload))
            .transpose()
    }
}

pub(crate) struct Row {
    rowid: i64,
    values: Vec<Value>,
}

impl Row {
    pub(crate) fn rowid(&self) -> i64 {
        self.rowid
    }

    pub(crate) fn value(&self, column: usize) -> &Value {
        &self.values[column]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/tests/data/sqlite_file/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(path).unwrap()
    }

    fn real(value: &Value) -> f64 {
        // sqlite writes a REAL column's whole numbers as integers
        match value {
            Value::Real(real) => *real,
            Value::Integer(integer) => *integer as f64,
            other => panic!("{other:?} is not a number"),
        }
    }

    #[test]
    fn full_scan_reads_an_interior_page_tree_in_rowid_order() {
        let bytes = fixture("page_size_512.sqlite");
        let database = Database::open(&bytes).unwrap();
        let numbers = database.table("numbers").unwrap();
        let root = database.table_page(numbers.root_page).unwrap();
        assert!(root.right_most_child.is_some());
        let [id, label, scaled, half] =
            ["id", "label", "scaled", "half"].map(|name| numbers.column_index(name).unwrap());
        assert!(numbers.is_rowid_alias(id));
        assert!(!numbers.is_rowid_alias(scaled));
        let rows = numbers.rows().unwrap();
        assert_eq!(rows.len(), 500);
        for (row, rowid) in rows.iter().zip(1i64..) {
            assert_eq!(row.rowid(), rowid);
            assert_eq!(row.value(id), &Value::Integer(rowid));
            assert_eq!(row.value(label), &Value::Text(format!("row {rowid}")));
            assert_eq!(row.value(scaled), &Value::Integer(-70000 * rowid));
            assert_eq!(real(row.value(half)), rowid as f64 / 2.0);
        }
    }

    #[test]
    fn rowid_lookup_descends_interior_pages() {
        let bytes = fixture("page_size_512.sqlite");
        let database = Database::open(&bytes).unwrap();
        let numbers = database.table("numbers").unwrap();
        let label = numbers.column_index("label").unwrap();
        for rowid in [1, 37, 250, 499, 500] {
            let row = numbers.row(rowid).unwrap().unwrap();
            assert_eq!(row.value(label), &Value::Text(format!("row {rowid}")));
        }
        for missing in [-3, 0, 501] {
            assert!(numbers.row(missing).unwrap().is_none());
        }
    }

    #[test]
    fn overflow_pages_complete_a_long_text() {
        let bytes = fixture("page_size_512.sqlite");
        let database = Database::open(&bytes).unwrap();
        let rows = database.table("long_text").unwrap().rows().unwrap();
        let expected: Vec<String> = (1..=1000).map(|number: i32| number.to_string()).collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value(0), &Value::Text(expected.join(",")));
    }

    #[test]
    fn page_size_field_of_1_reads_65536_byte_pages() {
        let bytes = fixture("page_size_65536.sqlite");
        let database = Database::open(&bytes).unwrap();
        assert_eq!(database.page_size, 65536);
        let numbers = database.table("numbers").unwrap();
        let label = numbers.column_index("label").unwrap();
        let labels: Vec<Value> = numbers
            .rows()
            .unwrap()
            .iter()
            .map(|row| row.value(label).clone())
            .collect();
        assert_eq!(
            labels,
            [Value::Text("one".into()), Value::Text("two".into())]
        );
    }

    #[test]
    fn unreadable_files_are_refused_with_the_reason() {
        let mut wal = fixture("page_size_512.sqlite");
        wal[18] = 2;
        wal[19] = 2;
        assert!(
            Database::open(&wal)
                .err()
                .is_some_and(|reason| reason.contains("WAL"))
        );
        assert_eq!(
            Database::open(b"not a database").err(),
            Some("file is not a database".to_string())
        );
        let database = Database::open(&[]).unwrap();
        assert_eq!(
            database.table("numbers").err(),
            Some("no such table: numbers".to_string())
        );
    }

    #[test]
    fn nine_byte_varint_takes_all_eight_bits_of_its_last_byte() {
        assert_eq!(varint(&[0x81, 0x00], 0).unwrap(), (128, 2));
        assert_eq!(varint(&[0xff; 9], 0).unwrap(), (u64::MAX, 9));
    }
}

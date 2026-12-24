//! The instrument master as a compact table: fixed-width columns and one block
//! of text. The bytes in memory are the bytes on disk, so a saved table loads
//! without parsing, and a row becomes an [`Instrument`] only when it is asked for.

use super::Instrument;
use super::store::{SearchParts, search_parts};
use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::path::Path;
use std::time::SystemTime;

/// Change this whenever the layout or the meaning of a column changes. A file
/// with another value is ignored and rebuilt from the JSON master.
const MAGIC: [u8; 8] = *b"KITEINS1";
const HEADER: usize = 64;
const CHECKSUM_AT: usize = 56;
const MAX_TABLE_BYTES: u64 = 128 * 1024 * 1024;
const NONE: u32 = u32::MAX;

/// Columns of four-byte values, after the eight-byte ones.
#[derive(Clone, Copy)]
pub(super) enum Col {
    Token,
    /// Row numbers in token order.
    ByToken,
    Symbol,
    Name,
    Exchange,
    Segment,
    Kind,
    Expiry,
    SymbolKey,
    NameKey,
    Suffix,
    /// The expiry as `month * 100 + day`, or 0 without expiry aliases.
    MonthDay,
    Lot,
    Freeze,
    MaxOrder,
    /// Which optional numbers are present.
    Present,
}
const COLS: usize = Col::Present as usize + 1;
const WIDE_COLS: usize = 3;
const STRIKE: u32 = 1;
const FREEZE: u32 = 2;
const MAX_ORDER: u32 = 4;

/// Identifies the JSON master a table was built from. A new master of the same
/// length can carry the same modification time, so this also holds what the
/// file system knows about the file itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Source {
    len: u64,
    secs: u64,
    nanos: u32,
    file: [u64; 2],
}

impl Source {
    /// Take this from the open file that is parsed, after any rename.
    pub(super) fn of(json: &File) -> Option<Self> {
        let meta = json.metadata().ok()?;
        let modified = meta
            .modified()
            .ok()?
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        Some(Self {
            len: meta.len(),
            secs: modified.as_secs(),
            nanos: modified.subsec_nanos(),
            file: file_identity(&meta),
        })
    }
}

/// The inode, and the time of its last change, which programs cannot set.
#[cfg(unix)]
fn file_identity(meta: &Metadata) -> [u64; 2] {
    use std::os::unix::fs::MetadataExt;
    let changed = meta
        .ctime()
        .wrapping_mul(1_000_000_000)
        .wrapping_add(meta.ctime_nsec());
    [meta.ino(), changed.cast_unsigned()]
}

#[cfg(windows)]
fn file_identity(meta: &Metadata) -> [u64; 2] {
    use std::os::windows::fs::MetadataExt;
    [meta.creation_time(), 0]
}

pub(super) struct Table {
    /// The header, then masks, strikes and tick sizes, then [`Col`] columns,
    /// then text offsets.
    bytes: Vec<u8>,
    text: String,
    rows: usize,
}

/// Bytes as bits, so one comparison rejects a row that lacks a query's letters.
/// Letters and digits have a bit each; other bytes share the rest.
pub(super) fn letters(text: &str) -> u64 {
    text.bytes().fold(0, |mask, byte| {
        mask | 1
            << match byte {
                b'A'..=b'Z' => byte - b'A',
                b'0'..=b'9' => byte - b'0' + 26,
                _ => 36 + byte % 28,
            }
    })
}

#[derive(Default)]
struct Pool {
    ids: HashMap<String, u32>,
    offsets: Vec<u32>,
    text: String,
}

impl Pool {
    /// Store text that is mostly unique, without looking for an earlier copy.
    fn add(&mut self, text: &str) -> u32 {
        let id = fit(self.offsets.len());
        self.offsets.push(fit(self.text.len()));
        self.text.push_str(text);
        id
    }

    fn shared(&mut self, text: &str) -> u32 {
        if let Some(id) = self.ids.get(text) {
            return *id;
        }
        let id = self.add(text);
        self.ids.insert(text.to_string(), id);
        id
    }

    /// [`Self::shared`] for a column whose neighbouring rows mostly agree.
    fn repeated<'a>(&mut self, last: &mut Option<(&'a str, u32)>, text: &'a str) -> u32 {
        if let Some((_, id)) = last.filter(|(seen, _)| *seen == text) {
            return id;
        }
        let id = self.shared(text);
        *last = Some((text, id));
        id
    }
}

/// The master has about 130,000 rows and 3 MB of distinct text.
fn fit(value: usize) -> u32 {
    u32::try_from(value).expect("the instrument master fits 32-bit offsets")
}

impl Table {
    pub(super) fn build(instruments: &[Instrument]) -> Self {
        let rows = instruments.len();
        let mut pool = Pool::default();
        let mut wide: Vec<u64> = vec![0; rows * WIDE_COLS];
        let mut cols: Vec<u32> = vec![0; rows * COLS];
        let (mut names, mut exchanges, mut segments) = (None, None, None);
        let (mut kinds, mut expiries) = (None, None);
        for (row, inst) in instruments.iter().enumerate() {
            let SearchParts {
                symbol,
                name,
                suffix,
                month_day,
                letters,
            } = search_parts(inst);
            wide[row] = letters;
            wide[rows + row] = inst.strike.unwrap_or_default().to_bits();
            wide[rows * 2 + row] = inst.tick_size.to_bits();
            let mut set = |col: Col, value: u32| cols[col as usize * rows + row] = value;
            set(Col::Token, inst.instrument_token);
            let own_symbol = pool.add(&inst.tradingsymbol);
            let own_name = pool.repeated(&mut names, &inst.name);
            set(Col::Symbol, own_symbol);
            set(Col::Name, own_name);
            set(Col::Exchange, pool.repeated(&mut exchanges, &inst.exchange));
            set(Col::Segment, pool.repeated(&mut segments, &inst.segment));
            set(Col::Kind, pool.repeated(&mut kinds, &inst.instrument_type));
            set(
                Col::Expiry,
                inst.expiry
                    .as_deref()
                    .map_or(NONE, |text| pool.repeated(&mut expiries, text)),
            );
            let symbol_key = if symbol == inst.tradingsymbol {
                own_symbol
            } else {
                pool.add(&symbol)
            };
            let name_key = if name == inst.name {
                own_name
            } else {
                pool.shared(&name)
            };
            set(Col::SymbolKey, symbol_key);
            set(Col::NameKey, name_key);
            set(
                Col::Suffix,
                suffix.as_deref().map_or(NONE, |text| pool.shared(text)),
            );
            set(Col::MonthDay, month_day);
            set(Col::Lot, inst.lot_size);
            set(Col::Freeze, inst.freeze_quantity.unwrap_or_default());
            set(Col::MaxOrder, inst.max_order_quantity.unwrap_or_default());
            let present = |value: bool, flag: u32| if value { flag } else { 0 };
            set(
                Col::Present,
                present(inst.strike.is_some(), STRIKE)
                    | present(inst.freeze_quantity.is_some(), FREEZE)
                    | present(inst.max_order_quantity.is_some(), MAX_ORDER),
            );
        }
        let mut order: Vec<u32> = (0..fit(rows)).collect();
        order.sort_by_key(|&row| instruments[row as usize].instrument_token);
        let at = Col::ByToken as usize * rows;
        cols[at..at + rows].copy_from_slice(&order);

        let Pool {
            mut offsets, text, ..
        } = pool;
        offsets.push(fit(text.len()));
        let mut bytes =
            Vec::with_capacity(HEADER + wide.len() * 8 + (cols.len() + offsets.len()) * 4);
        bytes.resize(HEADER, 0);
        bytes.extend(wide.iter().flat_map(|value| value.to_le_bytes()));
        bytes.extend(
            cols.iter()
                .chain(&offsets)
                .flat_map(|value| value.to_le_bytes()),
        );
        Self { bytes, text, rows }
    }

    /// Read a table saved from `source`. `None` for a missing, outdated or
    /// damaged file, which the caller rebuilds.
    pub(super) fn open(path: &Path, source: Source) -> Option<Self> {
        let mut bytes = read_regular_file(path)?;
        let (rows, strings, text_len) = parse_header(&bytes, source)?;
        let columns = HEADER
            .checked_add(rows.checked_mul(WIDE_COLS * 8 + COLS * 4)?)?
            .checked_add(strings.checked_add(1)?.checked_mul(4)?)?;
        if rows == 0
            || bytes.len() != columns.checked_add(text_len)?
            || checksum(&bytes) != u64_at(&bytes, CHECKSUM_AT)
        {
            return None;
        }
        let text = String::from_utf8(bytes.split_off(columns)).ok()?;
        let table = Self { bytes, text, rows };
        table.validate(strings).then_some(table)
    }

    fn validate(&self, strings: usize) -> bool {
        let offsets_at = self.offsets_at();
        let text_len = self.text.len();
        if strings == 0 || u32_at(&self.bytes, offsets_at) != 0 {
            return false;
        }
        let mut prev_offset = 0usize;
        for id in 1..=strings {
            let offset = u32_at(&self.bytes, offsets_at + id * 4) as usize;
            if offset < prev_offset || offset > text_len || !self.text.is_char_boundary(offset) {
                return false;
            }
            prev_offset = offset;
        }
        if prev_offset != text_len {
            return false;
        }

        let required_text = [
            Col::Symbol,
            Col::Name,
            Col::Exchange,
            Col::Segment,
            Col::Kind,
            Col::SymbolKey,
            Col::NameKey,
        ];
        let optional_text = [Col::Expiry, Col::Suffix];
        let mut prev_token = 0u32;
        for row in 0..self.rows {
            for col in required_text {
                if (self.get(col, row) as usize) >= strings {
                    return false;
                }
            }
            for col in optional_text {
                let id = self.get(col, row);
                if id != NONE && (id as usize) >= strings {
                    return false;
                }
            }
            let by_token = self.get(Col::ByToken, row) as usize;
            if by_token >= self.rows {
                return false;
            }
            let token = self.get(Col::Token, by_token);
            if row > 0 && token < prev_token {
                return false;
            }
            prev_token = token;

            let month_day = self.get(Col::MonthDay, row);
            if month_day != 0
                && (!(1..=12).contains(&(month_day / 100))
                    || !(1..=31).contains(&(month_day % 100)))
            {
                return false;
            }
        }
        true
    }

    /// Write the table for `source` to `file`.
    pub(super) fn save(&mut self, file: &mut impl Write, source: Source) -> std::io::Result<()> {
        let strings = (self.bytes.len() - self.offsets_at()) / 4 - 1;
        self.bytes.extend_from_slice(self.text.as_bytes());
        self.bytes[..8].copy_from_slice(&MAGIC);
        self.bytes[8..16].copy_from_slice(&source.len.to_le_bytes());
        self.bytes[16..24].copy_from_slice(&source.secs.to_le_bytes());
        for (at, value) in [
            (24, source.nanos),
            (28, fit(self.rows)),
            (32, fit(strings)),
            (36, fit(self.text.len())),
        ] {
            self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (at, value) in [(40, source.file[0]), (48, source.file[1])] {
            self.bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        let sum = checksum(&self.bytes);
        self.bytes[CHECKSUM_AT..HEADER].copy_from_slice(&sum.to_le_bytes());
        let written = file.write_all(&self.bytes);
        self.bytes.truncate(self.bytes.len() - self.text.len());
        written
    }

    pub(super) fn len(&self) -> usize {
        self.rows
    }

    fn offsets_at(&self) -> usize {
        HEADER + self.rows * (WIDE_COLS * 8 + COLS * 4)
    }

    pub(super) fn get(&self, col: Col, row: usize) -> u32 {
        u32_at(
            &self.bytes,
            HEADER + self.rows * (WIDE_COLS * 8 + col as usize * 4) + row * 4,
        )
    }

    fn text_of(&self, id: u32) -> &str {
        let at = self.offsets_at() + id as usize * 4;
        &self.text[u32_at(&self.bytes, at) as usize..u32_at(&self.bytes, at + 4) as usize]
    }

    /// The text in a column that every row has.
    pub(super) fn text(&self, col: Col, row: usize) -> &str {
        self.text_of(self.get(col, row))
    }

    /// The text in a column that some rows lack.
    pub(super) fn optional(&self, col: Col, row: usize) -> Option<&str> {
        let id = self.get(col, row);
        (id != NONE).then(|| self.text_of(id))
    }

    /// Rows whose search keys could contain every letter in `wanted`.
    pub(super) fn rows_with(&self, wanted: u64) -> impl Iterator<Item = usize> {
        self.bytes[HEADER..HEADER + self.rows * 8]
            .as_chunks::<8>()
            .0
            .iter()
            .enumerate()
            .filter(move |(_, mask)| u64::from_le_bytes(**mask) & wanted == wanted)
            .map(|(row, _)| row)
    }

    /// The last row with `token`.
    pub(super) fn by_token(&self, token: u32) -> Option<usize> {
        let at = |order: usize| self.get(Col::ByToken, order) as usize;
        let (mut low, mut high) = (0, self.rows);
        while low < high {
            let mid = usize::midpoint(low, high);
            if self.get(Col::Token, at(mid)) <= token {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let row = at(low.checked_sub(1)?);
        (self.get(Col::Token, row) == token).then_some(row)
    }

    pub(super) fn instrument(&self, row: usize) -> Instrument {
        let wide =
            |col: usize| f64::from_bits(u64_at(&self.bytes, HEADER + (col * self.rows + row) * 8));
        let present = self.get(Col::Present, row);
        let number = |col, flag| (present & flag != 0).then(|| self.get(col, row));
        Instrument {
            instrument_token: self.get(Col::Token, row),
            tradingsymbol: self.text(Col::Symbol, row).to_string(),
            name: self.text(Col::Name, row).to_string(),
            exchange: self.text(Col::Exchange, row).to_string(),
            expiry: self.optional(Col::Expiry, row).map(str::to_string),
            strike: (present & STRIKE != 0).then(|| wide(1)),
            tick_size: wide(2),
            lot_size: self.get(Col::Lot, row),
            instrument_type: self.text(Col::Kind, row).to_string(),
            segment: self.text(Col::Segment, row).to_string(),
            freeze_quantity: number(Col::Freeze, FREEZE),
            max_order_quantity: number(Col::MaxOrder, MAX_ORDER),
        }
    }
}

fn read_regular_file(path: &Path) -> Option<Vec<u8>> {
    let before = std::fs::symlink_metadata(path).ok()?;
    if !before.file_type().is_file() || before.len() > MAX_TABLE_BYTES {
        return None;
    }
    let file = File::open(path).ok()?;
    let after = file.metadata().ok()?;
    if !after.file_type().is_file()
        || after.len() > MAX_TABLE_BYTES
        || file_identity(&before) != file_identity(&after)
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_TABLE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_TABLE_BYTES).then_some(bytes)
}

#[cfg(test)]
pub(super) fn test_offsets(rows: usize) -> (usize, usize) {
    let col_base = HEADER + rows * WIDE_COLS * 8;
    let offsets_at = col_base + rows * COLS * 4;
    (col_base, offsets_at)
}

#[cfg(test)]
pub(super) fn test_recompute_checksum(bytes: &mut [u8]) {
    let sum = checksum(bytes);
    bytes[CHECKSUM_AT..HEADER].copy_from_slice(&sum.to_le_bytes());
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut value = [0; 4];
    value.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(value)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0; 8];
    value.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(value)
}

/// Rows, distinct strings and text length, when the header matches `source`.
fn parse_header(bytes: &[u8], source: Source) -> Option<(usize, usize, usize)> {
    if bytes.len() < HEADER || bytes[..8] != MAGIC {
        return None;
    }
    let saved = Source {
        len: u64_at(bytes, 8),
        secs: u64_at(bytes, 16),
        nanos: u32_at(bytes, 24),
        file: [u64_at(bytes, 40), u64_at(bytes, 48)],
    };
    let count = |at| u32_at(bytes, at) as usize;
    (saved == source).then(|| (count(28), count(32), count(36)))
}

/// Detects damage anywhere in a saved table, its header included.
fn checksum(table: &[u8]) -> u64 {
    fold(fold(0, &table[..CHECKSUM_AT]), &table[HEADER..])
}

/// Four lanes keep this far below the time to read the file.
fn fold(seed: u64, bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x9E37_79B1_85EB_CA87;
    let mut lanes = [seed ^ 1, seed ^ 2, seed ^ 3, seed ^ 4];
    let (chunks, tail) = bytes.as_chunks::<32>();
    for chunk in chunks {
        for (at, lane) in lanes.iter_mut().enumerate() {
            *lane = (*lane ^ u64_at(chunk, at * 8))
                .wrapping_mul(PRIME)
                .rotate_left(29);
        }
    }
    lanes
        .into_iter()
        .chain(tail.iter().map(|byte| u64::from(*byte)))
        .fold(bytes.len() as u64, |sum, value| {
            (sum ^ value).wrapping_mul(PRIME).rotate_left(31)
        })
}

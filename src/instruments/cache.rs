use super::table::{Source, Table};
use super::{IST_OFFSET_SECS, Instrument, InstrumentStore};
use crate::app::http::{DOWNLOAD_TIMEOUT, client_builder};
use kiteconnect::DEFAULT_BASE_URL as BASE_URL;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use serde::Serialize;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

const INSTRUMENTS_JSON_PATH: &str = "/instruments.json";
const MASTER_FILE: &str = "instruments.json";
const PUBLISH_HOUR_IST: u64 = 7;
static DOWNLOAD_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
pub struct CacheInfo {
    pub path: PathBuf,
    pub exists: bool,
    pub stale: bool,
    /// The first publication cutoff after the cache was written.
    /// `None` when no cache timestamp is available.
    pub fresh_until_unix_seconds: Option<u64>,
    pub size_bytes: Option<u64>,
    pub modified_unix_seconds: Option<u64>,
    pub record_count: Option<usize>,
}

/// # Errors
/// Returns an error if no usable cache can be loaded and downloading or parsing fails.
pub async fn load(app_uuid: &str) -> Result<InstrumentStore, String> {
    load_from(
        &format!("{BASE_URL}{INSTRUMENTS_JSON_PATH}"),
        cache_path().as_deref(),
        app_uuid,
    )
    .await
}

pub(crate) async fn load_from(
    url: &str,
    path: Option<&Path>,
    app_uuid: &str,
) -> Result<InstrumentStore, String> {
    if let Some(path) = path
        && cache_is_fresh(path)
        && let Ok(store) = load_cached(path).await
        && !store.is_empty()
    {
        return Ok(store);
    }

    refresh_from(url, path, &download_client(app_uuid)?).await
}

/// How old a saved list may be to stand in for today's.
const STAND_IN_AGE: Duration = Duration::from_hours(7 * 24);

/// The saved list, although a newer one is published, and when it was saved in
/// epoch seconds. For when [`load`] fails. It leaves out the contracts that have
/// expired: an exchange gives their tokens to new ones, whose prices would show
/// under the old names. Lot and tick sizes can be out of date.
pub async fn load_recent() -> Option<(InstrumentStore, u64)> {
    recent_from(&cache_path()?, SystemTime::now()).await
}

async fn recent_from(path: &Path, now: SystemTime) -> Option<(InstrumentStore, u64)> {
    let saved = std::fs::metadata(path).ok()?.modified().ok()?;
    if now.duration_since(saved).ok()? > STAND_IN_AGE {
        return None;
    }
    let store = load_cached(path).await.ok()?;
    let today = crate::tui::format::date_ist_string(epoch_secs(now)?);
    let store = blocking(move || Ok(without_expired(store, &today)))
        .await
        .ok()
        .filter(|store| !store.is_empty())?;
    Some((store, epoch_secs(saved)?))
}

fn epoch_secs(time: SystemTime) -> Option<u64> {
    let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some(since.as_secs())
}

fn without_expired(store: InstrumentStore, today: &str) -> InstrumentStore {
    let expired = |instrument: &Instrument| {
        let expiry = instrument.expiry.as_deref().unwrap_or_default();
        !expiry.is_empty() && expiry < today
    };
    let mut rows = store.first(store.len());
    if !rows.iter().any(expired) {
        return store;
    }
    rows.retain(|instrument| !expired(instrument));
    InstrumentStore::new(rows)
}

/// Download and parse the master, publishing the cache only after parsing succeeds.
///
/// # Errors
/// Returns an error if downloading or parsing the instrument master fails.
pub async fn refresh(app_uuid: &str) -> Result<InstrumentStore, String> {
    let client = download_client(app_uuid)?;
    refresh_from(
        &format!("{BASE_URL}{INSTRUMENTS_JSON_PATH}"),
        cache_path().as_deref(),
        &client,
    )
    .await
}

async fn refresh_from(
    url: &str,
    path: Option<&Path>,
    client: &reqwest::Client,
) -> Result<InstrumentStore, String> {
    let Some(path) = path else {
        return parse_json_store(download_bytes(url, client).await?).await;
    };
    let Ok((temp, file)) = open_download_temp(path).await else {
        return parse_json_store(download_bytes(url, client).await?).await;
    };
    if let Err(err) = download_to_file(url, file, client).await {
        drop(temp);
        return match err {
            DownloadError::Download(message) => Err(message),
            DownloadError::CacheWrite => parse_json_store(download_bytes(url, client).await?).await,
        };
    }
    let (mut store, file) = {
        let temp_path = temp.0.clone();
        blocking(move || {
            let file = open_master(&temp_path)?;
            steady(&file, || read_json_store(&file))
                .map(|(store, source)| (store, source.map(|_| file)))
        })
        .await?
    };
    if tokio::fs::rename(&temp.0, path).await.is_err() {
        return Ok(store);
    }
    let path = path.to_path_buf();
    blocking(move || {
        // The rename changed what the file system says about the file.
        save_table(&path, file.as_ref().and_then(Source::of), &mut store);
        Ok(store)
    })
    .await
}

/// Removes the file when dropped, so a cancelled download leaves nothing behind.
/// After the rename there is no file at this path, and its name is not used again.
struct DownloadTemp(PathBuf);

impl Drop for DownloadTemp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Create an exclusive sibling so concurrent downloads own separate files.
async fn open_download_temp(path: &Path) -> Result<(DownloadTemp, tokio::fs::File), String> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
    }
    remove_partial_files(path, ABANDONED_AFTER);
    for _ in 0..32 {
        let temp_path = partial_path(path, "download");
        // Not awaited: a cancelled open could still create the file afterwards.
        match File::create_new(&temp_path) {
            Ok(file) => return Ok((DownloadTemp(temp_path), file.into())),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(format!("failed to write {}: {err}", temp_path.display())),
        }
    }
    Err(format!(
        "failed to write {}: 32 temp file names were taken",
        path.display()
    ))
}

/// How long after its last write a partial file belongs to no running process.
/// A download is cut off after [`DOWNLOAD_TIMEOUT`], and a table saves in seconds.
const ABANDONED_AFTER: Duration = Duration::from_secs(3_600);

/// Removes the partial files beside the master at `json` that nothing has written
/// to for `age`. A process that is killed, as by Ctrl-C, cannot remove its own.
fn remove_partial_files(json: &Path, age: Duration) -> bool {
    let Some(entries) = json.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return false;
    };
    let now = SystemTime::now();
    let mut removed = false;
    for entry in entries.flatten() {
        let abandoned = || {
            let modified = entry.metadata().and_then(|meta| meta.modified()).ok()?;
            Some(age.is_zero() || now.duration_since(modified).ok()? >= age)
        };
        if entry.file_name().to_str().is_some_and(is_partial_file) && abandoned() == Some(true) {
            removed |= std::fs::remove_file(entry.path()).is_ok();
        }
    }
    removed
}

/// Whether `name` is one that [`partial_path`] makes.
fn is_partial_file(name: &str) -> bool {
    let number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    matches!(
        name.split('.').collect::<Vec<_>>().as_slice(),
        ["instruments", "json", pid, sequence, "download"]
        | ["instruments", "bin", pid, sequence, "tmp"]
            if number(pid) && number(sequence)
    )
}

/// A name of its own beside `path` for a file that is still being written.
fn partial_path(path: &Path, suffix: &str) -> PathBuf {
    let sequence = DOWNLOAD_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.{sequence}.{suffix}", std::process::id()));
    name.into()
}

fn open_master(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|err| format!("failed to read {}: {err}", path.display()))
}

pub(super) fn read_instruments(file: &File) -> Result<Vec<Instrument>, String> {
    parse_instruments_reader(&mut BufReader::new(file))
}

fn read_json_store(file: &File) -> Result<InstrumentStore, String> {
    read_instruments(file).map(InstrumentStore::new)
}

/// What `read` returns, and what identifies `file` unless it changed meanwhile.
/// A table saved under the new identity would hide the new contents.
fn steady<T>(
    file: &File,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<(T, Option<Source>), String> {
    let before = Source::of(file);
    let value = read()?;
    Ok((value, before.filter(|_| before == Source::of(file))))
}

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|err| format!("instrument parse task failed: {err}"))?
}

/// Load a master from any file. This writes nothing beside it.
///
/// # Errors
/// Returns an error if the file cannot be read or parsed, or the parse task fails.
pub async fn load_store_from_path(path: &Path) -> Result<InstrumentStore, String> {
    let path = path.to_path_buf();
    blocking(move || read_json_store(&open_master(&path)?)).await
}

/// Load the cached master at `path` from the table saved beside it. Without one
/// that matches, parse the JSON and save a table for the next command.
pub(super) async fn load_cached(path: &Path) -> Result<InstrumentStore, String> {
    let path = path.to_path_buf();
    blocking(move || {
        let file = open_master(&path)?;
        if let Some(table) = saved_table(&path, &file) {
            return Ok(InstrumentStore::from_table(table));
        }
        let (mut store, source) = steady(&file, || read_json_store(&file))?;
        save_table(&path, source, &mut store);
        Ok(store)
    })
    .await
}

fn table_path(json: &Path) -> PathBuf {
    json.with_extension("bin")
}

/// The table saved from `file`, the open master at `json`.
fn saved_table(json: &Path, file: &File) -> Option<Table> {
    Table::open(&table_path(json), Source::of(file)?)
}

/// Save the table for the master at `json`. Loading works without it, so a
/// failure only costs the next command the time to parse the JSON.
fn save_table(json: &Path, source: Option<Source>, store: &mut InstrumentStore) {
    let Some(source) = source else {
        return;
    };
    let path = table_path(json);
    let temp_path = partial_path(&path, "tmp");
    let Ok(mut file) = File::create_new(&temp_path) else {
        return;
    };
    let saved = store.table_mut().save(&mut file, source);
    drop(file);
    let saved = saved.and_then(|()| std::fs::rename(&temp_path, &path));
    if saved.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
}

#[must_use]
pub fn cache_path() -> Option<PathBuf> {
    let mut path = std::env::var_os("XDG_CACHE_HOME")
        .filter(|path| Path::new(path).is_absolute())
        .map(PathBuf::from)
        .or_else(dirs::cache_dir)?;
    path.push("kite");
    path.push(MASTER_FILE);
    Some(path)
}

#[must_use]
pub fn cache_is_fresh(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| cache_timestamp_is_fresh(modified, SystemTime::now()))
}

/// Epoch seconds of the most recent [`PUBLISH_HOUR_IST`] that has already
/// passed, in IST. This is the instant the current day's master became
/// available, so a cache written before it is describing yesterday.
pub(crate) fn last_publication_cutoff(now_secs: u64) -> u64 {
    let sod = (now_secs + IST_OFFSET_SECS) % 86_400;
    let publish = PUBLISH_HOUR_IST * 3_600;
    if sod >= publish {
        now_secs - (sod - publish)
    } else {
        now_secs - (sod + 86_400 - publish)
    }
}

/// A cache is fresh from the last publication cutoff until the next one.
/// There is no maximum age because the master changes only at publication.
fn cache_timestamp_is_fresh(modified: SystemTime, now: SystemTime) -> bool {
    let epoch = |time: SystemTime| {
        time.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs())
    };
    let now_secs = epoch(now);
    if now.duration_since(modified).is_err() {
        return false;
    }
    epoch(modified) >= last_publication_cutoff(now_secs)
}

pub async fn cache_info() -> Option<CacheInfo> {
    let path = cache_path()?;
    let meta = tokio::fs::metadata(&path).await.ok();
    let exists = meta.is_some();
    let modified = meta.as_ref().and_then(|m| m.modified().ok());
    let stale =
        !modified.is_some_and(|modified| cache_timestamp_is_fresh(modified, SystemTime::now()));
    let size_bytes = meta.as_ref().map(std::fs::Metadata::len);
    let modified_unix_seconds = modified
        .and_then(|ts| ts.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|dur| dur.as_secs());
    let record_count = if exists {
        let path = path.clone();
        tokio::task::spawn_blocking(move || {
            let file = open_master(&path)?;
            match saved_table(&path, &file) {
                Some(table) => Ok(table.len()),
                None => read_instruments(&file).map(|items| items.len()),
            }
        })
        .await
        .ok()
        .and_then(Result::ok)
    } else {
        None
    };
    Some(CacheInfo {
        path,
        exists,
        stale,
        fresh_until_unix_seconds: modified_unix_seconds
            .map(|written| last_publication_cutoff(written) + 86_400),
        size_bytes,
        modified_unix_seconds,
        record_count,
    })
}

/// Removes the master, its table and every partial file. Returns whether there
/// was anything to remove.
///
/// # Errors
/// Returns an error if the cache file cannot be removed.
pub async fn clear_cache() -> Result<bool, String> {
    let Some(path) = cache_path() else {
        return Ok(false);
    };
    blocking(move || clear_files(&path)).await
}

fn clear_files(path: &Path) -> Result<bool, String> {
    let partial = remove_partial_files(path, Duration::ZERO);
    let table = std::fs::remove_file(table_path(path)).is_ok();
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(partial || table),
        Err(err) => Err(format!("failed to remove {}: {err}", path.display())),
    }
}

/// The HTTP client for the public CDN that serves the master.
///
/// instruments.json is ~10MB compressed; use a generous timeout so a
/// slow-but-live download isn't cut short (distinct from the authed client's
/// tight 15s budget).
///
/// # Errors
/// Returns an error if the UUID header is invalid or the client cannot be built.
fn download_client(app_uuid: &str) -> Result<reqwest::Client, String> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(
        "X-Kite-App-UUID",
        HeaderValue::from_str(app_uuid).map_err(|_| "invalid app UUID header".to_string())?,
    );
    client_builder(DOWNLOAD_TIMEOUT)
        .default_headers(headers)
        .build()
        .map_err(|err| format!("failed to build HTTP client: {err}"))
}

async fn download_response(
    url: &str,
    client: &reqwest::Client,
) -> Result<reqwest::Response, String> {
    let response = client.get(url).send().await.map_err(|err| {
        format!(
            "request failed for {url}: {:#}",
            anyhow::Error::new(err.without_url())
        )
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "failed to download instruments.json: HTTP {}",
            status.as_u16()
        ));
    }
    Ok(response)
}

#[derive(Debug)]
enum DownloadError {
    Download(String),
    CacheWrite,
}

/// Stream the master into `file`, holding one response chunk at a time.
async fn download_to_file(
    url: &str,
    file: tokio::fs::File,
    client: &reqwest::Client,
) -> Result<(), DownloadError> {
    use tokio::io::AsyncWriteExt;

    let requested = SystemTime::now();
    // Each write to a Tokio file goes to another thread, and chunks are small.
    let mut file = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let mut response = download_response(url, client)
        .await
        .map_err(DownloadError::Download)?;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| DownloadError::Download(format!("failed to read {url}: {err}")))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|_| DownloadError::CacheWrite)?;
    }
    file.flush().await.map_err(|_| DownloadError::CacheWrite)?;
    // A list requested before a publication and saved after it is the old one, so date
    // it by the request. If that fails, the list still works.
    let _ = file.into_inner().into_std().await.set_modified(requested);
    Ok(())
}

/// Buffer the master when the cache cannot accept writes.
async fn download_bytes(url: &str, client: &reqwest::Client) -> Result<Vec<u8>, String> {
    let bytes = download_response(url, client)
        .await?
        .bytes()
        .await
        .map_err(|err| format!("failed to read {url}: {err}"))?;
    Ok(bytes.into())
}

async fn parse_json_store(bytes: Vec<u8>) -> Result<InstrumentStore, String> {
    tokio::task::spawn_blocking(move || {
        parse_instruments_reader(&mut Cursor::new(bytes)).map(InstrumentStore::new)
    })
    .await
    .map_err(|err| format!("instrument parse task failed: {err}"))?
}

/// Parse a JSON array or newline-delimited records without buffering the master.
fn parse_instruments_reader<R: BufRead>(reader: &mut R) -> Result<Vec<Instrument>, String> {
    let items = if opens_a_json_array(reader)? {
        serde_json::from_reader::<_, Vec<Instrument>>(reader)
            .map_err(|err| format!("invalid instruments JSON array: {err}"))?
    } else {
        let mut items = Vec::new();
        let mut line = String::new();
        let mut line_no = 0;
        loop {
            line.clear();
            if reader
                .read_line(&mut line)
                .map_err(|err| read_error(&err))?
                == 0
            {
                break;
            }
            line_no += 1;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let item = serde_json::from_str::<Instrument>(trimmed)
                .map_err(|err| format!("invalid instruments JSON line {line_no}: {err}"))?;
            items.push(item);
        }
        items
    };
    if items.is_empty() {
        return Err("instrument payload was empty".to_string());
    }
    Ok(items)
}

/// Peeks without consuming, so NDJSON line numbers stay correct.
fn opens_a_json_array<R: BufRead>(reader: &mut R) -> Result<bool, String> {
    let buffer = reader.fill_buf().map_err(|err| read_error(&err))?;
    Ok(buffer
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'['))
}

/// Preserve the distinct invalid-UTF-8 error from the line reader.
fn read_error(err: &std::io::Error) -> String {
    match err.kind() {
        std::io::ErrorKind::InvalidData => format!("instrument payload is not valid UTF-8: {err}"),
        _ => format!("failed to read instrument payload: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::cache_timestamp_is_fresh;
    use std::time::{Duration, SystemTime};

    /// An IST wall-clock instant as epoch seconds. `day` is an arbitrary whole
    /// day offset so the arithmetic reads like a calendar.
    fn ist(day: u64, hour: u64, minute: u64) -> SystemTime {
        let secs = day * 86_400 + hour * 3_600 + minute * 60 - super::IST_OFFSET_SECS;
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    /// The cache is valid for exactly one publication cycle: from the 07:00 IST
    /// that produced it until the next one, however many hours that spans.
    #[test]
    fn the_cache_lives_from_one_publication_to_the_next() {
        let fetched = ist(10, 9, 0); // fetched Monday 09:00, after publication

        assert!(cache_timestamp_is_fresh(fetched, ist(10, 9, 30)));
        assert!(cache_timestamp_is_fresh(fetched, ist(10, 23, 0)));
        assert!(cache_timestamp_is_fresh(fetched, ist(11, 0, 30)));
        assert!(cache_timestamp_is_fresh(fetched, ist(11, 6, 59)));
        assert!(!cache_timestamp_is_fresh(fetched, ist(11, 7, 0)));
        assert!(!cache_timestamp_is_fresh(fetched, ist(11, 8, 0)));
    }

    /// Regression for the bug the previous rule had. Expiring at IST midnight
    /// meant a 00:30 launch refetched, got *yesterday's* master (the exchange has
    /// not published yet), stamped it with today's date and then trusted it until
    /// the next midnight, running a full day on stale data and missing every
    /// contract listed that morning.
    #[test]
    fn a_file_fetched_before_this_mornings_publication_is_stale_by_it() {
        let fetched_after_midnight = ist(10, 0, 30);
        assert!(cache_timestamp_is_fresh(
            fetched_after_midnight,
            ist(10, 6, 59)
        ));
        assert!(!cache_timestamp_is_fresh(
            fetched_after_midnight,
            ist(10, 7, 0)
        ));
        assert!(!cache_timestamp_is_fresh(
            fetched_after_midnight,
            ist(10, 15, 0)
        ));
    }

    #[test]
    fn a_cutoff_lands_on_seven_in_the_morning_ist() {
        let epoch = |t: SystemTime| t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(
            super::last_publication_cutoff(epoch(ist(10, 7, 1))),
            epoch(ist(10, 7, 0))
        );
        assert_eq!(
            super::last_publication_cutoff(epoch(ist(10, 6, 59))),
            epoch(ist(9, 7, 0))
        );
        assert_eq!(
            super::last_publication_cutoff(epoch(ist(10, 7, 0))),
            epoch(ist(10, 7, 0))
        );
    }

    /// A file dated in the future cannot be reasoned about, so it is not trusted.
    #[test]
    fn a_future_timestamp_is_never_fresh() {
        assert!(!cache_timestamp_is_fresh(ist(11, 9, 0), ist(10, 9, 0)));
    }

    /// than `expiry`, and carrying keys [`super::Instrument`] deliberately no
    /// longer keeps (`exchange_token`, `isin`, `last_price`, `active`) which
    /// serde has to ignore.
    const ROWS: [&str; 2] = [
        r#"{"instrument_token":408065,"exchange_token":1594,"tradingsymbol":"INFY","name":"INFOSYS","exchange":"NSE","isin":"INE009A01021","last_price":0,"tick_size":0.05,"lot_size":1,"instrument_type":"EQ","segment":"NSE","active":true}"#,
        r#"{"instrument_token":13155586,"tradingsymbol":"NIFTY2671424400CE","name":"NIFTY","exchange":"NFO","strike":24400,"tick_size":0.05,"lot_size":65,"instrument_type":"CE","segment":"NFO-OPT","expiry_date":"2026-07-14"}"#,
    ];

    fn parse(payload: &str) -> Result<Vec<super::Instrument>, String> {
        super::parse_instruments_reader(&mut std::io::Cursor::new(payload.as_bytes()))
    }

    /// Every field the parse is responsible for populating, comparable across
    /// payload shapes.
    fn digest(items: &[super::Instrument]) -> Vec<String> {
        items
            .iter()
            .map(|i| serde_json::to_string(i).expect("serialize"))
            .collect()
    }

    #[test]
    fn the_streaming_parse_reads_arrays_and_newline_delimited_objects_alike() {
        let lines = parse(&format!("{}\n{}\n", ROWS[0], ROWS[1])).expect("ndjson");
        let array = parse(&format!("[{},{}]", ROWS[0], ROWS[1])).expect("array");
        assert_eq!(digest(&lines), digest(&array));

        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].tradingsymbol, "INFY");
        assert_eq!(lines[1].expiry.as_deref(), Some("2026-07-14"));
        assert_eq!(lines[1].strike, Some(24400.0));

        let padded = parse(&format!("\n  {}\n\n{}\n", ROWS[0], ROWS[1])).expect("padded ndjson");
        assert_eq!(digest(&padded), digest(&lines));
    }

    #[test]
    fn a_malformed_record_is_reported_by_line_number() {
        let err = parse(&format!("{}\n{{not json}}\n", ROWS[0])).expect_err("must reject");
        assert!(err.starts_with("invalid instruments JSON line 2:"), "{err}");

        let err = parse("\n\n{not json}\n").expect_err("must reject");
        assert!(err.starts_with("invalid instruments JSON line 3:"), "{err}");

        let err = parse(&format!("[{},", ROWS[0])).expect_err("must reject");
        assert!(
            err.starts_with("invalid instruments JSON array: EOF while parsing a value"),
            "{err}"
        );
    }

    #[test]
    fn a_payload_with_no_records_is_an_error() {
        assert_eq!(parse("").unwrap_err(), "instrument payload was empty");
        assert_eq!(parse("[]").unwrap_err(), "instrument payload was empty");
        assert_eq!(
            parse("\n \n\n").unwrap_err(),
            "instrument payload was empty"
        );
    }

    #[tokio::test]
    async fn the_master_download_sends_cli_identity_headers_on_the_public_host() {
        assert_eq!(super::BASE_URL, "https://api.kite.trade");
        assert_eq!(super::INSTRUMENTS_JSON_PATH, "/instruments.json");
        let server = httpmock::MockServer::start_async().await;
        let mock = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET)
                    .path("/instruments.json")
                    .header("user-agent", crate::app::http::user_agent())
                    .header("x-kite-app-uuid", "5b697354-64d2-49c4-a080-6b25475555e3");
                then.status(200).body("[]");
            })
            .await;

        let response = super::download_client("5b697354-64d2-49c4-a080-6b25475555e3")
            .unwrap()
            .get(server.url("/instruments.json"))
            .send()
            .await
            .unwrap();

        mock.assert_async().await;
        assert!(response.status().is_success());
    }

    fn test_cache_path() -> std::path::PathBuf {
        let sequence = super::DOWNLOAD_SEQUENCE.fetch_add(1, super::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "kite-instruments-test-{}-{sequence}",
                std::process::id()
            ))
            .join("instruments.json")
    }

    fn read_only_token(store: &super::InstrumentStore) -> u32 {
        assert_eq!(store.len(), 1);
        store.by_exact_symbol("INFY")[0].instrument_token
    }

    /// The table beside the master must never outlive it or hide damage.
    #[tokio::test]
    async fn a_saved_table_is_used_only_while_it_matches_the_master() {
        use super::{Source, Table, load_cached, table_path};
        let path = test_cache_path();
        let table = table_path(&path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let write_master = |row: &str, secs: u64| {
            std::fs::write(&path, row).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        };
        let first = ROWS[0].to_string();
        let token = read_only_token(&super::InstrumentStore::new(parse(&first).unwrap()));
        let second = first.replace(&token.to_string(), &(token + 1).to_string());
        assert_eq!(first.len(), second.len());

        write_master(&first, 1_000);
        assert!(!table.exists());
        assert_eq!(read_only_token(&load_cached(&path).await.unwrap()), token);
        let saved_by = || Source::of(&std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(Table::open(&table, saved_by()).unwrap().len(), 1);

        // A new master of the same length, with its time set to the old one.
        #[cfg(unix)]
        {
            write_master(&second, 1_000);
            assert_eq!(
                read_only_token(&load_cached(&path).await.unwrap()),
                token + 1
            );
        }

        // A new time alone is a new master.
        write_master(&first, 1_000);
        assert_eq!(read_only_token(&load_cached(&path).await.unwrap()), token);
        write_master(&second, 1_001);
        assert_eq!(
            read_only_token(&load_cached(&path).await.unwrap()),
            token + 1
        );

        // Any damage falls back to the JSON and repairs the table.
        write_master(&first, 1_002);
        load_cached(&path).await.unwrap();
        let (saved, source) = (std::fs::read(&table).unwrap(), saved_by());
        for at in 0..saved.len() {
            let mut damaged = saved.clone();
            damaged[at] ^= 0x10;
            std::fs::write(&table, &damaged).unwrap();
            assert!(Table::open(&table, source).is_none(), "byte {at}");
            std::fs::write(&table, &saved[..at]).unwrap();
            assert!(Table::open(&table, source).is_none(), "cut at {at}");
        }
        assert_eq!(read_only_token(&load_cached(&path).await.unwrap()), token);
        assert_eq!(std::fs::read(&table).unwrap(), saved);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            2
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// One more row and 22 fewer strings fill the same number of bytes.
    #[tokio::test]
    async fn a_header_changed_to_the_same_total_length_is_damage() {
        use super::{Source, Table, load_cached, table_path};
        let path = test_cache_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let rows: Vec<String> = (100..150)
            .map(|n| {
                ROWS[0]
                    .replace("408065", &format!("408{n}"))
                    .replace("\"INFY\"", &format!("\"INFY{n}\""))
            })
            .collect();
        std::fs::write(&path, rows.join("\n")).unwrap();
        assert_eq!(load_cached(&path).await.unwrap().len(), 50);

        let table = table_path(&path);
        let source = Source::of(&std::fs::File::open(&path).unwrap()).unwrap();
        let mut bytes = std::fs::read(&table).unwrap();
        for (at, delta) in [(28, 1), (32, -22)] {
            let count = i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            bytes[at..at + 4].copy_from_slice(&(count + delta).to_le_bytes());
        }
        assert!(Table::open(&table, source).is_some());
        std::fs::write(&table, bytes).unwrap();
        assert!(Table::open(&table, source).is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_saved_list_stands_in_for_a_week() {
        use super::{Duration, SystemTime, recent_from};
        let path = test_cache_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = SystemTime::now();
        assert!(recent_from(&path, now).await.is_none());

        std::fs::write(&path, ROWS[0]).unwrap();
        let day = Duration::from_hours(24);
        let (store, _) = recent_from(&path, now + 6 * day).await.unwrap();
        assert_eq!(store.len(), 1);
        assert!(recent_from(&path, now + 8 * day).await.is_none());

        let row = |symbol: &str, token: u32, expiry: &str| {
            serde_json::json!({
                "instrument_token": token, "tradingsymbol": symbol, "name": "NIFTY",
                "exchange": "NFO", "segment": "NFO-FUT", "instrument_type": "FUT",
                "expiry_date": expiry, "lot_size": 65, "tick_size": 0.05
            })
            .to_string()
        };
        let rows = [
            row("OLDFUT", 1, "2020-01-30"),
            row("NEWFUT", 2, "2099-01-30"),
        ];
        std::fs::write(&path, rows.join("\n")).unwrap();
        let (store, _) = recent_from(&path, now + day).await.unwrap();
        assert!(store.by_exact_symbol("OLDFUT").is_empty(), "it has expired");
        assert_eq!(store.by_exact_symbol("NEWFUT").len(), 1);

        std::fs::write(&path, "not a list").unwrap();
        assert!(recent_from(&path, now + day).await.is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn loading_any_other_file_writes_nothing_beside_it() {
        let path = test_cache_path();
        let other = path.with_extension("bin");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, ROWS[0]).unwrap();
        std::fs::write(&other, "mine").unwrap();
        assert_eq!(super::load_store_from_path(&path).await.unwrap().len(), 1);
        assert_eq!(std::fs::read(&other).unwrap(), b"mine");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_master_changed_while_it_is_read_has_no_identity() {
        use std::io::Write;
        let path = test_cache_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, ROWS[0]).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        assert!(super::steady(&file, || Ok(())).unwrap().1.is_some());
        let changed = super::steady(&file, || {
            let mut other = std::fs::File::options().append(true).open(&path).unwrap();
            other.write_all(b"\n").unwrap();
            Ok(())
        });
        assert!(changed.unwrap().1.is_none());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn http_rejections_are_not_downloaded_again_and_leave_the_cache_intact() {
        let server = httpmock::MockServer::start_async().await;
        let mock = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/instruments.json");
                then.status(503);
            })
            .await;
        let path = test_cache_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, ROWS[0]).unwrap();

        let err = super::refresh_from(
            &server.url("/instruments.json"),
            Some(&path),
            &super::download_client("5b697354-64d2-49c4-a080-6b25475555e3").unwrap(),
        )
        .await
        .unwrap_err();

        assert_eq!(err, "failed to download instruments.json: HTTP 503");
        assert_eq!(mock.calls_async().await, 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ROWS[0]);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn concurrent_refreshes_publish_complete_masters_and_remove_only_their_temps() {
        let server = httpmock::MockServer::start_async().await;
        let first = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/first");
                then.status(200).body(ROWS[0]);
            })
            .await;
        let second = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/second");
                then.status(200).body(ROWS[1]);
            })
            .await;
        let path = test_cache_path();
        let first_url = server.url("/first");
        let second_url = server.url("/second");
        let client = super::download_client("5b697354-64d2-49c4-a080-6b25475555e3").unwrap();
        let (first_store, second_store) = tokio::join!(
            super::refresh_from(&first_url, Some(&path), &client),
            super::refresh_from(&second_url, Some(&path), &client),
        );

        assert_eq!(
            first_store
                .unwrap()
                .by_token(408_065)
                .unwrap()
                .tradingsymbol,
            "INFY"
        );
        assert_eq!(
            second_store
                .unwrap()
                .by_token(13_155_586)
                .unwrap()
                .tradingsymbol,
            "NIFTY2671424400CE"
        );
        assert_eq!(first.calls_async().await, 1);
        assert_eq!(second.calls_async().await, 1);
        let cached = std::fs::read_to_string(&path).unwrap();
        assert!(cached == ROWS[0] || cached == ROWS[1], "{cached}");
        // Whichever table was saved last, the answer is the published master.
        let expected = if cached == ROWS[0] {
            408_065
        } else {
            13_155_586
        };
        let store = super::load_cached(&path).await.unwrap();
        assert_eq!(store.len(), 1);
        assert!(store.by_token(expected).is_some());
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            2,
            "only the master and its table remain"
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// A list requested before 07:00 and saved after it is not the new one.
    #[tokio::test]
    async fn a_download_is_dated_by_its_request() {
        const DELAY: Duration = Duration::from_millis(1500);
        let server = httpmock::MockServer::start_async().await;
        server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/instruments.json");
                then.delay(DELAY).status(200).body(ROWS[0]);
            })
            .await;
        let path = test_cache_path();
        let client = super::download_client("5b697354-64d2-49c4-a080-6b25475555e3").unwrap();
        super::refresh_from(&server.url("/instruments.json"), Some(&path), &client)
            .await
            .unwrap();

        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(modified.elapsed().unwrap() >= DELAY);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_dropped_download_leaves_no_file() {
        let server = httpmock::MockServer::start_async().await;
        server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/instruments.json");
                then.delay(Duration::from_secs(5)).status(200).body(ROWS[0]);
            })
            .await;
        let path = test_cache_path();
        let directory = path.parent().unwrap();
        let files = || std::fs::read_dir(directory).map_or(0, Iterator::count);
        let url = server.url("/instruments.json");
        let client = super::download_client("5b697354-64d2-49c4-a080-6b25475555e3").unwrap();
        {
            let download = super::refresh_from(&url, Some(&path), &client);
            let temp_file_opened = async {
                while files() == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            tokio::select! {
                _ = download => panic!("the reply is delayed"),
                () = temp_file_opened => {}
            }
        }

        assert_eq!(files(), 0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// The partial files of a killed download and a killed table save, last
    /// written `age` ago, beside files that are not ours to remove.
    fn leave_partial_files(master: &std::path::Path, age: Duration) -> [std::path::PathBuf; 2] {
        let directory = master.parent().unwrap();
        std::fs::create_dir_all(directory).unwrap();
        let write = |name: &str| {
            let path = directory.join(name);
            let file = std::fs::File::create(&path).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
            path
        };
        for name in KEPT {
            write(name);
        }
        [
            write("instruments.json.4242.0.download"),
            write("instruments.bin.4242.1.tmp"),
        ]
    }

    const KEPT: [&str; 4] = [
        "instruments.json.download",
        "instruments.json.mine.0.download",
        "instruments.json.4242.0.bak",
        "other.json.4242.0.download",
    ];

    #[tokio::test]
    async fn a_download_removes_what_killed_ones_left_but_not_a_running_one() {
        let server = httpmock::MockServer::start_async().await;
        server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/instruments.json");
                then.status(200).body(ROWS[0]);
            })
            .await;
        let url = server.url("/instruments.json");
        let client = super::download_client("5b697354-64d2-49c4-a080-6b25475555e3").unwrap();
        for (age, kept) in [(2 * super::ABANDONED_AFTER, false), (Duration::ZERO, true)] {
            let path = test_cache_path();
            let partial = leave_partial_files(&path, age);
            super::refresh_from(&url, Some(&path), &client)
                .await
                .unwrap();
            for file in &partial {
                assert_eq!(file.exists(), kept, "{} at {age:?}", file.display());
            }
            let directory = path.parent().unwrap();
            for name in KEPT {
                assert!(directory.join(name).exists(), "{name} is not ours");
            }
            assert!(path.exists());
            std::fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn clearing_the_cache_removes_partial_files_of_any_age() {
        let path = test_cache_path();
        let directory = path.parent().unwrap();
        assert_eq!(super::clear_files(&path), Ok(false), "no cache folder");
        for age in [Duration::ZERO, 2 * super::ABANDONED_AFTER] {
            let partial = leave_partial_files(&path, age);
            assert_eq!(super::clear_files(&path), Ok(true), "only partial files");
            assert!(partial.iter().all(|file| !file.exists()), "{age:?}");
            assert_eq!(super::clear_files(&path), Ok(false), "nothing is left");
        }
        std::fs::write(&path, ROWS[0]).unwrap();
        assert_eq!(super::clear_files(&path), Ok(true));
        assert!(!path.exists());
        for name in KEPT {
            assert!(directory.join(name).exists(), "{name} is not ours");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_partial_file_is_recognised_by_the_name_it_is_given() {
        let master = std::path::Path::new("kite").join(super::MASTER_FILE);
        let table = super::table_path(&master);
        for path in [
            super::partial_path(&master, "download"),
            super::partial_path(&table, "tmp"),
        ] {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(super::is_partial_file(name), "{name}");
        }
    }

    #[tokio::test]
    async fn an_unparseable_download_does_not_replace_the_cache_or_retry() {
        let server = httpmock::MockServer::start_async().await;
        let mock = server
            .mock_async(|when, then| {
                when.method(httpmock::Method::GET).path("/instruments.json");
                then.status(200).body("[]");
            })
            .await;
        let path = test_cache_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, ROWS[0]).unwrap();

        assert_eq!(
            super::refresh_from(
                &server.url("/instruments.json"),
                Some(&path),
                &super::download_client("5b697354-64d2-49c4-a080-6b25475555e3").unwrap()
            )
            .await
            .unwrap_err(),
            "instrument payload was empty"
        );
        assert_eq!(mock.calls_async().await, 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ROWS[0]);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn corrupt_table_invariants_with_valid_checksum_are_rejected() {
        use super::super::table::{Col, test_offsets, test_recompute_checksum};
        use super::{Source, Table, load_cached, table_path};

        let path = test_cache_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let utf8_row = ROWS[0].replace("\"INFOSYS\"", "\"INFOSYS\u{00E9}\"");
        let second_row = ROWS[1];
        std::fs::write(&path, format!("{utf8_row}\n{second_row}\n")).unwrap();
        assert_eq!(load_cached(&path).await.unwrap().len(), 2);

        let table = table_path(&path);
        let source = Source::of(&std::fs::File::open(&path).unwrap()).unwrap();
        let saved = std::fs::read(&table).unwrap();
        let rows = 2usize;
        let strings = u32::from_le_bytes(saved[32..36].try_into().unwrap());
        let text_len = u32::from_le_bytes(saved[36..40].try_into().unwrap());
        let (col_base, offsets_at) = test_offsets(rows);
        let col_at = |col: Col, row: usize| col_base + (col as usize * rows + row) * 4;
        let put = |buf: &mut [u8], at: usize, value: u32| {
            buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        let get = |buf: &[u8], at: usize| u32::from_le_bytes(buf[at..at + 4].try_into().unwrap());

        let check_rejected = |label: &str, mutate: &dyn Fn(&mut [u8])| {
            let mut damaged = saved.clone();
            mutate(&mut damaged);
            test_recompute_checksum(&mut damaged);
            std::fs::write(&table, &damaged).unwrap();
            assert!(Table::open(&table, source).is_none(), "{label}");
        };

        // OOB required and optional string IDs.
        check_rejected("required string id == strings", &|b| {
            put(b, col_at(Col::Symbol, 0), strings);
        });
        check_rejected("required string id > strings", &|b| {
            put(b, col_at(Col::Symbol, 0), strings + 1);
        });
        check_rejected("optional string id == strings", &|b| {
            put(b, col_at(Col::Expiry, 0), strings);
        });

        // Invalid text offsets: non-zero start, reversed, past text_len, short end, mid-UTF-8.
        check_rejected("first offset non-zero", &|b| put(b, offsets_at, 1));
        check_rejected("reversed offset", &|b| {
            let first_end = get(b, offsets_at + 4);
            put(b, offsets_at + 8, first_end - 1);
        });
        check_rejected("offset past text_len", &|b| {
            put(b, offsets_at + strings as usize * 4, text_len + 1);
        });
        check_rejected("last offset shorter than text_len", &|b| {
            put(b, offsets_at + strings as usize * 4, text_len - 1);
        });
        check_rejected("mid-UTF-8 offset", &|b| {
            let name_id = get(b, col_at(Col::Name, 0)) as usize;
            let name_end = get(b, offsets_at + (name_id + 1) * 4);
            // "INFOSYSé" ends with a 2-byte UTF-8 sequence, so end - 1 is inside 'é'.
            put(b, offsets_at + (name_id + 1) * 4, name_end - 1);
        });

        // OOB and unsorted ByToken indices.
        check_rejected("ByToken out of bounds", &|b| {
            put(b, col_at(Col::ByToken, 0), 2);
        });
        check_rejected("ByToken unsorted", &|b| {
            let a = get(b, col_at(Col::ByToken, 0));
            let c = get(b, col_at(Col::ByToken, 1));
            put(b, col_at(Col::ByToken, 0), c);
            put(b, col_at(Col::ByToken, 1), a);
        });

        // Out-of-range MonthDay values that would underflow/overflow MONTH_NAMES.
        check_rejected("MonthDay month 0", &|b| {
            put(b, col_at(Col::MonthDay, 0), 1);
        });
        check_rejected("MonthDay month 13", &|b| {
            put(b, col_at(Col::MonthDay, 0), 1301);
        });
        check_rejected("MonthDay day 0", &|b| {
            put(b, col_at(Col::MonthDay, 0), 100);
        });

        // Fallback to JSON restores a working table after rejection.
        let store = load_cached(&path).await.unwrap();
        assert_eq!(store.len(), 2);
        assert!(Table::open(&table, source).is_some());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

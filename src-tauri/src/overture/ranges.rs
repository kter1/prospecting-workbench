//! Only published, pinned data objects, read with our normal public-only HTTP client.
use super::{files::File, invalid, AppError, AppResult, RELEASE};
use bytes::Bytes;
use reqwest::{header, Client, StatusCode};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, LazyLock, Mutex,
    },
    time::Duration,
};
use tokio::task::JoinSet;

pub(super) const CHUNK: u64 = 512 * 1024;
const HOSTS: &[&str] = &[
    "overturemaps-us-west-2.s3.us-west-2.amazonaws.com",
    "overturemapswestus2.blob.core.windows.net",
];

// The application has a single pinned, immutable release. Retain recent
// compressed ranges in RAM to avoid repeating transfers on overlapping
// searches or when retrying a page. Never persist raw source data.
type Key = (u8, Range<u64>);
#[derive(Default)]
struct Cache {
    data: HashMap<Key, Bytes>,
    keys: VecDeque<Key>,
    bytes: usize,
}

impl Cache {
    fn insert(&mut self, key: Key, data: Bytes, capacity: usize) {
        if data.len() > capacity || self.data.contains_key(&key) {
            return;
        }
        while self.bytes + data.len() > capacity || self.data.len() >= 1024 {
            let Some(old) = self.keys.pop_front() else {
                return;
            };
            if let Some(value) = self.data.remove(&old) {
                self.bytes -= value.len();
            }
        }
        self.bytes += data.len();
        self.keys.push_back(key.clone());
        self.data.insert(key, data);
    }
}
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::default()));

#[derive(Clone)]
pub(super) struct Transfer {
    client: Client,
    bytes: Arc<AtomicU64>,
    use_mirror: Arc<AtomicBool>,
}

fn validate_response(
    status: StatusCode,
    headers: &header::HeaderMap,
    start: u64,
    end: u64,
    size: u64,
) -> AppResult<()> {
    if status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::SERVICE_UNAVAILABLE && headers.contains_key(header::RETRY_AFTER))
    {
        let seconds = headers
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60)
            .clamp(1, 86_400);
        return Err(AppError::Message(format!(
            "RATE_LIMIT:overture:{seconds}:Overture Places asked us to wait before retrying."
        )));
    }
    let expected = format!("bytes {start}-{}/{size}", end - 1);
    if status != StatusCode::PARTIAL_CONTENT
        || headers
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            != Some(&expected)
        || headers.get(header::CONTENT_LENGTH).is_some_and(|v| {
            v.to_str().ok().and_then(|s| s.parse::<u64>().ok()) != Some(end - start)
        })
    {
        return Err(invalid(format!(
            "Invalid partial response (HTTP {status}) for {expected}"
        )));
    }
    Ok(())
}

impl Transfer {
    pub fn new(client: &Client) -> Self {
        Self {
            client: client.clone(),
            bytes: Arc::default(),
            use_mirror: Arc::default(),
        }
    }
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    async fn exact(&self, url: &str, start: u64, end: u64, size: u64) -> AppResult<Bytes> {
        let mut response = self
            .client
            .get(url)
            .header(header::RANGE, format!("bytes={start}-{}", end - 1))
            .header(header::ACCEPT_ENCODING, "identity")
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        validate_response(response.status(), response.headers(), start, end, size)?;
        let mut data = Vec::with_capacity((end - start) as usize);
        while let Some(piece) = response.chunk().await? {
            self.bytes.fetch_add(piece.len() as u64, Ordering::Relaxed);
            if data.len() + piece.len() > (end - start) as usize {
                return Err(invalid("Oversized byte range."));
            }
            data.extend_from_slice(&piece);
        }
        if data.len() != (end - start) as usize {
            return Err(invalid("Incomplete byte range."));
        }
        Ok(data.into())
    }

    async fn range(&self, file: &File, span: Range<u64>) -> AppResult<Bytes> {
        if span.is_empty() || span.end > file.size || span.end - span.start > CHUNK {
            return Err(invalid("Unexpected byte range in Places file."));
        }
        let key = (file.id, span.clone());
        if let Some(data) = CACHE.lock().map_err(invalid)?.data.get(&key).cloned() {
            return Ok(data);
        }
        let mut last = invalid("Range unavailable.");
        for host in HOSTS
            .iter()
            .skip(usize::from(self.use_mirror.load(Ordering::Relaxed)))
        {
            let url = format!(
                "https://{host}/release/{RELEASE}/theme=places/type=place/{}",
                file.name
            );
            match self.exact(&url, span.start, span.end, file.size).await {
                Ok(data) => {
                    CACHE
                        .lock()
                        .map_err(invalid)?
                        .insert(key, data.clone(), 64 * 1024 * 1024);
                    return Ok(data);
                }
                Err(AppError::Message(msg)) if msg.starts_with("RATE_LIMIT:") => {
                    return Err(AppError::Message(msg))
                }
                Err(e) => {
                    self.use_mirror.store(true, Ordering::Relaxed);
                    last = match e {
                        AppError::Network(ref err) if err.is_timeout() => {
                            invalid("Places range timed out.")
                        }
                        _ => e,
                    };
                }
            }
        }
        Err(last)
    }

    // Limit both open connections and total in-memory responses. Dropping
    // this future aborts outstanding requests via JoinSet.
    pub async fn read(&self, file: &'static File, spans: &[Range<u64>]) -> AppResult<Vec<Bytes>> {
        if spans.len() > 64 {
            return Err(invalid("Too many file ranges."));
        }
        let mut results = vec![Bytes::new(); spans.len()];
        let mut active = JoinSet::new();
        for (i, span) in spans.iter().cloned().enumerate() {
            let this = self.clone();
            active.spawn(async move { (i, this.range(file, span).await) });
            if active.len() == 6 {
                let (i, data) = active
                    .join_next()
                    .await
                    .expect("pending range")
                    .map_err(invalid)?;
                results[i] = data?;
            }
        }
        while let Some(done) = active.join_next().await {
            let (i, data) = done.map_err(invalid)?;
            results[i] = data?;
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compressed_cache_is_bounded_and_keeps_files_distinct() {
        let mut cache = Cache::default();
        let content = Bytes::from_static(b"12");
        for file in [1, 1, 2, 3] {
            cache.insert((file, 0..2), content.clone(), 4);
        }
        assert_eq!(cache.bytes, 4);
        assert!(!cache.data.contains_key(&(1, 0..2)));
        assert!(cache.data.contains_key(&(2, 0..2)));
        assert!(cache.data.contains_key(&(3, 0..2)));
    }
    #[test]
    fn checks_status_length_and_pinned_object_size_before_streaming_a_range() {
        let mut headers = header::HeaderMap::new();
        headers.insert(header::CONTENT_RANGE, "bytes 90-99/100".parse().unwrap());
        headers.insert(header::CONTENT_LENGTH, "10".parse().unwrap());
        let partial = StatusCode::PARTIAL_CONTENT;
        assert!(validate_response(partial, &headers, 90, 100, 100).is_ok());
        assert!(validate_response(StatusCode::OK, &headers, 90, 100, 100).is_err());
        assert!(validate_response(partial, &headers, 90, 100, 101).is_err());
        assert!(validate_response(partial, &headers, 89, 99, 100).is_err());
        headers.insert(header::CONTENT_LENGTH, "11".parse().unwrap());
        assert!(validate_response(partial, &headers, 90, 100, 100).is_err());
    }

    #[test]
    fn explicit_throttling_uses_the_shared_backoff_signal() {
        let mut headers = header::HeaderMap::new();
        headers.insert(header::RETRY_AFTER, "120".parse().unwrap());
        for status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let error = validate_response(status, &headers, 0, 1, 100).unwrap_err();
            assert!(error.to_string().starts_with("RATE_LIMIT:overture:120:"));
        }
    }

    #[tokio::test]
    async fn out_of_bounds_requests_fail_before_opening_the_network() {
        let reader = Transfer::new(&Client::new());
        let file = &crate::overture::FILES[0];
        for span in [0..0, 0..CHUNK + 1, file.size..file.size + 1] {
            assert!(reader.range(file, span).await.is_err());
        }
        assert!(reader.read(file, &vec![0..1; 65]).await.is_err());
        assert_eq!(reader.bytes(), 0);
    }
}

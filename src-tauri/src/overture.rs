//! Nationwide business discovery from Overture's public GeoParquet release.
//! The cursor is a checkpoint, never an input URL or an arbitrary byte offset.
use crate::error::{AppError, AppResult};
use crate::models::DiscoveryResult;
use reqwest::Client;

mod taxonomy;
pub use taxonomy::supports;
// Match terms against the downloaded taxonomy only. A broader class
// supplies leads, never evidence for a requested specialty.
pub(crate) fn unlisted_category(segment: &crate::models::TargetSegment) -> Option<String> {
    if segment.id != crate::catalog::GENERAL_BUSINESS
        || segment.label == crate::catalog::GENERAL_BUSINESS_LABEL
    {
        return None;
    }
    let key = segment
        .label
        .split_whitespace()
        .filter(|s| {
            !matches!(
                *s,
                "service"
                    | "services"
                    | "repair"
                    | "repairs"
                    | "shop"
                    | "shops"
                    | "stores"
                    | "store"
                    | "providers"
                    | "specialists"
            )
        })
        .map(|s| {
            s.strip_suffix('s')
                .filter(|x| x.len() >= 4 && !x.ends_with('s'))
                .unwrap_or(s)
        })
        .collect::<Vec<_>>()
        .join("_");
    (key.len() >= 4 && key.len() <= 100 && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .then(|| format!("market:{key}"))
}

pub const SOURCE: &str = "Overture Places";
pub const RELEASE: &str = "2026-12-16.0";

#[derive(Debug)]
pub struct Batch {
    pub rows: Vec<(String, DiscoveryResult)>,
    pub next_cursor: Option<String>,
    pub bytes: u64,
    pub area: String,
    pub warnings: Vec<String>,
}

fn invalid(msg: impl std::fmt::Display) -> AppError {
    AppError::Message(format!("{SOURCE}: {msg}"))
}

mod files;
mod geography;
mod parquet;
mod ranges;
mod records;
mod registry;
use files::FILES;
use geography::Scope;
use parquet::{Data, Group};
use ranges::Transfer;
pub(crate) use registry::{
    refresh_washington, registry_batch, registry_lanes, registry_lookup, wa_batch, wa_supported,
    WA_LABEL,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

// One file at a time. Rotate regularly between independent sections of
// the country, including data outside the app's named metro areas.
const GROUPS_PER_PAGE: usize = 4;
const FILE_QUANTUM: usize = GROUPS_PER_PAGE * 3;
const DONE: usize = usize::MAX;

#[derive(Serialize, Deserialize)]
struct Cursor {
    release: String,
    scope: String,
    file: usize,
    positions: [usize; FILES.len()],
}

impl Cursor {
    fn open(
        raw: Option<&str>,
        scope: &Scope,
        categories: &[String],
        geography: &str,
    ) -> AppResult<Self> {
        let signature = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&(geography, categories))?)
        );
        if let Some(raw) = raw {
            let value: Self = serde_json::from_str(raw)?;
            if value.release != RELEASE
                || value.scope != signature
                || value.file >= FILES.len()
                || value.positions.iter().any(|&n| n != DONE && n > 2048)
            {
                return Err(invalid(
                    "Source release or scope changed. Start a fresh pass.",
                ));
            }
            return Ok(value);
        }
        let mut positions = [0; FILES.len()];
        for (index, file) in FILES.iter().enumerate() {
            if !scope.intersects(file.bounds) {
                positions[index] = DONE;
            }
        }
        Ok(Self {
            release: RELEASE.into(),
            scope: signature,
            file: 0,
            positions,
        })
    }

    fn current(&self) -> Option<usize> {
        (0..FILES.len())
            .map(|offset| (self.file + offset) % FILES.len())
            .find(|&i| self.positions[i] != DONE)
    }

    fn advance(&mut self, file: usize, position: usize, total: usize) {
        self.positions[file] = if position >= total { DONE } else { position };
        self.file = if position >= total || position.is_multiple_of(FILE_QUANTUM) {
            (file + 1) % FILES.len()
        } else {
            file
        };
    }
}

fn ordered(groups: &[Group], scope: &Scope) -> Vec<usize> {
    let mut order = groups
        .iter()
        .enumerate()
        .filter(|(_, g)| scope.intersects(g.bounds))
        .map(|(idx, _)| idx)
        .collect::<Vec<_>>();
    let (x, y) = scope.bounds[0].centroid();
    let priority = |g: &Group| {
        if scope.bounds.len() == 1 {
            let (a, b) = g.bounds.centroid();
            (a - x).powi(2) + (b - y).powi(2) + g.bounds.area()
        } else {
            // Prefer large batches located in the US. Allow sparse areas to
            // advance too, without fetching worldwide data in small searches.
            let weight = if g.domestic { 1. } else { 0.5 };
            -(g.count as f64) * weight
        }
    };
    order.sort_by(|&a, &b| priority(&groups[a]).total_cmp(&priority(&groups[b])));
    order
}

pub async fn next_batch(
    client: &Client,
    categories: &[String],
    geography: &str,
    cursor: Option<&str>,
) -> AppResult<Batch> {
    let scope = Scope::parse(geography)?;
    let categories = categories
        .iter()
        .filter(|c| supports(c))
        .cloned()
        .collect::<Vec<_>>();
    if categories.is_empty() {
        return Err(invalid("No matching category in the Places taxonomy."));
    }
    let mut progress = Cursor::open(cursor, &scope, &categories, geography)?;
    let reader = Transfer::new(client);
    let mut rows = Vec::new();
    let mut area = String::new();
    if let Some(f) = progress.current() {
        let file = &FILES[f];
        let groups = parquet::index(&reader, file).await?;
        let order = ordered(&groups, &scope);
        let start = progress.positions[f];
        if start > order.len() {
            return Err(invalid("Invalid group checkpoint."));
        }
        let mut spans = Vec::new();
        let mut plan = Vec::new();
        for &idx in order.iter().skip(start).take(GROUPS_PER_PAGE) {
            let g = &groups[idx];
            let prior = spans.len();
            let parts = g.spans()?;
            if prior > 0 && prior + parts.len() > 64 {
                break;
            }
            spans.extend(parts);
            plan.push((idx, prior..spans.len()));
        }
        let end = start + plan.len();
        let body = reader.read(file, &spans).await?;
        area = format!(
            "{geography} · file {:05}, {end}/{} groups",
            file.id,
            order.len()
        );
        rows = tokio::task::spawn_blocking(move || {
            let mut results = Vec::new();
            for (idx, r) in plan {
                let section = Data {
                    group: &groups[idx],
                    spans: &spans[r.clone()],
                    bytes: &body[r],
                };
                records::decode(&section, &categories, &scope, file.id, &mut results)?;
            }
            Ok::<_, AppError>(results)
        })
        .await
        .map_err(invalid)??;
        progress.advance(f, end, order.len());
    }
    rows.sort_by_key(|(_, row)| row.website_url.is_none());
    Ok(Batch {
        area,
        rows,
        next_cursor: progress
            .current()
            .map(|_| serde_json::to_string(&progress))
            .transpose()?,
        bytes: reader.bytes(),
        warnings: vec![],
    })
}

#[cfg(test)]
mod tests;

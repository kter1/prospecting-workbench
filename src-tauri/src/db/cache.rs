//! Cached discoveries and pages, source backoff, and source capabilities.

use super::*;

pub fn cache_discoveries(
    connection: &Connection,
    cache_key: &str,
    source: &str,
    results: &[DiscoveryResult],
) -> AppResult<()> {
    connection.execute(
        "INSERT INTO discovery_cache(cache_key,source,payload_json,fetched_at) VALUES(?1,?2,?3,?4)
         ON CONFLICT(cache_key) DO UPDATE SET payload_json=excluded.payload_json,fetched_at=excluded.fetched_at",
        params![cache_key, source, serde_json::to_string(results)?, now()],
    )?;
    Ok(())
}

/// Normalized public results, age in hours, and the original evidence time.
pub type CachedDiscoveries = (Vec<DiscoveryResult>, i64, String);

pub fn cached_discoveries(
    connection: &Connection,
    cache_key: &str,
) -> AppResult<Option<CachedDiscoveries>> {
    let row: Option<(String, String)> = connection
        .query_row(
            "SELECT payload_json,fetched_at FROM discovery_cache WHERE cache_key=?1",
            params![cache_key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.map(|(json, fetched_at)| {
        let fetched = chrono::DateTime::parse_from_rfc3339(&fetched_at)
            .map_err(|_| AppError::Message("Discovery cache timestamp is invalid.".into()))?;
        let age = Utc::now()
            .signed_duration_since(fetched.with_timezone(&Utc))
            .num_hours()
            .max(0);
        Ok((serde_json::from_str(&json)?, age, fetched_at))
    })
    .transpose()
}

/// How long a cached page is reused instead of re-fetched.
pub(super) const PAGE_REUSE_HOURS: i64 = 24;
/// How long a cached page is kept at all.
pub(super) const PAGE_RETENTION_DAYS: i64 = 7;

// Earlier snapshots store an array of links without their passive contact data.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum PageLinks {
    WithContacts {
        links: Vec<String>,
        contacts: Vec<crate::research::contacts::ContactBlock>,
    },
    Plain(Vec<String>),
}

pub fn cached_page(
    connection: &Connection,
    account_id: &str,
    url: &str,
) -> AppResult<Option<FetchResult>> {
    let row = connection
        .query_row(
            "SELECT final_url,title,text,links_json,etag,modified_at,fetched_at,technologies_json,tv_form FROM page_cache WHERE account_id=?1 AND url=?2",
            params![account_id, url],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((
        final_url,
        title,
        text,
        links_json,
        etag,
        modified_at,
        fetched_at,
        technologies,
        tv_form,
    )) = row
    else {
        return Ok(None);
    };
    let fresh = chrono::DateTime::parse_from_rfc3339(&fetched_at).is_ok_and(|fetched| {
        Utc::now()
            .signed_duration_since(fetched.with_timezone(&Utc))
            .num_hours()
            < PAGE_REUSE_HOURS
    });
    let Ok(final_url) = url::Url::parse(&final_url) else {
        return Ok(None);
    };
    if !fresh {
        return Ok(None);
    }
    let (links, contact_blocks) = match serde_json::from_str(&links_json) {
        Ok(PageLinks::WithContacts { links, contacts }) => (links, Some(contacts)),
        Ok(PageLinks::Plain(links)) => (links, None),
        Err(_) => return Ok(None),
    };
    let links = links
        .iter()
        .filter_map(|link| url::Url::parse(link).ok())
        .collect();
    Ok(Some(FetchResult {
        final_url,
        title,
        text,
        links,
        contact_blocks,
        etag,
        modified_at,
        technologies: serde_json::from_str(&technologies).unwrap_or_default(),
        tv_form,
        cached_at: Some(fetched_at),
    }))
}

pub fn store_page(
    connection: &Connection,
    account_id: &str,
    url: &str,
    page: &FetchResult,
) -> AppResult<()> {
    let links = page
        .links
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let links = match &page.contact_blocks {
        Some(contacts) => PageLinks::WithContacts {
            links,
            contacts: contacts.clone(),
        },
        None => PageLinks::Plain(links),
    };
    connection.execute(
        "INSERT INTO page_cache(account_id,url,final_url,title,text,links_json,etag,modified_at,fetched_at,technologies_json,tv_form)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(account_id,url) DO UPDATE SET final_url=excluded.final_url,title=excluded.title,text=excluded.text,
           links_json=excluded.links_json,etag=excluded.etag,modified_at=excluded.modified_at,fetched_at=excluded.fetched_at,
           technologies_json=excluded.technologies_json,tv_form=excluded.tv_form",
        params![
            account_id,
            url,
            page.final_url.as_str(),
            page.title,
            page.text,
            serde_json::to_string(&links)?,
            page.etag,
            page.modified_at,
            now(),
            serde_json::to_string(&page.technologies)?,
            page.tv_form
        ],
    )?;
    Ok(())
}

pub(super) fn purge_page_cache(connection: &Connection) -> AppResult<()> {
    let cutoff = (Utc::now() - chrono::Duration::days(PAGE_RETENTION_DAYS)).to_rfc3339();
    connection.execute(
        "DELETE FROM page_cache WHERE fetched_at < ?1",
        params![cutoff],
    )?;
    Ok(())
}

pub fn set_source_backoff(
    connection: &Connection,
    source: &str,
    seconds: i64,
    message: &str,
) -> AppResult<()> {
    let not_before = (Utc::now() + Duration::seconds(seconds.clamp(1, 86_400))).to_rfc3339();
    connection.execute(
        "INSERT INTO source_backoff(source,not_before,last_error) VALUES(?1,?2,?3)
         ON CONFLICT(source) DO UPDATE SET not_before=excluded.not_before,last_error=excluded.last_error",
        params![source, not_before, message.chars().take(500).collect::<String>()],
    )?;
    Ok(())
}

pub fn source_backoff(connection: &Connection, source: &str) -> AppResult<Option<String>> {
    connection.query_row(
        "SELECT last_error FROM source_backoff WHERE source=?1 AND datetime(not_before)>datetime('now')",
        params![source],
        |row| row.get(0),
    ).optional().map_err(AppError::from)
}

pub fn source_capabilities(connection: &Connection) -> AppResult<Vec<SourceCapability>> {
    let searxng = connection
        .query_row(
            "SELECT value FROM settings WHERE key='searxng_url'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .is_some();
    Ok(vec![
        capability(
            "overpass",
            "OpenStreetMap Overpass",
            &["discover"],
            false,
            true,
            "Bounded, cached samples of businesses with a mapped physical premise, with OpenStreetMap attribution.",
        ),
        capability(
            "wikidata",
            "Open reference data (Wikidata)",
            &["discover"],
            false,
            true,
            "U.S. organizations of any described type that publish a website. Covers firms with no physical premise, which the map cannot reach.",
        ),
        capability(
            "company_web",
            "Company websites",
            &["refresh"],
            false,
            true,
            "Public pages, sitemaps, feeds, careers, leadership, and press pages.",
        ),
        capability(
            "sec",
            "SEC EDGAR",
            &["discover", "refresh"],
            false,
            true,
            "Public company records and filings.",
        ),
        capability(
            "usaspending",
            "USAspending",
            &["discover", "refresh"],
            false,
            true,
            "Federal award recipients and public award records.",
        ),
        capability(
            "gdelt",
            "GDELT",
            &["refresh"],
            false,
            true,
            "Recent public news coverage.",
        ),
        capability(
            "github",
            "GitHub",
            &["refresh"],
            false,
            true,
            "Unauthenticated public organization activity; rate limits apply.",
        ),
        capability(
            "greenhouse",
            "Greenhouse",
            &["refresh"],
            false,
            true,
            "Unauthenticated public job-board pages and endpoints.",
        ),
        capability(
            "lever",
            "Lever",
            &["refresh"],
            false,
            true,
            "Public job-board pages and postings.",
        ),
        capability(
            "searxng",
            "Local SearXNG",
            &["discover"],
            true,
            searxng,
            "Optional. Configure a local instance; the core workflow does not require it.",
        ),
    ])
}

pub(super) fn capability(
    id: &str,
    name: &str,
    modes: &[&str],
    requires_configuration: bool,
    enabled: bool,
    detail: &str,
) -> SourceCapability {
    SourceCapability {
        id: id.into(),
        name: name.into(),
        modes: modes.iter().map(|item| (*item).into()).collect(),
        requires_configuration,
        enabled,
        detail: detail.into(),
    }
}

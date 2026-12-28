//! Explicit US filing and procurement markets. A filing or an award is
//! evidence of a registry listing, never a verified business contact.
//! https://www.sec.gov/search-filings/edgar-application-programming-interfaces
//! https://api.usaspending.gov/api/v2/search/spending_by_category/recipient/
use crate::{
    error::{AppError, AppResult},
    matcher,
    models::DiscoveryResult,
    overture::Batch,
    regions, safety,
};
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const CODES: &str = "AL AK AZ AR CA CO CT DE DC FL GA HI ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE NV NH NJ NM NY NC ND OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY";
const RECIPIENTS: &str =
    "https://api.usaspending.gov/api/v2/search/spending_by_category/recipient/";
const TICKERS: &str = "https://www.sec.gov/files/company_tickers.json";
const MAX: usize = 5 * 1024 * 1024;

fn invalid(msg: &str) -> AppError {
    AppError::Message(msg.into())
}
fn clean(v: &Value) -> Option<&str> {
    let name = v.as_str()?.trim();
    (name.len() <= 300
        && name.chars().any(char::is_alphanumeric)
        && !name.chars().any(char::is_control)
        && !safety::looks_like_embedded_instruction(name))
    .then_some(name)
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    source: String,
    geography: String,
    after: u64,
    end: chrono::NaiveDate,
    first: Option<String>,
}
impl Cursor {
    fn open(source: &str, geo: &str, cursor: Option<&str>) -> AppResult<Self> {
        let end = chrono::Utc::now().date_naive() - chrono::Duration::days(1);
        let Some(raw) = cursor else {
            return Ok(Self {
                source: source.into(),
                geography: geo.into(),
                after: 0,
                end,
                first: None,
            });
        };
        let v: Self = serde_json::from_str(raw)?;
        if v.geography != geo
            || v.source != source
            || v.after == 0
            || v.after > 9_999_999_999
            || v.end > end
            || v.end < chrono::NaiveDate::from_ymd_opt(2009, 1, 1).unwrap()
        {
            return Err(invalid(
                "Federal source or area changed. Start a new search.",
            ));
        }
        Ok(v)
    }
}

async fn request(builder: RequestBuilder, batch: &mut Batch) -> AppResult<Value> {
    let mut result = builder.send().await?;
    if result.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry = result
            .headers()
            .get("retry-after")
            .and_then(|h| h.to_str().ok())
            .and_then(|v| {
                v.parse::<u64>().ok().or_else(|| {
                    chrono::DateTime::parse_from_rfc2822(v).ok().map(|ts| {
                        ts.signed_duration_since(chrono::Utc::now())
                            .num_seconds()
                            .max(1) as u64
                    })
                })
            })
            .unwrap_or(60)
            .clamp(1, 86400);
        let source = if result.url().host_str() == Some("api.usaspending.gov") {
            "usaspending"
        } else {
            "sec"
        };
        return Err(AppError::Message(format!(
            "RATE_LIMIT:{source}:{retry}:The source requested a pause of {retry} seconds."
        )));
    }
    if result.status() == reqwest::StatusCode::FORBIDDEN
        && matches!(
            result.url().host_str(),
            Some("www.sec.gov" | "data.sec.gov")
        )
    {
        return Err(invalid("SEC EDGAR declined automated access (HTTP 403). Progress is saved. Retry later or check SEC fair-access requirements."));
    }
    if !result.status().is_success() {
        return Err(AppError::Message(format!(
            "Federal source returned HTTP {}.",
            result.status()
        )));
    }
    let mut body = Vec::new();
    while let Some(bytes) = result.chunk().await? {
        if body.len() + bytes.len() > MAX {
            return Err(invalid("Federal response too large."));
        }
        batch.bytes += bytes.len() as u64;
        body.extend_from_slice(&bytes);
    }
    Ok(serde_json::from_slice(&body)?)
}

fn record(
    source: &str,
    id: String,
    name: &str,
    url: String,
    location: String,
    reason: String,
) -> DiscoveryResult {
    DiscoveryResult {
        source: source.into(),
        external_id: Some(id.clone()),
        source_external_id: Some(id),
        source_url: url,
        company_name: name.into(),
        location: Some(location),
        reason,
        domain: None,
        website_url: None,
        provenance: None,
        business_phone: None,
        identity_confidence: Some("high".into()),
    }
}

// Use a sorted, unique list of issuers. An offset into the SEC ticker file
// would drift on every reordering and count multiple share classes.
struct Index {
    at: Instant,
    ids: Arc<Vec<u64>>,
}
static INDEX: Mutex<Option<Index>> = Mutex::new(None);
fn issuers(data: &Value) -> AppResult<Vec<u64>> {
    let mut ids = data
        .as_object()
        .ok_or_else(|| invalid("Invalid SEC ticker file."))?
        .values()
        .filter_map(|row| row["cik_str"].as_u64())
        .filter(|id| (1..=9_999_999_999).contains(id))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Err(invalid("SEC ticker file had no issuer IDs."));
    }
    Ok(ids)
}

async fn index(client: &Client, batch: &mut Batch) -> AppResult<Arc<Vec<u64>>> {
    if let Ok(cache) = INDEX.lock() {
        if let Some(hit) = cache
            .as_ref()
            .filter(|i| i.at.elapsed() < Duration::from_secs(3600))
        {
            return Ok(hit.ids.clone());
        }
    }
    let ids = Arc::new(issuers(&request(client.get(TICKERS), batch).await?)?);
    if let Ok(mut cache) = INDEX.lock() {
        *cache = Some(Index {
            at: Instant::now(),
            ids: ids.clone(),
        })
    }
    Ok(ids)
}

fn submission(id: u64, item: &Value, geo: &str) -> Option<DiscoveryResult> {
    if item["cik"]
        .as_u64()
        .or_else(|| item["cik"].as_str()?.parse::<u64>().ok())?
        != id
    {
        return None;
    }
    let address = &item["addresses"]["business"];
    let code = address["stateOrCountry"].as_str()?;
    if !CODES.split_whitespace().any(|s| s == code) {
        return None;
    }
    let state = regions::place(code)?.state;
    let city = clean(&address["city"])?;
    let location = format!("{city}, {state}, United States");
    if let Some(want) = regions::place(geo) {
        if want.state != state
            || (want.metro.is_some() && regions::place(&location)?.metro != want.metro)
            || regions::requested_city(geo).is_some_and(|s| s != matcher::normalized(city))
        {
            return None;
        }
    }
    let form = item["filings"]["recent"]["form"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|f| {
            matches!(
                *f,
                "10-K" | "10-Q" | "20-F" | "40-F" | "10-K/A" | "10-Q/A" | "20-F/A" | "40-F/A"
            )
        })?;
    let industry = clean(&item["sicDescription"]).unwrap_or("Industry unspecified");
    Some(record(
        "SEC EDGAR",
        format!("{id:010}"),
        clean(&item["name"])?,
        format!("https://www.sec.gov/edgar/browse/?CIK={id:010}&owner=exclude"),
        location,
        format!("Public company with a recent {form} filing. CIK {id:010}. {industry}."),
    ))
}

fn scope(geo: &str) -> AppResult<(Value, String)> {
    let Some(p) = regions::place(geo) else {
        return match matcher::normalized(geo).as_str() {
            ""
            | "us"
            | "usa"
            | "u s"
            | "united states"
            | "united states of america"
            | "america"
            | "nationwide" => Ok((json!({"country":"USA"}), "United States".into())),
            _ => Err(invalid(
                "Choose a US city and state, state or United States.",
            )),
        };
    };
    let state = CODES
        .split_whitespace()
        .find(|s| regions::place(s).is_some_and(|x| x.state == p.state))
        .ok_or_else(|| invalid("Unknown US state."))?;
    let mut place = json!({"country":"USA","state":state});
    let mut area = format!("{}, United States", p.state);
    if let Some(city) = regions::requested_city(geo)
        .or_else(|| p.metro.map(|s| s.trim_end_matches(" metro").to_owned()))
    {
        let city = match city.as_str() {
            "Washington DC" => "Washington",
            "Dallas-Fort Worth" if matcher::normalized(geo).contains("fort worth") => "Fort Worth",
            "Dallas-Fort Worth" => "Dallas",
            "San Francisco Bay Area" => "San Francisco",
            "Riverside-San Bernardino" if matcher::normalized(geo).contains("san bernardino") => {
                "San Bernardino"
            }
            "Riverside-San Bernardino" => "Riverside",
            "Minneapolis-St. Paul" if matcher::normalized(geo).contains("paul") => "Saint Paul",
            "Minneapolis-St. Paul" => "Minneapolis",
            _ => &city,
        };
        place["city"] = json!(city.to_uppercase());
        area = format!("{city}, {area}");
    }
    Ok((place, area))
}

fn recipient(item: &Value, area: &str, start: &str, end: &str) -> Option<DiscoveryResult> {
    let id = item["recipient_id"].as_str()?;
    let (hash, level) = id.rsplit_once('-')?;
    if !matches!(level, "C" | "P" | "R") || uuid::Uuid::parse_str(hash).ok()?.to_string() != hash {
        return None;
    }
    let name = clean(&item["name"])?;
    if matches!(
        name,
        "MULTIPLE RECIPIENTS" | "REDACTED" | "INDIVIDUAL RECIPIENT"
    ) {
        return None;
    }
    let amount = item["amount"].as_f64()?;
    if amount <= 0. {
        return None;
    }
    Some(record("USAspending",id.into(),name,format!("https://www.usaspending.gov/recipient/{id}/latest"),
        area.into(),format!("Federal prime contract recipient. Net contract obligations of ${amount:.0} from {start} through {end}. Recipient location filter: {area}.")))
}

fn collect_recipients(
    payload: &Value,
    cursor: &mut Cursor,
    batch: &mut Batch,
    start: &str,
) -> AppResult<bool> {
    let meta = &payload["page_metadata"];
    let rows = payload["results"]
        .as_array()
        .ok_or_else(|| invalid("Missing recipient list."))?;
    let more = meta["hasNext"]
        .as_bool()
        .ok_or_else(|| invalid("Missing USAspending page information."))?;
    let first = rows
        .iter()
        .find_map(|r| r["recipient_id"].as_str())
        .map(str::to_owned);
    if payload["category"] != "recipient"
        || meta["page"] != cursor.after + 1
        || (more && rows.is_empty())
        || (first.is_some() && first == cursor.first)
    {
        return Err(invalid("USAspending returned a repeated or invalid page."));
    }
    cursor.first = first;
    cursor.after += 1;
    let end = cursor.end.to_string();
    for row in rows {
        if let Some(r) = recipient(row, &batch.area, start, &end) {
            batch.rows.push(("federal_supplier".into(), r))
        }
    }
    Ok(more)
}

pub(super) async fn fetch(
    client: &Client,
    source: &str,
    geography: &str,
    target: &str,
    cursor: Option<&str>,
) -> AppResult<Batch> {
    let (location, area) = scope(geography)?;
    let mut cursor = Cursor::open(source, geography, cursor)?;
    let mut batch = Batch {
        rows: Vec::new(),
        area,
        bytes: 0,
        warnings: Vec::new(),
        next_cursor: None,
    };
    let more = match (source, target) {
        ("sec", "public_company") => {
            batch.area = geography.to_owned();
            let ids = index(client, &mut batch).await?;
            let offset = ids.partition_point(|id| *id <= cursor.after);
            for &id in ids.iter().skip(offset).take(6) {
                // Well below SEC's limit of 10 requests/s. The scale runner
                // serializes all public connector batches across projects.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let url = format!("https://data.sec.gov/submissions/CIK{id:010}.json");
                let item = request(client.get(url), &mut batch).await?;
                if let Some(r) = submission(id, &item, geography) {
                    batch.rows.push((target.into(), r))
                }
                cursor.after = id;
            }
            ids.last().is_some_and(|id| *id > cursor.after)
        }
        ("usaspending", "federal_supplier") => {
            // Freeze the period throughout pagination, including after restart.
            let start = (cursor.end - chrono::Duration::days(364)).to_string();
            let args = json!({"filters":{"time_period":[{"start_date":start,"end_date":cursor.end}],
                "award_type_codes":["A","B","C","D"],"recipient_locations":[location]},
                "category":"recipient","page":cursor.after+1,"limit":100,"spending_level":"transactions"});
            let data = request(
                client
                    .post(RECIPIENTS)
                    .timeout(Duration::from_secs(60))
                    .json(&args),
                &mut batch,
            )
            .await?;
            collect_recipients(&data, &mut cursor, &mut batch, &start)?
        }
        _ => return Err(invalid("Unrecognized federal discovery target.")),
    };
    if more {
        batch.next_cursor = Some(serde_json::to_string(&cursor)?)
    }
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_uses_distinct_ciks_real_business_locations_and_reporting_forms() {
        let tickers =
            json!({"a":{"cik_str":801},"b":{"cik_str":8},"c":{"cik_str":801},"d":{"cik_str":-1}});
        assert_eq!(issuers(&tickers).unwrap(), vec![8, 801]);
        let mut item = json!({"cik":"0000000801","name":"Example Corp","addresses":{"business":{"stateOrCountry":"CO","city":"DENVER"}},"filings":{"recent":{"form":["8-K","10-Q"]}}});
        let r = submission(801, &item, "Denver, Colorado").unwrap();
        assert!(r.website_url.is_none() && r.domain.is_none());
        assert_eq!(r.source_external_id.as_deref(), Some("0000000801"));
        assert!(r.reason.contains("10-Q"));
        assert!(submission(802, &item, "United States").is_none());
        assert!(submission(801, &item, "Durango, CO").is_none());
        assert!(submission(801, &item, "New York").is_none());
        item["addresses"]["business"]["stateOrCountry"] = json!("A0");
        assert!(submission(801, &item, "United States").is_none());
        item["addresses"]["business"]["stateOrCountry"] = json!("CO");
        item["filings"]["recent"]["form"] = json!(["8-K"]);
        assert!(submission(801, &item, "United States").is_none());
    }

    #[test]
    fn contracts_skip_aggregates_guard_scope_and_reject_repeated_pages() {
        let geo = "Denver, CO";
        let (filter, area) = scope(geo).unwrap();
        assert_eq!(
            filter,
            json!({"country":"USA","state":"CO","city":"DENVER"})
        );
        assert!(scope("Japan").is_err());
        let mut cursor = Cursor::open("usaspending", geo, None).unwrap();
        let mut page = Batch {
            rows: Vec::new(),
            area,
            bytes: 0,
            warnings: Vec::new(),
            next_cursor: None,
        };
        let mut data = json!({"category":"recipient","page_metadata":{"page":1,"hasNext":true},
         "results":[{"name":"MULTIPLE RECIPIENTS","recipient_id":null,"amount":99},
         {"name":"Sample Firm","recipient_id":"005a8812-bab5-2780-533b-b62c33271882-C","amount":500},
         {"name":"Bad ID","recipient_id":"test/../abc","amount":300}]});
        assert!(collect_recipients(&data, &mut cursor, &mut page, "2025-01-01").unwrap());
        assert_eq!(page.rows.len(), 1);
        let (key, r) = &page.rows[0];
        assert_eq!(key, "federal_supplier");
        assert!(r.website_url.is_none() && r.domain.is_none());
        assert!(r
            .source_url
            .starts_with("https://www.usaspending.gov/recipient/"));
        let raw = serde_json::to_string(&cursor).unwrap();
        assert!(Cursor::open("usaspending", "Boston, MA", Some(&raw)).is_err());
        assert!(Cursor::open("sec", geo, Some(&raw)).is_err());
        let mut resumed = Cursor::open("usaspending", geo, Some(&raw)).unwrap();
        data["page_metadata"]["page"] = json!(2);
        assert!(collect_recipients(&data, &mut resumed, &mut page, "2025-01-01").is_err());
    }

    #[tokio::test]
    #[ignore = "Live EDGAR submissions read, subject to SEC fair access"]
    async fn live_federal_sec() {
        let client = crate::build_client().unwrap();
        let page = fetch(&client, "sec", "United States", "public_company", None)
            .await
            .unwrap();
        assert!(page.next_cursor.is_some());
        assert!(!page.rows.is_empty());
        assert!(page
            .rows
            .iter()
            .all(|(k, r)| k == "public_company" && r.website_url.is_none()));
    }

    #[tokio::test]
    #[ignore = "Live USAspending recipient read with resume"]
    async fn live_federal_usaspending() {
        let client = crate::build_client().unwrap();
        let mut cursor = None;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..2 {
            let page = fetch(
                &client,
                "usaspending",
                "Denver, CO",
                "federal_supplier",
                cursor.as_deref(),
            )
            .await
            .unwrap();
            println!("USAspending {} rows {} bytes", page.rows.len(), page.bytes);
            assert!(!page.rows.is_empty());
            for (key, row) in page.rows {
                assert_eq!(key, "federal_supplier");
                assert!(row.website_url.is_none() && seen.insert(row.source_url));
            }
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        }
    }
}

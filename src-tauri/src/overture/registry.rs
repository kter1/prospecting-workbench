//! Business discovery and verification. Requests contain only fixed column and
//! license filters, never a lead's identity, phone, location or search text.
mod markets;
mod washington;
use super::{AppError, AppResult, DiscoveryResult};
use crate::{db, matcher, regions, safety};
pub(crate) use markets::{registry_batch, registry_lanes};
use reqwest::{Client, StatusCode};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use time::Date;
use tokio::sync::Mutex;
pub(crate) use washington::{wa_batch, wa_supported};
pub(crate) const WA_LABEL: &str = "Washington Labor & Industries";

pub(super) fn valid_phone(raw: &str) -> Option<String> {
    if !raw
        .chars()
        .all(|c| c.is_ascii_digit() || " ().-+".contains(c))
    {
        return None;
    }
    let phone = db::normalize_us_phone(raw)?;
    let n = phone.as_bytes();
    if n[2] < b'2'
        || n[5] < b'2'
        || n[2..].iter().all(|d| d == &n[2])
        || &phone[5..8] == "555" && phone[8..].starts_with("01")
    {
        return None;
    }
    Some(phone)
}
pub(super) fn postal(raw: &str) -> Option<&str> {
    let zip = raw.trim().split('-').next()?;
    (zip.len() == 5 && zip.bytes().all(|b| b.is_ascii_digit())).then_some(zip)
}
pub(super) fn address_key(raw: &str) -> Option<String> {
    let normalized = matcher::normalized(raw);
    if !normalized
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_digit)
        || normalized.split_whitespace().count() < 2
    {
        return None;
    }
    let key = normalized
        .split_whitespace()
        .map(|v| match v {
            "street" => "st",
            "road" => "rd",
            "avenue" => "ave",
            "boulevard" => "blvd",
            "drive" => "dr",
            "suite" => "ste",
            "highway" => "hwy",
            "lane" => "ln",
            "court" => "ct",
            "north" => "n",
            "south" => "s",
            "east" => "e",
            "west" => "w",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!("{:x}", Sha256::digest(key)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Ny,
    Wa,
    Or,
    Ca,
}
impl Source {
    fn label(self) -> &'static str {
        match self {
            Self::Ny => "NYC Department of Buildings",
            Self::Wa => WA_LABEL,
            Self::Or => "Oregon Construction Contractors Board",
            Self::Ca => "California Contractors State License Board",
        }
    }
    fn citation(self) -> &'static str {
        match self {
            Self::Ny => {
                "https://data.cityofnewyork.us/Housing-Development/DOB-License-Info/t8hj-ruu2"
            }
            Self::Wa => "https://data.wa.gov/Labor/L-I-Contractor-License-Data-General/m8qx-ubtq",
            Self::Or => "https://data.oregon.gov/business/CCB-Active-Licenses/g77e-6bhs",
            Self::Ca => "https://www.cslb.ca.gov/OnlineServices/DataPortal/ContractorList",
        }
    }
    fn state(self) -> &'static str {
        match self {
            Self::Ny => "NY",
            Self::Wa => "WA",
            Self::Or => "OR",
            Self::Ca => "CA",
        }
    }
    fn query(self) -> Option<(&'static str, &'static str, &'static str)> {
        Some(match self{
        Self::Ny=>("https://data.cityofnewyork.us/resource/t8hj-ruu2.csv",
            "license_sl_no,license_type,license_status,business_name,business_house_number,business_street_name,license_business_city,business_state,business_zip_code,business_phone_number",
            "license_type='MASTER PLUMBER' AND license_status='ACTIVE' AND business_state='NY'"),
        // Explicitly exclude individual registrations at the source. No principals.
        Self::Wa=>("https://data.wa.gov/resource/m8qx-ubtq.csv",
            "businessname,contractorlicensenumber,contractorlicensetypecode,address1,city,state,zip,phonenumber,licenseexpirationdate,businesstypecode,specialtycode1,specialtycode2,statuscode,ubi,licenseeffectivedate",
            "state='WA' AND statuscode='A' AND businesstypecode IN ('L','C','P','M') AND (contractorlicensetypecode='PC' OR (contractorlicensetypecode='CC' AND (specialtycode1='SM' OR specialtycode2='SM')))"),
        Self::Or=>("https://data.oregon.gov/resource/g77e-6bhs.csv",
            "license_number,license_type,lic_exp_date,full_name,address,city,state,zip_code,phone_number",
            "state='OR' AND license_type IN ('RSC','CSC1','CSC2','CGC1','CGC2','RGC') AND (upper(full_name) LIKE '%PLUMB%' OR upper(full_name) LIKE '%HVAC%' OR upper(full_name) LIKE '%HEATING%' OR upper(full_name) LIKE '%COOLING%' OR upper(full_name) LIKE '%AIR CONDITION%')"),
        Self::Ca=>return None
    })
    }
}
struct Entry {
    id: String,
    operator_id: Option<String>,
    name: String,
    city: String,
    phone: Option<String>,
    address: Option<String>,
    zip: Option<String>,
    class: String,
    expiration: Option<Date>,
    plumber: bool,
    hvac: bool,
}
type Index = HashMap<(String, String), Vec<Entry>>;
fn key(name: &str) -> String {
    matcher::normalized(name)
        .split_whitespace()
        .filter(|s| {
            !matches!(
                *s,
                "inc"
                    | "corporation"
                    | "corp"
                    | "company"
                    | "co"
                    | "llc"
                    | "llp"
                    | "ltd"
                    | "and"
                    | "incorporated"
            )
        })
        .collect()
}

fn normalized_date(s: &str) -> Option<Date> {
    let date = s.split('T').next()?;
    crate::dates::iso(date)
        .or_else(|_| {
            Date::parse(
                date,
                time::macros::format_description!("[month padding:none]/[day padding:none]/[year]"),
            )
        })
        .ok()
}

fn error(message: &str) -> AppError {
    AppError::Message(format!("Public contractor register: {message}"))
}

fn parse(source: Source, body: &[u8]) -> AppResult<Index> {
    let mut csv = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(body);
    let headers = csv
        .headers()
        .map_err(|_| error("Missing CSV header."))?
        .iter()
        .map(key)
        .collect::<Vec<_>>();
    let mut rows = Index::new();
    let ubi = headers.iter().position(|name| name == "ubi");
    let effective = headers
        .iter()
        .position(|name| name == "licenseeffectivedate");
    if source == Source::Wa && (ubi.is_none() || effective.is_none()) {
        return Err(error(
            "Missing Washington business identifier or effective date column.",
        ));
    }
    let mut raw = csv::ByteRecord::new();
    let mut count = 0;
    let today = time::OffsetDateTime::now_utc().date();
    // Resolve column names once. CSLB files use display labels, state portals
    // use the machine names in each fixed projection.
    let schema = match source {
        Source::Ny => [
            "license_sl_no",
            "business_name",
            "license_business_city",
            "business_state",
            "business_zip_code",
            "business_phone_number",
            "business_street_name",
            "license_type",
            "license_status",
            "",
            "business_house_number",
            "",
            "",
        ],
        Source::Wa => [
            "contractorlicensenumber",
            "businessname",
            "city",
            "state",
            "zip",
            "phonenumber",
            "address1",
            "contractorlicensetypecode",
            "statuscode",
            "licenseexpirationdate",
            "businesstypecode",
            "specialtycode1",
            "specialtycode2",
        ],
        Source::Or => [
            "license_number",
            "full_name",
            "city",
            "state",
            "zip_code",
            "phone_number",
            "address",
            "license_type",
            "",
            "lic_exp_date",
            "",
            "",
            "",
        ],
        Source::Ca => [
            "license number|license",
            "business name",
            "city",
            "state",
            "zip|zip code",
            "business phone|telephone|phone|business phone number",
            "mailing address|address",
            "classifications|classification",
            "primary status|license status|status",
            "expiration date|expire date",
            "business type|entity",
            "",
            "",
        ],
    };
    let fields = schema.map(|column| {
        column
            .split('|')
            .find_map(|alias| headers.iter().position(|x| x == &key(alias)))
    });
    if schema
        .iter()
        .zip(fields)
        .any(|(name, index)| !name.is_empty() && index.is_none())
    {
        return Err(error("Unexpected contractor file columns."));
    }
    while csv
        .read_byte_record(&mut raw)
        .map_err(|_| error("Malformed CSV row."))?
    {
        count += 1;
        if count
            > if source == Source::Ca {
                600_000
            } else {
                10_000
            }
        {
            return Err(error("Directory exceeded its row budget."));
        }
        let get = |index: usize| {
            fields[index]
                .and_then(|n| raw.get(n))
                .and_then(|v| std::str::from_utf8(v).ok())
                .unwrap_or("")
                .trim()
        };
        let (id, name, city, state, zip, phone, street, class, status, expires, extra) = (
            get(0),
            get(1),
            get(2),
            get(3),
            get(4),
            get(5),
            get(6),
            get(7),
            get(8),
            get(9),
            get(10),
        );
        if state != source.state()
            || name.is_empty()
            || city.is_empty()
            || id.is_empty()
            || name.len() > 240
            || city.len() > 90
            || id.len() > 50
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"*-".contains(&b))
            || safety::looks_like_embedded_instruction(name)
        {
            continue;
        }
        let expiration = normalized_date(expires);
        if source != Source::Ny && !expiration.is_some_and(|e| e >= today) {
            continue;
        }
        if source == Source::Wa
            && !effective
                .and_then(|idx| raw.get(idx))
                .and_then(|v| std::str::from_utf8(v).ok())
                .and_then(normalized_date)
                .is_some_and(|d| d <= today)
        {
            continue;
        }
        let (plumber, hvac) = match source {
            Source::Ny if status == "ACTIVE" && class == "MASTER PLUMBER" => (true, false),
            Source::Wa if status == "A" && matches!(extra, "L" | "C" | "P" | "M") => {
                // Exclude pump-only, well-only and backflow-only specialties.
                (
                    class == "PC" && matches!(get(11), "01" | "02" | "04"),
                    class == "CC" && (get(11) == "SM" || get(12) == "SM"),
                )
            }
            Source::Ca
                if status.eq_ignore_ascii_case("active")
                    && !extra.to_lowercase().contains("sole") =>
            {
                let codes = class.to_ascii_uppercase().replace('-', "");
                let has = |v| {
                    codes
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|x| x == v)
                };
                (has("C36"), has("C20"))
            }
            Source::Or if matches!(class, "RSC" | "CSC1" | "CSC2" | "CGC1" | "CGC2" | "RGC") => {
                let lower = name.to_ascii_lowercase();
                (
                    lower.contains("plumb"),
                    ["hvac", "heating", "cooling", "air condition"]
                        .iter()
                        .any(|s| lower.contains(s)),
                )
            }
            _ => continue,
        };
        if !plumber && !hvac {
            continue;
        }
        let normalized = matcher::normalized(name);
        // A DOB entry is attached to an individual license. Only a clearly
        // identifiable business with its own business phone can be surfaced.
        if matches!(source, Source::Ny | Source::Or)
            && !normalized.split_whitespace().any(|v| {
                matches!(
                    v,
                    "llc"
                        | "corp"
                        | "corporation"
                        | "company"
                        | "inc"
                        | "incorporated"
                        | "llp"
                        | "limited"
                )
            })
        {
            continue;
        }
        let address = if source == Source::Ny {
            address_key(&format!("{extra} {street}"))
        } else {
            address_key(street)
        };
        let name_key = key(name);
        if name_key.len() < 5 && (source != Source::Wa || name_key.is_empty()) {
            continue;
        }
        rows.entry((name_key, matcher::normalized(city)))
            .or_default()
            .push(Entry {
                id: id.into(),
                operator_id: match source {
                    Source::Wa => ubi
                        .and_then(|idx| raw.get(idx))
                        .and_then(|v| std::str::from_utf8(v).ok())
                        .filter(|v| {
                            v.len() == 9
                                && v.bytes().all(|b| b.is_ascii_digit())
                                && *v != "000000000"
                        })
                        .map(String::from),
                    Source::Ca | Source::Or => Some(id.into()),
                    Source::Ny => None, // master plumber license belongs to an individual
                },
                name: name.into(),
                city: city.into(),
                phone: valid_phone(phone),
                address,
                zip: postal(zip).map(String::from),
                class: if source == Source::Wa {
                    format!("{class} {}", if hvac { "SM" } else { get(11) })
                } else {
                    class.into()
                },
                expiration,
                plumber,
                hvac,
            });
    }
    if rows.is_empty() {
        return Err(error("No usable active business rows."));
    }
    // A single CCB license can have residential and commercial rows.
    // Keep both classifications on the same office, never two phone votes.
    if source == Source::Or {
        for entries in rows.values_mut() {
            entries.sort_unstable_by(|a, b| {
                (&a.id, &a.address, &a.class).cmp(&(&b.id, &b.address, &b.class))
            });
            entries.dedup_by(|later, first| {
                if later.id != first.id
                    || later.name != first.name
                    || later.address != first.address
                    || later.zip != first.zip
                    || later.expiration != first.expiration
                {
                    return false;
                }
                if later.phone != first.phone {
                    first.phone = None;
                }
                if !first.class.split(", ").any(|s| s == later.class) {
                    first.class.push_str(", ");
                    first.class.push_str(&later.class);
                }
                true
            });
        }
    }
    if source == Source::Wa {
        washington::suppress_shared_numbers(&mut rows);
    }
    Ok(rows)
}

struct Cached {
    when: Instant,
    outcome: Result<(Arc<Index>, String), String>,
}
static NY: Mutex<Option<Cached>> = Mutex::const_new(None);
static WA: Mutex<Option<Cached>> = Mutex::const_new(None);
static OR: Mutex<Option<Cached>> = Mutex::const_new(None);
static CA: Mutex<Option<Cached>> = Mutex::const_new(None);

async fn load(source: Source, client: &Client) -> AppResult<(Index, u64, String)> {
    if source == Source::Ca {
        // CSLB uses an interactive public portal. A user-provided official
        // Master CSV is the only supported path. Never automate its forms.
        return tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let path = std::env::var_os("PROSPECTOR_CSLB_LICENSE_MASTER_CSV")
                .ok_or_else(|| error("Missing CSLB file."))?;
            let file =
                std::fs::File::open(path).map_err(|_| error("Cannot open CSLB master CSV."))?;
            const MAX: u64 = 160 * 1024 * 1024;
            let meta = file.metadata()?;
            if !meta.is_file()
                || meta.len() > MAX
                || !meta
                    .modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d < Duration::from_secs(30 * 86400))
            {
                return Err(error("Choose a recent CSLB master CSV under 160 MiB."));
            }
            let mut body = Vec::new();
            file.take(MAX + 1).read_to_end(&mut body)?;
            if body.len() as u64 > MAX {
                return Err(error("CSLB file too large."));
            }
            Ok((
                parse(source, &body)?,
                0,
                crate::dates::stamp(time::OffsetDateTime::from(meta.modified()?)),
            ))
        })
        .await
        .map_err(|_| error("CSLB parse interrupted."))?;
    }
    let (url, columns, condition) = source
        .query()
        .ok_or_else(|| error("Unsupported dataset."))?;
    let mut response = client
        .get(url)
        .query(&[
            ("$select", columns),
            ("$where", condition),
            ("$limit", "10001"),
        ])
        .timeout(Duration::from_secs(18))
        .send()
        .await?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        {
            let retry = response
                .headers()
                .get("retry-after")
                .and_then(|s| s.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(3600)
                .max(3600);
            let lane = match source {
                Source::Wa => "wa_li",
                Source::Or => "or_ccb",
                Source::Ny => "ny_dob",
                Source::Ca => "ca_cslb",
            };
            return Err(AppError::Message(format!(
                "RATE_LIMIT:{lane}:{retry}:The register asked us to wait before retrying."
            )));
        }
    }
    const MAX: usize = 8 * 1024 * 1024;
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX as u64)
    {
        return Err(error("Public file unavailable or oversized."));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > MAX {
            return Err(error("Public file exceeded transfer limit."));
        }
        body.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || Ok((parse(source, &body)?, body.len() as u64, db::now())))
        .await
        .map_err(|_| error("Registry verification interrupted."))?
}

async fn cached(source: Source, client: &Client) -> AppResult<(Arc<Index>, u64, String)> {
    let state = match source {
        Source::Ny => &NY,
        Source::Wa => &WA,
        Source::Or => &OR,
        Source::Ca => &CA,
    };
    let mut cache = state.lock().await;
    if let Some(v) = cache.as_ref() {
        let ttl = match &v.outcome {
            Ok(_) => 6 * 3600,
            Err(msg) => msg
                .strip_prefix("RATE_LIMIT:")
                .and_then(|s| s.split(':').nth(1)?.parse().ok())
                .unwrap_or(3600),
        };
        if v.when.elapsed() < Duration::from_secs(ttl) {
            return v
                .outcome
                .clone()
                .map(|(index, checked)| (index, 0, checked))
                .map_err(AppError::Message);
        }
    }
    let mut bytes = 0;
    let outcome = load(source, client)
        .await
        .map(|(index, length, checked)| {
            bytes = length;
            (Arc::new(index), checked)
        })
        .map_err(|e| e.to_string());
    *cache = Some(Cached {
        when: Instant::now(),
        outcome: outcome.clone(),
    });
    outcome
        .map(|(index, checked)| (index, bytes, checked))
        .map_err(AppError::Message)
}

fn find(
    index: &Index,
    source: Source,
    company: &str,
    city: &str,
    plumbing: bool,
    phone: Option<&str>,
    address: Option<&str>,
) -> Vec<DiscoveryResult> {
    let company_key = key(company);
    // Short names can be discovered by official business ID, but cannot
    // safely be used for a cross-provider name match.
    if company_key.len() < 5 {
        return vec![];
    }
    let Some(entries) = index.get(&(company_key, matcher::normalized(city))) else {
        return vec![];
    };
    let phone = phone.and_then(valid_phone);
    let mut matches = entries.iter().filter(|e| {
        if source == Source::Wa && e.operator_id.is_none() {
            return false;
        }
        if (plumbing && !e.plumber) || (!plumbing && !e.hvac) {
            return false;
        }
        if e.expiration
            .is_some_and(|d| d < time::OffsetDateTime::now_utc().date())
        {
            return false;
        }
        let same_phone = phone.is_some() && phone == e.phone;
        let same_address = address.is_some() && address == e.address.as_deref();
        // Do not call conflicting numbers a confirmation, even at the same address.
        if phone.is_some() && e.phone.is_some() && !same_phone {
            return false;
        }
        if address.is_some() && e.address.is_some() && !same_address {
            return false;
        }
        same_phone || same_address
    });
    let Some(e) = matches.next() else {
        return vec![];
    };
    if matches.any(|other| {
        other.operator_id != e.operator_id || other.address != e.address || other.phone != e.phone
    }) {
        return vec![];
    }
    vec![record(source, e, if plumbing { "plumber" } else { "hvac" })]
}
fn record(source: Source, e: &Entry, trade: &str) -> DiscoveryResult {
    let state = regions::place(source.state())
        .map(|s| s.state)
        .unwrap_or(source.state());
    let location = format!("{}, {state}, United States", e.city);
    let reliable = source != Source::Or;
    let label = source.label();
    let mut provenance = json!({
        "operator":e.name, "operatorId":e.operator_id, "operatorBasis":"registered_business", "sourceId":e.id, "providers":[label],
        "addressKey":e.address, "postalCode":e.zip, "classification":e.class, "category":trade,
        "expiration":e.expiration, "status":"active", "active":true,"authoritative":true,"verifiedTrade":reliable,
        "phoneIndependent": e.phone.is_some(), "facts":[]
    });
    if source == Source::Wa {
        provenance["locationBasis"] = json!("registered_mailing_address");
        provenance["operatorIdType"] = json!("WA UBI");
    }
    if e.phone.is_some() {
        provenance["phoneOrigin"] = json!(label);
        provenance["phoneUpstream"] = json!(label);
    }
    let description = if source == Source::Wa {
        "Active Washington contractor registration at mailing location"
    } else if reliable {
        "Active contractor license"
    } else {
        "Active contractor registration. Trade requires separate confirmation"
    };
    DiscoveryResult {
        provenance: Some(provenance),
        source: label.into(),
        company_name: e.name.clone(),
        domain: None,
        website_url: None,
        source_external_id: Some(e.id.clone()),
        external_id: Some(e.id.clone()),
        business_phone: e.phone.clone(),
        location: Some(location.clone()),
        identity_confidence: Some("high".into()),
        source_url: source.citation().to_owned(),
        reason: format!(
            "{description} {} ({}), {location}. Trade to check: {trade}. Public business record from {label}.",
            e.id, e.class
        ),
    }
}

pub(crate) async fn registry_lookup(
    client: &Client,
    company: &str,
    location: &str,
    trade: &str,
    phone: Option<&str>,
    address_key: Option<&str>,
) -> AppResult<Vec<DiscoveryResult>> {
    let Some(place) = regions::place(location) else {
        return Ok(vec![]);
    };
    let Some((city, _)) = location.split_once(',') else {
        return Ok(vec![]);
    };
    let lower = trade.to_ascii_lowercase();
    let plumbing = lower.contains("plumb");
    if !plumbing
        && !lower.contains("hvac")
        && !lower.contains("heating")
        && !lower.contains("air conditioning")
    {
        return Ok(vec![]);
    }
    let source = match place.state {
        "New York" if plumbing => Source::Ny,
        "Washington" => Source::Wa,
        "Oregon" => Source::Or,
        "California" if std::env::var_os("PROSPECTOR_CSLB_LICENSE_MASTER_CSV").is_some() => {
            Source::Ca
        }
        _ => return Ok(vec![]),
    };
    let (index, _, checked) = cached(source, client).await?;
    let mut results = find(&index, source, company, city, plumbing, phone, address_key);
    for r in &mut results {
        stamp_record(r, &checked);
    }
    Ok(results)
}

fn stamp_record(row: &mut DiscoveryResult, checked: &str) {
    if let Some(v) = &mut row.provenance {
        v["registryCheckedAt"] = json!(checked);
    }
}

// A direct registration must keep the same license, business id, trade,
// name and city. A transfer or an omission holds the old office for review.
fn washington_record(
    index: &Index,
    listed: &DiscoveryResult,
    checked: &str,
) -> Option<DiscoveryResult> {
    let v = listed.provenance.as_ref()?;
    let ubi = v["operatorId"].as_str()?;
    let trade = v["category"].as_str()?;
    let license = listed.source_external_id.as_deref()?;
    let city = listed.location.as_deref()?.split_once(',')?.0;
    let current = index
        .get(&(key(&listed.company_name), matcher::normalized(city)))
        .into_iter()
        .flatten()
        .find(|e| {
            e.id == license
                && e.operator_id.as_deref() == Some(ubi)
                && ((trade == "plumber" && e.plumber) || (trade == "hvac" && e.hvac))
                && e.expiration
                    .is_none_or(|d| d >= time::OffsetDateTime::now_utc().date())
        });
    let mut row = if let Some(e) = current {
        record(Source::Wa, e, trade)
    } else {
        let mut held = listed.clone();
        held.business_phone = None;
        held.provenance = Some(
            json!({"operatorId":ubi,"category":trade,"status":"unconfirmed","phoneIndependent":false}),
        );
        held.reason="The latest active register did not confirm this license and office. Checking ownership.".into();
        held
    };
    stamp_record(&mut row, checked);
    Some(row)
}

pub(crate) async fn refresh_washington(
    client: &Client,
    listed: &DiscoveryResult,
) -> AppResult<Vec<DiscoveryResult>> {
    let (index, _, checked) = cached(Source::Wa, client).await?;
    Ok(washington_record(&index, listed, &checked)
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mask_addresses_and_reject_bad_numbers() {
        assert_eq!(
            valid_phone("+1 (206) 555-0200").as_deref(),
            Some("+12065550200")
        );
        for n in [
            "+44 207 4200 3223",
            "call 206 555 0200",
            "206-555-0130",
            "0000000000",
            "206-222-3333 x40",
        ] {
            assert_eq!(valid_phone(n), None);
        }
        assert_eq!(
            address_key("123 Example Street"),
            address_key("123 EXAMPLE ST.")
        );
        assert_ne!(
            address_key("123 Example Street"),
            address_key("123 Example St Unit 2")
        );
        assert!(!address_key("123 Example Street")
            .unwrap()
            .contains("Example"));
        assert_eq!(address_key("PO Box 123"), None);
    }
    #[test]
    fn active_business_only_not_a_person_or_a_conflicting_phone() {
        let data=b"license_sl_no,license_type,license_status,business_name,business_house_number,business_street_name,license_business_city,business_state,business_zip_code,business_phone_number\n1,MASTER PLUMBER,ACTIVE,EXAMPLE PLUMBING LLC,11,TEST ST,BROOKLYN,NY,11201,2125550201\n2,MASTER PLUMBER,EXPIRED,OTHER PLUMBING LLC,21,TEST ST,BROOKLYN,NY,11201,2125550201\n3,MASTER PLUMBER,ACTIVE,EXAMPLE PERSON,22,TEST ST,BROOKLYN,NY,11201,2125550201";
        let index = parse(Source::Ny, data).unwrap();
        assert_eq!(index.len(), 1);
        let get = |city, phone, trade| {
            find(
                &index,
                Source::Ny,
                "Example Plumbing",
                city,
                trade,
                Some(phone),
                None,
            )
        };
        assert!(find(
            &index,
            Source::Ny,
            "Example Plumbing",
            "Brooklyn",
            true,
            None,
            None
        )
        .is_empty());
        assert!(find(
            &index,
            Source::Ny,
            "Example Plumbing",
            "Brooklyn",
            true,
            Some("2125550201"),
            Some("different")
        )
        .is_empty());
        assert!(get("Queens", "2125550201", true).is_empty());
        assert!(get("Brooklyn", "2125550220", true).is_empty());
        assert!(get("Brooklyn", "2125550201", false).is_empty());
        let row = get("Brooklyn", "2125550201", true).pop().unwrap();
        let v = row.provenance.unwrap();
        assert!(v["phoneIndependent"] == true && v["verifiedTrade"] == true && v["active"] == true);
        assert!(v["operatorId"].is_null());
        assert!(db::normalize_public_url(&row.source_url).is_some());
    }
    #[test]
    fn california_master_filters_status_date_and_specialty() {
        let data=b"License Number,Business Name,City,State,Zip,Business Phone,Mailing Address,Classifications,Primary Status,Expiration Date,Business Type\n11,Example HVAC Inc,Fresno,CA,93721,2095550202,12 SAMPLE,C-20,Active,12/31/2099,Corporation\n12,Expired HVAC Inc,Fresno,CA,93721,2095550203,12 SAMPLE,C20,Active,12/31/2020,Corporation\n13,Example Electric Inc,Fresno,CA,93721,2095550204,12 SAMPLE,C10,Active,12/31/2099,Corporation\n14,Suspended Plumbing Corp,Fresno,CA,93721,2095550205,12 SAMPLE,C36,Suspended,12/31/2099,Corporation";
        let index = parse(Source::Ca, data).unwrap();
        assert_eq!(index.len(), 1);
        assert_eq!(
            find(
                &index,
                Source::Ca,
                "Example HVAC",
                "Fresno",
                false,
                Some("2095550202"),
                None
            )
            .len(),
            1
        );
    }
    #[test]
    fn oregon_registration_does_not_verify_a_specialty() {
        let body=b"license_number,license_type,lic_exp_date,full_name,address,city,state,zip_code,phone_number\n10001,CGC1,09/12/2099,Example Heating LLC,21 TEST AVE,Salem,OR,97301,5035550201";
        let index = parse(Source::Or, body).unwrap();
        let r = find(
            &index,
            Source::Or,
            "Example Heating",
            "Salem",
            false,
            Some("5035550201"),
            None,
        )
        .pop()
        .unwrap();
        assert_eq!(r.provenance.unwrap()["verifiedTrade"], false);
    }
    #[test]
    fn wa_blocks_individual_registration_and_preserves_business_id() {
        let body=b"businessname,contractorlicensenumber,contractorlicensetypecode,address1,city,state,zip,phonenumber,licenseexpirationdate,businesstypecode,specialtycode1,specialtycode2,statuscode,ubi,licenseeffectivedate\nExample Heating LLC,WA1234,CC,20 SAMPLE,Seattle,WA,98101,2065550201,2099-09-01T00:00:00.000,L,SM,,A,123456789,2000-01-01\nExample Person,WA2345,PC,20 SAMPLE,Seattle,WA,98101,2065550201,2099-09-01T00:00:00.000,I,01,,A,123456778,2000-01-01";
        let index = parse(Source::Wa, body).unwrap();
        assert_eq!(index.len(), 1);
        let e = find(
            &index,
            Source::Wa,
            "Example Heating",
            "Seattle",
            false,
            Some("2065550201"),
            None,
        )
        .pop()
        .unwrap();
        assert_eq!(e.provenance.unwrap()["operatorId"], "123456789");
    }
}

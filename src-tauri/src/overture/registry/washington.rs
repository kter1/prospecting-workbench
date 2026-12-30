//! Authoritative WA contractor discovery. Share the bounded L&I extract
//! with passive matching. Only registered businesses identified by UBI
//! can enter the discovery lane. A license is evidence, not an operator.
use super::*;
use crate::overture::Batch;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const PAGE_SIZE: usize = 192;

pub(crate) fn wa_supported(geography: &str, categories: &[String]) -> bool {
    if !categories
        .iter()
        .any(|k| matches!(k.as_str(), "plumber" | "hvac"))
    {
        return false;
    }
    let g = matcher::normalized(geography);
    if matches!(
        g.as_str(),
        "" | "us"
            | "usa"
            | "u s"
            | "united states"
            | "united states of america"
            | "nationwide"
            | "america"
    ) {
        return true;
    }
    // A fallback match anywhere in the string could turn "Washington,
    // D.C." or "Washington County" into the entire state of Washington.
    let local = g
        .trim_end_matches(" united states of america")
        .trim_end_matches(" united states")
        .trim_end_matches(" usa");
    let state_suffix = matches!(
        local.split_whitespace().next_back(),
        Some("wa" | "washington")
    );
    regions::place(geography).is_some_and(|p| {
        p.state == "Washington"
            && (state_suffix || local == "washington state" || p.metro.is_some())
    })
}

// A line shared by unrelated licensees is ambiguous. Multiple registrations
// for one business are still a single source for the number.
pub(super) fn suppress_shared_numbers(index: &mut Index) {
    let conflicts = {
        let mut owners = HashMap::new();
        let mut conflicts = HashSet::new();
        for e in index.values().flatten() {
            if let Some(phone) = &e.phone {
                let ubi = e.operator_id.as_deref();
                if ubi.is_none() || owners.insert(phone, ubi).is_some_and(|other| other != ubi) {
                    conflicts.insert(phone.clone());
                }
            }
        }
        conflicts
    };
    for e in index.values_mut().flatten() {
        if e.phone.as_ref().is_some_and(|p| conflicts.contains(p)) {
            e.phone = None;
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    scope: String,
    snapshot: String,
    after: String,
}

pub(crate) async fn wa_batch(
    client: &Client,
    categories: &[String],
    geography: &str,
    cursor: Option<&str>,
) -> AppResult<Batch> {
    if !wa_supported(geography, categories) {
        return Err(error("Unsupported Washington geography or trade."));
    }
    let resume = cursor.map(serde_json::from_str::<Cursor>).transpose()?;
    let (index, bytes, checked) = cached(Source::Wa, client).await?;
    let geography = geography.to_owned();
    let categories = categories.to_vec();
    tokio::task::spawn_blocking(move || {
        page(&index, &categories, &geography, resume, bytes, PAGE_SIZE).map(|mut batch| {
            for (_, row) in &mut batch.rows {
                stamp_record(row, &checked);
            }
            batch
        })
    })
    .await
    .map_err(|_| error("Washington license processing interrupted."))?
}

fn page(
    index: &Index,
    categories: &[String],
    geography: &str,
    resume: Option<Cursor>,
    bytes: u64,
    limit: usize,
) -> AppResult<Batch> {
    let scope = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&("wa-v1", geography, categories))?)
    );
    if resume.as_ref().is_some_and(|c| {
        c.scope != scope || c.after.len() != 9 || !c.after.bytes().all(|b| b.is_ascii_digit())
    }) {
        return Err(error("Invalid Washington scope or checkpoint."));
    }
    let city = regions::requested_city(geography);
    let metro = regions::place(geography).and_then(|p| p.metro);
    let mut local = HashMap::new();
    let today = time::OffsetDateTime::now_utc().date();
    let mut eligible = Vec::new();
    for ((_, town), entries) in index {
        if city.as_ref().is_some_and(|want| want != town) {
            continue;
        }
        if let Some(label) = metro {
            if !*local.entry(town).or_insert_with(|| {
                regions::place(&format!("{town}, WA")).and_then(|p| p.metro) == Some(label)
            }) {
                continue;
            }
        }
        for e in entries {
            let Some(ubi) = e.operator_id.as_deref() else {
                continue;
            };
            if !e.expiration.is_some_and(|date| date >= today) {
                continue;
            }
            let trade = if e.plumber { "plumber" } else { "hvac" };
            if let Some(rank) = categories.iter().position(|k| k == trade) {
                eligible.push((ubi, rank, trade, e));
            }
        }
    }
    // A business licensed in multiple trades belongs to the first matching
    // approved market. Filter by location before selecting its representative.
    eligible
        .sort_unstable_by_key(|&(ubi, rank, _, e)| (ubi, rank, e.phone.is_none(), e.id.as_str()));
    eligible.dedup_by_key(|row| row.0);
    let mut digest = Sha256::new();
    for (ubi, _, _, e) in &eligible {
        digest.update(ubi);
        digest.update(&e.id);
        digest.update([0]);
    }
    let snapshot = format!("{:x}", digest.finalize());
    let mut warnings = vec![];
    let mut start = 0;
    let original = if let Some(c) = resume {
        // Keyset pagination cannot skip a surviving business when a previous
        // license expires overnight. Flag additions behind the saved key.
        start = eligible.partition_point(|row| row.0 <= c.after.as_str());
        if c.snapshot != snapshot {
            warnings.push("Washington license coverage changed while resuming. A new pass can pick up earlier additions.".into());
        }
        c.snapshot
    } else {
        snapshot
    };
    let end = (start + limit).min(eligible.len());
    let rows = eligible[start..end]
        .iter()
        .map(|&(_, _, trade, e)| (trade.to_owned(), record(Source::Wa, e, trade)))
        .collect();
    let next_cursor = if end < eligible.len() {
        Some(serde_json::to_string(&Cursor {
            scope,
            snapshot: original,
            after: eligible[end - 1].0.into(),
        })?)
    } else {
        None
    };
    Ok(Batch {
        rows,
        next_cursor,
        bytes,
        area: format!("Washington · active licensees {end}/{}", eligible.len()),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE:&str="businessname,contractorlicensenumber,contractorlicensetypecode,address1,city,state,zip,phonenumber,licenseexpirationdate,businesstypecode,specialtycode1,specialtycode2,statuscode,ubi,licenseeffectivedate
Example Plumbing LLC,ABC123,PC,11 TEST ST,Seattle,WA,98101,2065550201,2099-09-01,L,01,,A,111111111,2000-01-01
Example Heating LLC,ABC124,CC,11 TEST ST,Seattle,WA,98101,2065550201,2099-09-01,L,SM,,A,111111111,2000-01-01
Second HVAC LLC,DEF125,CC,22 TEST ST,Spokane,WA,99001,5095550202,2099-09-01,L,,SM,A,222222222,2000-01-01
Third Plumbing LLC,GHI126,PC,33 TEST ST,Spokane Valley,WA,99001,5095550202,2099-09-01,C,04,,A,333333333,2000-01-01
Individual Plumbing,JKL127,PC,44 TEST ST,Seattle,WA,98101,,2099-09-01,I,02,,A,444444444,2000-01-01
No UBI Plumbing LLC,MNO128,PC,55 TEST ST,Seattle,WA,98101,,2099-09-01,L,01,,A,000000000,2000-01-01
Expired License LLC,PQR129,PC,66 TEST ST,Seattle,WA,98101,,2020-09-01,L,01,,A,666666666,2000-01-01
Other Type LLC,STU130,EC,77 TEST ST,Seattle,WA,98101,,2099-09-01,L,SM,,A,777777777,2000-01-01
Backflow Only LLC,VWX131,PC,88 TEST ST,Seattle,WA,98101,,2099-09-01,L,30,,A,888888888,2000-01-01
Suspended LLC,YZA132,PC,99 TEST ST,Seattle,WA,98101,,2099-09-01,L,02,,S,999999999,2000-01-01
Future Plumbing LLC,BZA157,PC,99 TEST ST,Seattle,WA,98101,,2099-09-01,L,02,,A,989898989,2098-10-01";

    #[test]
    fn register_refresh_preserves_provenance_and_holds_ownership_changes() {
        let index = parse(Source::Wa, SAMPLE.as_bytes()).unwrap();
        let entry = index.values().flatten().find(|e| e.id == "ABC123").unwrap();
        let original = record(Source::Wa, entry, "plumber");
        let checked = "2026-11-20T00:00:00Z";
        let fresh = washington_record(&index, &original, checked).unwrap();
        assert_eq!(
            fresh.provenance.as_ref().unwrap()["registryCheckedAt"],
            checked
        );
        assert_eq!(fresh.business_phone, original.business_phone);
        assert_eq!(fresh.provenance.as_ref().unwrap()["active"], true);
        let transfer = parse(
            Source::Wa,
            SAMPLE.replace("111111111", "333333333").as_bytes(),
        )
        .unwrap();
        let held = washington_record(&transfer, &original, checked).unwrap();
        assert_eq!(held.business_phone, None);
        assert_eq!(held.provenance.as_ref().unwrap()["status"], "unconfirmed");
        assert!(washington_record(&index, &held, checked)
            .unwrap()
            .business_phone
            .is_some());
    }

    #[test]
    fn only_registered_local_trades() {
        let cats = vec!["hvac".into(), "plumber".into()];
        for g in [
            "US",
            "United States",
            "WA",
            "Seattle",
            "Seattle metro, Washington, United States",
            "Spokane WA",
        ] {
            assert!(wa_supported(g, &cats), "{g}");
        }
        for g in [
            "Canada",
            "Washington, DC",
            "Washington, D.C.",
            "Washington County",
            "Portland, OR",
            "Phoenix AZ",
            "Denver CO",
        ] {
            assert!(!wa_supported(g, &cats), "{g}");
        }
        assert!(!wa_supported("US", &["restaurant".into()]));
        let index = parse(Source::Wa, SAMPLE.as_bytes()).unwrap();
        let one = page(&index, &cats, "Spokane, WA", None, 100, 12).unwrap();
        assert_eq!(one.rows.len(), 1);
        assert_eq!(one.rows[0].0, "hvac");
        assert!(one.rows[0].1.business_phone.is_none());
        let metro = page(&index, &cats, "Seattle metro", None, 0, 12).unwrap();
        assert_eq!(metro.rows.len(), 1);
        assert_eq!(metro.rows[0].0, "hvac");
        assert_eq!(
            metro.rows[0].1.source_external_id.as_deref(),
            Some("ABC124")
        );
        let plumbers = page(&index, &["plumber".into()], "WA", None, 0, 12).unwrap();
        assert_eq!(plumbers.rows.len(), 2);
        let r = &plumbers.rows[0].1;
        assert!(db::normalize_public_url(&r.source_url).is_some());
        assert_eq!(r.source_external_id.as_deref(), Some("ABC123"));
        let p = r.provenance.as_ref().unwrap();
        assert_eq!(p["operatorId"], "111111111");
        assert_eq!(p["expiration"], "2099-09-01");
        assert_eq!(p["phoneOrigin"], Source::Wa.label());
        assert_eq!(p["classification"], "PC 01");
    }

    #[test]
    fn resumes_by_business_and_flags_changes() {
        let cats = vec!["plumber".into(), "hvac".into()];
        let index = parse(Source::Wa, SAMPLE.as_bytes()).unwrap();
        let first = page(&index, &cats, "US", None, 1234, 1).unwrap();
        assert_eq!(first.bytes, 1234);
        let resume = || Some(serde_json::from_str(first.next_cursor.as_ref().unwrap()).unwrap());
        let second = page(&index, &cats, "US", resume(), 0, 2).unwrap();
        assert!(second.next_cursor.is_none() && second.warnings.is_empty());
        assert_eq!(second.rows.len(), 2);
        assert!(second.rows.iter().all(|(_, r)| r.business_phone.is_none()));
        assert!(page(&index, &cats, "Seattle", resume(), 0, 2).is_err());
        assert!(page(&index, &cats[..1], "US", resume(), 0, 2).is_err());
        let update = parse(
            Source::Wa,
            SAMPLE.replace("111111111", "000000000").as_bytes(),
        )
        .unwrap();
        let second = page(&update, &cats, "US", resume(), 0, 2).unwrap();
        assert_eq!(second.rows.len(), 2);
        assert!(!second.warnings.is_empty());
    }

    #[tokio::test]
    #[ignore = "Public WA L&I registry. Aggregate counts only."]
    async fn live_wa_active_businesses() {
        let client = crate::build_client().unwrap();
        let cats = vec!["plumber".into(), "hvac".into()];
        let start = Instant::now();
        for geo in [
            "United States",
            "Seattle metro, Washington, United States",
            "Spokane WA",
        ] {
            let mut cursor = None;
            let mut seen = HashSet::new();
            let (mut pages, mut bytes, mut plumbing, mut phones) = (0, 0, 0, 0);
            loop {
                let b = wa_batch(&client, &cats, geo, cursor.as_deref())
                    .await
                    .unwrap();
                pages += 1;
                bytes += b.bytes;
                assert!(b.warnings.is_empty());
                for (k, r) in b.rows {
                    let p = r.provenance.unwrap();
                    assert!(
                        p["verifiedTrade"] == true
                            && p["authoritative"] == true
                            && p["status"] == "active"
                    );
                    assert!(p["expiration"]
                        .as_str()
                        .and_then(normalized_date)
                        .is_some_and(|e| e >= time::OffsetDateTime::now_utc().date()));
                    assert!(seen.insert(p["operatorId"].as_str().unwrap().to_owned()));
                    if geo == "Spokane WA" {
                        assert!(r.location.unwrap().to_lowercase().starts_with("spokane,"));
                    }
                    if k == "plumber" {
                        plumbing += 1;
                    } else {
                        assert!(k == "hvac");
                    }
                    if r.business_phone.is_some() {
                        phones += 1;
                        assert!(p["phoneOrigin"] == Source::Wa.label());
                    }
                }
                cursor = b.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            eprintln!("WA {geo}: {} businesses, {plumbing} plumbing, {} HVAC, {phones} with phone, {pages} pages, {bytes} bytes, cumulative {:?}",seen.len(),seen.len()-plumbing,start.elapsed());
            assert!(!seen.is_empty());
        }
    }
}

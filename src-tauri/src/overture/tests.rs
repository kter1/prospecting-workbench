use super::*;
#[tokio::test]
#[ignore = "requires anonymous access to AWS or Azure Overture releases"]
async fn live_overture_pages() {
    let client = crate::build_client().unwrap();
    for geo in ["Denver, CO", "Phoenix, AZ", "United States"] {
        let mut cursor = None;
        let cats = vec!["plumber".to_owned(), "hvac".to_owned()];
        let mut found = 0;
        for _ in 0..if geo == "United States" { 3 } else { 1 } {
            let t = std::time::Instant::now();
            let batch = next_batch(&client, &cats, geo, cursor.as_deref())
                .await
                .unwrap();
            println!(
                "{}: {} results, {} websites, {} bytes in {:?}",
                batch.area,
                batch.rows.len(),
                batch
                    .rows
                    .iter()
                    .filter(|(_, r)| r.website_url.is_some())
                    .count(),
                batch.bytes,
                t.elapsed()
            );
            if cursor.is_none() {
                let replay = next_batch(&client, &cats, geo, None).await.unwrap();
                assert_eq!(replay.bytes, 0, "same release and group should be cached");
                assert_eq!(replay.next_cursor, batch.next_cursor);
                assert_eq!(replay.rows.len(), batch.rows.len());
            }
            found += batch.rows.len();
            cursor = batch.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert!(found > 0, "{geo}");
    }
}

#[tokio::test]
#[ignore = "live transfer up to 20 batches, no lead list is saved"]
async fn live_overture_national() {
    use std::collections::{BTreeMap, HashSet};
    let client = crate::build_client().unwrap();
    let start = std::time::Instant::now();
    let mut names = HashSet::new();
    let mut domains = HashSet::new();
    let mut records = HashSet::new();
    let mut totals = BTreeMap::new();
    let mut licenses = BTreeMap::new();
    let mut states = HashSet::new();
    let mut cursor = None;
    let cats = ["plumber".to_owned(), "hvac".to_owned()];
    let mut bytes = 0;
    let mut unique = 0;
    for _ in 0..20 {
        let batch = next_batch(&client, &cats, "United States", cursor.as_deref())
            .await
            .unwrap();
        assert!(batch.warnings.is_empty(), "{:?}", batch.warnings);
        bytes += batch.bytes;
        for (category, row) in batch.rows {
            assert_eq!(row.source, SOURCE);
            assert!(row.reason.contains(RELEASE));
            let (_, license) = row.reason.rsplit_once("Licenses: ").unwrap();
            assert!(
                !license.trim_end_matches('.').is_empty(),
                "unattributed listing"
            );
            *licenses.entry(license.to_owned()).or_insert(0) += 1;
            assert!(cats.contains(&category));
            let location = row.location.unwrap();
            assert!(location.ends_with(", United States"));
            states.insert(location.rsplit(", ").nth(1).unwrap().to_owned());
            let id = row.source_external_id.unwrap();
            assert!(row.source_url.ends_with(&id));
            assert!(records.insert(id));
            let new_name = names.insert(crate::matcher::normalized(&row.company_name));
            let new_site = match row.domain {
                Some(d) => domains.insert(d),
                None => true,
            };
            if new_name && new_site {
                unique += 1;
                *totals.entry(category).or_insert(0) += 1;
            }
        }
        println!("{}: {} records, {} distinct names/sites ({:?}), {} domains, {} states, {} bytes in {:?}",
            batch.area, records.len(), unique, totals, domains.len(), states.len(), bytes, start.elapsed());
        cursor = batch.next_cursor;
        if cursor.is_none() || unique >= 2000 {
            break;
        }
    }
    assert!(unique >= 2000);
    println!("Observed licensing combinations: {licenses:?}");
    assert_eq!(totals.len(), 2);
    assert!(states.len() > 2);
}

#[test]
fn checkpoint_preserves_position_and_binds_scope_and_release() {
    let scope = Scope::parse("United States").unwrap();
    let cats = ["plumber".into(), "hvac".into()];
    let mut cursor = Cursor::open(None, &scope, &cats, "United States").unwrap();
    cursor.advance(0, 4, 32);
    assert_eq!(cursor.current(), Some(0));
    cursor.advance(0, FILE_QUANTUM, 32);
    assert_eq!(cursor.current(), Some(1));
    cursor.advance(1, 4, 4);
    let raw = serde_json::to_string(&cursor).unwrap();
    let resumed = Cursor::open(Some(&raw), &scope, &cats, "United States").unwrap();
    assert_eq!(resumed.positions, cursor.positions);
    assert_eq!(resumed.current(), Some(2));
    assert!(Cursor::open(Some(&raw), &scope, &cats, "Arizona").is_err());
    assert!(Cursor::open(Some(&raw), &scope, &cats[1..], "United States").is_err());
    assert!(Cursor::open(
        Some(&raw.replace(RELEASE, "old")),
        &scope,
        &cats,
        "United States"
    )
    .is_err());
    for i in 2..FILES.len() {
        cursor.advance(i, 0, 0);
    }
    assert_eq!(cursor.current(), Some(0));
    cursor.advance(0, 32, 32);
    assert_eq!(cursor.current(), None);
}

#[test]
fn country_state_city_and_metro_limits_are_enforced_on_records() {
    let nation = Scope::parse("US").unwrap();
    assert!(nation
        .location("CA", "CA", "Vancouver", -123., 49.)
        .is_none());
    assert!(nation
        .location("US", "DC", "Washington", -77., 38.9)
        .is_some());
    assert!(nation
        .location("US", "AK", "Adak", -176.65, 51.87)
        .is_some());
    assert!(nation
        .location("US", "US-HI", "Honolulu", -157.9, 21.3)
        .is_some());
    assert!(nation.location("US", "ZZ", "", -90., 35.).is_none());
    assert!(Scope::parse("Belgium").is_err());
    let unknown_city = Scope::parse("Durango, CO").unwrap();
    assert!(unknown_city
        .location("US", "CO", "Denver", -104.9, 39.7)
        .is_none());
    assert!(unknown_city
        .location("US", "US-CO", "Durango", -107.88, 37.27)
        .is_some());
    let metro = Scope::parse("Phoenix, AZ").unwrap();
    assert!(metro
        .location("US", "AZ", "Phoenix", -112.07, 33.45)
        .is_some());
    assert!(metro
        .location("US", "AZ", "Tucson", -110.97, 32.22)
        .is_none());
    assert!(metro
        .location("US", "CA", "Phoenix", -112.07, 33.45)
        .is_none());
}

#[test]
fn category_and_site_filters_are_conservative() {
    for key in [
        "hvac",
        "plumber",
        "lawyer",
        "dentist",
        "logistics",
        "restaurant",
        "electrician",
    ] {
        assert!(supports(key));
        assert!(crate::catalog::find(key).is_some());
    }
    for key in ["", "literary_agency", "imaginary_business"] {
        assert!(!supports(key));
    }
    for url in [
        "https://m.facebook.com/acme",
        "https://www.yelp.com/acme",
        "http://127.0.0.1",
        "file:///etc/passwd",
    ] {
        assert!(records::website(url).is_none());
    }
    assert_eq!(
        records::website("https://www.example.org/#ref").as_deref(),
        Some("https://www.example.org/")
    );
}

#[tokio::test]
#[ignore = "anonymous public source feasibility check, outputs only aggregate counts"]
async fn live_registry_feasibility() {
    use std::collections::HashSet;
    let client = crate::build_client().unwrap();
    let categories = ["plumber".into(), "hvac".into()];
    for geo in ["Seattle, WA", "Portland, OR", "New York City, NY"] {
        let mut cursor = None;
        let mut seen = HashSet::new();
        let (mut phones, mut attributable, mut records, mut same_phone, mut verified_trade) =
            (0, 0, 0, 0, 0);
        for _ in 0..8 {
            let batch = next_batch(&client, &categories, geo, cursor.as_deref())
                .await
                .unwrap();
            cursor = batch.next_cursor;
            for (category, listing) in batch.rows {
                if listing.website_url.is_some()
                    || (geo.starts_with("New York") && category != "plumber")
                    || !seen.insert(crate::matcher::normalized(&listing.company_name))
                {
                    continue;
                }
                let v = listing.provenance.unwrap();
                phones += usize::from(listing.business_phone.is_some());
                attributable += usize::from(v["phoneOrigin"].is_string());
                let matches = registry_lookup(
                    &client,
                    &listing.company_name,
                    listing.location.as_deref().unwrap(),
                    &category,
                    listing.business_phone.as_deref(),
                    v["addressKey"].as_str(),
                )
                .await
                .unwrap();
                if let Some(record) = matches.first() {
                    records += 1;
                    same_phone += usize::from(
                        record.business_phone.is_some()
                            && record.business_phone == listing.business_phone,
                    );
                    verified_trade +=
                        usize::from(record.provenance.as_ref().unwrap()["verifiedTrade"] == true);
                }
                if seen.len() == 10 {
                    break;
                }
            }
            if seen.len() == 10 || cursor.is_none() {
                break;
            }
        }
        println!("{geo} sample={} phones={phones} attributable={attributable} registry={records} same_phone={same_phone} verified_trade={verified_trade}",seen.len());
        assert_eq!(seen.len(), 10);
    }
}

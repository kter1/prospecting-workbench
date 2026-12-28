use super::*;
use crate::{catalog, matcher::Text, signals};
use overture::Batch;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

fn categories(b: &SearchBrief) -> Vec<String> {
    b.segments
        .iter()
        .chain(&b.related_segments)
        .map(|s| s.id.clone())
        .collect()
}

pub(super) fn plan(b: &SearchBrief) -> Vec<Task> {
    let mut out = Vec::new();
    for lane in b.discovery_lanes.iter().filter(|l| l.mode == "automatic") {
        if lane.source == "wa_li" && !overture::wa_supported(&b.geography, &categories(b)) {
            continue;
        }
        if lane.source == "wikidata" && matches!(lane.id.as_str(), "tv-credits" | "tv-memberships")
        {
            if b.segments.iter().any(|s| s.id == signals::TV_SEGMENT) {
                out.push(Task::new(&lane.source, &lane.label, &lane.id, &b.geography));
            }
            continue;
        }
        if matches!(lane.source.as_str(), "sec" | "usaspending") {
            out.push(Task::new(&lane.source, &lane.label, &lane.id, &b.geography));
        } else if matches!(lane.source.as_str(), "wikidata" | "ror") {
            for s in b.segments.iter().filter(|s| s.discovery_category.is_none()) {
                if matches!(s.id.as_str(), "public_company" | "federal_supplier") {
                    continue;
                }
                if lane.source == "ror"
                    && !matches!(s.id.as_str(), "research_institute" | "university")
                {
                    continue;
                }
                out.push(Task::new(
                    &lane.source,
                    &format!("{} · {}", lane.label, s.label),
                    &s.id,
                    &b.geography,
                ));
            }
        } else {
            out.push(Task::new(&lane.source, &lane.label, "", &b.geography));
        }
    }
    out
}
pub(super) fn in_scope(b: &SearchBrief, r: &DiscoveryResult) -> bool {
    let text = Text::new(&format!(
        "{} {}",
        r.company_name,
        r.domain.as_deref().unwrap_or_default()
    ));
    if b.exclusions
        .iter()
        .any(|v| !v.is_empty() && text.mentions(v))
    {
        return false;
    }
    let location = r.location.as_deref().unwrap_or_default();
    if r.source == overture::SOURCE || r.source == producer_sites::LABEL {
        return true;
    }
    if let Some(want) = regions::place(&b.geography) {
        let Some(found) = regions::place(location) else {
            return false;
        };
        if want.state != found.state {
            return false;
        }
        if let Some(city) = regions::requested_city(&b.geography) {
            return Text::new(location).mentions(&format!("\"{city}\""));
        }
        return want.metro.is_none() || want.metro == found.metro;
    }
    matches!(
        crate::matcher::normalized(&b.geography).as_str(),
        "us" | "usa"
            | "u s"
            | "united states"
            | "united states of america"
            | "nationwide"
            | "america"
            | ""
    )
}
fn invalid(s: &str) -> AppError {
    AppError::Message(s.into())
}

pub(super) async fn fetch(
    state: &AppState,
    id: &str,
    b: &SearchBrief,
    t: &Task,
) -> AppResult<Batch> {
    static BULK: Semaphore = Semaphore::const_new(1);
    static PUBLIC: Semaphore = Semaphore::const_new(1);
    static WA: Semaphore = Semaphore::const_new(1);
    let _permit = if t.source == "overture" {
        &BULK
    } else if t.source == "wa_li" {
        &WA
    } else {
        &PUBLIC
    }
    .acquire()
    .await
    .expect("static source semaphore");
    if matches!(
        t.source.as_str(),
        "overture" | "irs" | "wa_li" | "or_ccb" | "ny_dob" | "ca_cslb"
    ) && crate::projects::available_space(&state.app_data_dir)
        .is_some_and(|n| n < 512 * 1024 * 1024)
    {
        return Err(invalid(
            "Less than 512 MB free. Progress is saved. Free space and resume the search.",
        ));
    }
    if let Some(msg) = db::source_backoff(&*state.connection()?, &t.source)? {
        return Err(AppError::Message(msg));
    }
    let mut page = Batch {
        rows: vec![],
        bytes: 0,
        area: b.geography.clone(),
        next_cursor: None,
        warnings: vec![],
    };
    match t.source.as_str() {
        "sec" | "usaspending" => {
            return federal::fetch(
                &state.client,
                &t.source,
                &b.geography,
                &t.target,
                t.cursor.as_deref(),
            )
            .await
        }
        "irs" => return irs::fetch(&state.client, &b.geography, t.cursor.as_deref()).await,
        "or_ccb" | "ny_dob" | "ca_cslb" => {
            return overture::registry_batch(
                &state.client,
                &t.source,
                &b.geography,
                &categories(b),
                t.cursor.as_deref(),
            )
            .await
        }
        "wa_li" => {
            return overture::wa_batch(
                &state.client,
                &categories(b),
                &b.geography,
                t.cursor.as_deref(),
            )
            .await
        }
        "overture" => {
            if t.version != overture::RELEASE {
                return Err(invalid(
                    "Places edition changed. Start a new search to use the newer edition.",
                ));
            }
            let mut cats = categories(b);
            let dynamic = b
                .segments
                .iter()
                .filter_map(overture::unlisted_category)
                .collect::<Vec<_>>();
            cats.extend(dynamic.iter().cloned());
            let mut batch =
                overture::next_batch(&state.client, &cats, &b.geography, t.cursor.as_deref())
                    .await?;
            for (key, _) in &mut batch.rows {
                if dynamic.contains(key) {
                    *key = catalog::GENERAL_BUSINESS.to_owned();
                }
            }
            return Ok(batch);
        }
        "overpass" => {
            let rotation = db::search_rotation(&*state.connection()?, id)?;
            let cats = b
                .segments
                .iter()
                .filter_map(|s| s.discovery_category.clone())
                .collect::<Vec<_>>();
            let data =
                adapters::discover_overpass(&state.client, &cats, &b.geography, 60, rotation)
                    .await?;
            if let Some(seconds) = data.rate_limited {
                db::set_source_backoff(
                    &*state.connection()?,
                    "overpass",
                    seconds,
                    "OpenStreetMap requested a delay.",
                )?;
            }
            if let Some(message) = data.problem() {
                page.warnings.push(message);
            }
            page.warnings.push("Regional sample only.".into());
            for row in data.results {
                if let Some(cat) = cats.iter().find(|cat| {
                    row.reason
                        .starts_with(&format!("Mapped {} in ", cat.replace('_', " ")))
                }) {
                    page.rows.push((cat.clone(), row));
                }
            }
        }
        producer_sites::SOURCE => {
            page.rows = producer_sites::candidates(b)
                .into_iter()
                .map(|r| (signals::TV_SEGMENT.into(), r))
                .collect();
            page.warnings
                .push("Selected producer sites. A submission policy is required.".into());
        }
        "wikidata" => wiki(state, b, t, &mut page).await?,
        "ror" => ror(state, b, t, &mut page).await?,
        _ => return Err(invalid("Unsupported discovery source.")),
    }
    Ok(page)
}
async fn wiki(state: &AppState, b: &SearchBrief, t: &Task, page: &mut Batch) -> AppResult<()> {
    if matches!(t.target.as_str(), "tv-credits" | "tv-memberships") {
        let offset = t
            .cursor
            .as_deref()
            .unwrap_or("0")
            .parse()
            .map_err(|_| invalid("Invalid credit offset."))?;
        let (rows, n) = wikidata::producer_page(
            &state.client,
            t.target == "tv-credits",
            offset,
            regions::wikidata_state(&b.geography).as_ref(),
        )
        .await?;
        page.rows = rows
            .into_iter()
            .map(|r| (signals::TV_SEGMENT.to_owned(), r))
            .collect();
        if n == 100 {
            page.next_cursor = Some(offset.saturating_add(n).to_string());
        }
        if n == 0 && offset == 0 {
            page.warnings
                .push("No matching relationships returned. Coverage is unconfirmed.".into());
        }
        return Ok(());
    }
    let target = b
        .segments
        .iter()
        .find(|s| s.id == t.target)
        .ok_or_else(|| invalid("Unknown target"))?;
    let (classes, index, offset): (Vec<wikidata::OrganizationClass>, usize, usize) =
        if let Some(s) = &t.cursor {
            serde_json::from_str(s)?
        } else {
            // These are class identifiers, never lists of company IDs. The
            // label search otherwise discards "book publisher" as a book.
            let known = match target.id.as_str() {
                "book_publisher" => Some("Q1320047"),
                "literary_agency" => Some("Q54989598"),
                "research_institute" => Some("Q31855"),
                _ => None,
            };
            let classes = if target.id == signals::TV_SEGMENT {
                vec![wikidata::production_company_class()]
            } else if let Some(id) = known {
                vec![wikidata::OrganizationClass {
                    id: id.into(),
                    label: target.label.clone(),
                    description: String::new(),
                }]
            } else {
                let terms = if target.id == catalog::GENERAL_BUSINESS {
                    local_model::reference_terms(&b.query)
                } else {
                    target.label.clone()
                };
                let phrases = wikidata::candidate_phrases(&terms);
                wikidata::resolve_classes(&state.client, &phrases)
                    .await?
                    .into_iter()
                    .filter(|c| {
                        Text::new(&terms).mentions(&c.label) || Text::new(&c.label).mentions(&terms)
                    })
                    .collect()
            };
            (classes, 0, 0)
        };
    let class = classes.get(index).ok_or_else(|| {
        invalid("No matching organization type was resolved. Try a narrower audience.")
    })?;
    let scope = regions::wikidata_state(&b.geography);
    let (records, n) =
        wikidata::fetch_page(&state.client, class, 100, offset, scope.as_ref()).await?;
    if records.is_empty() && offset == 0 {
        page.warnings.push(
            "No organization of this type was returned in scope. Coverage is unconfirmed.".into(),
        );
    }
    page.rows = records
        .into_iter()
        .map(|r| (target.id.clone(), r))
        .collect();
    if n == 100 || index + 1 < classes.len() {
        let next = if n == 100 {
            (classes, index, offset.saturating_add(n))
        } else {
            (classes, index + 1, 0)
        };
        page.next_cursor = Some(serde_json::to_string(&next)?);
    }
    Ok(())
}
async fn ror(state: &AppState, b: &SearchBrief, t: &Task, page: &mut Batch) -> AppResult<()> {
    let university = t.target == "university";
    let mut params = vec![(
        "filter",
        if university {
            "country.country_code:US,types:education"
        } else {
            "country.country_code:US"
        },
    )];
    if !university {
        params.push(("query", "research"));
    }
    let n = t
        .cursor
        .as_deref()
        .unwrap_or("1")
        .parse::<usize>()
        .map_err(|_| invalid("Invalid ROR page"))?;
    let number = n.to_string();
    params.push(("page", &number));
    let mut response = state
        .client
        .get("https://api.ror.org/v2/organizations")
        .query(&params)
        .send()
        .await?
        .error_for_status()?;
    let mut data = vec![];
    while let Some(chunk) = response.chunk().await? {
        if data.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err(invalid("Registry response too large."));
        }
        data.extend_from_slice(&chunk);
    }
    page.bytes = data.len() as u64;
    let root: serde_json::Value = serde_json::from_slice(&data)?;
    let records = root["items"]
        .as_array()
        .ok_or_else(|| invalid("Invalid registry response"))?;
    for record in records {
        if let Some(row) = ror_candidate(record, b, &t.target) {
            page.rows.push((t.target.clone(), row));
        }
    }
    if records.len() == 20
        && n.saturating_mul(20) < root["number_of_results"].as_u64().unwrap_or_default() as usize
    {
        page.next_cursor = Some((n + 1).to_string());
    }
    Ok(())
}

// Keep ROR IDs scoped to the issuing registry. A relationship identifies
// another organization, never an alias, website or permitted contact.
fn ror_id(value: &Value) -> Option<&str> {
    static ID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^https://ror\.org/0[0-9a-hjkmnp-tv-z]{6}[0-9]{2}$").unwrap()
    });
    value.as_str().filter(|id| ID.is_match(id))
}

fn ror_segment(target: &str, name: &str, types: &Value) -> bool {
    let Some(kinds) = types.as_array() else {
        return false;
    };
    let name = crate::matcher::normalized(name);
    let has = |kind: &str| kinds.iter().any(|v| v == kind);
    let supports = |allowed: &[&str]| {
        kinds
            .iter()
            .all(|v| v.as_str().is_some_and(|kind| allowed.contains(&kind)))
    };
    match target {
        "university" => {
            has("education")
                && supports(&["education", "funder", "nonprofit", "government"])
                && (name.ends_with(" university") || name.starts_with("university of "))
                && !name.split_whitespace().any(|part| {
                    matches!(
                        part,
                        "hospital"
                            | "association"
                            | "alumni"
                            | "foundation"
                            | "system"
                            | "society"
                            | "press"
                            | "library"
                            | "department"
                            | "center"
                            | "institute"
                            | "museum"
                            | "school"
                    )
                })
        }
        "research_institute" => {
            (has("facility") || has("nonprofit") || has("government") || has("education"))
                && supports(&["facility", "nonprofit", "government", "education", "funder"])
                && name.split_whitespace().any(|word| word == "research")
                && (name.ends_with(" institute")
                    || name.ends_with(" center")
                    || name.ends_with(" centre")
                    || name.starts_with("institute for ")
                    || name.starts_with("center for ")
                    || name.starts_with("centre for "))
        }
        _ => false,
    }
}

fn ror_candidate(record: &Value, b: &SearchBrief, target: &str) -> Option<DiscoveryResult> {
    let keyword = match target {
        "university" => "university",
        "research_institute" => "research",
        _ => return None,
    };
    let id = ror_id(&record["id"])?;
    let name = record["names"].as_array()?.iter().find(|v| {
        v["types"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "ror_display"))
    })?["value"]
        .as_str()?
        .trim();
    let locations = record["locations"].as_array()?;
    let geo = &locations
        .iter()
        .find(|loc| loc["geonames_details"]["country_code"] == "US")?["geonames_details"];
    if record["status"] != "active" || !name.to_lowercase().contains(keyword) {
        return None;
    }
    let city = geo["name"].as_str().unwrap_or_default().trim();
    let state = geo["country_subdivision_name"]
        .as_str()
        .unwrap_or_default()
        .trim();
    let location = [city, state, "United States"]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let site = record["links"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["type"] == "website"))
        .and_then(|v| v["value"].as_str())
        .and_then(db::normalize_public_url);
    let mut row = DiscoveryResult {
        provenance: None,
        source: "ROR".into(),
        company_name: name.into(),
        domain: site.as_deref().and_then(db::normalize_domain),
        website_url: site,
        external_id: Some(id.into()),
        reason: format!("Active US Research Organization Registry entry in {location}."),
        source_url: id.into(),
        source_external_id: Some(id.into()),
        business_phone: None,
        location: Some(location),
        identity_confidence: Some("medium".into()),
    };
    let edges = record["relationships"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let relationships = edges
        .iter()
        .filter_map(|edge| {
            let kind = edge["type"].as_str()?;
            let other = ror_id(&edge["id"])?;
            (other != id
                && matches!(
                    kind,
                    "parent" | "child" | "successor" | "predecessor" | "related"
                ))
            .then(|| json!({"type":kind, "id":other}))
        })
        .collect::<Vec<_>>();
    // The broad keyword search remains useful even if the exact type, office
    // or current ownership is uncertain. Only corroborated rows count.
    let consistent_state = regions::place(state).is_some_and(|place| {
        place.state.eq_ignore_ascii_case(state)
            && geo["country_subdivision_code"]
                .as_str()
                .map_or(true, |code| {
                    regions::place(code).is_some_and(|coded| coded.state == place.state)
                })
    });
    let verified = b.approved
        && b.segments.iter().any(|s| s.id == target)
        && locations.len() == 1
        && !city.is_empty()
        && !city.eq_ignore_ascii_case("unknown")
        && consistent_state
        && in_scope(b, &row)
        && !edges.iter().any(|edge| edge["type"] == "successor")
        && ror_segment(target, name, &record["types"]);
    row.provenance = Some(json!({
        "operatorId":id, "status":"active", "authoritative":true,
        "types":record["types"], "relationships":relationships,
        "category":target, "verifiedTrade":verified
    }));
    Some(row)
}

#[cfg(test)]
mod ror_tests {
    use super::*;

    async fn approved(query: &str) -> SearchBrief {
        let mut b = local_model::interpret_search_brief(query, None, "United States", 10, None)
            .await
            .unwrap();
        b.approved = true;
        b
    }

    fn record() -> Value {
        json!({
            "id":"https://ror.org/01abcde42", "status":"active", "types":["education","funder"],
            "names":[{"types":["ror_display"],"value":"North Bay University"}],
            "locations":[{"geonames_details":{"country_code":"US","country_subdivision_name":"Maine","country_subdivision_code":"ME","name":"Portland"}}],
            "links":[{"type":"website","value":"https://campus.example/"}],
            "relationships":[{"type":"child","id":"https://ror.org/02abcde43"}]
        })
    }

    #[tokio::test]
    async fn related_ids_remain_distinct_even_at_one_site() {
        let b = approved("I sell training software to universities").await;
        let mut input = record();
        let parent = ror_candidate(&input, &b, "university").unwrap();
        let data = parent.provenance.as_ref().unwrap();
        assert_eq!(data["verifiedTrade"], true);
        assert_eq!(data["operatorId"], input["id"]);
        assert_eq!(data["relationships"], input["relationships"]);
        input["id"] = json!("https://ror.org/02abcde43");
        input["relationships"] = json!([{"type":"parent","id":"https://ror.org/01abcde42"}]);
        let child = ror_candidate(&input, &b, "university").unwrap();
        assert_ne!(child.source_external_id, parent.source_external_id);
        assert_eq!(
            child.provenance.as_ref().unwrap()["relationships"],
            input["relationships"]
        );
        let dir = tempfile::tempdir().unwrap();
        let mut c = db::open(&dir.path().join("ror.sqlite3")).unwrap();
        let run = db::create_search_run(&c, &b).unwrap();
        let batch = [(parent, false), (child, false)];
        for _ in 0..2 {
            db::import_discovery_batch(&mut c, &run.id, &batch, |_| Ok(())).unwrap();
        }
        let count: i64 = c.query_row("SELECT count(DISTINCT operator_id) FROM operator_decisions WHERE state='confirmed' AND primary_contact_id IS NULL AND usable_json='{}'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            c.query_row("SELECT count(*) FROM accounts", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn ambiguous_matches_stay_discoverable_without_confirmation() {
        let mut b = approved("I sell equipment to research institutes").await;
        let mut input = record();
        input["names"][0]["value"] = json!("North Bay Research Institute");
        input["types"] = json!(["facility"]);
        let verified = |r: &Value, brief: &SearchBrief| {
            ror_candidate(r, brief, "research_institute")
                .unwrap()
                .provenance
                .unwrap()["verifiedTrade"]
                == true
        };
        assert!(verified(&input, &b));
        b.geography = "Portland, OR".into();
        assert!(!verified(&input, &b));
        b.geography = "Portland, ME".into();
        assert!(verified(&input, &b));
        let mut uncertain = input.clone();
        uncertain["locations"][0]["geonames_details"]["country_subdivision_code"] = json!("OR");
        assert!(!verified(&uncertain, &b));
        uncertain = input.clone();
        uncertain["locations"][0]["geonames_details"]["name"] = json!("");
        assert!(!verified(&uncertain, &b));
        input["types"] = json!(["company"]);
        assert!(!verified(&input, &b));
        input["types"] = json!(["nonprofit"]);
        input["names"][0]["value"] = json!("North Bay Research Association");
        assert!(!verified(&input, &b));
        assert!(!ror_segment(
            "university",
            "North Bay University Hospital",
            &json!(["education"])
        ));
        assert!(!ror_segment(
            "university",
            "North Bay University",
            &json!(["healthcare"])
        ));
    }

    #[tokio::test]
    async fn succession_never_supplies_identity_or_a_contact_route() {
        let b = approved("I sell training software to universities").await;
        let mut input = record();
        input["links"] = json!([]);
        input["relationships"] = json!([
            {"type":"successor","id":"https://ror.org/02abcde43","url":"https://other.example"},
            {"type":"parent","id":"https://ror.org/01abcde42"},
            {"type":"child","id":"https://ror.org/invalid"}
        ]);
        let row = ror_candidate(&input, &b, "university").unwrap();
        let data = row.provenance.unwrap();
        assert_eq!(data["operatorId"], input["id"]);
        assert_eq!(data["verifiedTrade"], false);
        assert_eq!(
            data["relationships"],
            json!([{"type":"successor","id":"https://ror.org/02abcde43"}])
        );
        assert!(row.website_url.is_none() && row.business_phone.is_none());
        input["status"] = json!("inactive");
        assert!(ror_candidate(&input, &b, "university").is_none());
        input["status"] = json!("active");
        input["id"] = json!("https://ror.org/01abcde42?redirect=other");
        assert!(ror_candidate(&input, &b, "university").is_none());
    }
}

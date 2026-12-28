use super::*;
use crate::{catalog, matcher::Text, signals};
use overture::Batch;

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
    if matches!(t.source.as_str(), "overture" | "irs" | "wa_li")
        && crate::projects::available_space(&state.app_data_dir)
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
        "ror" => ror(state, t, &mut page).await?,
        _ => return Err(invalid("Unsupported discovery source.")),
    }
    Ok(page)
}
async fn wiki(state: &AppState, b: &SearchBrief, t: &Task, page: &mut Batch) -> AppResult<()> {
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
async fn ror(state: &AppState, t: &Task, page: &mut Batch) -> AppResult<()> {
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
        let Some(name) = record["names"]
            .as_array()
            .and_then(|names| {
                names.iter().find(|v| {
                    v["types"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v == "ror_display"))
                })
            })
            .and_then(|v| v["value"].as_str())
        else {
            continue;
        };
        let Some(id) = record["id"]
            .as_str()
            .filter(|v| v.starts_with("https://ror.org/"))
        else {
            continue;
        };
        let geo = &record["locations"][0]["geonames_details"];
        if record["status"] != "active"
            || geo["country_code"] != "US"
            || !name
                .to_lowercase()
                .contains(if university { "university" } else { "research" })
        {
            continue;
        }
        let site = record["links"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["type"] == "website"))
            .and_then(|v| v["value"].as_str())
            .and_then(db::normalize_public_url);
        let location = format!(
            "{}, {}, United States",
            geo["name"].as_str().unwrap_or_default(),
            geo["country_subdivision_name"].as_str().unwrap_or_default()
        );
        page.rows.push((
            t.target.clone(),
            DiscoveryResult {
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
            },
        ));
    }
    if records.len() == 20
        && n.saturating_mul(20) < root["number_of_results"].as_u64().unwrap_or_default() as usize
    {
        page.next_cursor = Some((n + 1).to_string());
    }
    Ok(())
}

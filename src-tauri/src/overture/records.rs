//! Keep discovery evidence separate from the company's own publications.
use super::{
    geography::Scope, parquet::Data, registry, taxonomy, AppResult, DiscoveryResult, RELEASE,
    SOURCE,
};
use crate::{catalog, db, matcher, safety};
use ::parquet::data_type::{ByteArrayType as Text, DoubleType as Number};
use std::collections::BTreeSet;

pub(super) fn website(v: &str) -> Option<String> {
    let url = db::normalize_public_url(v)?;
    let domain = db::normalize_domain(&url)?;
    if matches!(
        domain.as_str(),
        "facebook.com"
            | "instagram.com"
            | "yelp.com"
            | "twitter.com"
            | "x.com"
            | "linkedin.com"
            | "yellowpages.com"
            | "mapquest.com"
            | "google.com"
            | "angieslist.com"
            | "angi.com"
            | "nextdoor.com"
            | "youtube.com"
            | "tiktok.com"
            | "bbb.org"
            | "homeadvisor.com"
            | "thumbtack.com"
            | "linktr.ee"
            | "bing.com"
            | "manta.com"
            | "chamberofcommerce.com"
            | "houzz.com"
            | "porch.com"
            | "apple.com"
            | "goo.gl"
            | "bit.ly"
            | "square.site"
            | "business.site"
            | "hub.biz"
            | "chamberofcommerce.org"
            | "yp.com"
            | "bizapedia.com"
            | "merchantcircle.com"
    ) {
        return None;
    }
    Some(url)
}

fn valid(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 300
        && text.chars().any(char::is_alphanumeric)
        && !text.chars().any(char::is_control)
        && !safety::looks_like_embedded_instruction(text)
}

// Overture SourceItem uses a JSON pointer. The root applies only where
// there is no more specific source. Never pair misaligned nullable lists.
fn phone_origin(paths: &[&str], datasets: &[&str]) -> Option<String> {
    if paths.len() != datasets.len() {
        return None;
    }
    let mut priority = 0;
    let mut names = BTreeSet::new();
    for (&path, &dataset) in paths.iter().zip(datasets) {
        let rank = match path {
            "" => 1,
            "/properties" => 2,
            "/properties/phones" | "/phones" => 3,
            "/properties/phones/0" | "/phones/0" => 4,
            _ => continue,
        };
        if rank > priority {
            names.clear();
            priority = rank;
        }
        if rank == priority {
            names.insert(dataset.to_ascii_lowercase());
        }
    }
    if names.len() != 1 {
        return None;
    }
    names
        .pop_first()
        .filter(|s| valid(s) && !matches!(s.as_str(), "unknown" | "overture" | "overture-signals"))
}

fn active(status: &str, confidence: f64) -> bool {
    status == "open" && (0.75..=1.).contains(&confidence)
}

fn closed_name(name: &str) -> bool {
    let padded = format!(" {name} ");
    name.ends_with(" closed")
        || [
            " permanently closed ",
            " temporarily closed ",
            " out of business ",
            " ceased operations ",
            " no longer in business ",
        ]
        .iter()
        .any(|s| padded.contains(s))
}
// A directory may put parts counters and sales representatives in the
// same category as contractors. Require positive service evidence only
// where the name itself points to a different line of business.
fn trade_conflict(category: &str, normalized_name: &str) -> bool {
    if !matches!(category, "plumber" | "hvac") {
        return false;
    }
    let name = format!(" {normalized_name} ");
    let has = |terms: &[&str]| terms.iter().any(|term| name.contains(term));
    let supply = normalized_name.ends_with(" supply")
        || has(&[
            " wholesale ",
            " wholesaler ",
            " wholesalers ",
            " distributor ",
            " distributors ",
            " distribution ",
            " supplier ",
            " suppliers ",
            " supplies ",
            " supply house ",
            " supply company ",
            " supply co ",
            " supply llc ",
            " supply inc ",
            " plumbing supply ",
            " plumbers supply ",
            " hvac supply ",
            " equipment supply ",
            " parts store ",
            " showroom ",
            " manufacturing ",
            " manufacturer ",
            " manufacturers ",
            " sales agency ",
            " sales representative ",
            " equipment sales ",
            " mechanical sales ",
            " hvac sales ",
            " sales reps ",
            " sales representatives ",
        ]);
    let other_trade = has(&[
        " appliance ",
        " appliances ",
        " kitchen and bath ",
        " kitchen bath ",
    ]) || (has(&[
        " bath ",
        " baths ",
        " bathroom ",
        " bathrooms ",
        " shower ",
        " showers ",
    ]) && has(&[
        " remodel ",
        " remodeling ",
        " remodelers ",
        " renovations ",
        " renovation ",
        " refinishing ",
        " conversion ",
        " design ",
    ]));
    if !supply && !other_trade {
        return false;
    }
    let contractor = match category {
        "plumber" => has(&[
            " plumbing ",
            " plumber ",
            " drain cleaning ",
            " sewer repair ",
            " rooter ",
        ]),
        _ => has(&[
            " hvac ",
            " heating ",
            " cooling ",
            " air conditioning ",
            " furnace ",
            " ac ",
            " a c ",
        ]),
    };
    let service = has(&[
        " contractor ",
        " contractors ",
        " installation ",
        " installers ",
        " service ",
        " services ",
        " repair ",
        " repairs ",
        " maintenance ",
    ]);
    !(contractor && (!supply || service))
}

pub(super) fn decode(
    data: &Data<'_>,
    classes: &[String],
    scope: &Scope,
    file_id: u8,
    rows: &mut Vec<(String, DiscoveryResult)>,
) -> AppResult<()> {
    let primary = data.column::<Text>("taxonomy.primary")?;
    let hierarchy = data.column::<Text>("taxonomy.hierarchy.list.element")?;
    let status = data.column::<Text>("operating_status")?;
    let score = data.column::<Number>("confidence")?;
    let id = data.column::<Text>("id")?;
    let names = data.column::<Text>("names.primary")?;
    let sites = data.column::<Text>("websites.list.element")?;
    let locality = data.column::<Text>("addresses.list.element.locality")?;
    let country = data.column::<Text>("addresses.list.element.country")?;
    let state = data.column::<Text>("addresses.list.element.region")?;
    let x = data.column::<Number>("bbox.xmin")?;
    let y = data.column::<Number>("bbox.ymin")?;
    let datasets = data.column::<Text>("sources.list.element.dataset")?;
    let licenses = data.column::<Text>("sources.list.element.license")?;
    let phones = data.optional_text("phones.list.element")?;
    let streets = data.optional_text("addresses.list.element.freeform")?;
    let postcodes = data.optional_text("addresses.list.element.postcode")?;
    let brands = data.optional_text("brand.names.primary")?;
    let brand_ids = data.optional_text("brand.wikidata")?;
    let attributes = data.optional_text("sources.list.element.property")?;
    let originators = data.optional_text("sources.list.element.provider")?;
    for i in 0..data.group.count {
        if !active(status.text(i), score.number(i)) {
            continue;
        }
        // The first matching segment wins, keeping original markets ahead of related ones.
        let Some(category) = classes.iter().find(|c| {
            taxonomy::matches(c, primary.text(i))
                || hierarchy.strings(i).any(|k| taxonomy::matches(c, k))
        }) else {
            continue;
        };
        let name = names.text(i).trim();
        let normalized = matcher::normalized(name);
        if closed_name(&normalized) || trade_conflict(category, &normalized) {
            continue;
        }
        // Broader listing classes require supporting identity evidence.
        let lower = name.to_lowercase();
        if match category.as_str() {
            "university" => !lower.contains("university"),
            "book_publisher" => {
                !["book", "press", "publishing", "publishers"]
                    .iter()
                    .any(|w| lower.contains(w))
                    || [
                        "newspaper",
                        "magazine",
                        "music",
                        "game",
                        "directory",
                        "media group",
                    ]
                    .iter()
                    .any(|w| lower.contains(w))
            }
            _ => false,
        } {
            continue;
        }
        let city = locality.text(i);
        let record = id.text(i);
        if !valid(name)
            || (!city.is_empty() && !valid(city))
            || uuid::Uuid::parse_str(record).is_err()
        {
            continue;
        }
        // Selecting the first populated element of two different addresses
        // could invent a city/state pair. Do not combine multiple addresses.
        if country.items(i).len() != 1 || state.items(i).len() != 1 || locality.items(i).len() > 1 {
            continue;
        }
        let Some(location) = scope.location(
            country.text(i),
            state.text(i),
            city,
            x.number(i),
            y.number(i),
        ) else {
            continue;
        };
        let site = sites.strings(i).find_map(website);
        let business_phone = phones.strings(i).find_map(registry::valid_phone);
        let address_key = (streets.items(i).len() == 1)
            .then(|| registry::address_key(streets.text(i)))
            .flatten();
        let postal = (postcodes.items(i).len() == 1)
            .then(|| registry::postal(postcodes.text(i)))
            .flatten();
        let providers = datasets
            .strings(i)
            .chain(originators.strings(i))
            .filter(|s| valid(s))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let terms = licenses
            .strings(i)
            .filter(|s| valid(s))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let mut provenance = serde_json::json!({
            "operator":name, "operatorBasis":"listed_name",
            "brandId":brand_ids.strings(i).find(|v|valid(v)),
            "brandName":brands.strings(i).find(|v|valid(v)),
            "addressKey":address_key, "postalCode":postal,
            "providers":providers, "licenses":terms, "sourceId":record,
            "release":RELEASE, "category":category, "taxonomy":primary.text(i),
            "status":status.text(i), "active":true, "confidence":score.number(i),
            "verifiedTrade":false, "authoritative":false, "phoneIndependent":false, "facts":[]
        });
        if business_phone.is_some() && phones.items(i).len() == 1 {
            if let Some(origin) = phone_origin(
                &attributes.strings(i).collect::<Vec<_>>(),
                &datasets.strings(i).collect::<Vec<_>>(),
            ) {
                // A provider ID establishes provenance. A republisher cannot
                // by itself establish independent confirmation of the line.
                provenance["phoneOrigin"] = serde_json::json!(origin);
            }
        }
        let providers = providers.join(", ");
        let terms = terms.join(", ");
        let industry = match category.as_str() {
            "book_publisher" => "Publisher (book specialization unconfirmed)",
            "tv_production" => "Movie or television studio (TV role unconfirmed)",
            "research_institute" => "Research institute",
            value if value.starts_with("market:") => {
                "Related listing category, specialty unconfirmed"
            }
            "university" => "University",
            _ => catalog::find(category).map(|c| c.label).unwrap_or(category),
        };
        let label = primary.text(i).replace('_', " ");
        let reason = format!(
            "{industry} ({label}) in {location}. {SOURCE} {RELEASE}, group {}. Sources: {providers}. Licenses: {terms}.",
            data.group.id
        );
        let source_url = format!(
            "https://stac.overturemaps.org/{RELEASE}/places/place/{file_id:05}/{file_id:05}.json#{record}"
        );
        rows.push((
            category.clone(),
            DiscoveryResult {
                source: SOURCE.into(),
                company_name: name.into(),
                domain: site.as_deref().and_then(db::normalize_domain),
                website_url: site,
                source_external_id: Some(record.into()),
                external_id: Some(record.into()),
                location: Some(location),
                reason,
                source_url,
                identity_confidence: Some("medium".into()),
                business_phone,
                provenance: Some(provenance),
            },
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phone_lineage_honours_overrides_and_refuses_ambiguity() {
        assert_eq!(
            phone_origin(&["", "/properties/confidence"], &["Meta", "Overture"]).as_deref(),
            Some("meta")
        );
        assert_eq!(
            phone_origin(&["", "/properties/phones"], &["Meta", "Microsoft"]).as_deref(),
            Some("microsoft")
        );
        assert_eq!(phone_origin(&["", ""], &["Meta", "Microsoft"]), None);
        assert_eq!(phone_origin(&[""], &["Meta", "Microsoft"]), None);
        assert_eq!(phone_origin(&["/properties/confidence"], &["Meta"]), None);
    }

    #[test]
    fn checks_operating_status_confidence_and_explicit_name_closures() {
        for status in [
            "",
            "unknown",
            "temporarily_closed",
            "permanently_closed",
            "closed",
        ] {
            assert!(!active(status, 1.0));
        }
        for score in [0.749, 1.1, f64::NAN] {
            assert!(!active("open", score));
        }
        assert!(active("open", 0.75));
        for name in [
            "North Inc (closed)",
            "Permanently Closed - HVAC",
            "Coast • out of business",
        ] {
            assert!(closed_name(&matcher::normalized(name)), "{name}");
        }
        assert!(!closed_name("closed loop heating"));
    }

    #[test]
    fn separates_parts_counters_and_unrelated_repairs_from_field_service() {
        for name in [
            "All Appliance Repair",
            "Coastal Plumbing Supply",
            "HVAC Wholesalers",
            "Manufacturer’s Representatives",
            "Summit Mechanical Sales",
            "North Bath Remodeling",
            "Village Kitchen & Bath",
            "Air Equipment Distributors",
            "Valley Supply Co.",
        ] {
            let normalized = matcher::normalized(name);
            assert!(trade_conflict("plumber", &normalized), "{name}");
            assert!(trade_conflict("hvac", &normalized), "{name}");
            assert!(!trade_conflict("hardware", &normalized), "{name}");
        }
    }

    #[test]
    fn does_not_require_keywords_or_exclude_mixed_service_contractors() {
        for (key, name) in [
            ("plumber", "Three Rivers LLC"),
            ("hvac", "Air Supply Heating & Cooling"),
            ("plumber", "Hill Plumbing Services and Supply"),
            ("hvac", "HVAC Sales & Service"),
            ("hvac", "Air Conditioning and Appliance Repair"),
            ("plumber", "Lakeside Plumbing & Bath Remodeling"),
            ("plumber", "Bathurst Drain Cleaning"),
        ] {
            assert!(!trade_conflict(key, &matcher::normalized(name)), "{name}");
        }
    }
}

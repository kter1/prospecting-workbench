//! Keep discovery evidence separate from the company's own publications.
use super::{
    geography::Scope, parquet::Data, taxonomy, AppResult, DiscoveryResult, RELEASE, SOURCE,
};
use crate::{catalog, db, safety};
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
    for i in 0..data.group.count {
        if status.text(i) != "open" || !(0.75..=1.).contains(&score.number(i)) {
            continue;
        }
        // The first matching segment wins, keeping original markets ahead of related ones.
        let Some(category) = classes.iter().find(|c| {
            let accepted = taxonomy::classes(c);
            accepted.contains(&primary.text(i))
                || hierarchy.strings(i).any(|k| accepted.contains(&k))
        }) else {
            continue;
        };
        let name = names.text(i).trim();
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
        let providers = datasets
            .strings(i)
            .filter(|s| valid(s))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        let terms = licenses
            .strings(i)
            .filter(|s| valid(s))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        let industry = match category.as_str() {
            "book_publisher" => "Publisher (book specialization unconfirmed)",
            "tv_production" => "Movie or television studio (TV role unconfirmed)",
            "research_institute" => "Research institute",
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
                business_phone: None,
            },
        ));
    }
    Ok(())
}

//! Optional approved public profiles. PROSPECTOR_PUBLIC_PROFILES points to a
//! local JSON array of {kind, name, location, phone, url}.
//! The file selects a specific association, chamber, booking or registry profile.
//! Its contents alone cannot supply evidence. Quotes have to be present on that
//! current public profile, independent of the map listing. No phone votes.
use crate::{
    db,
    matcher::{self, Text},
    models::{Account, DiscoveryResult},
    qualification::supporting_statement,
    safety::{
        fetch_public, looks_like_embedded_instruction, robots_allows, validate_url, FetchResult,
    },
    signals,
};
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashSet, time::Duration};
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    kind: String,
    name: String,
    location: String,
    phone: String,
    url: String,
}

impl Profile {
    fn target(&self, name: &str, location: &str, listed: &DiscoveryResult) -> Option<Url> {
        let company = matcher::normalized(&self.name);
        let place = matcher::normalized(&self.location);
        if !matches!(
            self.kind.as_str(),
            "association" | "chamber" | "booking" | "registry"
        ) || company.len() < 3
            || self.url.len() > 500
            || company != matcher::normalized(name)
            || company != matcher::normalized(&listed.company_name)
            || place != matcher::normalized(location)
            || place != matcher::normalized(listed.location.as_deref()?)
            || self
                .location
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .count()
                < 3
            || db::normalize_us_phone(&self.phone)?
                != db::normalize_us_phone(listed.business_phone.as_deref()?)?
        {
            return None;
        }
        let url = Url::parse(&self.url).ok()?;
        validate_url(&url).ok()?;
        if url.scheme() != "https"
            || url.path() == "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || db::normalize_domain(&self.url)? == db::normalize_domain(&listed.source_url)?
        {
            return None;
        }
        Some(url)
    }

    fn read(&self, url: &Url, page: &FetchResult) -> Option<DiscoveryResult> {
        if &page.final_url != url || page.cached_at.is_some() {
            return None;
        }
        let host = db::normalize_domain(url.as_str())?;
        let mut claims = Vec::new();
        let mut seen = HashSet::new();
        let number = db::normalize_us_phone(&self.phone)?;
        let digits = number.trim_start_matches("+1");
        let short_location = self
            .location
            .split(',')
            .take(2)
            .collect::<Vec<_>>()
            .join(",");
        let scope = Text::new(&page.text);
        // Even on an approved site the page must be a dedicated business
        // profile, rather than a results list, review or category page.
        let matches = Text::new(&page.title).mentions(&self.name)
            && scope.mentions(&short_location)
            && page.text.lines().any(|line| {
                let numbers = line
                    .chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>();
                numbers == digits || numbers == number.trim_start_matches('+')
            });
        if matches {
            let rules = signals::RULE_TEMPLATES
                .iter()
                .filter(|t| t.component == "signal" && !t.id.starts_with("tv_"))
                .map(|rule| signals::rule_from_template(rule, "pack"))
                .collect::<Vec<_>>();
            for quote in page.text.lines().map(str::trim) {
                if quote.len() < 12 || quote.len() > 480 || looks_like_embedded_instruction(quote) {
                    continue;
                }
                let text = Text::new(quote);
                if !text.mentions(&self.name)
                    || [
                        "review",
                        "testimonial",
                        "rated",
                        "sponsored",
                        "advertisement",
                        "I called",
                        "I booked",
                        "I recommend",
                    ]
                    .iter()
                    .any(|term| text.mentions(term))
                    || !seen.insert(matcher::normalized(quote))
                {
                    continue;
                }
                // One source statement can only supply one operational fact.
                if let Some(rule) = rules.iter().find(|rule| {
                    supporting_statement(&rule.id, &rule.keywords, quote, &text).is_some()
                }) {
                    claims.push(json!({"origin":host,"rule":rule.id,"excerpt":quote}));
                    if claims.len() == 16 {
                        break;
                    }
                }
            }
        }
        // A successfully checked but changed profile withdraws its old
        // claims. A network problem never replaces a valid observation.
        Some(DiscoveryResult {
            company_name: self.name.clone(),
            location: Some(self.location.clone()),
            source: "Approved public profile".into(),
            source_url: self.url.clone(),
            source_external_id: Some(self.url.clone()),
            external_id: None,
            website_url: None,
            domain: None,
            business_phone: None,
            identity_confidence: None,
            reason: "Operational evidence on an approved public profile.".into(),
            provenance: Some(
                json!({"profileChecked":true, "profileKind":self.kind,"origin":host,"checkedAt":db::now(),"facts":claims}),
            ),
        })
    }
}

async fn check(client: &reqwest::Client, profile: &Profile, url: Url) -> Option<DiscoveryResult> {
    let robots = url.join("/robots.txt").ok()?;
    match fetch_public(client, robots.clone()).await {
        Ok(result) if result.final_url == robots && robots_allows(&result.text, url.path()) => (),
        Err(err) if err.to_string().starts_with("Source returned HTTP 404 ") => (),
        _ => return None,
    }
    let page = fetch_public(client, url.clone()).await.ok()?;
    profile.read(&url, &page)
}

pub(crate) async fn lookup(
    client: &reqwest::Client,
    account: &Account,
    listed: &DiscoveryResult,
) -> Vec<DiscoveryResult> {
    let Some(file) = std::env::var_os("PROSPECTOR_PUBLIC_PROFILES") else {
        return vec![];
    };
    let Some(location) = account.location.as_deref() else {
        return vec![];
    };
    let Ok(info) = std::fs::symlink_metadata(&file) else {
        return vec![];
    };
    if !info.is_file() || info.len() > 2_000_000 {
        return vec![];
    }
    let Ok(raw) = std::fs::read(file) else {
        return vec![];
    };
    let Ok(profiles) = serde_json::from_slice::<Vec<Profile>>(&raw) else {
        return vec![];
    };
    let mut records = vec![];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    for (row, url) in profiles
        .iter()
        .filter_map(|row| Some((row, row.target(&account.name, location, listed)?)))
        .take(3)
    {
        match tokio::time::timeout_at(deadline, check(client, row, url)).await {
            Ok(Some(record)) => records.push(record),
            Ok(None) => continue,
            Err(_) => break,
        }
    }
    records
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (Profile, DiscoveryResult, FetchResult) {
        let profile: Profile = serde_json::from_value(json!({
            "kind":"association","name":"Acme Plumbing","location":"Denver, CO, United States",
            "phone":"(303) 555-0108","url":"https://association.example/members/acme",
        }))
        .unwrap();
        let listed = DiscoveryResult {
            company_name: profile.name.clone(),
            location: Some(profile.location.clone()),
            source: "OpenStreetMap".into(),
            source_url: "https://www.openstreetmap.org/node/7789".into(),
            external_id: None,
            source_external_id: None,
            business_phone: Some("+13035550108".into()),
            domain: None,
            website_url: None,
            identity_confidence: None,
            reason: "Mapped plumber".into(),
            provenance: None,
        };
        let page=FetchResult{
            final_url:Url::parse(&profile.url).unwrap(),title:"Member profile for Acme Plumbing".into(),
            text:"Our business is in Denver, CO.\nOffice phone (303) 555-0108\nAcme Plumbing offers 24 hour emergency plumbing service.\nSchedule an appointment with Acme Plumbing.\nSchedule an appointment with Another Company.\nAcme Plumbing accepts pitches for TV.".into(),
            links:vec![],etag:None,modified_at:None,cached_at:None,contact_blocks:None,tv_form:None,technologies:vec![]
        };
        (profile, listed, page)
    }

    #[test]
    fn profile_matches_scope_and_cites_only_current_published_operational_facts() {
        let (profile, listed, mut page) = sample();
        let url = profile
            .target(
                &listed.company_name,
                listed.location.as_deref().unwrap(),
                &listed,
            )
            .unwrap();
        let result = profile.read(&url, &page).unwrap();
        assert!(result.business_phone.is_none());
        let provenance = result.provenance.unwrap();
        let facts = provenance["facts"].as_array().unwrap();
        assert_eq!(facts.len(), 2, "{facts:?}");
        assert_eq!(facts[0]["rule"], "after_hours");
        assert_eq!(facts[1]["rule"], "appointment");
        assert_eq!(facts[1]["origin"], "association.example");
        page.text = page.text.replace("(303) 555-0108", "(303) 555-0170");
        let withdrawn = profile.read(&url, &page).unwrap();
        assert_eq!(withdrawn.provenance.unwrap()["facts"], json!([]));
        page.cached_at = Some(db::now());
        assert!(profile.read(&url, &page).is_none());
    }

    #[test]
    fn profile_does_not_fetch_an_unmatched_or_non_public_target() {
        let (mut profile, listed, _) = sample();
        let name = &listed.company_name;
        let location = listed.location.as_deref().unwrap();
        assert!(profile
            .target("Other Plumbing", location, &listed)
            .is_none());
        assert!(profile
            .target(name, "Boulder, CO, United States", &listed)
            .is_none());
        for url in [
            "http://localhost/a",
            "https://127.0.0.1/profile",
            "https://other.example/",
            "https://www.openstreetmap.org/node/7789",
        ] {
            profile.url = url.into();
            assert!(profile.target(name, location, &listed).is_none());
        }
    }
}

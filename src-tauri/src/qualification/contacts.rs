//! Contact decisions are computed from current evidence, including on rechecks.
//! Only the trusted source adapters may emit verified_*_record claims. An
//! ordinary map, import, website or free-form excerpt is never a second vote.
use super::{current, db, official, place_site_matches};
use crate::models::{ContactPoint, Evidence, ProspectPackage};
use crate::research::contacts::{
    another_office, contains_email, contains_phone, local_line, scoped_line,
};
use std::collections::HashSet;

fn field<'a>(row: &'a Evidence, key: &str) -> Option<&'a str> {
    let mut values = row
        .quality_flags
        .iter()
        .filter_map(|flag| flag.strip_prefix(key));
    let value = values.next()?.trim();
    (!value.is_empty()
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "unknown" | "unverified" | "none"
        )
        && values.next().is_none())
    .then_some(value)
}

fn claimed(row: &Evidence, package: &ProspectPackage) -> bool {
    matches!(
        row.source_kind.as_str(),
        "verified_phone_record" | "verified_fit_record"
    ) && row.account_id == package.account.id
        && current(row)
        && db::normalize_public_url(&row.source_url).is_some()
        && field(row, "origin=").is_some()
        && field(row, "operator=").is_some()
        && field(row, "location=").is_some()
        && !row.excerpt.trim().is_empty()
}

// A package is one location. Never combine evidence from two branches, even
// when their owner or switchboard is shared. Wait for a split or correction.
fn consistent_scope(package: &ProspectPackage, reference: &Evidence) -> bool {
    package
        .evidence
        .iter()
        .filter(|row| claimed(row, package))
        .all(|row| {
            field(row, "operator=") == field(reference, "operator=")
                && field(row, "location=") == field(reference, "location=")
        })
}

pub(super) fn matches_fit(package: &ProspectPackage, row: &Evidence, rule: &str) -> bool {
    row.source_kind == "verified_fit_record"
        && !rule.is_empty()
        && !rule.starts_with("tv_")
        && field(row, "rule=") == Some(rule)
        && claimed(row, package)
        && consistent_scope(package, row)
}

// A directory may point a local listing at a namesake in another state.
// A single page or lack of city text is inconclusive. Require the same
// conflicting metro on separate pages and no evidence of the target area.
fn conflicting_market<'a>(location: &str, pages: impl Iterator<Item = (&'a str, String)>) -> bool {
    use crate::{matcher::Text, regions};
    let Some(expected) = regions::place(location) else {
        return false;
    };
    let city = location
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches(" metro");
    let mut seen = HashSet::new();
    let mut repeated = false;
    for (url, text) in pages {
        let words = Text::new(&text);
        if (!city.is_empty() && words.mentions(city)) || words.mentions(expected.state) {
            return false;
        }
        if let Some(actual) = regions::place(&text) {
            if actual.state == expected.state {
                return false;
            }
            if let Some(metro) = actual.metro {
                repeated |= seen
                    .iter()
                    .any(|&(area, source)| area == metro && source != url);
                seen.insert((metro, url));
            }
        }
    }
    repeated
}

pub(super) fn site_issue(package: &ProspectPackage) -> Option<&'static str> {
    use crate::matcher::Text;
    static CLOSED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:permanently closed|closed permanently|ceased (?:trading|operations)|out of business|no longer (?:operating|in business)|has been sold to|under new ownership)\b").unwrap()
    });
    package.account.domain.as_ref()?;
    let mapped = package.evidence.iter().any(|e| {
        matches!(
            e.source_kind.as_str(),
            "overture_places_record" | "openstreetmap_record"
        )
    });
    let local = package
        .account
        .location
        .as_deref()
        .and_then(|s| s.split_once(','))
        .filter(|(city, state)| {
            mapped
                && !city.is_empty()
                && !city.ends_with(" metro")
                && crate::regions::place(state).is_some()
        });
    let mut confirmed = false;
    for row in &package.evidence {
        if !matches!(
            row.source_kind.as_str(),
            "company_page" | "contact_page" | "contact_record" | "leadership_page"
        ) || !official(package, row)
        {
            continue;
        }
        if CLOSED.is_match(&row.excerpt) {
            return Some(
                "The website reports closure or changed ownership. Verify the current operator.",
            );
        }
        if let Some((city, _)) = local {
            let city = city
                .trim()
                .to_lowercase()
                .replace("mt. ", "mount ")
                .replace("mt ", "mount ");
            let place = format!("{} {}", row.title, row.excerpt)
                .to_lowercase()
                .replace("mt. ", "mount ")
                .replace("mt ", "mount ");
            if Text::new(&place).mentions(&city) {
                confirmed = true;
            }
        }
    }
    if local.is_some() && !confirmed {
        return Some("The business website does not confirm the listed office or service area.");
    }
    None
}

/// Expiration is checked again when the user opens or acts on a result.
pub(crate) fn verified_site(package: &ProspectPackage) -> bool {
    package.account.domain.is_some()
        && package.evidence.iter().any(|row| {
            matches!(
                row.source_kind.as_str(),
                "company_page" | "contact_page" | "leadership_page"
            ) && official(package, row)
        })
        && place_site_matches(package)
        && site_issue(package).is_none()
        && !(package.evidence.iter().any(|e| {
            matches!(
                e.source_kind.as_str(),
                "overture_places_record" | "openstreetmap_record"
            )
        }) && package.account.location.as_deref().is_some_and(|location| {
            conflicting_market(
                location,
                package
                    .evidence
                    .iter()
                    .filter(|e| {
                        matches!(e.source_kind.as_str(), "company_page" | "contact_page")
                            && official(package, e)
                    })
                    .map(|e| (e.source_url.as_str(), format!("{} {}", e.title, e.excerpt))),
            )
        }))
}

fn corroborated_phone(package: &ProspectPackage, value: &str) -> Vec<String> {
    let Some(number) = db::normalize_us_phone(value) else {
        return vec![];
    };
    let mut origins = HashSet::new();
    let mut publications = HashSet::new();
    let mut scope = None;
    let mut citations = Vec::new();
    for row in package
        .evidence
        .iter()
        .filter(|row| row.source_kind == "verified_phone_record" && claimed(row, package))
    {
        let location = (field(row, "operator="), field(row, "location="));
        if scope
            .replace(location)
            .is_some_and(|first| first != location)
        {
            return vec![];
        }
        if field(row, "phone=")
            .and_then(db::normalize_us_phone)
            .as_ref()
            != Some(&number)
        {
            // A current disagreement over the main line has to be researched.
            return vec![];
        }
        if !contains_phone(&row.excerpt, &number) {
            return vec![];
        }
        if let Some(origin) = field(row, "upstream=").or_else(|| field(row, "origin=")) {
            let Some(publisher) = db::normalize_domain(&row.source_url) else {
                continue;
            };
            origins.insert(
                db::normalize_domain(origin).unwrap_or_else(|| crate::matcher::normalized(origin)),
            );
            publications.insert(publisher);
            citations.push(row.id.clone());
        }
    }
    citations.sort_unstable();
    citations.dedup();
    if origins.len() >= 2 && publications.len() >= 2 && citations.len() >= 2 {
        citations
    } else {
        vec![]
    }
}

/// Return the actual supporting IDs. Empty means this route must be held.
/// The publication date is never inferred from the time the UI reads it.
pub(crate) fn contact_evidence_ids(
    package: &ProspectPackage,
    contact: &ContactPoint,
) -> Vec<String> {
    if contact.account_id != package.account.id || package.suppressed {
        return vec![];
    }
    let Some(domain) = &package.account.domain else {
        return if package.account.website_url.is_none()
            && contact.kind == "company_main"
            && contact.person_id.is_none()
        {
            corroborated_phone(package, &contact.value)
        } else {
            vec![]
        };
    };
    let valid = match contact.kind.as_str() {
        "company_main" | "work_direct" => db::normalize_us_phone(&contact.value).is_some(),
        "work_email" | "role_email" => db::normalize_email(&contact.value).is_some_and(|email| {
            email
                .split_once('@')
                .is_some_and(|(_, host)| host == domain || host.ends_with(&format!(".{domain}")))
        }),
        _ => false,
    };
    if !valid || !verified_site(package) {
        return vec![];
    }
    let mut local = Vec::new();
    if !contact.kind.ends_with("email") {
        let number = db::normalize_us_phone(&contact.value);
        let mut elsewhere = false;
        for row in &package.evidence {
            if row.source_kind == "verified_phone_record"
                && claimed(row, package)
                && field(row, "phone=").and_then(db::normalize_us_phone) != number
            {
                return vec![];
            }
            if row.source_kind == "contact_record" && official(package, row) {
                if another_office(&package.account, &row.excerpt, &contact.value) {
                    elsewhere = true;
                } else if local_line(&package.account, &row.excerpt, &contact.value) {
                    local.push(row.id.clone());
                }
            }
        }
        if elsewhere && local.is_empty() {
            return vec![];
        }
    }
    let mut ids = package
        .evidence
        .iter()
        .filter(|row| {
            row.id == contact.evidence_id
                && crate::research::contacts::allowed_purpose(&row.excerpt, &contact.value)
                && (!contact.kind.ends_with("email")
                    || (contains_email(&row.excerpt, &contact.value)
                        && !matches!(row.source_kind.as_str(), "careers_page" | "company_news")))
                && (contact.kind.ends_with("email")
                    || scoped_line(&package.account, &row.excerpt, &contact.value))
                && matches!(
                    row.source_kind.as_str(),
                    "company_page"
                        | "contact_record"
                        | "contact_page"
                        | "leadership_page"
                        | "careers_page"
                        | "company_news"
                )
                && official(package, row)
        })
        .map(|row| row.id.clone())
        .collect::<Vec<_>>();
    if !ids.is_empty() {
        ids.extend(local);
        ids.sort_unstable();
        ids.dedup();
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_remote_market_requires_no_local_evidence() {
        let held = |pages: &[(&str, &str)]| {
            conflicting_market(
                "Newark, NJ, United States",
                pages.iter().map(|(url, text)| (*url, text.to_string())),
            )
        };
        let first = ("/", "Services in Denver");
        let other = ("/contact", "Denver metro appointments");
        assert!(held(&[first, other]));
        assert!(!held(&[first, first]));
        assert!(!held(&[first, other, ("/locations", "Newark, NJ office")]));
        assert!(!held(&[("/", "Call our main office")]));
    }
}

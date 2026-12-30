//! Explicit ranges require evidence. A preference for small businesses
//! allows unknown sizes while excluding a verified oversized company.
use std::sync::LazyLock;

use regex::Regex;

use crate::models::{FitFeature, HardGate, ProspectPackage, SearchBrief};

static HEADCOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:(under|below|less than|fewer than|up to|at most|over|more than|at least|between|from)\s+)?([0-9][0-9,]*)(?:\s*(?:-|–|to|and)\s*([0-9][0-9,]*))?(\+)?\s+(?:full[- ]time\s+)?(?:employees?|staff members?|people on staff|team members?|workers?)\b").unwrap()
});

fn range(caps: regex::Captures<'_>) -> Option<(u32, u32)> {
    let number = |v: &str| v.replace(',', "").parse::<u32>().ok();
    let n = number(&caps[2])?;
    let (min, max) = if let Some(other) = caps.get(3) {
        (n, number(other.as_str())?)
    } else if caps.get(4).is_some() {
        (n, u32::MAX)
    } else {
        match caps
            .get(1)
            .map(|v| v.as_str().to_ascii_lowercase())
            .as_deref()
        {
            Some("under" | "below" | "less than" | "fewer than") => (1, n.checked_sub(1)?),
            Some("up to" | "at most") => (1, n),
            Some("over" | "more than") => (n.checked_add(1)?, u32::MAX),
            Some("at least") => (n, u32::MAX),
            _ => (n, n),
        }
    };
    (max >= min && min > 0).then_some((min, max))
}

pub(crate) fn requested_sizes(query: &str) -> Vec<String> {
    HEADCOUNT
        .captures_iter(query)
        .filter_map(range)
        .map(|(min, max)| match max {
            u32::MAX => format!("{min}+"),
            _ if min == max => min.to_string(),
            _ => format!("{min}-{max}"),
        })
        .collect()
}

fn parse_band(text: &str) -> Option<(u32, u32)> {
    let value = text.trim().trim_end_matches(" employees");
    let rendered = format!("{value} employees");
    let caps = HEADCOUNT.captures(&rendered)?;
    if caps.get(0)?.as_str() != rendered {
        return None;
    }
    range(caps)
}

pub(super) fn assess(
    package: &ProspectPackage,
    brief: &SearchBrief,
    gates: &mut Vec<HardGate>,
    features: &mut Vec<FitFeature>,
) {
    let required = !brief.company_sizes.is_empty();
    if !required && !crate::matcher::Text::new(&brief.query).mentions("small") {
        return;
    }
    let allowed: Vec<_> = if required {
        brief
            .company_sizes
            .iter()
            .filter_map(|band| parse_band(band))
            .collect()
    } else {
        vec![(1, 50)]
    };
    let mut matches = Vec::new();
    let mut misses = Vec::new();
    let mut uncertain = Vec::new();
    let mut observations = std::collections::BTreeSet::new();
    for row in &package.evidence {
        if !super::official(package, row)
            || !matches!(
                row.source_kind.as_str(),
                "size_excerpt" | "company_page" | "leadership_page" | "careers_page"
            )
        {
            continue;
        }
        for caps in HEADCOUNT.captures_iter(&row.excerpt) {
            let prefix = &row.excerpt[..caps.get(0).unwrap().start()];
            let Some((min, max)) = range(caps) else {
                continue;
            };
            // A customer profile, hiring goal or plan description does not
            // establish the headcount of this organization.
            let clause = prefix
                .rsplit(['.', '!', '?', '\n'])
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if ![
                "we employ",
                "we have",
                "we are a team of",
                "our team of",
                "our staff of",
                "our workforce of",
                "our company has",
                "our company employs",
                "our team has",
                "our team includes",
                "with a team of",
                "is a team of",
            ]
            .iter()
            .any(|text| clause.ends_with(text))
                && !clause.ends_with(&format!(
                    "{} employs",
                    package.account.name.to_ascii_lowercase()
                ))
                && !clause.ends_with(&format!(
                    "{} has",
                    package.account.name.to_ascii_lowercase()
                ))
            {
                continue;
            }
            let dated = row.retrieved_at.get(..10).unwrap_or("unknown date");
            let reported = match max {
                u32::MAX => format!("{min}+"),
                _ if min == max => min.to_string(),
                _ => format!("{min}–{max}"),
            };
            observations.insert(format!("{reported} employees (checked {dated})"));
            if allowed.iter().any(|&(low, high)| min >= low && max <= high) {
                matches.push(row.id.clone());
            } else if !allowed.is_empty()
                && allowed.iter().all(|&(low, high)| max < low || min > high)
            {
                misses.push(row.id.clone());
            } else {
                uncertain.push(row.id.clone());
            }
        }
    }
    let confirmed = !matches.is_empty() && misses.is_empty() && uncertain.is_empty();
    let mismatch = matches.is_empty() && !misses.is_empty() && uncertain.is_empty();
    let range = if required {
        brief.company_sizes.join(" or ")
    } else {
        "1-50".into()
    };
    let reason = if confirmed {
        format!("The business reports an employee count within {range}.")
    } else if mismatch {
        format!("The published headcount is outside {range} employees.")
    } else {
        format!("No unambiguous company headcount confirms {range} employees.")
    };
    let reason = if observations.is_empty() {
        reason
    } else {
        format!(
            "{} {reason}",
            observations.into_iter().collect::<Vec<_>>().join(", ")
        )
    };
    if required || mismatch || (!matches.is_empty() && !misses.is_empty()) {
        gates.push(HardGate {
            label: format!("Required size ({range} employees)"),
            status: if confirmed {
                "pass"
            } else if mismatch {
                "fail"
            } else {
                "unknown"
            }
            .into(),
            reason: reason.clone(),
        });
    }
    features.push(FitFeature {
        rule_id: "company_size".into(),
        label: reason,
        component: "icp".into(),
        value: if confirmed {
            "present"
        } else if mismatch {
            "outside"
        } else {
            "unknown"
        }
        .into(),
        points_awarded: if confirmed { 10 } else { 0 },
        evidence_ids: matches.into_iter().chain(misses).chain(uncertain).collect(),
        confidence: if confirmed || mismatch { "high" } else { "low" }.into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numeric_constraints_create_required_size_bands() {
        assert!(requested_sizes("small local plumbers").is_empty());
        assert_eq!(
            requested_sizes("small HVAC businesses under 50 employees"),
            ["1-49"]
        );
        assert_eq!(
            requested_sizes("contractors with 10–50 employees"),
            ["10-50"]
        );
        assert_eq!(requested_sizes("at least 25 employees"), ["25+"]);
        assert_eq!(parse_band("1,001+"), Some((1001, u32::MAX)));
        assert_eq!(parse_band("small"), None);
    }
}

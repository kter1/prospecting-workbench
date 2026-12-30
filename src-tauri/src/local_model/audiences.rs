//! Plan audiences independently. The approved list is finite even for an
//! open-ended offer. Product keywords never create extra original markets.
use super::*;

static EXCEPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[\s,])(?:except(?: for)?|excluding|exclude|but not|and not|no|without|not)\s+",
    )
    .unwrap()
});
static SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s+(?:and|or|plus)\s+|[,;]").unwrap());

pub(super) fn split(query: &str) -> (&str, Vec<String>) {
    let Some(m) = EXCEPT.find(query) else {
        return (query, vec![]);
    };
    let exclusions = SPLIT
        .split(&query[m.end()..])
        .map(|s| s.trim_matches(|c: char| c.is_whitespace() || c == '.'))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    (query[..m.start()].trim(), exclusions)
}

pub(super) fn mapped(query: &str) -> Vec<&'static catalog::Category> {
    let target = audience_clause(query).unwrap_or(query);
    let lower = target.to_ascii_lowercase();
    let target = match lower.find(" serving ") {
        Some(i) if audience_clause(query).is_some() => &target[..i],
        _ => target,
    };
    let mut found = catalog::match_query(target);
    if target.to_lowercase().contains("federal contractor")
        || target.to_lowercase().contains("government contractor")
    {
        found.retain(|c| c.id != "builder");
    }
    if found
        .iter()
        .any(|c| c.sector == "trades" && c.id != "builder")
        && !target.to_lowercase().contains("general contractor")
    {
        found.retain(|c| c.id != "builder");
    }
    found
}

pub(super) fn reference_targets(query: &str, segments: &mut Vec<TargetSegment>) {
    if segments.iter().any(|s| s.id == signals::TV_SEGMENT) {
        return;
    }
    let target = audience_clause(query).unwrap_or(query);
    let mut extra = Vec::new();
    for clause in SPLIT.split(target) {
        if !mapped(clause).is_empty() {
            continue;
        }
        let clause = clause.trim();
        let text = clause.to_lowercase();
        let (id, label) = if [
            "federal contractor",
            "federal supplier",
            "government contractor",
            "federal award recipient",
        ]
        .iter()
        .any(|t| text.contains(t))
        {
            ("federal_supplier", "Federal contract recipient")
        } else if [
            "public compan",
            "publicly traded",
            "reporting compan",
            "sec filer",
        ]
        .iter()
        .any(|t| text.contains(t))
        {
            ("public_company", "Public reporting company")
        } else if [
            "television production compan",
            "tv production compan",
            "television studio",
            "tv studio",
        ]
        .iter()
        .any(|s| text.contains(s))
        {
            (signals::TV_SEGMENT, "Television production companies")
        } else if text.contains("literary agen") {
            ("literary_agency", "Literary agency")
        } else if text.contains("book publish") || text.contains("publisher") {
            ("book_publisher", "Book publisher")
        } else if text.contains("research institut")
            || text.contains("research organi")
            || text.contains("research center")
        {
            ("research_institute", "Research institute")
        } else if text.contains("universit") {
            ("university", "University")
        } else if text.contains("nonprofit") || text.contains("non-profit") {
            ("nonprofit", "Nonprofit organization")
        } else {
            let terms = reference_terms(clause);
            if terms.is_empty()
                || !segments.iter().any(|s| s.discovery_category.is_some())
                || terms.len() < 4
                || [
                    "small businesses",
                    "companies",
                    "local businesses",
                    "small business",
                ]
                .contains(&terms.as_str())
            {
                continue;
            }
            extra.push(TargetSegment {
                id: format!("reference_{}", extra.len()),
                label: terms,
                discovery_category: None,
            });
            continue;
        };
        if !extra.iter().any(|s| s.id == id) {
            extra.push(TargetSegment {
                id: id.into(),
                label: label.into(),
                discovery_category: None,
            });
        }
    }
    if !extra.is_empty() {
        segments.retain(|s| s.id != catalog::GENERAL_BUSINESS);
        segments.extend(extra);
    }
}

pub(super) fn related(
    query: &str,
    segments: &[TargetSegment],
    exclusions: &[String],
    assumptions: &mut Vec<String>,
) -> Vec<TargetSegment> {
    let lower = query.to_lowercase();
    let text = crate::matcher::Text::new(&lower);
    if ["only", "exclusively", "specifically", "strictly"]
        .iter()
        .any(|w| text.mentions(w))
        || segments.iter().any(|s| s.id == signals::TV_SEGMENT)
    {
        return vec![];
    }
    let omit = exclusions
        .iter()
        .flat_map(|e| catalog::match_query(e))
        .map(|c| c.id)
        .collect::<HashSet<_>>();
    let mut out = Vec::new();
    for target in segments {
        let Some(base) = catalog::find(&target.id) else {
            continue;
        };
        let next = match base.sector {
            "trades" => vec![
                "electrician",
                "pest_control",
                "locksmith",
                "plumber",
                "hvac",
            ],
            _ => catalog::CATEGORIES
                .iter()
                .filter(|c| c.sector == base.sector && c.signals == base.signals)
                .map(|c| c.id)
                .collect(),
        };
        let picks = next
            .into_iter()
            .filter(|id| {
                !omit.contains(id)
                    && !segments.iter().any(|s| s.id == *id)
                    && crate::overture::supports(id)
            })
            .take(2);
        for id in picks {
            if out.iter().any(|s: &TargetSegment| s.id == id) {
                continue;
            }
            if let Some(s) = segment_template(id) {
                assumptions.push(format!(
                    "Related market · {} and {} share {}. These results stay separate.",
                    s.label,
                    base.label,
                    if base.sector == "trades" {
                        "service calls and appointment scheduling"
                    } else {
                        "similar customer and operational workflows"
                    }
                ));
                out.push(s);
            }
        }
    }
    out
}

pub(super) fn unlisted_market(included: &str) -> Option<String> {
    let clause = audience_clause(included)?.to_ascii_lowercase();
    let end = [
        " serving ",
        " with ",
        " who ",
        " that ",
        " located ",
        " in ",
        " near ",
    ]
    .iter()
    .filter_map(|m| clause.find(m))
    .min()
    .unwrap_or(clause.len());
    let terms = reference_terms(&clause[..end]);
    let words: Vec<_> = terms
        .split_whitespace()
        .filter(|w| {
            !matches!(
                *w,
                "public"
                    | "large"
                    | "private"
                    | "small"
                    | "local"
                    | "independent"
                    | "nearby"
                    | "new"
                    | "american"
                    | "regional"
                    | "only"
                    | "organizations"
                    | "teams"
                    | "owners"
                    | "professionals"
                    | "operators"
            )
        })
        .collect();
    if words.is_empty()
        || words.len() > 4
        || words
            .iter()
            .any(|w| w.len() > 32 || !w.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        return None;
    }
    Some(words.join(" "))
}

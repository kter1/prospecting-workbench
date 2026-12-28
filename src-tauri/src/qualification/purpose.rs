//! Invitation searches authorize a single first-party route with its own
//! purpose, format and material limits. No ordinary sales contact grants it.
use super::official;
use crate::matcher::{normalized, Text};
use crate::models::{Evidence, FitFeature, HardGate, ProspectPackage, SearchBrief};
use regex::Regex;
use std::sync::LazyLock;

static INVITE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:accept(?:s|ing)?|welcomes?|open to|invites?|send|submit|open for)\b(?:[ ,-]+[a-z]+){0,7}[ ,-]+quer(?:y|ies)\b|\bqueries (?:are )?(?:welcome|open|accepted)\b").unwrap()
});
static CLOSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:closed|paused|suspended|not (?:currently )?(?:open|accepting|taking|reviewing)|do(?:es)? not accept|no unsolicited|no quer(?:y|ies)|by (?:referral|invitation)|agent(?:ed)? only|represented writers only|referral required|submission fee|submission window|deadline|reopens?|opens? (?:in|on)|until \w+|through 20\d\d)\b").unwrap()
});
static LIMITED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:only (?:accept|consider|review|seek)|(?:manuscripts?|submissions?|queries|projects?) (?:must be|limited to)|(?:fiction|nonfiction|fantasy|horror|comedy|drama|romance|thrillers?|children|documentar(?:y|ies)|unscripted|scripted|writers?|authors?|residents?) only)\b").unwrap()
});

pub(super) fn restrictions_match(brief: &SearchBrief, policy: &str) -> bool {
    let text = normalized(policy);
    if !LIMITED.is_match(&text) {
        return true;
    }
    let requested = Text::new(&brief.query);
    let words = Text::new(&text);
    // Seller location is distinct from the search's target geography.
    if words.mentions("resident")
        || words.mentions("writers only")
        || words.mentions("authors only")
    {
        return false;
    }
    [
        "fantasy",
        "horror",
        "comedy",
        "drama",
        "romance",
        "thriller",
        "nonfiction",
        "fiction",
        "children",
        "documentary",
        "unscripted",
        "scripted",
    ]
    .iter()
    .all(|genre| !words.mentions(genre) || requested.mentions(genre))
}

// Never lend a named agent's invitation to a neighbouring mailbox.
// A bare agency invitation may point to a department, while a named
// recipient must be addressed in that same sentence.
fn recipient_match(line: &str, email: &str) -> bool {
    static PERSON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
      r"(?i)^(?:agent\s+)?([\p{L}'-]+)(?:\s+([\p{L}'-]+))?\s+(?:is (?:currently )?(?:open|accepting)|accepts|welcomes|invites)\b"
    ).unwrap()
    });
    let local = email.split_once('@').unwrap().0;
    let Some(name) = PERSON.captures(line) else {
        return matches!(
            local,
            "queries" | "query" | "submissions" | "pitches" | "scripts" | "literary"
        );
    };
    let first = name[1].to_lowercase();
    let last = name
        .get(2)
        .map_or(String::new(), |s| s.as_str().to_lowercase());
    let mailbox = normalized(local).replace(' ', "");
    if ["agency", "literary", "team", "studio", "company", "we"].contains(&first.as_str())
        || ["agency", "team", "studio", "company"].contains(&last.as_str())
    {
        return matches!(local, "queries" | "query" | "submissions" | "literary");
    }
    line.to_lowercase().contains(email)
        && (mailbox == first
            || mailbox == last
            || mailbox == format!("{first}{last}")
            || (!last.is_empty() && mailbox == format!("{}{last}", first.chars().next().unwrap())))
}

fn literary_route<'a>(
    pkg: &'a ProspectPackage,
    brief: &SearchBrief,
    row: &'a Evidence,
) -> Option<&'a str> {
    if row.source_kind != "tv_policy"
        || !official(pkg, row)
        || !restrictions_match(brief, &row.excerpt)
    {
        return None;
    }
    let requested = Text::new(&brief.query);
    let lines = row.excerpt.lines().map(str::trim).collect::<Vec<_>>();
    for (i, line) in lines.iter().enumerate() {
        if !INVITE.is_match(line) || CLOSED.is_match(line) {
            continue;
        }
        let terms = Text::new(line);
        let format = if requested.mentions("pilot")
            || requested.mentions("screenwriter")
            || requested.mentions("screenplay")
        {
            ["pilot", "screenplay", "television", "tv", "screenwriter"]
                .iter()
                .any(|s| terms.mentions(s))
        } else {
            [
                "book",
                "manuscript",
                "novel",
                "author",
                "writer",
                "literary",
                "fiction",
                "nonfiction",
            ]
            .iter()
            .any(|s| terms.mentions(s))
        };
        if !format {
            continue;
        }
        let mut directions = line.to_lowercase();
        if !directions.contains('@') {
            let Some(next) = lines.get(i + 1) else {
                continue;
            };
            let next = next.to_lowercase();
            if ![
                "queries:",
                "query letters:",
                "submissions:",
                "send queries to ",
                "queries@",
                "query@",
            ]
            .iter()
            .any(|word| next.starts_with(word))
            {
                continue;
            }
            directions = next;
        }
        if directions.matches('@').count() != 1 {
            continue;
        }
        for contact in &pkg.contacts {
            let email = contact.value.to_lowercase();
            if !contact.kind.ends_with("email")
                || contact.account_id != pkg.account.id
                || !crate::research::contacts::contains_email(&directions, &email)
                || !crate::research::contacts::query_address(&pkg.account, &email)
                || !recipient_match(line, &email)
            {
                continue;
            }
            let prefix = directions
                .split_once(&email)?
                .0
                .trim_end_matches([' ', ':', '-']);
            let dedicated = email.starts_with("queries@")
                || email.starts_with("query@")
                || email.starts_with("submissions@");
            let directed = [
                " to",
                " at",
                " via",
                "queries",
                "submissions",
                "query letters",
            ]
            .iter()
            .any(|v| prefix.ends_with(v));
            if !(directed || (dedicated && prefix.is_empty()))
                || [
                    "press",
                    "other agent",
                    "internships",
                    "publicity",
                    "jobs",
                    "careers",
                    "rights only",
                    "general inquiries",
                ]
                .iter()
                .any(|v| prefix.contains(v))
            {
                continue;
            }
            return Some(&contact.value);
        }
    }
    None
}

pub(super) fn literary_gate(
    package: &ProspectPackage,
    brief: &SearchBrief,
    gates: &mut Vec<HardGate>,
    features: &mut Vec<FitFeature>,
) {
    let closed = package.evidence.iter().find(|e| {
        e.source_kind == "tv_policy" && official(package, e) && CLOSED.is_match(&e.excerpt)
    });
    let route = package
        .evidence
        .iter()
        .find_map(|row| literary_route(package, brief, row).map(|email| (row, email)));
    let (status, reason) = if let Some(row) = closed {
        features.push(FitFeature {
            rule_id: "literary_restriction".into(),
            label: "Review current submission restrictions.".into(),
            component: "policy".into(),
            value: "restricted".into(),
            points_awarded: 0,
            evidence_ids: vec![row.id.clone()],
            confidence: "high".into(),
        });
        (
            "unknown",
            "Submission restrictions or a dated window require checking the current policy.".into(),
        )
    } else if let Some((row, email)) = route {
        let reason =
            format!("Written query only via {email}. Do not attach a manuscript or script.");
        features.push(FitFeature {
            rule_id: "literary_route".into(),
            label: reason.clone(),
            component: "policy".into(),
            value: email.to_owned(),
            points_awarded: 0,
            evidence_ids: vec![row.id.clone()],
            confidence: "high".into(),
        });
        ("pass", reason)
    } else {
        ("unknown","Verify a current invitation covering this material and a recipient on the same policy.".into())
    };
    gates.push(HardGate {
        label: "Literary query permission".into(),
        status: status.into(),
        reason,
    });
}

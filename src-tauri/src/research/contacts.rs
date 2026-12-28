//! Passive contact extraction. Never treat markup, navigation, JSON-LD or
//! contact labels as product evidence, submission permission or a URL to visit.
use super::*;
use crate::safety::{looks_like_embedded_instruction, validate_url};
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ContactBlock {
    pub(super) quote: String,
    value: String,
    owner: Option<String>,
    locality: Option<String>,
}

static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z0-9._%+\-]+@[a-z0-9.\-]+\.[a-z]{2,}\b").unwrap());
static PHONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\+?1[ .\-]?)?(?:\([2-9][0-9]{2}\)|[2-9][0-9]{2})[ .\-]?[2-9][0-9]{2}[ .\-]?[0-9]{4}(?:(?:;ext=|[, ]*(?:ext(?:ension)?\.?|x)[:. ]*)[0-9]{1,8})?\b",
    )
    .unwrap()
});
static BUSINESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:business|corporate|company|office|main|switchboard|reception|dispatch|telephone|tel|phone|call us|call today|contact us|customer service|sales|reservations|appointments)\b").unwrap()
});
static EXCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:mobile|cell(?:ular)?|text me|personal (?:phone|email|line|number)|private|sample|demo|example (?:phone|email|number)|tracking|fax|web design|designed by|powered by|website by|vendor|directory|advertiser|do not (?:call|contact)|no longer|closed permanently|former (?:office|number))\b").unwrap()
});
const MAX_BLOCKS: usize = 48;

// Bare city labels in branch selectors often omit "office". A short
// unknown location label is ambiguous even when it is absent from our metro
// list. A contact for another location must not escape through cached evidence.
pub(crate) fn scoped_line(account: &Account, quote: &str, value: &str) -> bool {
    let Some(number) = db::normalize_us_phone(value) else {
        return false;
    };
    let Some(first) = PHONE.find(quote) else {
        return false;
    };
    let mut matches = false;
    for item in PHONE.find_iter(quote) {
        let Some(listed) = db::normalize_us_phone(item.as_str()) else {
            return false;
        };
        if listed == number {
            matches = true;
            let tail = quote[item.end()..].trim_start().to_ascii_lowercase();
            if tail.starts_with(";ext")
                || tail.starts_with("ext.")
                || tail.starts_with("extension")
                || tail.starts_with("ext ")
                || tail.starts_with('#')
            {
                return false;
            }
        } else if listed.split(';').next() == number.split(';').next() && listed.contains(';') {
            return false;
        }
    }
    if !matches {
        return false;
    }
    let Some(location) = &account.location else {
        return true;
    };
    static ADDRESS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b([a-z][a-z.'-]*)\s*,\s*([a-z]{2})\s+\d{5}\b").unwrap());
    for address in ADDRESS.captures_iter(quote) {
        let expected = crate::regions::place(location);
        let actual = crate::regions::place(&address[2]);
        if matches!((expected,actual),(Some(a),Some(b)) if a.state!=b.state)
            || (location.contains(',') && !Text::new(location).mentions(&address[1]))
        {
            return false;
        }
    }
    let prefix = quote[..first.start()].trim_end_matches([':', ' ', '-', '–']);
    let prefix = prefix.strip_suffix("tel").unwrap_or(prefix);
    let label = matcher::normalized(prefix);
    if label.is_empty()
        || label.split_whitespace().count() > 4
        || BUSINESS.is_match(&label)
        || label.split_whitespace().any(|word| {
            matches!(
                word,
                "call"
                    | "contact"
                    | "reach"
                    | "service"
                    | "schedule"
                    | "support"
                    | "help"
                    | "free"
                    | "emergency"
                    | "appointments"
                    | "book"
                    | "hours"
                    | "dial"
                    | "hotline"
                    | "estimate"
                    | "estimates"
                    | "request"
                    | "today"
                    | "now"
            )
        })
        || !label.chars().all(|c| c.is_ascii_alphabetic() || c == ' ')
    {
        return true;
    }
    Text::new(location).mentions(&label) || Text::new(&account.name).mentions(&label)
}

impl ContactBlock {
    pub(super) fn contact(&self, account: &Account, url: &Url) -> Option<(String, String, String)> {
        let domain = account.domain.as_deref()?;
        if db::normalize_domain(url.as_str()).as_deref() != Some(domain) {
            return None;
        }
        if let Some(owner) = &self.owner {
            let name = matcher::normalized(&account.name);
            let listed = matcher::normalized(owner);
            if listed.is_empty()
                || name.is_empty()
                || !(listed == name
                    || listed
                        .strip_prefix(&name)
                        .is_some_and(|suffix| matches!(suffix, " llc" | " inc" | " ltd" | " corp"))
                    || name
                        .strip_prefix(&listed)
                        .is_some_and(|suffix| matches!(suffix, " llc" | " inc" | " ltd" | " corp")))
            {
                return None;
            }
        }
        if let Some(city) = &self.locality {
            if !Text::new(account.location.as_deref()?).mentions(city) {
                return None;
            }
        } else if let Some(location) = account.location.as_deref().and_then(crate::regions::place) {
            // A chain can publish a contact card for another office on the
            // same domain. A shared brand does not transfer that route.
            let label = self.quote.to_ascii_lowercase();
            for term in [" office", " branch", " location"] {
                if let Some((place, _)) = label.split_once(term) {
                    if crate::regions::place(place).is_some_and(|listed| {
                        location.state != listed.state ||
                        matches!((location.metro, listed.metro), (Some(a), Some(b)) if a != b)
                    }) {
                        return None;
                    }
                }
            }
        }
        if let Some((local, host)) = self.value.split_once('@') {
            if !(host == domain || host.ends_with(&format!(".{domain}")))
                || matches!(
                    local,
                    "noreply"
                        | "no-reply"
                        | "donotreply"
                        | "example"
                        | "sample"
                        | "test"
                        | "personal"
                        | "privacy"
                        | "abuse"
                        | "webmaster"
                )
            {
                return None;
            }
            let kind = if matches!(
                local,
                "info"
                    | "sales"
                    | "hello"
                    | "contact"
                    | "support"
                    | "business"
                    | "office"
                    | "service"
                    | "dispatch"
                    | "bookings"
                    | "appointments"
                    | "queries"
                    | "submissions"
            ) {
                "role_email"
            } else {
                "work_email"
            };
            return Some((kind.into(), self.value.clone(), "high".into()));
        }
        (matches!(source_kind(url).as_str(), "contact_page" | "company_page")
            && scoped_line(account, &self.quote, &self.value))
        .then(|| ("company_main".into(), self.value.clone(), "medium".into()))
    }
}

fn admissible(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 500
        && !looks_like_embedded_instruction(text)
        && !EXCLUDE.is_match(text)
}

fn normalized_phone(value: &str) -> Option<String> {
    let phone = db::normalize_us_phone(value)?;
    let digits = phone[2..].split(';').next()?;
    if !PHONE.is_match(digits) || digits.as_bytes().iter().all(|d| *d == digits.as_bytes()[0]) {
        return None;
    }
    Some(phone)
}

pub(super) fn plain_text(line: &str) -> Vec<ContactBlock> {
    let mut out = vec![];
    if !admissible(line) {
        return out;
    }
    let block = |value| ContactBlock {
        value,
        quote: line.to_owned(),
        owner: None,
        locality: None,
    };
    for email in EMAIL.find_iter(line).take(8) {
        out.push(block(email.as_str().to_ascii_lowercase()));
    }
    if BUSINESS.is_match(line) {
        let mut numbers = PHONE
            .find_iter(line)
            .filter(|m| !line[..m.start()].ends_with(|c: char| c.is_ascii_digit()));
        if let (Some(found), None) = (numbers.next(), numbers.next()) {
            if let Some(number) = normalized_phone(found.as_str()) {
                out.push(block(number));
            }
        }
    }
    out
}

fn excluded(node: ElementRef<'_>) -> bool {
    let element = node.value();
    matches!(
        element.name(),
        "script"
            | "style"
            | "noscript"
            | "svg"
            | "canvas"
            | "iframe"
            | "object"
            | "embed"
            | "form"
            | "template"
            | "button"
            | "textarea"
            | "select"
            | "head"
    ) || element.attr("hidden").is_some()
        || element
            .attr("aria-hidden")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
        || element.attr("style").is_some_and(|s| {
            let style = s.to_ascii_lowercase().replace(char::is_whitespace, "");
            style.contains("display:none") || style.contains("visibility:hidden")
        })
        || element.attr("class").is_some_and(|s| {
            s.split_whitespace().any(|s| {
                matches!(
                    s,
                    "hidden"
                        | "d-none"
                        | "tracking"
                        | "call-tracking"
                        | "callrail"
                        | "phone-tracking"
                )
            })
        })
}

fn visible(node: ElementRef<'_>) -> bool {
    std::iter::once(node)
        .chain(node.ancestors().filter_map(ElementRef::wrap))
        .take(32)
        .enumerate()
        .all(|(n, el)| n < 31 && !excluded(el))
}

// Limit context to the nearby label, never a page-wide collection of numbers.
fn context(node: ElementRef<'_>) -> String {
    let mut label = String::new();
    for part in node.descendants().take(64) {
        if !part.value().is_text()
            || !part
                .parent()
                .and_then(ElementRef::wrap)
                .is_some_and(visible)
        {
            continue;
        }
        let text = part.value().as_text().unwrap().trim();
        if text.is_empty() {
            continue;
        }
        if label.len() + text.len() > 360 {
            break;
        }
        if !label.is_empty() {
            label.push(' ');
        }
        label.push_str(text);
    }
    label
}

fn linked(node: ElementRef<'_>, href: &str) -> Option<ContactBlock> {
    let (scheme, target) = href.split_once(':')?;
    if scheme.eq_ignore_ascii_case("tel") && target.contains(['?', '#']) {
        return None;
    }
    let target = target.split(['?', '#']).next()?.trim();
    if target.len() > 128 {
        return None;
    }
    let target = target
        .replace("%40", "@")
        .replace("%2B", "+")
        .replace("%20", " ");
    let email = scheme.eq_ignore_ascii_case("mailto");
    let value = if email {
        if EMAIL.find(&target)?.as_str() != target {
            return None;
        }
        target.to_ascii_lowercase()
    } else if scheme.eq_ignore_ascii_case("tel") {
        normalized_phone(&target)?
    } else {
        return None;
    };
    let parent = node.parent().and_then(ElementRef::wrap);
    let label = context(node);
    let aria = node.value().attr("aria-label").unwrap_or("");
    let local = parent
        .filter(|el| !matches!(el.value().name(), "body" | "main" | "article" | "section"))
        .map(context)
        .unwrap_or_default();
    let detail = if local.is_empty() || !local.contains(&label) {
        &label
    } else {
        &local
    };
    let quote = format!("{detail} {aria} {scheme}:{target}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !admissible(&quote)
        || (!email
            && !BUSINESS.is_match(&format!("{detail} {aria}"))
            && !node
                .ancestors()
                .filter_map(ElementRef::wrap)
                .any(|n| matches!(n.value().name(), "footer" | "address" | "header")))
    {
        return None;
    }
    if !email
        && PHONE.find_iter(&label).any(|found| {
            let other = normalized_phone(found.as_str());
            other.as_ref() != Some(&value) && other.as_deref() != value.split(';').next()
        })
    {
        return None;
    }
    if email
        && EMAIL
            .find_iter(&label)
            .any(|found| !found.as_str().eq_ignore_ascii_case(&value))
    {
        return None;
    }
    Some(ContactBlock {
        value,
        quote,
        owner: None,
        locality: None,
    })
}

fn structured(item: &Value, base: &Url, out: &mut Vec<ContactBlock>) {
    let kind = item["@type"].as_str().unwrap_or("");
    if !matches!(
        kind,
        "Organization"
            | "LocalBusiness"
            | "Corporation"
            | "ProfessionalService"
            | "HomeAndConstructionBusiness"
            | "HVACBusiness"
            | "Plumber"
            | "Electrician"
            | "Restaurant"
            | "MedicalBusiness"
            | "Store"
            | "EducationalOrganization"
            | "ResearchOrganization"
    ) {
        return;
    }
    let Some(owner) = item["name"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 130)
    else {
        return;
    };
    if let Some(url) = item["url"].as_str() {
        if !base.join(url).is_ok_and(|url| {
            db::normalize_domain(url.as_str()) == db::normalize_domain(base.as_str())
        }) {
            return;
        }
    }
    let city = item["address"]["addressLocality"].as_str();
    let points = &item["contactPoint"];
    let entries: &[Value] = points
        .as_array()
        .map_or(std::slice::from_ref(points), Vec::as_slice);
    for entry in std::iter::once(item).chain(
        entries
            .iter()
            .filter(|e| e["@type"] == "ContactPoint")
            .take(8),
    ) {
        if out.len() >= MAX_BLOCKS {
            break;
        }
        let purpose = entry["contactType"].as_str().unwrap_or("");
        for key in ["telephone", "email"] {
            let Some(raw) = entry[key].as_str() else {
                continue;
            };
            let quote = format!("{} {} {} {key}: {raw}", owner, city.unwrap_or(""), purpose);
            if !admissible(&quote) {
                continue;
            }
            let value = if key == "telephone" {
                normalized_phone(raw)
            } else {
                EMAIL
                    .find(raw)
                    .filter(|m| m.as_str() == raw)
                    .map(|m| m.as_str().to_ascii_lowercase())
            };
            if let Some(value) = value {
                out.push(ContactBlock {
                    value,
                    owner: Some(owner.into()),
                    locality: city.map(str::to_owned),
                    quote,
                });
            }
        }
    }
}

pub(crate) fn from_html(raw: &str, base: &Url, links: &mut Vec<Url>) -> Vec<ContactBlock> {
    let mut out = vec![];
    if !raw.contains('@')
        && !raw.contains("contact")
        && !raw.as_bytes().iter().any(u8::is_ascii_digit)
    {
        return out;
    }
    let doc = Html::parse_document(raw);
    let anchor = Selector::parse("a[href]").unwrap();
    for node in doc.select(&anchor).take(512).filter(|el| visible(*el)) {
        let href = node.value().attr("href").unwrap_or("").trim();
        if let Some(block) = linked(node, href) {
            if out.len() < MAX_BLOCKS {
                out.push(block);
            }
        } else if links.len() < 8 && href.to_ascii_lowercase().contains("contact") {
            if let Ok(url) = base.join(href) {
                if url.origin() == base.origin()
                    && validate_url(&url).is_ok()
                    && !links.contains(&url)
                {
                    links.push(url);
                }
            }
        }
    }
    for node in doc
        .select(&Selector::parse("script[type='application/ld+json']").unwrap())
        .take(12)
    {
        let Some(raw) = node.text().next().filter(|raw| raw.len() <= 64 * 1024) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        let items = json
            .as_array()
            .or_else(|| json["@graph"].as_array())
            .map_or(std::slice::from_ref(&json), Vec::as_slice);
        for item in items.iter().take(32) {
            structured(item, base, &mut out);
        }
    }
    // Only start from visible, unlinked values. A rejected href must never
    // re-enter as text after its contradictory target or label was stripped.
    let mut inspected = 0;
    for node in doc.tree.root().descendants().take(20_000) {
        if out.len() >= MAX_BLOCKS || inspected >= 128 {
            break;
        }
        let Some(text) = node.value().as_text() else {
            continue;
        };
        if !(text.contains('@') || PHONE.is_match(text)) {
            continue;
        }
        let Some(parent) = node.parent().and_then(ElementRef::wrap) else {
            continue;
        };
        if !visible(parent)
            || std::iter::once(parent)
                .chain(parent.ancestors().filter_map(ElementRef::wrap))
                .any(|el| el.value().name() == "a")
        {
            continue;
        }
        inspected += 1;
        let mut label = text.trim().to_owned();
        if label.len() < 160
            && !matches!(
                parent.value().name(),
                "body" | "main" | "section" | "article"
            )
        {
            let container = if matches!(parent.value().name(), "span" | "b" | "strong" | "em" | "i")
            {
                parent.parent().and_then(ElementRef::wrap).unwrap_or(parent)
            } else {
                parent
            };
            let nearby = context(container);
            if nearby.contains(&label) {
                label = nearby;
            }
        }
        let available = MAX_BLOCKS - out.len();
        out.extend(
            plain_text(&label)
                .into_iter()
                .filter(|b| {
                    if b.value.contains('@') {
                        text.to_ascii_lowercase().contains(&b.value)
                    } else {
                        PHONE
                            .find_iter(text)
                            .any(|m| normalized_phone(m.as_str()).as_ref() == Some(&b.value))
                    }
                })
                .take(available),
        );
    }
    out
}

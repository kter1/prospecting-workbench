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

pub(super) static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z0-9._%+\-]+@[a-z0-9.\-]+\.[a-z]{2,}\b").unwrap());
static PHONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:(?:\+1|\b1)[ .\-]?)?(?:\([2-9][0-9]{2}\)|[2-9][0-9]{2})[ .\-]?[2-9][0-9]{2}[ .\-]?[0-9]{4}(?:(?:;ext=|[, ]*(?:ext(?:ension)?\.?|x)[:. ]*)[0-9]{1,8})?\b",
    )
    .unwrap()
});
static BUSINESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:business|corporate|company|office|main|switchboard|reception|dispatch|telephone|tel|phone|call us|call today|contact us|customer service|sales|reservations|appointments)\b").unwrap()
});
static EXCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:mobile|cell(?:ular)?|text me|personal (?:phone|email|line|number)|private|sample|demo|example (?:phone|email|number)|tracking|fax|web design|designed by|powered by|website by|vendor|directory|advertiser|do not (?:call|contact)|no longer|closed permanently|former (?:office|number))\b").unwrap()
});
// A dedicated urgent, personal or administrative channel is not a public
// office line. Match the purpose next to the value, not the industry or offer.
static LIMITED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:existing (?:customers|clients|patients|members)|(?:customer|member|patient|emergency|emergencies|text|sms|support|service|after[- ]hours) only|for (?:emergencies|emergency (?:calls|service)|after[- ]hours (?:help|service))|(?:emergency|after[- ]hours) (?:hotline|number|line|calls|phone)|^(?:emergency|emergency service|after[- ]hours)\s*:?\s*(?:tel:)?\+?1?\s*\(?[2-9]\d{2,10}|opt[- ]out|unsubscribe|privacy (?:inquiries|requests)|(?:media|press) (?:contacts?|inquiries)|employment applications?|send (?:your )?(?:resume|cv)|applicants only|technical support|billing inquiries|accounts (?:receivable|payable))\b"
).unwrap()
});
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b([a-z][a-z.'-]*)\s*,\s*([a-z]{2})\b(?:\s+(\d{5})\b)?").unwrap()
});
static DIRECT_ROLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:business (?:inquiries|email)|sales|contact us|office|customer service|service requests|appointments|estimates|reservations|general inquiries|reach us|email us|requests for quotes)\b"
).unwrap()
});

pub(crate) fn allowed_purpose(quote: &str, value: &str) -> bool {
    if LIMITED.is_match(quote) || EXCLUDE.is_match(quote) {
        return false;
    }
    let Some((local, _)) = value.split_once('@') else {
        return true;
    };
    let local = local.to_ascii_lowercase();
    let bare = local.split('+').next().unwrap_or("");
    let role = bare
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or("");
    if matches!(
        role,
        "hr" | "jobs"
            | "careers"
            | "career"
            | "hiring"
            | "recruiting"
            | "employment"
            | "resumes"
            | "press"
            | "media"
            | "pr"
            | "legal"
            | "privacy"
            | "billing"
            | "accounting"
            | "payroll"
            | "invoices"
            | "payments"
            | "abuse"
            | "webmaster"
            | "security"
            | "compliance"
            | "noreply"
            | "donotreply"
            | "test"
            | "example"
            | "personal"
            | "sample"
            | "returns"
            | "complaints"
            | "warranty"
            | "technical"
            | "investors"
            | "investor"
            | "refunds"
            | "copyright"
            | "accessibility"
            | "donations"
    ) || matches!(bare, "no-reply" | "do-not-reply")
    {
        return false;
    }
    matches!(
        role,
        "info"
            | "sales"
            | "contact"
            | "hello"
            | "general"
            | "business"
            | "service"
            | "services"
            | "shop"
            | "support"
            | "office"
            | "admin"
            | "dispatch"
            | "inquiries"
            | "bookings"
            | "appointments"
            | "estimates"
            | "quotes"
            | "reservations"
            | "reception"
            | "frontdesk"
            | "queries"
            | "submissions"
    ) || DIRECT_ROLE.is_match(&EMAIL.replace_all(quote, ""))
}

const MAX_BLOCKS: usize = 48;

// Submission inboxes need their own permission check. Reject unrelated
// departments even when a policy page is published on the correct domain.
pub(crate) fn query_address(account: &Account, email: &str) -> bool {
    let Some(domain) = account.domain.as_deref() else {
        return false;
    };
    email.split_once('@').is_some_and(|(local, host)| {
        (domain == host || host.ends_with(&format!(".{domain}")))
            && allowed_purpose("Business email", email)
            && !matches!(
                local,
                "sales"
                    | "support"
                    | "careers"
                    | "marketing"
                    | "casting"
                    | "talent"
                    | "finance"
                    | "rights"
                    | "agents"
                    | "booking"
                    | "events"
            )
    })
}

pub(crate) fn contains_email(quote: &str, email: &str) -> bool {
    EMAIL
        .find_iter(quote)
        .any(|m| m.as_str().eq_ignore_ascii_case(email))
}

pub(crate) fn contains_phone(quote: &str, value: &str) -> bool {
    let Some(expected) = normalized_phone(value) else {
        return false;
    };
    PHONE
        .find_iter(quote)
        .any(|m| normalized_phone(m.as_str()).as_ref() == Some(&expected))
}

fn same_city(actual: &str, expected: &str) -> bool {
    let normalize = |s: &str| {
        matcher::normalized(s)
            .split_whitespace()
            .map(|word| match word {
                "mt" => "mount",
                "st" => "saint",
                other => other,
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    normalize(actual) == normalize(expected)
}

// Require the same value next to the requested office, not just somewhere
// in the same contact page, before accepting a shared switchboard.
pub(crate) fn local_line(account: &Account, quote: &str, value: &str) -> bool {
    let Some((city, _)) = account.location.as_deref().and_then(|s| s.split_once(',')) else {
        return false;
    };
    let Some(number) = normalized_phone(value) else {
        return false;
    };
    if city.is_empty()
        || city.ends_with(" metro")
        || !allowed_purpose(quote, value)
        || !scoped_line(account, quote, &number)
    {
        return false;
    }
    if let Some(local) = city_menu(account, quote, &number) {
        return local;
    }
    if PHONE
        .find_iter(quote)
        .any(|m| normalized_phone(m.as_str()).as_deref() != Some(number.as_str()))
    {
        return false;
    }
    let text = Text::new(quote);
    if text.mentions(&format!("{city} office")) || text.mentions(&format!("{city} branch")) {
        return true;
    }
    let Some(expected) = account.location.as_deref().and_then(crate::regions::place) else {
        return false;
    };
    ADDRESS.captures_iter(quote).any(|a| {
        let place = &quote[..a.get(1).unwrap().end()];
        let n = city.split_whitespace().count();
        let words = place.split_whitespace().collect::<Vec<_>>();
        let label = words[words.len().saturating_sub(n)..].join(" ");
        crate::regions::place(&a[2]).is_some_and(|p| p.state == expected.state)
            && same_city(&label, city)
            && PHONE
                .find_iter(quote)
                .any(|m| m.start().abs_diff(a.get(0).unwrap().end()) <= 96)
    })
}

// Some sites publish a menu of "number (town)" links. All anchors can
// share the same surrounding text. Match the label immediately following
// each number, never the mere presence of the expected town in the menu.
fn city_menu(account: &Account, quote: &str, value: &str) -> Option<bool> {
    if !quote.contains('(') || !quote.contains(')') {
        return None;
    }
    let (city, _) = account.location.as_deref()?.split_once(',')?;
    let city = matcher::normalized(city);
    if city.is_empty() || city.ends_with(" metro") {
        return None;
    }
    static LABEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*\(([\p{L}][\p{L} .’'-]{1,50})\)").unwrap());
    let mut labels = HashSet::new();
    let mut matched = false;
    let mut different = false;
    for m in PHONE.find_iter(quote) {
        let Some(captures) = LABEL.captures(&quote[m.end()..]) else {
            continue;
        };
        let label = matcher::normalized(&captures[1]);
        if matches!(
            label.as_str(),
            "sales"
                | "support"
                | "main"
                | "scheduling"
                | "office"
                | "fax"
                | "tel"
                | "local"
                | "phone"
                | "toll free"
                | "service"
        ) {
            continue;
        }
        if normalized_phone(m.as_str()).as_deref() == Some(value) {
            if same_city(&label, &city) {
                matched = true;
            } else {
                different = true;
            }
        }
        labels.insert(label);
    }
    // An explicit listing at each office is positive evidence of a shared
    // line. A menu of other towns never authorizes the current office.
    (labels.len() > 1 && (matched || different)).then_some(matched)
}

// Bare city labels in branch selectors often omit "office". A short
// unknown location label is ambiguous even when it is absent from our metro
// list. A contact for another location must not escape through cached evidence.
pub(crate) fn scoped_line(account: &Account, quote: &str, value: &str) -> bool {
    let Some(number) = db::normalize_us_phone(value) else {
        return false;
    };
    if city_menu(account, quote, &number) == Some(false) {
        return false;
    }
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
    for address in ADDRESS.captures_iter(quote) {
        let Some(actual) = crate::regions::place(&address[2]) else {
            continue;
        };
        let expected = crate::regions::place(location);
        if expected.is_some_and(|a| a.state != actual.state)
            || (address.get(3).is_some()
                && location.contains(',')
                && !location.contains(" metro")
                && !Text::new(location).mentions(&address[1]))
        {
            return false;
        }
    }
    let prefix = quote[..first.start()].trim_end_matches([':', ' ', '-', '–']);
    let prefix = prefix.strip_suffix("tel").unwrap_or(prefix);
    let label = matcher::normalized(prefix);
    let label = label
        .trim_end_matches(" phone")
        .trim_end_matches(" office")
        .trim_end_matches(" branch");
    if label.is_empty()
        || label.split_whitespace().count() > 4
        || BUSINESS.is_match(label)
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
    Text::new(location).mentions(label) || Text::new(&account.name).mentions(label)
}

/// A current, explicitly labelled branch on a second page outweighs a
/// repeated unlabelled header. Ignore lists with no one-to-one association.
pub(crate) fn another_office(account: &Account, quote: &str, value: &str) -> bool {
    if value.contains('@') || !allowed_purpose(quote, value) {
        return false;
    }
    let Some(number) = PHONE.find(quote) else {
        return false;
    };
    if let Some(local) = city_menu(account, quote, value) {
        return !local;
    }
    // A postal box alone cannot assign a service phone to another office.
    // The box still does not establish a positive contact at this location.
    static MAILBOX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:p\.?\s*o\.?|post office)\s+box\s+\d").unwrap());
    if MAILBOX.is_match(quote) {
        return false;
    }
    // A tel link often repeats the printed number. Different phones
    // leave the association ambiguous, even when one is the target.
    if PHONE
        .find_iter(quote)
        .any(|m| normalized_phone(m.as_str()).as_deref() != Some(value))
    {
        return false;
    }
    let mut addresses = ADDRESS
        .captures_iter(quote)
        .filter(|a| crate::regions::place(&a[2]).is_some());
    let Some(address) = addresses.next() else {
        return false;
    };
    if addresses.next().is_some() {
        return false;
    }
    // In a card headed "City Office", the phone can precede the
    // street address. Require the matching city in the address too.
    if let Some(location) = account
        .location
        .as_ref()
        .filter(|s| s.contains(',') && !s.contains(" metro"))
    {
        let heading = Text::new(&quote[..number.start()]);
        if !Text::new(location).mentions(&address[1])
            && (heading.mentions(&format!("{} office", &address[1]))
                || heading.mentions(&format!("{} branch", &address[1])))
        {
            return true;
        }
    }
    let end = address.get(0).unwrap().end();
    address.get(3).is_some()
        && end <= number.start()
        && number.start() - end <= 96
        && !scoped_line(account, quote, value)
}

impl ContactBlock {
    pub(super) fn other_office(&self, account: &Account, url: &Url) -> bool {
        self.owner.is_none()
            && self.locality.is_none()
            && account.domain.is_some()
            && db::normalize_domain(url.as_str()) == account.domain
            && another_office(account, &self.quote, &self.value)
    }

    pub(super) fn contact(&self, account: &Account, url: &Url) -> Option<(String, String, String)> {
        let domain = account.domain.as_deref()?;
        if !allowed_purpose(&self.quote, &self.value)
            || another_office(account, &self.quote, &self.value)
            || db::normalize_domain(url.as_str()).as_deref() != Some(domain)
        {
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
            if matches!(source_kind(url).as_str(), "careers_page" | "company_news") {
                return None;
            }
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
    // A linked button is often inside a wrapper with its branch address
    // and role in the adjacent heading. Do not borrow a sibling office card.
    let mut local = local;
    if !email && !ADDRESS.is_match(&local) && !LIMITED.is_match(&local) {
        for wrapper in node
            .ancestors()
            .filter_map(ElementRef::wrap)
            .skip(1)
            .take(3)
        {
            if matches!(
                wrapper.value().name(),
                "body" | "main" | "article" | "footer" | "nav"
            ) {
                break;
            }
            let nearby = context(wrapper);
            if !nearby.contains(&local)
                || PHONE
                    .find_iter(&nearby)
                    .any(|m| normalized_phone(m.as_str()).as_deref() != value.split(';').next())
            {
                break;
            }
            if ADDRESS.is_match(&nearby) || LIMITED.is_match(&nearby) {
                local = nearby;
                break;
            }
        }
    }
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
            // An unlabeled structured mailbox can be a stale CMS default.
            // Visible mail links are independently collected above.
            if key == "email" && !DIRECT_ROLE.is_match(purpose) {
                continue;
            }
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

// A site often repeats every branch phone in its header without the city.
// Where the body explicitly pairs those lines with separate addresses, cite
// the actual address and phone together even for the header copies.
fn bind_offices(doc: &Html, blocks: &mut [ContactBlock]) {
    use std::collections::{HashMap, HashSet};
    let numbers = blocks
        .iter()
        .filter(|b| !b.value.contains('@'))
        .map(|b| b.value.as_str())
        .collect::<HashSet<_>>();
    if numbers.len() < 2 {
        return;
    }
    let mut text = String::new();
    for node in doc.tree.root().descendants().take(20_000) {
        let Some(part) = node.value().as_text() else {
            continue;
        };
        if part.trim().is_empty()
            || !node
                .parent()
                .and_then(ElementRef::wrap)
                .is_some_and(visible)
        {
            continue;
        }
        if text.len() + part.len() > 128_000 {
            break;
        }
        text.push(' ');
        text.push_str(part.trim());
    }
    let mut offices = HashMap::new();
    for address in ADDRESS.captures_iter(&text) {
        let Some(zip) = address.get(3) else {
            continue;
        };
        let following = &text[zip.end()..];
        let window = following
            .char_indices()
            .nth(96)
            .map_or(following, |(end, _)| &following[..end]);
        let Some(line) = PHONE.find(window) else {
            continue;
        };
        if !matcher::normalized(&window[..line.start()])
            .split_whitespace()
            .all(|w| {
                matches!(
                    w,
                    "phone"
                        | "call"
                        | "us"
                        | "get"
                        | "directions"
                        | "tel"
                        | "office"
                        | "telephone"
                        | "main"
                )
            })
        {
            continue;
        }
        let Some(number) = normalized_phone(line.as_str()) else {
            continue;
        };
        if !numbers.contains(number.as_str()) {
            continue;
        }
        let label = &text[address.get(0).unwrap().start()..zip.end() + line.end()];
        offices
            .entry(number)
            .or_insert_with(HashMap::new)
            .insert(matcher::normalized(&address[0]), label);
    }
    if offices.len() < 2 {
        return;
    }
    for block in blocks {
        let Some(labels) = offices.get(&block.value) else {
            continue;
        };
        // Shared switchboards can legitimately appear beside several addresses.
        if labels.len() == 1
            && !ADDRESS.is_match(&block.quote)
            && allowed_purpose(&block.quote, &block.value)
        {
            block.quote = labels.values().next().unwrap().to_string();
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
    bind_offices(&doc, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedicated_routes_require_a_public_business_purpose() {
        for addr in [
            "jobs@acme.example",
            "press@acme.example",
            "billing@acme.example",
            "no-reply@acme.example",
        ] {
            assert!(!allowed_purpose("Contact us", addr));
        }
        assert!(!allowed_purpose("Author Pat", "pat@acme.example"));
        assert!(allowed_purpose("For sales contact Pat", "pat@acme.example"));
        assert!(allowed_purpose("Email", "hello@acme.example"));
        assert!(!allowed_purpose("For emergencies call us", "+13035550107"));
        assert!(!allowed_purpose(
            "Emergency Service tel:+13035550107",
            "+13035550107"
        ));
        assert!(!allowed_purpose("Existing customers only", "+13035550107"));
        assert!(allowed_purpose("Office for appointments", "+13035550107"));
    }

    #[test]
    fn nested_role_and_office_labels_follow_their_link() {
        let account: Account = serde_json::from_value(serde_json::json!({
            "id":"a", "name":"Acme", "domain":"acme.example", "status":"new",
            "location":"Newark, New Jersey, United States", "createdAt":"now"
        }))
        .unwrap();
        let base = Url::parse("https://acme.example/contact").unwrap();
        let accepted = |label: &str| {
            let html = format!(
                r#"<div><h2>{label}</h2><p><a href="tel:+19735550107">Office</a></p></div>"#
            );
            from_html(&html, &base, &mut vec![])
                .iter()
                .any(|b| b.contact(&account, &base).is_some())
        };
        let menu="973-555-0107 (East Orange) 973-555-0108 (Newark) 973-555-0109 (Trenton) tel:+19735550107";
        assert!(another_office(&account, menu, "+19735550107"));
        assert!(!scoped_line(&account, menu, "+19735550107"));
        assert!(!another_office(&account, menu, "+19735550108"));
        assert!(scoped_line(&account, menu, "+19735550108"));
        assert!(!another_office(
            &account,
            "PO Box 17 Trenton, NJ 08601 Phone: 973-555-0108",
            "+19735550108"
        ));
        assert_eq!(
            city_menu(
                &account,
                "973-555-0107 (Sales) 973-555-0108 (Support)",
                "+19735550108"
            ),
            None
        );
        // A ZIP ending in 1 must not become a phone's country code.
        let other = "+19735550107";
        assert!(another_office(
            &account,
            "Trenton, NJ 08601 (973) 555-0107",
            other
        ));
        assert!(another_office(
            &account,
            "Trenton Office 973-555-0107 12 First St, Trenton, NJ tel:973-555-0107",
            other
        ));
        assert!(!another_office(
            &account,
            "Newark Office 973-555-0107 12 First St, Newark, NJ tel:973-555-0107",
            other
        ));
        assert!(!another_office(
            &account,
            "Trenton Office 973-555-0107 12 First St, Trenton, NJ tel:973-555-0108",
            other
        ));
        assert!(accepted("Newark, NJ 07102"));
        assert!(!accepted("Portland, ME"));
        assert!(!accepted("Emergency line"));
        let html = r#"<header><p>Phone: 973-555-0107</p><p>Phone: 973-555-0108</p><p>Office: 973-555-0109</p></header>
         <address>Trenton, NJ 08608</address><p>Get Directions Call Us Phone: 973-555-0107</p>
         <address>Newark, NJ 07102</address><p>Phone: 973-555-0108</p>
         <p>Trenton , NJ 08608 Phone: 973-555-0107</p>"#;
        let values = from_html(html, &base, &mut vec![])
            .iter()
            .filter_map(|b| b.contact(&account, &base))
            .map(|c| c.1)
            .collect::<HashSet<_>>();
        assert!(!values.contains("+19735550107"));
        assert!(values.contains("+19735550108"));
        assert!(values.contains("+19735550109"));
    }
}

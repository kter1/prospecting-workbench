# TV query discovery

A TV search can start with two independent sources. **Producer policy pages**
checks a small list of first-party URLs. **Television production companies**
uses Wikidata to find additional producers in the US. Either can run alone.
A failed or throttled directory lookup stays visible in the run warnings even
when the reviewed sites return results.

## What the list establishes

The [source list](../src-tauri/src/signals/producer_sites.rs) stores names,
public office areas and starting URLs only. This sample covers 12 companies
in the US, with locations in California, Florida, Kansas and New York.
A nationwide search checks a company with multiple offices once. A local
search selects a matching office. A country-only entry cannot satisfy a
state or city request. A state-only entry cannot satisfy a city request.
The list contains no inboxes,
stored submission instructions or permission flags. Some companies also
manage writers. A management service alone cannot satisfy the producer check.

First-party pages reviewed on 2026-12-27:

| Candidate | Pages |
| --- | --- |
| Zero Gravity Management | [Writer contact page and offices in Los Angeles and New York](https://www.zerogravitymanagement.com/contact-us/) and [production work](https://www.zerogravitymanagement.com/about-us/) |
| Night Drive Management | [Company and contact information](https://nightdrivela.com/) |
| Auracle Productions | [Malibu studio and query instructions](https://auracleproductions.com/). The invitation is general and the address uses a different domain. Confirm TV eligibility and the official route first. |
| TCBL Productions | [Project review in development](https://www.tcbrainlab.com/) and [Miami Beach office](https://www.tcbrainlab.com/copy-of-catalogue). The site links to a separate form for project submissions. |
| SPACEMOB | [TV series pitch process](https://space-mob.com/pitch-us/), [production work](https://space-mob.com/) and [Kansas location](https://space-mob.com/privacy-policy/). Check the preferred production stage and whether the project fits. |
| Robb Entertainment | [Submission process](https://robbent.com/submissions/) and [company FAQ](https://robbent.com/faqs/) |
| Shaky Alibi Productions | [Reality pitches](https://www.shakyalibiproductions.com/pitch-us), [production work](https://www.shakyalibiproductions.com/about) and [office](https://www.shakyalibiproductions.com/contac) |
| Movikarma | [Pitch process](https://www.movikarma.org/pitch) and [organization](https://www.movikarma.org/) |
| Happy Misfit Productions | [Contact and production work](https://www.happy-misfit.com/contact) |
| YASNY Entertainment | [Pitch process](https://www.yasnyentertainment.com/pitch-us) and [company information](https://www.yasnyentertainment.com/about) |
| Karga Seven Pictures | [Pitch process](https://karga7la.com/pitch-your-idea) and [production work](https://karga7la.com/bio/) |
| B6 Studios | [Studio and creative development](https://www.b6studios.com/) |

## Reading the results

The TV check reads public pages live, including on a re-score. It checks
robots.txt before reading each site. Each search candidate gets one pass of
up to six pages within 18 seconds. The crawler never fills forms or submits
material. Some sites hide their forms or instructions behind scripts, a
login or an external platform. These can remain unverified.

- **Shortlist** requires producer evidence, an explicit invitation covering
  television queries and an official query address or verifiable form.
  Check the cited writer instructions, including what belongs in the body.
  Permission to query never grants permission to send a file.
- **Watchlist** can include a cited TV pitch, script, release or form process.
  Open the cited page to check format, timing and prerequisites. A pitch
  process alone grants no permission to email a query. A producer with only
  a directory entry can also remain unverified.
- **Excluded** includes explicit closures, referral or representation
  requirements, conflicting geography and disallowed formats. Check the
  recorded reason for a failed site check before retrying.

Revisit the links when maintaining the list. Remove obsolete entries and
keep the current permission decision in the live evidence checks.

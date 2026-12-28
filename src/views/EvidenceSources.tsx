import { useState } from "react";
import { openExternal } from "../lib/external";
import { formatDate } from "../lib/format";
import { safePublicWebsite } from "../lib/search";
import type { Evidence, FitFeature } from "../types";

// Unknown optional headcount makes no positive claim. A requested size
// range still has its own mandatory evidence gate on the assessment.
export function needsCitation(feature: FitFeature) {
  return !(
    feature.ruleId === "company_size" &&
    feature.value === "unknown" &&
    feature.pointsAwarded === 0 &&
    !feature.evidenceIds.length
  );
}

export function isCurrent(source?: Evidence) {
  return (
    source?.freshness === "fresh" &&
    source.qualityFlags.every(
      (flag) => !flag.startsWith("expires=") || Date.parse(flag.slice(8)) > Date.now()
    ) &&
    !source.qualityFlags.some((flag) => ["retired", "stale", "contradictory"].includes(flag))
  );
}

function SourceQuote({ source }: { source: Evidence }) {
  const [error, setError] = useState<string>();
  const url = safePublicWebsite(source.sourceUrl);
  const flags = Array.from(
    new Set([source.freshness, ...source.qualityFlags.filter((flag) => !flag.includes("="))])
  );
  return (
    <figure className="discovery-quote">
      <blockquote>{source.excerpt}</blockquote>
      <figcaption>
        {url ? (
          <button type="button" title={url} onClick={() => openExternal(url, setError)}>
            {source.title || new URL(url).hostname} ↗
          </button>
        ) : (
          source.title
        )}
        {" · "}
        {Number.isFinite(Date.parse(source.retrievedAt))
          ? formatDate(source.retrievedAt)
          : "Date unknown"}{" "}
        · {flags.join(" · ")}
      </figcaption>
      {error && <span role="alert">{error}</span>}
    </figure>
  );
}

export function Quotes({ ids, evidence }: { ids: string[]; evidence: Map<string, Evidence> }) {
  const sources = ids.flatMap((id) => evidence.get(id) ?? []);
  return (
    <>
      {sources[0] && <SourceQuote key={sources[0].id} source={sources[0]} />}
      {sources.length > 1 && (
        <details>
          <summary>
            {sources.length - 1} more cited {sources.length === 2 ? "excerpt" : "excerpts"}
          </summary>
          {sources.slice(1).map((source) => (
            <SourceQuote key={source.id} source={source} />
          ))}
        </details>
      )}
      {(!sources.length || sources.length < ids.length) && (
        <small>A cited excerpt is unavailable. Check the original source.</small>
      )}
    </>
  );
}

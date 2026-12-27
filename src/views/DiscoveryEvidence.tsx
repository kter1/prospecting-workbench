import { useEffect, useState } from "react";
import { api } from "../api";
import { openExternal } from "../lib/external";
import { formatDate } from "../lib/format";
import { safePublicWebsite } from "../lib/search";
import type { Evidence, ProspectPackage, SearchRunAccount } from "../types";

export function checking(item: SearchRunAccount) {
  return ["discovered", "screening", "researching"].includes(item.state);
}

export function signals(item: SearchRunAccount) {
  return item.matchedFeatures.filter(
    (feature) => feature.component === "signal" && feature.evidenceIds.length
  );
}

export function isCurrent(source?: Evidence) {
  return (
    source?.freshness === "fresh" &&
    !source.qualityFlags.some((flag) => ["retired", "stale", "contradictory"].includes(flag))
  );
}

function SourceQuote({ source }: { source: Evidence }) {
  const [error, setError] = useState<string>();
  const url = safePublicWebsite(source.sourceUrl);
  const flags = Array.from(new Set([source.freshness, ...source.qualityFlags]));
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

function Proof({
  item,
  data,
  tv,
  evidence,
  needsRefresh
}: {
  item: SearchRunAccount;
  data: ProspectPackage;
  tv: boolean;
  evidence: Map<string, Evidence>;
  needsRefresh: boolean;
}) {
  const contacts = data.contacts.filter(
    (contact) => contact.accountId === item.account.id && evidence.has(contact.evidenceId)
  );
  const features = [
    ...item.matchedFeatures.filter((feature) => feature.component === "policy"),
    ...item.matchedFeatures.filter((feature) => feature.component === "signal"),
    ...item.matchedFeatures.filter(
      (feature) => feature.component !== "signal" && feature.component !== "policy"
    )
  ].filter(
    (feature) =>
      feature.ruleId !== "tv_route" ||
      (!needsRefresh && !data.suppressed && !data.account.trashedAt && item.state === "qualified")
  );
  return (
    <>
      {data.suppressed && <strong className="discovery-hold">Do not contact</strong>}
      {features.length > 0 && (
        <section aria-label="Cited claims" className="discovery-claims">
          {features.map((feature, index) => (
            <details
              key={feature.ruleId}
              open={
                feature.component === "policy" ||
                (feature.component === "signal" && (tv || index < 2))
              }
            >
              <summary>
                {feature.label}{" "}
                <small>
                  +{feature.pointsAwarded} {feature.component === "icp" ? "fit" : feature.component}
                </small>
              </summary>
              {feature.evidenceIds.length ? (
                <Quotes ids={feature.evidenceIds} evidence={evidence} />
              ) : (
                <small>No supporting excerpt was recorded.</small>
              )}
            </details>
          ))}
        </section>
      )}
      <section>
        <h4>{tv ? "Query guidance" : "Business contact"}</h4>
        {data.suppressed || data.account.trashedAt ? (
          <p>Outreach on hold.</p>
        ) : tv ? (
          <p>
            A general contact does not establish permission to submit material. Check the published
            query policy first.
          </p>
        ) : contacts.length ? (
          contacts.map((contact) => {
            const source = evidence.get(contact.evidenceId)!;
            const hold = !isCurrent(source);
            return (
              <details key={contact.id}>
                <summary>
                  {contact.kind.replaceAll("_", " ")} · {hold ? "Recheck needed" : contact.value}{" "}
                  {source.sourceKind === "user_import" && " · User supplied"}
                </summary>
                <SourceQuote source={source} />
              </details>
            );
          })
        ) : (
          <p>
            {checking(item)
              ? "Checking for a public contact."
              : "No contact backed by a stored source."}
          </p>
        )}
      </section>
    </>
  );
}

/** A keyed row fetches the company's package in this run. Discard late replies
 * and resolve claim IDs only against the same company’s stored evidence. */
export function DiscoveryEvidence({
  item,
  runId,
  running,
  tv,
  onOpenAccount
}: {
  item: SearchRunAccount;
  runId: string;
  running: boolean;
  tv: boolean;
  onOpenAccount: (accountId: string, runId: string) => void;
}) {
  const [data, setData] = useState<ProspectPackage>();
  const [error, setError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [linkError, setLinkError] = useState<string>();
  const { account } = item;
  const url = safePublicWebsite(account.websiteUrl);
  const pending = checking(item);
  const label = account.trashedAt
    ? "In Trash"
    : pending
      ? running
        ? "Checking evidence"
        : "Checks paused"
      : item.resultTier === "strong"
        ? "Ready to review"
        : item.resultTier === "near_match"
          ? "On watchlist"
          : item.state === "failed"
            ? "Research failed"
            : "Excluded";
  // biome-ignore lint/correctness/useExhaustiveDependencies: reload on each explicit retry
  useEffect(() => {
    let active = true;
    setError(undefined);
    api
      .getProspectPackage(account.id, runId)
      .then((result) => {
        if (!active) return;
        if (
          result.account.id !== account.id ||
          (result.discoveryContext && result.discoveryContext.searchRunId !== runId)
        ) {
          throw new Error("Evidence belongs to a different prospect or search.");
        }
        setData(result);
      })
      .catch((reason) => {
        if (active) setError(String(reason));
      });
    return () => {
      active = false;
    };
  }, [account.id, runId, attempt]);
  const evidence = new Map(
    (data?.evidence ?? []).filter((row) => row.accountId === account.id).map((row) => [row.id, row])
  );
  const needsRefresh =
    Boolean(data) &&
    item.matchedFeatures.some(
      (feature) =>
        !feature.evidenceIds.length ||
        feature.evidenceIds.some((id) => !isCurrent(evidence.get(id)))
    );
  const missing = [
    ...new Set([
      ...(data?.suppressed ? ["Do not contact this business."] : []),
      ...(needsRefresh
        ? ["Some cited evidence is missing or no longer current. Refresh before outreach."]
        : []),
      ...(account.trashedAt ? ["This prospect is in Trash."] : []),
      ...item.rejectionReasons,
      ...(item.assessment?.hardGates
        .filter((gate) => gate.status !== "pass")
        .map((gate) => gate.reason) ?? [])
    ])
  ];
  return (
    <article className="discovery-evidence" aria-label={account.name}>
      <div className="discovery-identity">
        <div>
          <span className={item.resultTier === "strong" ? "discovery-ready" : "discovery-hold"}>
            {label}
          </span>
          <h3>
            <button type="button" onClick={() => onOpenAccount(account.id, runId)}>
              {account.name}
            </button>
          </h3>
          <small>
            {[
              account.location,
              item.discoverySource,
              item.evidenceConfidence !== "unknown" && `${item.evidenceConfidence} confidence`
            ]
              .filter(Boolean)
              .join(" · ")}
          </small>
        </div>
        {item.score != null && (
          <strong className="discovery-score">
            {item.score}
            <small>Fit</small>
          </strong>
        )}
      </div>
      <section>
        <h4>Why this one</h4>
        <p>{item.discoveryReason}</p>
      </section>
      {error ? (
        <div role="alert">
          Could not load evidence. {error}{" "}
          <button
            type="button"
            className="button ghost"
            onClick={() => setAttempt((value) => value + 1)}
          >
            Retry
          </button>
        </div>
      ) : data ? (
        <Proof item={item} data={data} tv={tv} evidence={evidence} needsRefresh={needsRefresh} />
      ) : (
        <p>Loading cited sources…</p>
      )}
      <section>
        <h4>What's missing</h4>
        {missing.length ? (
          <ul>
            {missing.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
        ) : (
          <p>
            {pending
              ? running
                ? "Research is in progress."
                : "Evidence checks did not finish."
              : item.resultTier === "strong"
                ? "No flagged gaps. Review the cited evidence before outreach."
                : "No specific reason was recorded. Review the source before relying on this result."}
          </p>
        )}
      </section>
      {data &&
        !tv &&
        !data.suppressed &&
        !needsRefresh &&
        !account.trashedAt &&
        item.resultTier === "strong" &&
        signals(item).some((feature) =>
          ["after_hours", "call_first", "intake_hiring"].includes(feature.ruleId)
        ) && (
          <section>
            <h4>Question to ask</h4>
            <p>How do you handle incoming calls when nobody is free to answer?</p>
          </section>
        )}
      <div className="discovery-actions">
        <button
          type="button"
          className="button primary"
          onClick={() => onOpenAccount(account.id, runId)}
        >
          Open prospect
        </button>
        {url && (
          <button
            type="button"
            className="button secondary"
            onClick={() => openExternal(url, setLinkError)}
          >
            Website ↗
          </button>
        )}
      </div>
      {linkError && <p role="alert">{linkError}</p>}
    </article>
  );
}

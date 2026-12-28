import { useEffect, useEffectEvent, useState } from "react";
import { api, isDesktopRuntime } from "../api";
import { outsideShortlist } from "../lib/discovery";
import { openExternal } from "../lib/external";
import { formatDate } from "../lib/format";
import { safePublicWebsite } from "../lib/search";
import type { Evidence, FitFeature, ProspectPackage, SearchRunAccount } from "../types";
import { type Detail, workspace } from "../workspace";
import { isCurrent, needsCitation, Quotes } from "./EvidenceSources";
import { outreachState } from "./ProspectOutreach";
import { type OnReview, ReviewControls } from "./ReviewControls";

export { Quotes } from "./EvidenceSources";

export function checking(item: SearchRunAccount) {
  return ["discovered", "screening", "researching"].includes(item.state);
}

export function signals(item: SearchRunAccount) {
  return item.matchedFeatures.filter(
    (feature) => feature.component === "signal" && feature.evidenceIds.length
  );
}

// A single policy paragraph can prove more than one requirement. Group claims
// only when their complete sets of sources agree, preserving the original links.
function groupClaims(features: FitFeature[], evidence: Map<string, Evidence>, held: boolean) {
  const weight = (claim: FitFeature) =>
    claim.component === "signal" ? 2 : claim.component === "policy" ? 1 : 0;
  const ranked = features
    .filter((claim) => claim.ruleId !== "tv_route" && claim.ruleId !== "tv_body_guidance")
    .sort((a, b) => weight(b) - weight(a) || b.pointsAwarded - a.pointsAwarded);
  const groups = new Map<string, FitFeature[]>();
  for (const claim of ranked) {
    const rows = claim.evidenceIds.flatMap((id) => evidence.get(id) ?? []);
    if (
      !rows.length ||
      rows.length !== claim.evidenceIds.length ||
      (held && rows.some((row) => /@|(?:\d[. ()+-]*){7}/.test(row.excerpt)))
    )
      continue;
    const key = JSON.stringify(
      rows.map((row) => [row.sourceUrl, row.excerpt.trim().replace(/\s+/g, " ")]).sort()
    );
    const group = groups.get(key) ?? [];
    group.push(claim);
    groups.set(key, group);
  }
  return Array.from(groups.values(), (group) => {
    const rules = new Set(group.map((feature) => feature.ruleId));
    return {
      label:
        rules.has("tv_queries") && rules.has("tv_format")
          ? "The producer invites television queries."
          : Array.from(new Set(group.map((feature) => feature.label))).join(" · "),
      ids: group[0].evidenceIds,
      groupedIds: group.flatMap((feature) => feature.evidenceIds)
    };
  });
}

function nextStep(item: SearchRunAccount, tv: boolean, active: boolean) {
  if (checking(item)) {
    return active
      ? "Wait for the public evidence check to finish."
      : "Resume the unfinished checks before deciding.";
  }
  if (item.state === "failed") return "Open the prospect and refresh its public evidence.";
  if (item.resultTier === "excluded") return "Check the exclusion against the original source.";
  const missing = item.assessment?.hardGates.find((gate) => gate.status !== "pass");
  if (tv)
    return "Check the producer’s current invitation, accepted formats and query instructions.";
  if (item.verification?.state === "provisional") return "Check which operator runs each location.";
  if (
    !item.account.websiteUrl &&
    !item.account.domain &&
    missing?.label === "Published business contact"
  )
    return "Check the same business phone and location against two independent sources.";
  if (missing?.label === "Published business contact")
    return "Check the company’s contact page for a published office number or email.";
  if (missing?.label === "Two independent signals")
    return "Look for another sign of fit on the service or booking page.";
  return "Review the remaining gaps before preparing outreach.";
}

function question(item: SearchRunAccount) {
  const rules = new Set(signals(item).map((feature) => feature.ruleId));
  if (rules.has("after_hours")) return "How do you handle urgent calls outside office hours?";
  if (rules.has("intake_hiring")) return "How do you divide incoming calls between team members?";
  if (rules.has("appointment") && rules.has("call_first"))
    return "How do you handle booking calls when the team is busy?";
  if (rules.has("call_first"))
    return "What happens when someone calls and nobody is free to answer?";
}

type Snapshot = { data: ProspectPackage; detail?: Detail };
async function readEvidence(id: string, runId: string): Promise<Snapshot> {
  // Use one consistent snapshot of the package and the same eligibility
  // checks as the prospect screen, including holds from other projects.
  const detail = isDesktopRuntime ? await workspace.detail(id, runId) : undefined;
  const data = detail ? detail.package : await api.getProspectPackage(id, runId);
  if (
    !data ||
    data.account.id !== id ||
    (detail && !data.discoveryContext) ||
    (data.discoveryContext && data.discoveryContext.searchRunId !== runId)
  )
    throw new Error("Evidence belongs to a different prospect or search.");
  return { data, detail };
}

export function DiscoveryEvidence({
  item,
  runId,
  running,
  tv,
  onOpenAccount,
  pinned = false,
  busy = false,
  onRefresh,
  onReview
}: {
  item: SearchRunAccount;
  runId: string;
  running: boolean;
  tv: boolean;
  onOpenAccount: (accountId: string, runId: string) => void;
  pinned?: boolean;
  busy?: boolean;
  onRefresh?: (item: SearchRunAccount) => void;
  onReview?: OnReview;
}) {
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [error, setError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [linkError, setLinkError] = useState<string>();
  const [exported, setExported] = useState<string>();
  const [exporting, setExporting] = useState(false);
  const [changed, setChanged] = useState(false);
  const { account } = item;
  const url = safePublicWebsite(account.websiteUrl);
  const pending = checking(item);
  // A pinned company can leave the visible page as rankings change. Keep
  // the reader and bookmark action in sync with its own current evidence.
  const syncPin = useEffectEvent((data: ProspectPackage) => {
    const context = data.discoveryContext;
    if (!pinned || !context || item.verification?.correction) return;
    onRefresh?.({
      ...item,
      ...context,
      account: data.account,
      score: context.assessment?.total ?? item.score
    });
  });
  const follow = isDesktopRuntime || (pinned && running);
  const updating = pinned && busy;
  // biome-ignore lint/correctness/useExhaustiveDependencies: reload on explicit retry and on entering or leaving the visible page.
  useEffect(() => {
    let active = true;
    let timer: number;
    let prior: string | undefined;
    setSnapshot(undefined);
    setError(undefined);
    async function read() {
      try {
        const result = await readEvidence(account.id, runId);
        if (!active) return;
        const revision = JSON.stringify([
          result.detail?.token,
          result.detail?.routeBlocker,
          result.detail?.usableContacts
        ]);
        if (prior !== undefined && revision !== prior) {
          setChanged(true);
          setExported(undefined);
        }
        prior = revision;
        syncPin(result.data);
        setSnapshot(result);
        setError(undefined);
      } catch (reason) {
        if (!active) return;
        setSnapshot(undefined);
        setError(String(reason));
      }
      if (follow && active) timer = window.setTimeout(read, running ? 5000 : 15000);
    }
    if (!updating) void read();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [account.id, runId, attempt, follow, pinned, updating, running]);

  const { data, detail } = snapshot ?? {};
  const eligibility = data && outreachState(data, detail);
  const isTv =
    tv ||
    eligibility?.tv ||
    item.matchedFeatures.some((feature) => feature.ruleId.startsWith("tv_"));
  const evidence = new Map<string, Evidence>();
  const cutoff = Date.now() - 7 * 86400000;
  for (const row of eligibility?.evidence.values() ?? []) {
    if (isCurrent(row) && (!isTv || Date.parse(row.retrievedAt) >= cutoff))
      evidence.set(row.id, row);
  }
  const stale =
    Boolean(data) &&
    item.matchedFeatures.some(
      (feature) =>
        needsCitation(feature) &&
        (!feature.evidenceIds.length || feature.evidenceIds.some((id) => !evidence.has(id)))
    );
  const trashed = account.trashedAt || data?.account.trashedAt;
  const suppressed =
    account.status === "suppressed" || data?.suppressed || detail?.blockedElsewhere;
  const blocked = Boolean(trashed || suppressed || detail?.notes.decision === "pass");
  const qualified = item.state === "qualified" && item.resultTier !== "excluded";
  const outside = outsideShortlist(item);
  const routes =
    qualified &&
    !blocked &&
    !stale &&
    eligibility &&
    !eligibility.blocked &&
    eligibility.tv === isTv
      ? eligibility.routes
      : [];
  const ready = routes.length > 0 && !item.verification?.correction;
  async function exportContact() {
    if (!ready || !detail || exporting) return;
    setExporting(true);
    try {
      setExported(await workspace.exportUsable(runId, account.id, detail.token));
    } catch (reason) {
      setLinkError(String(reason));
      setSnapshot(undefined);
      setAttempt((v) => v + 1);
    } finally {
      setExporting(false);
    }
  }
  const claims = groupClaims(item.matchedFeatures, evidence, !ready);
  const cited = new Set(claims.flatMap((claim) => claim.groupedIds));
  const guidance = item.matchedFeatures.find((feature) => feature.ruleId === "tv_body_guidance");
  const instructions = guidance?.evidenceIds.filter(
    (id) => !cited.has(id) && !routes.some((route) => route.cited.includes(id))
  );
  const reasons = new Set<string>();
  if (trashed) reasons.add("This prospect is in Trash.");
  if (suppressed) reasons.add("Do not contact this business.");
  if (detail?.notes.decision === "pass") reasons.add("You passed on this prospect.");
  if (stale)
    reasons.add("Some cited evidence is missing or no longer current. Refresh before outreach.");
  if (!outside) for (const reason of item.rejectionReasons) reasons.add(reason);
  for (const gate of item.assessment?.hardGates ?? []) {
    if (gate.status !== "pass") reasons.add(gate.reason);
  }
  if (data && !ready && qualified && !reasons.size) {
    reasons.add(
      detail?.routeBlocker ??
        (isTv
          ? "No current invitation and official query route were verified."
          : "No current published business contact was verified.")
    );
  }
  const gaps = Array.from(reasons);

  function statusLabel() {
    if (trashed) return "In Trash";
    if (blocked) return "Outreach on hold";
    if (pending) return running ? "Checking evidence" : "Checks paused";
    if (ready) return "Ready to review";
    if (qualified) return snapshot ? "Review required" : "Qualified";
    if (item.resultTier === "near_match") return "On watchlist";
    return item.state === "failed" ? "Research failed" : "Excluded";
  }
  const prompt = ready && !isTv && question(item);
  function recommendedAction() {
    if (ready && isTv)
      return (
        guidance?.label ?? "Follow the producer’s query instructions. Leave out files and links."
      );
    if (ready)
      return prompt || "Review the sources and contact channel before preparing a message.";
    if (blocked) return "Open the prospect to review its contact restrictions.";
    if (stale || qualified) return "Refresh the prospect’s public evidence before outreach.";
    return nextStep(item, isTv, running);
  }
  return (
    <article className="discovery-evidence" data-id={account.id} aria-label={account.name}>
      <div className="discovery-identity">
        <div>
          <span className={ready ? "discovery-ready" : "discovery-hold"}>
            {statusLabel()}
            {outside && " · Outside shortlist"}
            {item.rank != null && ` · Rank ${item.rank}`}
          </span>
          <h3>
            <button type="button" onClick={() => onOpenAccount(account.id, runId)}>
              {account.name}
            </button>
          </h3>
          <small>
            {[account.location, account.domain || account.websiteUrl].filter(Boolean).join(" · ")}
          </small>
        </div>
        {item.score != null && (
          <strong className="discovery-score">
            {item.score}
            <small>Fit</small>
          </strong>
        )}
      </div>
      {changed && (
        <p role="status">The evidence or contact restrictions changed. Check the latest sources.</p>
      )}
      {item.verification && (
        <section className="discovery-verification" aria-label="Business identity">
          <h4>
            {item.verification.state === "confirmed"
              ? "Operator confirmed"
              : item.verification.state === "provisional"
                ? "Ownership under review"
                : item.verification.state === "excluded"
                  ? "Outside this search"
                  : "Checking identity"}
          </h4>
          <p>{item.verification.reason}</p>
          {!isTv && (
            <small>
              {account.employeeBand
                ? `Reported size · ${account.employeeBand}`
                : "Employee count unknown"}
            </small>
          )}
          {Number.isFinite(Date.parse(item.verification.updatedAt)) && (
            <small>Last change · {formatDate(item.verification.updatedAt)}</small>
          )}
          {item.verification.locations.length > 1 && (
            <details>
              <summary>{item.verification.locations.length} locations · View offices</summary>
              {item.verification.locations.map((place) => (
                <button
                  key={place.id}
                  type="button"
                  className="button ghost"
                  onClick={() => onOpenAccount(place.id, runId)}
                >
                  {place.name} · {place.location ?? "Location unknown"}
                </button>
              ))}
            </details>
          )}
        </section>
      )}
      <section aria-label="Cited claims" className="discovery-claims">
        <h4>Why this one</h4>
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
        ) : !data ? (
          <p>Loading cited sources…</p>
        ) : claims.length ? (
          claims.map((claim, index) => (
            <details key={claim.ids.join("/")} open={index === 0}>
              <summary>{claim.label}</summary>
              <Quotes ids={claim.ids} evidence={evidence} />
            </details>
          ))
        ) : (
          <p>{pending ? "Waiting for cited evidence." : "No current match evidence to show."}</p>
        )}
      </section>
      {ready && (
        <section className="discovery-route">
          <h4>{isTv ? "Written query only" : "Business contact"}</h4>
          {routes.map((route, index) => {
            const ids = isTv ? route.cited.filter((id) => !cited.has(id)) : route.cited;
            return ids.length ? (
              <details key={route.label}>
                <summary>{isTv ? route.label : `${route.channel} · ${route.label}`}</summary>
                {!isTv && index === 0 && (
                  <small>
                    {account.domain
                      ? "Preferred public contact on the company website"
                      : "Business line confirmed by independent sources"}
                  </small>
                )}
                <Quotes ids={ids} evidence={evidence} />
              </details>
            ) : (
              <p key={route.label}>{route.label}</p>
            );
          })}
        </section>
      )}
      {gaps.length > 0 && (
        <section className="discovery-gaps">
          <h4>What's missing</h4>
          <p>{gaps[0]}</p>
          {gaps.length > 1 && (
            <details>
              <summary>
                {gaps.length - 1} more {gaps.length === 2 ? "gap" : "gaps"}
              </summary>
              <ul>
                {gaps.slice(1).map((reason) => (
                  <li key={reason}>{reason}</li>
                ))}
              </ul>
            </details>
          )}
        </section>
      )}
      {data && (
        <section className="discovery-recommendation">
          <h4>{prompt ? "Question to ask" : ready ? "Next step" : "Next check"}</h4>
          <p>{recommendedAction()}</p>
          {ready && isTv && Boolean(instructions?.length) && (
            <details>
              <summary>Producer instructions</summary>
              <Quotes ids={instructions ?? []} evidence={evidence} />
            </details>
          )}
          {!ready && detail?.checkGap && <p>{detail.checkGap}</p>}
          {detail?.lastAttemptAt && (
            <small>Last attempt · {formatDate(detail.lastAttemptAt)}</small>
          )}
          {detail?.retryExhausted ? (
            <small>Retries paused. Recheck manually or wait for new source data.</small>
          ) : (
            detail?.nextSource && <small>Next source · {detail.nextSource}</small>
          )}
          {detail?.nextCheckAt &&
            Number.isFinite(Date.parse(detail.nextCheckAt)) &&
            !detail.notes.paused &&
            !blocked && <small>Next check · {formatDate(detail.nextCheckAt)}</small>}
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
        {isDesktopRuntime && ready && detail && (
          <button
            type="button"
            className="button secondary"
            disabled={exporting}
            onClick={() => void exportContact()}
          >
            Export verified contact
          </button>
        )}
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
      {exported && <p role="status">Saved locally · {exported}</p>}
      {linkError && <p role="alert">{linkError}</p>}
      {isDesktopRuntime && onReview && (
        <ReviewControls runId={runId} items={[item]} onReview={onReview} />
      )}
      <details className="discovery-more">
        <summary>Discovery source · {item.discoverySource}</summary>
        <p>{item.discoveryReason}</p>
        {item.matchedFeatures.some((feature) => !needsCitation(feature)) && (
          <p>Headcount unknown. Company size was optional.</p>
        )}
        {item.evidenceConfidence !== "unknown" && (
          <small>Evidence confidence · {item.evidenceConfidence}</small>
        )}
        {!gaps.length && (
          <>
            <h4>What's missing</h4>
            <p>
              {ready ? "No flagged gaps." : "Review the evidence before relying on this result."}
            </p>
          </>
        )}
      </details>
    </article>
  );
}

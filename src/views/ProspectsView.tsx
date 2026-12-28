import { useEffect, useState } from "react";
import { isDesktopRuntime } from "../api";
import { Badge } from "../components/Badge";
import type { ConfirmRequest } from "../components/ConfirmDialog";
import { openExternal } from "../lib/external";
import { formatDate } from "../lib/format";
import { safePublicWebsite } from "../lib/search";
import type {
  Account,
  LibraryAction,
  OutcomeKind,
  ProspectPackage,
  ResearchJob,
  SalesPlay
} from "../types";
import { Quotes } from "./DiscoveryEvidence";
import { outreachState, ProspectOutreach } from "./ProspectOutreach";
import { ProspectReview, useProspectReview } from "./ProspectReview";

export function ProspectsView({
  accounts,
  selected: requested,
  runId,
  play,
  onRefresh,
  selectedId,
  busy,
  draftJob,
  onError,
  requestConfirm,
  onSelect,
  onLibraryAction,
  onPermanentDelete,
  onResearch,
  onGenerate,
  onOutcome,
  onSuppress
}: {
  accounts: Account[];
  selected?: ProspectPackage;
  runId?: string;
  play?: SalesPlay;
  onRefresh?: () => Promise<void>;
  selectedId?: string;
  busy?: string;
  draftJob?: ResearchJob;
  onError: (message: string) => void;
  requestConfirm: (request: ConfirmRequest) => void;
  onSelect: (id: string) => void;
  onLibraryAction: (ids: string[], action: LibraryAction) => void;
  onPermanentDelete: (ids: string[]) => void;
  onResearch: () => void;
  onGenerate: (kind?: "initial" | "follow_up") => void;
  onOutcome: (outcome: OutcomeKind) => void;
  onSuppress: (suppressed: boolean) => void;
}) {
  // Parent selection can change before the requested package arrives.
  // Keep every action bound to the account and search the user sees.
  const candidate =
    requested &&
    requested.account.id === selectedId &&
    (runId || accounts.some((account) => account.id === selectedId)) &&
    (!runId || requested.discoveryContext?.searchRunId === runId)
      ? requested
      : undefined;
  const contextId = runId ?? candidate?.discoveryContext?.searchRunId;
  const { detail, review, error, reload } = useProspectReview(candidate, contextId, play);
  const selected = detail?.package ?? candidate;
  // A live search can return a new account before the dashboard refreshes.
  const library =
    selected && !accounts.some((account) => account.id === selected.account.id)
      ? [selected.account, ...accounts]
      : accounts;
  const eligibility = selected ? outreachState(selected, detail) : undefined;
  const ready = Boolean(isDesktopRuntime && detail && !eligibility?.blocked);
  const [filter, setFilter] = useState<"saved" | "favorites" | "all" | "trash">("saved");
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [query, setQuery] = useState("");
  const [manualPage, setManualPage] = useState<number>();
  function showPage(index?: number) {
    setManualPage(index);
    setChecked(new Set());
  }
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-run when the selected account or its library state changes, not on every reload
  useEffect(() => {
    if (selected?.account.trashedAt) setFilter("trash");
    else if (selected && !selected.account.savedAt) setFilter("all");
  }, [selected?.account.id, selected?.account.savedAt, selected?.account.trashedAt]);
  const filtered = library.filter((account) =>
    filter === "trash"
      ? Boolean(account.trashedAt)
      : !account.trashedAt &&
        (filter === "all" || filter === "favorites"
          ? filter === "all" || Boolean(account.favoritedAt)
          : Boolean(account.savedAt))
  );
  // Don't mount the entire project when opening one prospect from a large run.
  // Follow that company until the seller explicitly changes pages.
  const pageSize = 25;
  const terms = query.toLowerCase().trim().split(/\s+/).filter(Boolean);
  const matches = terms.length
    ? filtered.filter((account) => {
        const text = [account.name, account.domain, account.websiteUrl, account.location]
          .join(" ")
          .toLowerCase();
        return terms.every((word) => text.includes(word));
      })
    : filtered;
  const selectedIndex = matches.findIndex((account) => account.id === selectedId);
  const lastPage = Math.ceil(matches.length / pageSize) - 1;
  const page = Math.max(0, Math.min(lastPage, manualPage ?? Math.floor(selectedIndex / pageSize)));
  const start = page * pageSize;
  const visible = matches.slice(start, start + pageSize);
  const visibleIds = visible.map((account) => account.id);
  const selectedIds = visibleIds.filter((id) => checked.has(id));
  const apply = (action: LibraryAction) => {
    onLibraryAction(selectedIds, action);
    setChecked(new Set());
  };
  const assessment = selected?.discoveryContext?.assessment ?? selected?.assessment;
  const generating = Boolean(
    draftJob &&
      draftJob.accountId === selectedId &&
      ["pending", "running"].includes(draftJob.status)
  );
  if (!library.length && !runId) return <EmptyState />;
  return (
    <div className="prospect-layout">
      <section className="account-list panel">
        <div className="library-tabs">
          {(["saved", "favorites", "all", "trash"] as const).map((value) => (
            <button
              type="button"
              className={filter === value ? "active" : ""}
              onClick={() => {
                setFilter(value);
                setQuery("");
                showPage();
              }}
              key={value}
            >
              {value === "all" ? "All discovered" : value}
            </button>
          ))}
        </div>
        {(filtered.length > pageSize || !!query) && (
          <input
            className="library-search"
            type="search"
            aria-label="Filter prospects"
            placeholder="Name, website or location"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              showPage(0);
            }}
          />
        )}
        {lastPage > 0 && (
          <div className="library-pages">
            <button
              type="button"
              aria-label="Previous prospects"
              disabled={!page}
              onClick={() => showPage(page - 1)}
            >
              ←
            </button>
            <span>
              {start + 1}–{start + visible.length} of {matches.length.toLocaleString("en-US")}
            </span>
            <button
              type="button"
              aria-label="Next prospects"
              disabled={page === lastPage}
              onClick={() => showPage(page + 1)}
            >
              →
            </button>
          </div>
        )}
        <div className="list-heading">
          <button
            type="button"
            className="select-all"
            onClick={() =>
              setChecked(selectedIds.length === visible.length ? new Set() : new Set(visibleIds))
            }
          >
            {selectedIds.length === visible.length && visible.length
              ? "Clear all"
              : "Select all visible"}
          </button>
          <span>
            {visible.length}{" "}
            {lastPage > 0 ? "on this page" : visible.length === 1 ? "account" : "accounts"}
          </span>
        </div>
        {selectedIds.length > 0 && (
          <div className="bulk-toolbar compact">
            <strong>{selectedIds.length} selected</strong>
            {filter === "trash" ? (
              <>
                <button type="button" onClick={() => apply("restore")}>
                  Restore
                </button>
                <button
                  type="button"
                  className="danger-text"
                  onClick={() =>
                    requestConfirm({
                      title: "Delete permanently?",
                      body: `${selectedIds.length} trashed prospect${selectedIds.length === 1 ? "" : "s"} and all related evidence will be removed. This cannot be undone.`,
                      confirmLabel: "Delete permanently",
                      onConfirm: () => onPermanentDelete(selectedIds)
                    })
                  }
                >
                  Delete permanently
                </button>
              </>
            ) : (
              <>
                <button type="button" onClick={() => apply("save")}>
                  Save
                </button>
                <button type="button" onClick={() => apply("unsave")}>
                  Unsave
                </button>
                <button type="button" onClick={() => apply("favorite")}>
                  Favorite
                </button>
                <button type="button" onClick={() => apply("unfavorite")}>
                  Unfavorite
                </button>
                <button type="button" className="danger-text" onClick={() => apply("trash")}>
                  Trash
                </button>
              </>
            )}
          </div>
        )}
        {visible.map((account) => (
          <article
            key={account.id}
            className={selectedId === account.id ? "account-row selected" : "account-row"}
          >
            <button
              type="button"
              className={checked.has(account.id) ? "avatar selector selected" : "avatar selector"}
              aria-pressed={checked.has(account.id)}
              aria-label={`Select ${account.name}`}
              onClick={() =>
                setChecked((current) => {
                  const next = new Set(current);
                  next.has(account.id) ? next.delete(account.id) : next.add(account.id);
                  return next;
                })
              }
            >
              {checked.has(account.id) ? "✓" : account.name.slice(0, 2).toUpperCase()}
            </button>
            <button
              type="button"
              className="account-open"
              aria-label={`${account.name} ${account.domain ?? account.websiteUrl ?? "Public-source account"}`}
              onClick={() => onSelect(account.id)}
            >
              <span className="account-meta">
                <strong title={account.name}>{account.name}</strong>
                <small title={account.domain ?? account.websiteUrl}>
                  {account.domain ?? account.websiteUrl ?? "Public-source account"}
                </small>
              </span>
              <span className="score">
                <b>{account.score ?? "—"}</b>
                <small>{account.scoreLabel ?? "Not scored"}</small>
              </span>
            </button>
          </article>
        ))}
        {!visible.length && (
          <p className="muted library-empty">
            {query.trim() ? "No prospects match your filter." : "No prospects in this view."}
          </p>
        )}
      </section>
      <section className="prospect-detail">
        {!selected || !eligibility ? (
          <div className="panel skeleton">Select a prospect to review its full record.</div>
        ) : (
          <>
            <div className="panel detail-hero">
              <div>
                <span className="eyebrow">{selected.account.domain ?? "Public record"}</span>
                <h2>{selected.account.name}</h2>
                {safePublicWebsite(selected.account.websiteUrl) && (
                  <button
                    type="button"
                    className="website-link prominent"
                    onClick={() =>
                      openExternal(safePublicWebsite(selected.account.websiteUrl)!, onError)
                    }
                  >
                    Open website ↗
                  </button>
                )}
                <div className="badge-row">
                  <Badge
                    tone={selected.suppressed || selected.account.trashedAt ? "danger" : "success"}
                  >
                    {selected.account.trashedAt
                      ? "In trash"
                      : selected.suppressed
                        ? "Do not contact"
                        : (selected.discoveryContext?.state.replaceAll("_", " ") ??
                          selected.account.status.replaceAll("_", " "))}
                  </Badge>
                  <Badge>{selected.account.savedAt ? "Saved" : "Unsaved discovery"}</Badge>
                  {selected.account.favoritedAt && <Badge tone="warning">Favorite</Badge>}
                  {selected.account.location && <Badge>{selected.account.location}</Badge>}
                  {selected.account.industry && <Badge>{selected.account.industry}</Badge>}
                  <Badge>{selected.evidence.length} evidence items</Badge>
                </div>
              </div>
              <div className="hero-score">
                <strong>{assessment?.total ?? selected.account.score ?? "—"}</strong>
                <span>fit score</span>
              </div>
            </div>
            <div className="action-strip">
              <button
                type="button"
                className="button secondary"
                disabled={busy === "research" || Boolean(selected.account.trashedAt)}
                onClick={onResearch}
              >
                {busy === "research" ? "Researching…" : "Refresh public evidence"}
              </button>
              <button
                type="button"
                className="button primary"
                disabled={
                  !ready || generating || busy === "draft-readiness" || !selected.evidence.length
                }
                onClick={() => onGenerate("initial")}
              >
                {generating
                  ? `${draftJob?.progressPercent}% · ${draftJob?.progressStage}`
                  : "Generate with Ollama"}
              </button>
              {eligibility.canFollowUp && (
                <button
                  type="button"
                  className="button secondary"
                  disabled={!ready || busy === "draft-readiness" || generating}
                  onClick={() => onGenerate("follow_up")}
                >
                  Draft follow-up
                </button>
              )}
              <button
                type="button"
                className="button ghost danger-text"
                disabled={Boolean(selected.account.trashedAt) || Boolean(detail?.blockedElsewhere)}
                onClick={() => onSuppress(!selected.suppressed)}
              >
                {selected.suppressed ? "Remove suppression" : "Do not contact"}
              </button>
            </div>
            {isDesktopRuntime &&
              (error ? (
                <div role="alert">
                  Could not load the review. {error}{" "}
                  <button className="button secondary" type="button" onClick={reload}>
                    Retry
                  </button>
                </div>
              ) : review ? (
                <ProspectReview
                  key={selected.account.id + JSON.stringify(review.notes)}
                  accountId={selected.account.id}
                  detail={review}
                  loading={!detail}
                  reload={reload}
                  onRefresh={onRefresh}
                  onError={onError}
                  blocked={
                    selected.suppressed ||
                    review.blockedElsewhere ||
                    Boolean(selected.account.trashedAt)
                  }
                />
              ) : (
                <p role="status">Loading review…</p>
              ))}
            <div className="detail-grid">
              <section className="panel span-2">
                <h3>Manual outcome</h3>
                <div className="outcome-grid">
                  {(
                    [
                      "contacted",
                      "replied",
                      "meeting",
                      "not_interested",
                      "wrong_fit",
                      "do_not_contact"
                    ] as OutcomeKind[]
                  ).map((outcome) => (
                    <button
                      type="button"
                      className={selected.latestOutcome === outcome ? "selected" : ""}
                      aria-pressed={selected.latestOutcome === outcome}
                      disabled={Boolean(selected.account.trashedAt) || busy === "outcome"}
                      onClick={() => onOutcome(outcome)}
                      key={outcome}
                    >
                      {outcome.replaceAll("_", " ")}
                    </button>
                  ))}
                </div>
              </section>
              {ready && detail ? (
                <ProspectOutreach
                  key={[selected.account.id, runId, detail.token, selected.draft?.id].join("/")}
                  selected={selected}
                  detail={detail}
                  state={eligibility}
                  play={play}
                  runId={contextId}
                  onError={onError}
                  reload={() => {
                    if (onRefresh)
                      void onRefresh()
                        .then(reload)
                        .catch((reason) => onError(String(reason)));
                    else reload();
                  }}
                />
              ) : (
                isDesktopRuntime &&
                detail && (
                  <section className="panel span-2 review-warning">
                    <h3>Outreach on hold</h3>
                    <p>{eligibility.blocked}</p>
                    {selected.draft && <p>Previous draft blocked. {eligibility.staleDraft}</p>}
                  </section>
                )
              )}

              {selected.discoveryContext && (
                <section className="panel span-2 discovery-context">
                  <div className="section-heading">
                    <div>
                      <span className="step">Discovery context</span>
                      <h3>
                        {selected.discoveryContext.state === "qualified" &&
                        selected.discoveryContext.resultTier !== "excluded"
                          ? selected.discoveryContext.resultTier === "strong"
                            ? "Shortlisted"
                            : "Qualified outside the shortlist"
                          : selected.discoveryContext.resultTier.replaceAll("_", " ")}
                      </h3>
                    </div>
                    <Badge>{selected.discoveryContext.evidenceConfidence} confidence</Badge>
                  </div>
                  <p>
                    <b>Search:</b> {selected.discoveryContext.query}
                  </p>
                  <p>
                    <b>Source:</b> {selected.discoveryContext.discoverySource}
                  </p>
                  <p>
                    <b>Why it appeared:</b> {selected.discoveryContext.discoveryReason}
                  </p>
                  {selected.discoveryContext.rejectionReasons.length > 0 && (
                    <>
                      <b>Caveats</b>
                      <ul>
                        {selected.discoveryContext.rejectionReasons.map((reason) => (
                          <li key={reason}>{reason}</li>
                        ))}
                      </ul>
                    </>
                  )}
                  <b>All matched features</b>
                  {selected.discoveryContext.matchedFeatures.length ? (
                    <ul>
                      {selected.discoveryContext.matchedFeatures
                        .filter((feature) => ready || feature.ruleId !== "tv_route")
                        .map((feature) => (
                          <li key={feature.ruleId}>
                            <details>
                              <summary>
                                {feature.label} · {feature.pointsAwarded} points ·{" "}
                                {feature.confidence} confidence
                              </summary>
                              <Quotes ids={feature.evidenceIds} evidence={eligibility.evidence} />
                            </details>
                          </li>
                        ))}
                    </ul>
                  ) : (
                    <p>No supported qualification features were found.</p>
                  )}
                </section>
              )}
              <section className="panel">
                <h3>Qualification</h3>
                {assessment ? (
                  <>
                    <div className="score-bars">
                      {[
                        "ICP fit",
                        assessment.icpFit,
                        "Signal",
                        assessment.signalRelevance,
                        "Persona",
                        assessment.personaFit,
                        "Evidence",
                        assessment.evidenceContactability
                      ].reduce<React.ReactNode[]>((nodes, value, index, array) => {
                        if (index % 2) return nodes;
                        const amount = Number(array[index + 1]);
                        nodes.push(
                          <div key={String(value)}>
                            <span>
                              {value}
                              <b>{amount}</b>
                            </span>
                            <i>
                              <em style={{ width: `${amount}%` }} />
                            </i>
                          </div>
                        );
                        return nodes;
                      }, [])}
                    </div>
                    <div className="gate-list">
                      {assessment.hardGates.map((gate) => (
                        <div key={gate.label}>
                          <Badge
                            tone={
                              gate.status === "pass"
                                ? "success"
                                : gate.status === "fail"
                                  ? "danger"
                                  : "warning"
                            }
                          >
                            {gate.status}
                          </Badge>
                          <span>
                            <strong>{gate.label}</strong>
                            <small>
                              {!ready &&
                              gate.label === "Official query route" &&
                              gate.status === "pass"
                                ? "Route withheld pending review."
                                : gate.reason}
                            </small>
                          </span>
                        </div>
                      ))}
                    </div>
                    <ul className="reason-list">
                      {(!eligibility.tv || ready) &&
                        assessment.reasons.map((reason) => (
                          <li key={reason.text}>
                            <details>
                              <summary>{reason.text}</summary>
                              <Quotes ids={reason.evidenceIds} evidence={eligibility.evidence} />
                            </details>
                          </li>
                        ))}
                    </ul>
                  </>
                ) : (
                  <p className="muted">No run-specific assessment is available yet.</p>
                )}
              </section>
              <section className="panel">
                <h3>{eligibility.tv ? "Query policy" : "Business contacts"}</h3>
                {eligibility.tv ? (
                  <p>
                    Only the published written query channel applies. A general company contact does
                    not grant permission to submit material.
                  </p>
                ) : selected.suppressed || detail?.blockedElsewhere ? (
                  <p>Do not contact</p>
                ) : selected.contacts.length ? (
                  selected.contacts
                    .filter((contact) => contact.accountId === selected.account.id)
                    .map((contact) => (
                      <details className="review-contact" key={contact.id}>
                        <summary>
                          {contact.kind.replaceAll("_", " ")} · {contact.value}
                        </summary>
                        <Quotes ids={[contact.evidenceId]} evidence={eligibility.evidence} />
                      </details>
                    ))
                ) : (
                  <div className="missing">No published route on file</div>
                )}
              </section>
              <section className="panel span-2">
                <h3>Reason-now signals</h3>
                {selected.signals.length ? (
                  <div className="signal-grid">
                    {selected.signals.map((signal) => (
                      <div key={signal.id}>
                        <Badge>{signal.category}</Badge>
                        <details>
                          <summary>{signal.summary}</summary>
                          <Quotes ids={[signal.evidenceId]} evidence={eligibility.evidence} />
                        </details>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="muted">No timely public signal found. Do not invent urgency.</p>
                )}
              </section>
              {eligibility.usableCall && selected.callBrief && (
                <section className="panel span-2">
                  <h3>Call brief</h3>
                  <div className="call-brief">
                    <p>
                      <b>Opener</b>
                      {selected.callBrief.opener}
                    </p>
                    <p>
                      <b>Reason now</b>
                      {selected.callBrief.reasonNow}
                    </p>
                    <b>Labeled hypotheses</b>
                    <ol>
                      {selected.callBrief.hypotheses.map((hypothesis) => (
                        <li key={hypothesis}>{hypothesis}</li>
                      ))}
                    </ol>
                    <b>Discovery questions</b>
                    <ol>
                      {selected.callBrief.discoveryQuestions.map((question) => (
                        <li key={question}>{question}</li>
                      ))}
                    </ol>
                    <b>Relevant proof</b>
                    <ul>
                      {selected.callBrief.relevantProof.map((proof) => (
                        <li key={proof}>{proof}</li>
                      ))}
                    </ul>
                    <b>Likely objections</b>
                    <ul>
                      {selected.callBrief.likelyObjections.map((objection) => (
                        <li key={objection}>{objection}</li>
                      ))}
                    </ul>
                    <p>
                      <b>Desired outcome</b>
                      {selected.callBrief.desiredOutcome}
                    </p>
                  </div>
                  <details>
                    <summary>Call brief sources</summary>
                    <Quotes ids={selected.callBrief.evidenceIds} evidence={eligibility.evidence} />
                  </details>
                </section>
              )}
              <section className="panel span-2">
                <h3>Evidence ledger</h3>
                {selected.evidence.length ? (
                  <div className="evidence-list">
                    {Array.from(eligibility.evidence.values()).map((item, index) => (
                      <details key={item.id} open={index === 0}>
                        <summary>
                          <span>
                            <Badge>{item.sourceKind}</Badge>
                            <strong>{item.title}</strong>
                            {item.qualityFlags.map((flag) => (
                              <Badge
                                key={flag}
                                tone={flag === "contradictory" ? "danger" : "warning"}
                              >
                                {flag}
                              </Badge>
                            ))}
                          </span>
                          <small>
                            {formatDate(item.retrievedAt)} · {item.freshness}
                          </small>
                        </summary>
                        <p>{item.excerpt}</p>
                        <button
                          type="button"
                          className="link-button"
                          onClick={() => {
                            const target = safePublicWebsite(item.sourceUrl);
                            if (target) openExternal(target, onError);
                            else
                              onError(`This evidence has no public web address: ${item.sourceUrl}`);
                          }}
                        >
                          Open source ↗
                        </button>
                      </details>
                    ))}
                  </div>
                ) : (
                  <p className="muted">No evidence collected.</p>
                )}
              </section>
            </div>
          </>
        )}
      </section>
    </div>
  );
}

function EmptyState() {
  return (
    <section className="empty panel">
      <div className="empty-orbit">
        <span>⌕</span>
      </div>
      <span className="eyebrow">No prospect data</span>
      <h2>Start with companies you already understand.</h2>
      <p>
        Import domains or a CSV. The workbench will collect public evidence before it attempts to
        rank or personalize anything.
      </p>
    </section>
  );
}

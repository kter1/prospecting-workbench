import { useEffect, useState } from "react";
import { Badge } from "../components/Badge";
import type { ConfirmRequest } from "../components/ConfirmDialog";
import { openExternal } from "../lib/external";
import { formatDate } from "../lib/format";
import { safePublicWebsite } from "../lib/search";
import type { Account, LibraryAction, OutcomeKind, ProspectPackage, ResearchJob } from "../types";

export function ProspectsView({
  accounts,
  selected,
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
  const [filter, setFilter] = useState<"saved" | "favorites" | "all" | "trash">("saved");
  const [checked, setChecked] = useState<Set<string>>(new Set());
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-run when the selected account or its library state changes, not on every reload
  useEffect(() => {
    if (selected?.account.trashedAt) setFilter("trash");
    else if (selected && !selected.account.savedAt) setFilter("all");
  }, [selected?.account.id, selected?.account.savedAt, selected?.account.trashedAt]);
  const visible = accounts.filter((account) =>
    filter === "trash"
      ? Boolean(account.trashedAt)
      : !account.trashedAt &&
        (filter === "all" || filter === "favorites"
          ? filter === "all" || Boolean(account.favoritedAt)
          : Boolean(account.savedAt))
  );
  const assessment = selected?.discoveryContext?.assessment ?? selected?.assessment;
  const generating = Boolean(
    draftJob &&
      draftJob.accountId === selectedId &&
      ["pending", "running"].includes(draftJob.status)
  );
  if (!accounts.length) return <EmptyState />;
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
                setChecked(new Set());
              }}
              key={value}
            >
              {value === "all" ? "All discovered" : value}
            </button>
          ))}
        </div>
        <div className="list-heading">
          <button
            type="button"
            className="select-all"
            onClick={() =>
              setChecked(
                checked.size === visible.length
                  ? new Set()
                  : new Set(visible.map((account) => account.id))
              )
            }
          >
            {checked.size === visible.length && visible.length ? "Clear all" : "Select all visible"}
          </button>
          <span>{visible.length} accounts</span>
        </div>
        {checked.size > 0 && (
          <div className="bulk-toolbar compact">
            <strong>{checked.size} selected</strong>
            {filter === "trash" ? (
              <>
                <button type="button" onClick={() => onLibraryAction([...checked], "restore")}>
                  Restore
                </button>
                <button
                  type="button"
                  className="danger-text"
                  onClick={() =>
                    requestConfirm({
                      title: "Delete permanently?",
                      body: `${checked.size} trashed prospect${checked.size === 1 ? "" : "s"} and all related evidence will be removed. This cannot be undone.`,
                      confirmLabel: "Delete permanently",
                      onConfirm: () => onPermanentDelete([...checked])
                    })
                  }
                >
                  Delete permanently
                </button>
              </>
            ) : (
              <>
                <button type="button" onClick={() => onLibraryAction([...checked], "save")}>
                  Save
                </button>
                <button type="button" onClick={() => onLibraryAction([...checked], "unsave")}>
                  Unsave
                </button>
                <button type="button" onClick={() => onLibraryAction([...checked], "favorite")}>
                  Favorite
                </button>
                <button type="button" onClick={() => onLibraryAction([...checked], "unfavorite")}>
                  Unfavorite
                </button>
                <button
                  type="button"
                  className="danger-text"
                  onClick={() => onLibraryAction([...checked], "trash")}
                >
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
            <button type="button" className="account-open" onClick={() => onSelect(account.id)}>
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
        {!visible.length && <p className="muted library-empty">No prospects in this view.</p>}
      </section>
      <section className="prospect-detail">
        {!selected ? (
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
                  selected.suppressed ||
                  Boolean(selected.account.trashedAt) ||
                  generating ||
                  busy === "draft-readiness" ||
                  !selected.evidence.length
                }
                onClick={() => onGenerate("initial")}
              >
                {generating
                  ? `${draftJob?.progressPercent}% · ${draftJob?.progressStage}`
                  : "Generate with Ollama"}
              </button>
              {selected.draft && (
                <button
                  type="button"
                  className="button secondary"
                  disabled={
                    selected.suppressed || Boolean(selected.account.trashedAt) || generating
                  }
                  onClick={() => onGenerate("follow_up")}
                >
                  Draft requested follow-up
                </button>
              )}
              <button
                type="button"
                className="button ghost danger-text"
                disabled={Boolean(selected.account.trashedAt)}
                onClick={() => onSuppress(!selected.suppressed)}
              >
                {selected.suppressed ? "Remove suppression" : "Do not contact"}
              </button>
            </div>
            <div className="detail-grid">
              {selected.discoveryContext && (
                <section className="panel span-2 discovery-context">
                  <div className="section-heading">
                    <div>
                      <span className="step">Discovery context</span>
                      <h3>{selected.discoveryContext.resultTier.replaceAll("_", " ")}</h3>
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
                      {selected.discoveryContext.matchedFeatures.map((feature) => (
                        <li key={feature.ruleId}>
                          {feature.label} · {feature.pointsAwarded} points · {feature.confidence}{" "}
                          confidence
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
                            <small>{gate.reason}</small>
                          </span>
                        </div>
                      ))}
                    </div>
                    <ul className="reason-list">
                      {assessment.reasons.map((reason) => (
                        <li key={reason.text}>{reason.text}</li>
                      ))}
                    </ul>
                  </>
                ) : (
                  <p className="muted">No run-specific assessment is available yet.</p>
                )}
              </section>
              <section className="panel">
                <h3>People and business contacts</h3>
                {selected.people.map((person) => (
                  <div className="person-row" key={person.id}>
                    <span className="avatar">{person.name.slice(0, 2).toUpperCase()}</span>
                    <span>
                      <strong>{person.name}</strong>
                      <small>{person.title ?? "Role not publicly found"}</small>
                    </span>
                  </div>
                ))}
                {selected.contacts.length ? (
                  selected.contacts.map((contact) => (
                    <div className="contact-row" key={contact.id}>
                      <span>{contact.kind.replaceAll("_", " ")}</span>
                      <strong>{contact.value}</strong>
                      <Badge>{contact.confidence}</Badge>
                    </div>
                  ))
                ) : (
                  <div className="missing">Not publicly found</div>
                )}
              </section>
              <section className="panel span-2">
                <h3>Reason-now signals</h3>
                {selected.signals.length ? (
                  <div className="signal-grid">
                    {selected.signals.map((signal) => (
                      <div key={signal.id}>
                        <Badge>{signal.category}</Badge>
                        <p>{signal.summary}</p>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="muted">No timely public signal found. Do not invent urgency.</p>
                )}
              </section>
              <section className="panel span-2">
                <h3>Email draft</h3>
                {selected.draft ? (
                  <div className="draft">
                    <div className="subject">
                      <span>Subject</span>
                      <strong>{selected.draft.subject}</strong>
                      <Badge tone={selected.draft.verified ? "success" : "danger"}>
                        {selected.draft.verified ? "Verified" : "Blocked"}
                      </Badge>
                    </div>
                    <pre>{selected.draft.body}</pre>
                  </div>
                ) : (
                  <p className="muted">
                    No draft yet. Research the account, then generate with the local model.
                  </p>
                )}
              </section>
              <section className="panel">
                <h3>Call brief</h3>
                {selected.callBrief ? (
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
                ) : (
                  <p className="muted">No call brief yet.</p>
                )}
              </section>
              <section className="panel">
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
                      onClick={() => onOutcome(outcome)}
                      key={outcome}
                    >
                      {outcome.replaceAll("_", " ")}
                    </button>
                  ))}
                </div>
              </section>
              <section className="panel span-2">
                <h3>Evidence ledger</h3>
                {selected.evidence.length ? (
                  <div className="evidence-list">
                    {selected.evidence.map((item, index) => (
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

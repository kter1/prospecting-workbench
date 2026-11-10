import type { FormEvent } from "react";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { Badge } from "../components/Badge";
import type { ConfirmRequest } from "../components/ConfirmDialog";
import { openExternal } from "../lib/external";
import { splitList } from "../lib/format";
import {
  canRunAutomatically,
  coverageLabel,
  guidedSearchQueries,
  mergeSuggestedRules,
  safePublicWebsite,
  searchProgress,
  shortfallExplanation
} from "../lib/search";
import { SignalEditor } from "../SignalEditor";
import type {
  DashboardSnapshot,
  DiscoveryResult,
  LibraryAction,
  SearchBrief,
  SearchRun,
  SearchRunSummary
} from "../types";

/** Up to three signal rules a candidate matched, each with its source count. */
function ruleChips(item: SearchRun["accounts"][number]) {
  const signals = item.matchedFeatures.filter(
    (feature) => feature.component === "signal" && feature.evidenceIds.length > 0
  );
  if (!signals.length) return null;
  return (
    <div className="rule-chips">
      {signals.slice(0, 3).map((feature) => (
        <span
          className="chip"
          key={feature.ruleId}
          title={`${feature.evidenceIds.length} quoted source${feature.evidenceIds.length === 1 ? "" : "s"}; open the candidate to read them`}
        >
          {feature.label}
        </span>
      ))}
      {signals.length > 3 && <span className="chip muted-chip">+{signals.length - 3}</span>}
    </div>
  );
}

const RULE_VERDICT: Record<string, string> = {
  not_discriminating: "fired on almost every candidate, so it is not telling them apart",
  never_found: "was found nowhere; its keywords may not match how these sites write"
};

/** Rules that are not doing their job in this run, so the user can fix them. */
function RuleHealth({ rates }: { rates: NonNullable<SearchRun["ruleHealth"]> }) {
  const flagged = rates.filter((rate) => RULE_VERDICT[rate.verdict]);
  if (!flagged.length) return null;
  return (
    <div className="rule-health" role="note">
      <strong>Signals to review</strong>
      <ul>
        {flagged.map((rate) => (
          <li key={rate.ruleId}>
            <b>{rate.label}</b> ({rate.hits} of {rate.assessed}) {RULE_VERDICT[rate.verdict]}.
          </li>
        ))}
      </ul>
      <span>Use “Edit signals and re-score” to adjust them without searching again.</span>
    </div>
  );
}

export function DiscoverView({
  capabilities,
  recentRuns,
  activeRun,
  busy,
  requestConfirm,
  onInterpret,
  onStart,
  onCancel,
  onClearRun,
  onClearHistory,
  onOpenRun,
  onOpenAccount,
  onLibraryAction,
  onImport,
  onDiscover,
  onAddResults
}: {
  capabilities: DashboardSnapshot["sourceCapabilities"];
  recentRuns: SearchRunSummary[];
  activeRun?: SearchRun;
  busy?: string;
  onInterpret: (
    query: string,
    geography: string,
    resultLimit: number,
    productWebsite?: string
  ) => Promise<SearchBrief>;
  onStart: (brief: SearchBrief, reuseCandidatesFrom?: string) => Promise<void>;
  onCancel: () => void;
  onClearRun: () => void;
  onClearHistory: () => void;
  requestConfirm: (request: ConfirmRequest) => void;
  onOpenRun: (runId: string) => Promise<void>;
  onOpenAccount: (accountId: string, runId: string) => void;
  onLibraryAction: (accountIds: string[], action: LibraryAction) => void;
  onImport: (raw: string) => void;
  onDiscover: (source: string, query: string) => Promise<DiscoveryResult[]>;
  onAddResults: (results: DiscoveryResult[]) => void;
}) {
  const [query, setQuery] = useState("");
  const [productWebsite, setProductWebsite] = useState("");
  const [geography, setGeography] = useState("United States");
  const [resultLimit, setResultLimit] = useState(10);
  const [brief, setBrief] = useState<SearchBrief>();
  const [interpreting, setInterpreting] = useState(false);
  const [localError, setLocalError] = useState<string>();
  const [raw, setRaw] = useState("");
  const [source, setSource] = useState("sec");
  const [sourceResults, setSourceResults] = useState<DiscoveryResult[]>([]);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [searching, setSearching] = useState(false);
  const [clock, setClock] = useState(Date.now());
  const [selectedAccounts, setSelectedAccounts] = useState<Set<string>>(new Set());
  const [suggestionStatus, setSuggestionStatus] = useState<string>();
  const [rescoreFrom, setRescoreFrom] = useState<{ runId: string; candidates: number }>();
  const planRef = useRef<HTMLElement>(null);

  // The plan compiles instantly and offline, and renders below the prompt. On a
  // short window that put it off-screen, so submitting looked like it did
  // nothing at all. Move focus and view to the plan the moment it exists.
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the plan or run identity so edits to it do not re-run this
  useEffect(() => {
    if (!brief) return;
    planRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    planRef.current?.focus({ preventScroll: true });
  }, [brief?.id]);

  // Ask the local model for product-specific signals once per plan. The plan is
  // usable immediately; suggestions merge in when they arrive and never
  // overwrite a rule the user has already edited.
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the plan or run identity so edits to it do not re-run this
  useEffect(() => {
    if (!brief || brief.interpreter === "browser_preview") return;
    const planId = brief.id;
    let current = true;
    setSuggestionStatus("Asking the local model for signals specific to your product…");
    api
      .suggestSignalRules(
        brief.query,
        brief.segments.map((segment) => segment.label),
        brief.positiveSignals
      )
      .then((result) => {
        if (!current) return;
        setBrief((latest) =>
          latest && latest.id === planId
            ? {
                ...latest,
                positiveSignals: mergeSuggestedRules(latest.positiveSignals, result.rules)
              }
            : latest
        );
        setSuggestionStatus(result.message);
      })
      .catch((reason) => {
        if (current)
          setSuggestionStatus(`Local model suggestions are unavailable: ${String(reason)}`);
      });
    return () => {
      current = false;
    };
  }, [brief?.id]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the plan or run identity so edits to it do not re-run this
  useEffect(() => setSelectedAccounts(new Set()), [activeRun?.id]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the plan or run identity so edits to it do not re-run this
  useEffect(() => {
    if (activeRun?.status !== "running") return;
    setClock(Date.now());
    const timer = window.setInterval(() => setClock(Date.now()), 1_000);
    return () => window.clearInterval(timer);
  }, [activeRun?.id, activeRun?.status]);

  const interpret = async (event: FormEvent) => {
    event.preventDefault();
    if (activeRun?.status === "running") {
      setLocalError(
        "Another automatic search is still running. Cancel it or wait for it to finish before starting a new one."
      );
      return;
    }
    setInterpreting(true);
    setLocalError(undefined);
    try {
      setBrief(await onInterpret(query, geography, resultLimit, productWebsite || undefined));
      onClearRun();
    } catch (reason) {
      setLocalError(String(reason));
    } finally {
      setInterpreting(false);
    }
  };

  const discoverSource = async (event: FormEvent) => {
    event.preventDefault();
    setSearching(true);
    setLocalError(undefined);
    try {
      const next = await onDiscover(source, query);
      setSourceResults(next);
      setSelected(new Set(next.map((_, index) => index)));
    } catch (reason) {
      setLocalError(String(reason));
    } finally {
      setSearching(false);
    }
  };

  // Re-open the finished run's plan for editing, keeping its candidates.
  const editAndRescore = async (finished: SearchRun) => {
    try {
      const previous = await api.getSearchBrief(finished.briefId);
      setRescoreFrom({ runId: finished.id, candidates: finished.accounts.length });
      setBrief({ ...previous, id: crypto.randomUUID(), approved: false });
      setSelectedAccounts(new Set());
      onClearRun();
    } catch (reason) {
      setLocalError(String(reason));
    }
  };

  const run = activeRun;
  const progress = searchProgress(run);
  const elapsedSeconds = run
    ? Math.max(
        0,
        Math.floor(
          ((run.completedAt ? new Date(run.completedAt).getTime() : clock) -
            new Date(run.startedAt).getTime()) /
            1_000
        )
      )
    : 0;
  const elapsedLabel =
    elapsedSeconds < 60
      ? `${elapsedSeconds}s`
      : `${Math.floor(elapsedSeconds / 60)}m ${elapsedSeconds % 60}s`;
  const runStatus = !run
    ? ""
    : run.status === "running"
      ? run.progressStage
      : run.status === "complete"
        ? `Finished in ${elapsedLabel}`
        : run.status === "cancelled"
          ? `Cancelled after ${elapsedLabel}`
          : `Search stopped after ${elapsedLabel}`;
  const guidedQueries = brief ? guidedSearchQueries(brief) : [];
  const automatic = canRunAutomatically(brief);
  const strongMatches = run?.accounts.filter((item) => item.resultTier === "strong") ?? [];
  const nearMatches = run?.accounts.filter((item) => item.resultTier === "near_match") ?? [];
  const excluded = run?.accounts.filter((item) => item.resultTier === "excluded") ?? [];
  const selectableAccounts =
    run?.status === "running" ? run.accounts : [...strongMatches, ...nearMatches];
  const candidateSection = (
    title: string,
    items: SearchRun["accounts"],
    tone: "success" | "warning" | "neutral" = "neutral"
  ) =>
    items.length ? (
      <section className="candidate-section">
        <div className="candidate-section-heading">
          <h3>{title}</h3>
          <Badge tone={tone}>{items.length}</Badge>
        </div>
        <div className="candidate-grid">
          {items.map((item) => (
            <article key={item.account.id} className="candidate-card">
              <div className="candidate-card-top">
                <button
                  type="button"
                  className={
                    selectedAccounts.has(item.account.id)
                      ? "avatar selector selected"
                      : "avatar selector"
                  }
                  aria-pressed={selectedAccounts.has(item.account.id)}
                  aria-label={`Select ${item.account.name}`}
                  onClick={() =>
                    setSelectedAccounts((current) => {
                      const next = new Set(current);
                      next.has(item.account.id)
                        ? next.delete(item.account.id)
                        : next.add(item.account.id);
                      return next;
                    })
                  }
                >
                  {selectedAccounts.has(item.account.id)
                    ? "✓"
                    : item.account.name.slice(0, 2).toUpperCase()}
                </button>
                <div className="badge-row">
                  <Badge
                    tone={
                      item.resultTier === "strong"
                        ? "success"
                        : item.resultTier === "excluded"
                          ? "danger"
                          : "warning"
                    }
                  >
                    {item.resultTier.replaceAll("_", " ")}
                  </Badge>
                  <Badge>{item.discoverySource}</Badge>
                </div>
              </div>
              <button
                type="button"
                className="candidate-body"
                onClick={() => onOpenAccount(item.account.id, run!.id)}
              >
                <h3 title={item.account.name}>{item.account.name}</h3>
                <p className="clamp-3" title={item.discoveryReason}>
                  {item.discoveryReason}
                </p>
                {ruleChips(item)}
                {item.rejectionReasons[0] && (
                  <p className="candidate-caveat clamp-2" title={item.rejectionReasons[0]}>
                    {item.rejectionReasons[0]}
                  </p>
                )}
              </button>
              {safePublicWebsite(item.account.websiteUrl) && (
                <button
                  type="button"
                  className="website-link"
                  onClick={() =>
                    openExternal(safePublicWebsite(item.account.websiteUrl)!, setLocalError)
                  }
                >
                  Website ↗
                </button>
              )}
              <div className="candidate-footer">
                <span>
                  <b>{item.score ?? "—"}</b> fit
                </span>
                <span>Evidence: {item.evidenceConfidence}</span>
              </div>
            </article>
          ))}
        </div>
      </section>
    ) : null;

  return (
    <div className="discover-workflow">
      <section className="prompt-hero panel">
        <span className="eyebrow">Targeting compiler</span>
        <h2>What do you sell, and what business problem does it solve?</h2>
        <p>
          The search plan is compiled instantly. The workbench exposes its assumptions before it
          accesses any discovery source.
        </p>
        <form onSubmit={interpret} className="prompt-form">
          <textarea
            aria-label="What you sell and who buys it"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            required
            minLength={12}
            placeholder="I sell a voice intake system to businesses that depend on inbound calls. Find companies showing evidence of after-hours, appointment, consultation, intake, or dispatch workflows."
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                event.currentTarget.form?.requestSubmit();
              }
            }}
          />
          <div className="prompt-controls">
            <input
              aria-label="Optional product website"
              value={productWebsite}
              onChange={(event) => setProductWebsite(event.target.value)}
              placeholder="Optional product website"
            />
            <input
              aria-label="Search geography"
              value={geography}
              onChange={(event) => setGeography(event.target.value)}
              placeholder="United States"
            />
            <select
              aria-label="Result limit"
              value={resultLimit}
              onChange={(event) => setResultLimit(Number(event.target.value))}
            >
              <option value={10}>Up to 10 strong matches</option>
              <option value={25}>Up to 25 strong matches</option>
              <option value={50}>Up to 50 strong matches</option>
            </select>
            <button type="submit" className="button primary" disabled={interpreting}>
              {interpreting ? "Building plan…" : "Build search plan"}
            </button>
          </div>
        </form>
        {localError && (
          <div className="alert error">
            <strong>Could not continue</strong>
            <span>{localError}</span>
          </div>
        )}
      </section>

      {brief && !run && (
        <section
          className="search-receipt panel"
          ref={planRef}
          tabIndex={-1}
          aria-label="Search plan"
        >
          <div className="section-heading">
            <div>
              <span className="step">Step 2 of 2</span>
              <h2>Review this plan, then start</h2>
            </div>
            <Badge tone="warning">Nothing has run yet</Badge>
          </div>
          <p className="receipt-summary">
            Looking for{" "}
            <strong>
              {brief.segments.map((item) => item.label).join(", ") ||
                "organizations matching your description"}
            </strong>{" "}
            in <strong>{brief.geography}</strong>, and keeping up to{" "}
            <strong>{brief.resultLimit}</strong> that public evidence actually supports.
          </p>
          <div className="receipt-actions primary-first">
            {automatic ? (
              <button
                type="button"
                className="button primary"
                disabled={busy === "search-run"}
                onClick={() => void onStart({ ...brief, approved: true }, rescoreFrom?.runId)}
              >
                {busy === "search-run"
                  ? "Starting…"
                  : rescoreFrom
                    ? `Re-score ${rescoreFrom.candidates} candidates`
                    : `Start search for up to ${brief.resultLimit} matches`}
              </button>
            ) : (
              <strong className="blocked-reason">
                This plan cannot run automatically. See below.
              </strong>
            )}
            <button
              type="button"
              className="button ghost"
              onClick={() => {
                setBrief(undefined);
                setRescoreFrom(undefined);
              }}
            >
              Edit the description
            </button>
          </div>
          {rescoreFrom ? (
            <p className="alert">
              Re-scoring the {rescoreFrom.candidates} candidates from your earlier search with these
              signals. Pages read in the last 24 hours are reused, so nothing is discovered or
              re-downloaded.
            </p>
          ) : (
            <p className="muted">
              Sources: {coverageLabel(brief)}. Searching visits public websites; reviewing this plan
              does not.
            </p>
          )}
          <div className="receipt-grid">
            <div>
              <span className="eyebrow">Outcome</span>
              <p>{brief.customerOutcome}</p>
            </div>
            <div>
              <span className="eyebrow">Personas</span>
              <div className="chip-row">
                {brief.targetPersonas.map((item) => (
                  <span className="chip" key={item}>
                    {item}
                  </span>
                ))}
              </div>
            </div>
            <div>
              <span className="eyebrow">Exclusions</span>
              <div className="chip-row">
                {brief.exclusions.length ? (
                  brief.exclusions.map((item) => (
                    <span className="chip muted-chip" key={item}>
                      {item}
                    </span>
                  ))
                ) : (
                  <span className="muted">None proposed</span>
                )}
              </div>
            </div>
          </div>
          <SignalEditor
            rules={brief.positiveSignals}
            status={suggestionStatus}
            onChange={(positiveSignals) => setBrief({ ...brief, positiveSignals })}
          />
          <div className="lane-list">
            {brief.discoveryLanes.map((lane) => (
              <div key={lane.id}>
                <Badge tone={lane.mode === "automatic" ? "success" : "neutral"}>{lane.mode}</Badge>
                <span>
                  <strong>{lane.label}</strong>
                  <small>
                    {lane.reason} {lane.limitation}
                  </small>
                </span>
              </div>
            ))}
          </div>
          {brief.assumptions.length > 0 && (
            <div className="assumption-box">
              <strong>Assumptions to review</strong>
              <ul>
                {brief.assumptions.map((item) => (
                  <li key={item}>{item}</li>
                ))}
              </ul>
            </div>
          )}
          <details className="advanced-brief">
            <summary>Edit boundaries</summary>
            <div className="form-grid">
              <label>
                Geography
                <input
                  value={brief.geography}
                  onChange={(event) => setBrief({ ...brief, geography: event.target.value })}
                />
              </label>
              <label>
                Qualification threshold
                <input
                  type="number"
                  min={1}
                  max={100}
                  value={brief.qualificationThreshold}
                  onChange={(event) =>
                    setBrief({ ...brief, qualificationThreshold: Number(event.target.value) })
                  }
                />
              </label>
              <label>
                Maximum primary score span
                <input
                  type="number"
                  min={0}
                  max={20}
                  value={brief.qualityBand}
                  onChange={(event) =>
                    setBrief({ ...brief, qualityBand: Number(event.target.value) })
                  }
                />
              </label>
              <label className="span-2">
                Exclusions
                <textarea
                  value={brief.exclusions.join("\n")}
                  onChange={(event) =>
                    setBrief({ ...brief, exclusions: splitList(event.target.value) })
                  }
                />
              </label>
            </div>
          </details>
          {!automatic && (
            <div className="coverage-callout">
              <strong>No curated directory covers this audience</strong>
              <p>
                Automatic discovery samples OpenStreetMap, which maps physical businesses, trades,
                professional and healthcare practices, automotive, hospitality, retail and consumer
                services. Nothing in it matches this description, and the workbench will not guess
                at a source query rather than say so.
              </p>
              <p>
                Two routes still work, and both feed the same evidence, scoring, and drafting: open
                a guided search below and paste the company websites you pick, or import a list
                directly. Results you add this way are researched and qualified exactly like
                automatic ones. No search-result page is ever scraped.
              </p>
              <textarea
                value={raw}
                onChange={(event) => setRaw(event.target.value)}
                placeholder={"https://company-one.example\nhttps://company-two.example"}
              />
              <button
                type="button"
                className="button secondary"
                disabled={busy === "import"}
                onClick={() => onImport(raw)}
              >
                Import selected websites
              </button>
              <small>
                For automated general-web discovery, configure your own free local SearXNG instance
                in Setup.
              </small>
            </div>
          )}
          {guidedQueries.length > 0 && (
            <div className="query-list">
              {guidedQueries.map((item) => (
                <button
                  type="button"
                  key={item}
                  onClick={() =>
                    openExternal(
                      `https://duckduckgo.com/?q=${encodeURIComponent(item)}`,
                      setLocalError
                    )
                  }
                >
                  <span>{item}</span>
                  <b>Open ↗</b>
                </button>
              ))}
            </div>
          )}
        </section>
      )}

      {run && (
        <section className="run-panel panel">
          <div className="section-heading">
            <div>
              <span className="step">{run.status}</span>
              <h2>Quality-first results</h2>
              <p>{run.query}</p>
            </div>
            <div className="run-metric">
              <strong>{progress}%</strong>
              <span>
                {run.researchedCount}/{run.candidateCount || run.progressTotal} researched
              </span>
            </div>
          </div>
          <div
            className="progress-track"
            role="progressbar"
            aria-label={runStatus}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={progress}
          >
            <span style={{ width: `${progress}%` }} />
          </div>
          <div className="run-status-line" role="status">
            <span className={run.status === "running" ? "status-dot" : "status-dot stopped"} />
            <strong>{runStatus}</strong>
            <span>Elapsed {elapsedLabel}</span>
          </div>
          {run.status === "failed" && run.lastError && (
            <div className="alert error">
              <strong>Search failed</strong>
              <span>{run.lastError}</span>
            </div>
          )}
          {run.warnings.map((warning) => (
            <div className="alert warning" key={`${warning.source}-${warning.message}`}>
              <strong>{warning.source}</strong>
              <span>
                {warning.message}
                {warning.usedCachedResults
                  ? ` Cached results${warning.cacheAgeHours !== undefined ? ` (${warning.cacheAgeHours}h old)` : ""} were used.`
                  : ""}
              </span>
            </div>
          ))}
          {run.status === "running" && (
            <button
              type="button"
              className="button ghost"
              disabled={busy === "cancel-run"}
              onClick={onCancel}
            >
              Cancel search
            </button>
          )}
          {selectableAccounts.length > 0 && (
            <button
              type="button"
              className="select-all result-select-all"
              onClick={() =>
                setSelectedAccounts(
                  selectedAccounts.size === selectableAccounts.length
                    ? new Set()
                    : new Set(selectableAccounts.map((item) => item.account.id))
                )
              }
            >
              {selectedAccounts.size === selectableAccounts.length
                ? "Clear visible selection"
                : "Select all visible matches"}
            </button>
          )}
          {selectedAccounts.size > 0 && (
            <div className="bulk-toolbar">
              <strong>{selectedAccounts.size} selected</strong>
              <button type="button" onClick={() => onLibraryAction([...selectedAccounts], "save")}>
                Save
              </button>
              <button
                type="button"
                onClick={() => onLibraryAction([...selectedAccounts], "favorite")}
              >
                Favorite
              </button>
              <button
                type="button"
                className="danger-text"
                onClick={() => onLibraryAction([...selectedAccounts], "trash")}
              >
                Move to Trash
              </button>
              <button type="button" onClick={() => setSelectedAccounts(new Set())}>
                Clear
              </button>
            </div>
          )}
          {run.status === "running" ? (
            candidateSection("Candidates being evaluated", run.accounts)
          ) : (
            <>
              <div className="result-summary">
                <strong>
                  {run.strongCount} strong match{run.strongCount === 1 ? "" : "es"}
                </strong>
                <span>
                  Discovered {run.candidateCount} · Researched {run.researchedCount} · Requested up
                  to {run.resultLimit}
                </span>
                {run.strongCount < run.resultLimit && <small>{shortfallExplanation(run)}</small>}
              </div>
              <RuleHealth rates={run.ruleHealth ?? []} />
              {candidateSection("Strong Matches", strongMatches, "success")}
              {candidateSection("Near Matches", nearMatches, "warning")}
              {excluded.length > 0 && (
                <details className="excluded-results">
                  <summary>Excluded or failed diagnostics ({excluded.length})</summary>
                  {candidateSection("Excluded or Failed", excluded)}
                </details>
              )}
            </>
          )}
          {!run.accounts.length && run.status !== "running" && (
            <p className="muted">
              No automatic candidates were returned. Use the guided or seeded routes; the workbench
              will not fill the list with unsupported matches.
            </p>
          )}
          {run.status !== "running" && (
            <div className="receipt-actions">
              <button
                type="button"
                className="button primary"
                onClick={() => {
                  setBrief(undefined);
                  setRescoreFrom(undefined);
                  setSelectedAccounts(new Set());
                  onClearRun();
                }}
              >
                Start another search
              </button>
              {run.briefId && run.accounts.length > 0 && (
                <button
                  type="button"
                  className="button secondary"
                  onClick={() => void editAndRescore(run)}
                >
                  Edit signals and re-score
                </button>
              )}
            </div>
          )}
        </section>
      )}

      {!run && recentRuns.length > 0 && (
        <section className="panel">
          <div className="section-heading">
            <div>
              <h3>Recent searches</h3>
            </div>
            <button
              type="button"
              className="button ghost danger-text"
              onClick={() =>
                requestConfirm({
                  title: "Clear search history?",
                  body: `This removes all ${recentRuns.length} past searches and their cached results. Saved prospects are kept.`,
                  confirmLabel: "Clear history",
                  onConfirm: onClearHistory
                })
              }
            >
              Clear history
            </button>
          </div>
          <div className="recent-runs">
            {recentRuns.slice(0, 5).map((item) => (
              <button type="button" key={item.id} onClick={() => void onOpenRun(item.id)}>
                <span>
                  <strong>{item.query}</strong>
                  <small>
                    {item.strongCount} strong · {item.qualifiedCount} qualified · {item.reviewCount}{" "}
                    review
                  </small>
                </span>
                <Badge>{item.status}</Badge>
              </button>
            ))}
          </div>
        </section>
      )}

      <details className="alternate-routes panel">
        <summary>Seeded and source-specific discovery</summary>
        <div className="page-grid discover-grid">
          <section>
            <h3>Import domains or CSV</h3>
            <p>Contact details remain labeled as user-supplied evidence.</p>
            <textarea
              className="seed-input"
              value={raw}
              onChange={(event) => setRaw(event.target.value)}
              placeholder={
                "example.com\nacme.test\n\n, or, \nCompany,Website,Person,Job Title,Work Email,Business Phone"
              }
            />
            <button
              type="button"
              className="button secondary wide"
              disabled={busy === "import"}
              onClick={() => onImport(raw)}
            >
              Import seeds
            </button>
          </section>
          <section>
            <h3>Search a specific public source</h3>
            <form className="inline-form" onSubmit={discoverSource}>
              <select value={source} onChange={(event) => setSource(event.target.value)}>
                <option value="sec">SEC EDGAR</option>
                <option value="usaspending">USAspending</option>
                <option value="searxng">Local SearXNG</option>
              </select>
              <input
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                required
                placeholder="Company or recipient name"
              />
              <button type="submit" className="button secondary" disabled={searching}>
                {searching ? "Searching…" : "Search"}
              </button>
            </form>
            {sourceResults.length > 0 && (
              <div className="result-list">
                {sourceResults.map((result, index) => (
                  <label key={`${result.source}-${result.externalId ?? index}`}>
                    <input
                      type="checkbox"
                      checked={selected.has(index)}
                      onChange={() =>
                        setSelected((current) => {
                          const next = new Set(current);
                          next.has(index) ? next.delete(index) : next.add(index);
                          return next;
                        })
                      }
                    />
                    <span>
                      <strong>{result.companyName}</strong>
                      <small>{result.reason}</small>
                    </span>
                    <Badge>{result.source}</Badge>
                  </label>
                ))}
                <button
                  type="button"
                  className="button primary"
                  onClick={() =>
                    onAddResults(sourceResults.filter((_, index) => selected.has(index)))
                  }
                >
                  Add selected
                </button>
              </div>
            )}
          </section>
        </div>
        <div className="capability-row">
          {capabilities.map((capability) => (
            <Badge key={capability.id} tone={capability.enabled ? "success" : "neutral"}>
              {capability.name}: {capability.enabled ? "ready" : "optional"}
            </Badge>
          ))}
        </div>
      </details>
      <p className="attribution">
        Automatic mapped-business discovery uses © OpenStreetMap contributors, available under ODbL.
        Coverage varies.
      </p>
    </div>
  );
}

import type { FormEvent } from "react";
import { useEffect, useRef, useState } from "react";
import { api, isDesktopRuntime } from "../api";
import { Badge } from "../components/Badge";
import type { ConfirmRequest } from "../components/ConfirmDialog";
import { type PlanMode, shortlistPreview, widerPlan } from "../lib/discovery";
import { openExternal } from "../lib/external";
import { splitList } from "../lib/format";
import {
  canRunAutomatically,
  coverageLabel,
  guidedSearchQueries,
  isSubmissionSearch,
  mergeSuggestedRules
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
import { type DiscoveryControls, DiscoveryResults } from "./DiscoveryResults";
import { DiscoveryScope } from "./DiscoveryScope";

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
  returnToId,
  position,
  onRemember,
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
  onAddResults,
  onSchedule,
  schedule,
  onPause,
  onResume,
  onImportForSearch,
  passes = []
}: DiscoveryControls & {
  passes?: [string, number][];
  onImportForSearch?: (raw: string, brief: SearchBrief) => Promise<void>;
  capabilities: DashboardSnapshot["sourceCapabilities"];
  recentRuns: SearchRunSummary[];
  activeRun?: SearchRun;
  returnToId?: string;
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
  const [sourceQuery, setSourceQuery] = useState("");
  const [sizeInput, setSizeInput] = useState("");
  const [exclusionInput, setExclusionInput] = useState("");
  const [suggestionStatus, setSuggestionStatus] = useState<string>();
  const [savedBrief, setSavedBrief] = useState<SearchBrief>();
  const [revision, setRevision] = useState<{ mode: PlanMode; run: SearchRun }>();
  const rescoreFrom = revision?.mode === "repeat" ? undefined : revision?.run;
  const tv = brief ? isSubmissionSearch(brief) : false;
  const showPlan = (next: SearchBrief, previous?: typeof revision) => {
    setRevision(previous);
    setSuggestionStatus(undefined);
    setSizeInput(next.companySizes.join(", "));
    setExclusionInput(next.exclusions.join("\n"));
    setBrief(next);
  };
  const planRef = useRef<HTMLElement>(null);
  const briefId = activeRun?.briefId;
  const currentBrief =
    briefId && brief?.id === briefId
      ? brief
      : briefId && savedBrief?.id === briefId
        ? savedBrief
        : undefined;

  useEffect(() => {
    if (!isDesktopRuntime || !briefId || currentBrief) return;
    let active = true;
    api
      .getSearchBrief(briefId)
      .then((result) => {
        if (active && result.id === briefId) setSavedBrief(result);
      })
      .catch(() => {
        /* Legacy runs can still be inspected without a saved plan. */
      });
    return () => {
      active = false;
    };
  }, [briefId, currentBrief]);

  // The approval step replaces the composer. Focus it without moving the
  // app header offscreen when the user is already at the top.
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the plan or run identity so edits to it do not re-run this
  useEffect(() => {
    if (!brief) return;
    if ((planRef.current?.getBoundingClientRect().top ?? 0) < 0) {
      planRef.current?.scrollIntoView({ block: "start" });
    }
    planRef.current?.focus({ preventScroll: true });
  }, [brief?.id]);

  // Ask the local model for product-specific signals once per plan. The plan is
  // usable immediately; suggestions merge in when they arrive and never
  // overwrite a rule the user has already edited.
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the plan or run identity so edits to it do not re-run this
  useEffect(() => {
    if (activeRun || !brief || tv || revision || brief.interpreter === "browser_preview") return;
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
  }, [brief?.id, activeRun?.id]);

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
      showPlan(await onInterpret(query, geography, resultLimit, productWebsite || undefined));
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
      setSourceResults([]);
      const next = await onDiscover(source, sourceQuery);
      setSourceResults(next);
      setSelected(new Set(next.map((_, index) => index)));
    } catch (reason) {
      setLocalError(String(reason));
    } finally {
      setSearching(false);
    }
  };

  // Both a refresh and a re-score go back through explicit plan approval.
  const editPlan = async (finished: SearchRun, mode: PlanMode) => {
    try {
      setLocalError(undefined);
      // Start from the approved rules even if a suggestion arrived during launch.
      const saved = await api.getSearchBrief(finished.briefId);
      // The first fifty qualified scores suffice for a preview of the
      // largest possible shortlist. Never estimate it from an arbitrary page.
      const eligible =
        finished.page && mode !== "repeat"
          ? (
              await api.getSearchPage(finished.id, {
                audience: "original",
                view: "qualified",
                filter: "",
                focus: "all",
                order: "rank",
                offset: 0,
                limit: 50
              })
            ).accounts
          : finished.accounts;
      const previous = mode === "expand" ? widerPlan(saved, eligible) : saved;
      setQuery(previous.query);
      setGeography(previous.geography);
      setResultLimit(previous.resultLimit);
      setProductWebsite("");
      showPlan(
        { ...previous, id: crypto.randomUUID(), approved: false },
        { mode, run: { ...finished, accounts: eligible } }
      );
      onClearRun();
    } catch (reason) {
      setLocalError(String(reason));
    }
  };

  const run = activeRun;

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
      ? `${run.progressStage} · ${elapsedLabel}`
      : run.status === "paused"
        ? "Paused · Progress saved"
        : run.status === "complete"
          ? `Finished in ${elapsedLabel}`
          : run.status === "cancelled"
            ? `Cancelled after ${elapsedLabel}`
            : `Search stopped after ${elapsedLabel}`;
  const guidedQueries = brief ? guidedSearchQueries(brief) : [];
  const automatic = Boolean(rescoreFrom) || canRunAutomatically(brief);
  const sizeError = brief?.companySizes.some((item) => {
    const match = item.match(/^([1-9]\d*)(?:[-–]([1-9]\d*)|\+)?$/);
    return (
      !match ||
      Number(match[1]) > 4294967295 ||
      (match[2] && (Number(match[2]) < Number(match[1]) || Number(match[2]) > 4294967295))
    );
  });
  const invalid =
    sizeError ||
    !brief?.geography.trim() ||
    ![brief.resultLimit, brief.qualificationThreshold, brief.qualityBand].every(Number.isInteger) ||
    brief.resultLimit < 1 ||
    brief.resultLimit > 50 ||
    brief.qualificationThreshold < 1 ||
    brief.qualificationThreshold > 100 ||
    brief.qualityBand < 0 ||
    brief.qualityBand > 20;
  const discardPlan = () => {
    setRevision(undefined);
    setBrief(undefined);
    setLocalError(undefined);
  };
  const reset = () => {
    discardPlan();
    onClearRun();
  };
  const forTV =
    run &&
    (currentBrief
      ? isSubmissionSearch(currentBrief)
      : run.accounts.some((item) =>
          item.matchedFeatures.some((feature) => feature.ruleId.startsWith("tv_"))
        ) ||
        (/\b(tv|television|pilot)\b/i.test(run.query) &&
          /\b(quer(?:y|ies)|submissions?|pitch(?:es)?|submit|logline|unsolicited)\b/i.test(
            run.query
          )));
  const preview = rescoreFrom && brief ? shortlistPreview(rescoreFrom.accounts, brief) : undefined;
  const inspectSeeds = () => {
    if (brief && onImportForSearch) {
      void onImportForSearch(raw, { ...brief, approved: true }).catch((reason) =>
        setLocalError(String(reason))
      );
    } else onImport(raw);
  };
  return (
    <div className="discover-workflow">
      {run && (
        <>
          <DiscoveryResults
            key={run.id}
            run={run}
            onReload={onOpenRun}
            status={runStatus}
            busy={busy}
            tv={Boolean(forTV)}
            schedule={schedule}
            onSchedule={onSchedule}
            onPause={onPause}
            onResume={onResume}
            onCancel={onCancel}
            onOpenAccount={onOpenAccount}
            onLibraryAction={onLibraryAction}
            onEdit={(mode) => void editPlan(run, mode)}
            brief={currentBrief}
            returnToId={returnToId}
            position={position}
            onRemember={onRemember}
            onReset={reset}
          />
          {!forTV && run.status !== "running" && <RuleHealth rates={run.ruleHealth ?? []} />}
        </>
      )}
      {(!run || (run.status === "running" && !isDesktopRuntime)) && !brief && (
        <section
          className={run ? "prompt-hero panel discovery-next" : "prompt-hero panel discovery-start"}
        >
          {!run && <DiscoveryScope />}
          <h2>{run ? "Plan another search" : "Who do you want to reach?"}</h2>
          <p>
            Describe the audience and what would make a good match. You’ll review the plan before
            any websites are checked.
          </p>
          <form onSubmit={interpret} onChange={discardPlan} className="prompt-form">
            <textarea
              aria-label="What you sell and who buys it"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              required
              minLength={12}
              placeholder="Find small plumbing and HVAC companies that book by phone and offer emergency service. I sell an AI receptionist."
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey) {
                  event.preventDefault();
                  event.currentTarget.form?.requestSubmit();
                }
              }}
            />
            <div className="prompt-controls">
              <label>
                Where
                <input
                  aria-label="Search geography"
                  value={geography}
                  required
                  onChange={(event) => setGeography(event.target.value)}
                  placeholder="City and state, or United States"
                />
              </label>
              <label>
                Shortlist size
                <select
                  aria-label="Result limit"
                  value={resultLimit}
                  onChange={(event) => setResultLimit(Number(event.target.value))}
                >
                  {[10, 25, 50].map((n) => (
                    <option key={n} value={n}>
                      Up to {n} matches
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Product website <span>Optional</span>
                <input
                  aria-label="Optional product website"
                  value={productWebsite}
                  onChange={(event) => setProductWebsite(event.target.value)}
                  placeholder="yourcompany.com"
                />
              </label>
              <button
                type="submit"
                className="button primary"
                disabled={interpreting || Boolean(busy)}
              >
                {interpreting ? "Building plan…" : "Build search plan"}
                <svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" fill="none">
                  <path
                    d="M2 8h12m-5-5 5 5-5 5"
                    stroke="currentColor"
                    strokeWidth="1.8"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </svg>
              </button>
            </div>
          </form>
          {!run && (
            <div className="discovery-examples">
              <span>Try an example</span>
              {[
                [
                  "AI receptionist for trades",
                  "I sell an AI receptionist to small businesses like plumbing and HVAC companies"
                ],
                [
                  "Open TV queries",
                  "Find production companies that take open queries for TV shows"
                ],
                [
                  "Restaurant scheduling",
                  "I sell shift scheduling software to restaurants with hourly staff"
                ]
              ].map(([label, example]) => (
                <button type="button" key={label} onClick={() => setQuery(example)}>
                  {label}
                </button>
              ))}
            </div>
          )}
        </section>
      )}
      {localError && (
        <div className="alert error" role="alert">
          <strong>Could not continue</strong>
          <span>{localError}</span>
        </div>
      )}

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
            in <strong>{brief.geography}</strong>. The shortlist shows up to{" "}
            <strong>{brief.resultLimit}</strong> top matches. You can review all discoveries and
            every qualified match.
          </p>
          {!!brief.relatedSegments?.length && (
            <div className="discovery-related-plan">
              <strong>Related markets · tracked separately</strong>
              <p>{brief.relatedSegments.map((segment) => segment.label).join(" · ")}</p>
              <small>
                These markets have their own totals and ranking. A company in both groups counts
                once in your original markets.
              </small>
            </div>
          )}
          <div className="discovery-rating">
            <div>
              <strong>Shortlist range</strong>
              <p>
                Require a score of at least {brief.qualificationThreshold} and all evidence checks.
                Keep matches within {brief.qualityBand} points of the top score.
              </p>
            </div>
            <fieldset aria-label="Shortlist range">
              {[
                [4, "Tight"],
                [10, "Balanced"],
                [20, "Wide"]
              ].map(([points, label]) => (
                <button
                  type="button"
                  key={points}
                  aria-pressed={brief.qualityBand === points}
                  onClick={() => setBrief({ ...brief, qualityBand: Number(points) })}
                >
                  {label}
                  <small>{points} pts</small>
                </button>
              ))}
            </fieldset>
            {preview && preview.best > 0 && (
              <div role="status" className="discovery-preview">
                <b>
                  {rescoreFrom?.strongCount} → {preview.count} shortlisted
                </b>{" "}
                using the last assessment. Estimated cutoff {preview.cutoff} of 100. New evidence or
                rule edits can change this.
              </div>
            )}
          </div>
          <div className="receipt-actions primary-first">
            {automatic ? (
              <button
                type="button"
                className="button primary"
                disabled={busy === "search-run" || invalid}
                onClick={() => void onStart({ ...brief, approved: true }, rescoreFrom?.id)}
              >
                {busy === "search-run"
                  ? "Starting…"
                  : rescoreFrom
                    ? `Re-score ${rescoreFrom.page ? rescoreFrom.candidateCount : rescoreFrom.accounts.length} candidates`
                    : `Start search · ${brief.resultLimit} shortlist slots`}
              </button>
            ) : (
              <strong className="blocked-reason">
                This plan cannot run automatically. See below.
              </strong>
            )}
            <button type="button" className="button ghost" onClick={discardPlan}>
              Edit the description
            </button>
          </div>
          {rescoreFrom ? (
            <p className="alert">
              Re-score the same{" "}
              {rescoreFrom.page ? rescoreFrom.candidateCount : rescoreFrom.accounts.length}{" "}
              companies.{" "}
              {tv
                ? "Recheck current producer policies online."
                : "Reuse available cached pages and check missing or expired pages online."}
            </p>
          ) : (
            <p className="muted">
              {coverageLabel(brief)}. Starting a search visits public websites.
            </p>
          )}
          {!tv && brief.positiveSignals.length > 0 && (
            <section className="discovery-indicators">
              <h3>Evidence to look for</h3>
              <div className="chip-row">
                {brief.positiveSignals.map((rule) => (
                  <span key={rule.id} className="chip">
                    {rule.label}
                    {rule.hardGate ? " · Required" : ""}
                  </span>
                ))}
              </div>
            </section>
          )}
          <div className="receipt-grid">
            <div>
              <span className="eyebrow">Outcome</span>
              <p>{brief.customerOutcome}</p>
            </div>
            <div>
              <span className="eyebrow">{tv ? "Audience" : "Personas"}</span>
              {!brief.targetPersonas.length && (
                <p>{tv ? "TV production companies" : "No role specified"}</p>
              )}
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
          {tv ? (
            <section className="discovery-policy">
              <h3>TV query policy checks</h3>
              <p>
                Look for explicit permission to query about television projects, a published route
                and any eligibility restrictions. An invitation to make an inquiry does not
                authorize sending scripts or attachments.
              </p>
              <ul>
                {brief.positiveSignals.map((rule) => (
                  <li key={rule.id}>{rule.label}</li>
                ))}
              </ul>
            </section>
          ) : (
            <>
              <label className="discovery-size">
                Required employee count
                <input
                  value={sizeInput}
                  placeholder="Any size, or enter 1-50, 51-200 or 201+"
                  aria-invalid={Boolean(sizeError)}
                  onChange={(event) => {
                    setSizeInput(event.target.value);
                    setBrief({ ...brief, companySizes: splitList(event.target.value) });
                  }}
                />
                <span>
                  {sizeError
                    ? "Use employee counts or ranges such as 1-50, 51-200 or 201+."
                    : brief.companySizes.length
                      ? "A match requires published evidence of headcount in one of these ranges."
                      : /\bsmall\b/i.test(brief.query)
                        ? "Small is a preference for 1–50 employees. Unknown headcounts remain eligible."
                        : "Leave blank to allow any business size."}
                </span>
              </label>
              <details className="discovery-rules">
                <summary>Review and edit signals · {brief.positiveSignals.length}</summary>
                <SignalEditor
                  rules={brief.positiveSignals}
                  status={suggestionStatus}
                  onChange={(positiveSignals) => setBrief({ ...brief, positiveSignals })}
                />
              </details>
            </>
          )}
          {passes.length > 0 && (
            <section className="discovery-policy">
              <h3>Repeated reasons for passing in this project</h3>
              <ul>
                {passes.map(([reason, count]) => (
                  <li key={reason}>
                    {reason} · {count} passes
                  </li>
                ))}
              </ul>
              <p>
                Review these patterns before you change signals or exclusions. They have no effect
                on scoring by themselves.
              </p>
            </section>
          )}
          {rescoreFrom && (
            <section className="discovery-policy">
              <h3>Previous search</h3>
              <p>
                {rescoreFrom.strongCount} shortlisted · {rescoreFrom.nearMatchCount} near matches
              </p>
              {rescoreFrom.page ? (
                <p>
                  Estimated shortlist based on the highest previously qualified scores. All
                  companies will be rechecked against the updated rules.
                </p>
              ) : (
                <p>
                  {
                    rescoreFrom.accounts.filter(
                      (item) => item.score != null && item.score >= brief.qualificationThreshold
                    ).length
                  }{" "}
                  of {rescoreFrom.accounts.length} companies reached the current threshold of{" "}
                  {brief.qualificationThreshold} using their previous scores. Re-score to apply your
                  edits and check all requirements.
                </p>
              )}
              {!tv && <RuleHealth rates={rescoreFrom.ruleHealth ?? []} />}
            </section>
          )}
          {invalid && (
            <p role="alert">
              Review the employee count, geography, threshold, score range and shortlist limit
              before starting.
            </p>
          )}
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
              <strong>Original assumptions to review</strong>
              <ul>
                {brief.assumptions.map((item) => (
                  <li key={item}>{item}</li>
                ))}
              </ul>
            </div>
          )}
          <details className="advanced-brief" open={Boolean(rescoreFrom && tv)}>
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
              <label>
                Shortlist limit
                <input
                  type="number"
                  min={1}
                  max={50}
                  value={brief.resultLimit}
                  onChange={(event) =>
                    setBrief({ ...brief, resultLimit: Number(event.target.value) })
                  }
                />
              </label>
              <label className="span-2">
                Exclusions
                <textarea
                  value={exclusionInput}
                  onChange={(event) => {
                    setExclusionInput(event.target.value);
                    setBrief({ ...brief, exclusions: splitList(event.target.value) });
                  }}
                />
              </label>
            </div>
          </details>
          {!rescoreFrom && (!automatic || onImportForSearch) && (
            <details className="advanced-brief" open={!automatic}>
              <summary>Check company websites against this plan</summary>
              <p>
                Paste domains, URLs or a CSV with up to 100 company websites. Review the checks
                before starting.
              </p>
              <textarea
                aria-label="Company websites for this plan"
                value={raw}
                onChange={(event) => setRaw(event.target.value)}
                placeholder={"https://company-one.example\nhttps://company-two.example"}
              />
              <button
                className="button secondary"
                type="button"
                disabled={Boolean(busy) || invalid || !raw.trim()}
                onClick={inspectSeeds}
              >
                {onImportForSearch ? "Approve plan and check websites" : "Import selected websites"}
              </button>
            </details>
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

      {!run && !brief && recentRuns.length > 0 && (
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
                  body: "This removes all past searches and their cached results. Saved prospects are kept.",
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
                    {item.strongCount} shortlisted · {item.qualifiedCount} qualified overall ·{" "}
                    {item.reviewCount} for review
                    {Number.isFinite(Date.parse(item.startedAt)) && (
                      <> · {new Date(item.startedAt).toLocaleDateString()}</>
                    )}
                  </small>
                </span>
                <Badge>{item.status}</Badge>
              </button>
            ))}
          </div>
        </section>
      )}

      <details className="alternate-routes panel">
        <summary>Import companies or search a public directory</summary>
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
                <option value="searxng">Configured SearXNG</option>
              </select>
              <input
                value={sourceQuery}
                onChange={(event) => setSourceQuery(event.target.value)}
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

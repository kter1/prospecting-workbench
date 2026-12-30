import { useEffect, useRef, useState } from "react";
import {
  canExpand,
  type Focus,
  hasPolicyLead,
  listFor,
  lists,
  type Order,
  outsideShortlist,
  type PlanMode,
  resultsFor
} from "../lib/discovery";
import { searchProgress } from "../lib/search";
import type { Audience, LibraryAction, SearchBrief, SearchRun, SearchRunAccount } from "../types";
import { nativeWorkspace } from "../workspace";
import { checking, DiscoveryEvidence, signals } from "./DiscoveryEvidence";
import {
  CoverageReport,
  numberLabel,
  Stages,
  stageCounts,
  stageKey,
  stageMatches,
  type View
} from "./DiscoveryStages";
import { ReviewControls } from "./ReviewControls";
import { useDiscoveryPage, usesPages } from "./useDiscoveryPage";
import "./discovery.css";

export interface DiscoveryPosition {
  runId: string;
  item: SearchRunAccount;
  view: View;
  audience: Audience;
  offset: number;
  filter: string;
  focus: Focus;
  order: Order;
}

export interface DiscoveryControls {
  position?: DiscoveryPosition;
  onRemember?: (position: DiscoveryPosition) => void;
  schedule?: {
    intervalHours: number;
    watchEnabled: boolean;
    nextRunAt?: string;
    nextCheckAt?: string;
  };
  onSchedule?: (intervalHours: number, watchEnabled: boolean) => Promise<void>;
  onPause?: () => Promise<void>;
  onResume?: () => Promise<void>;
}

function summary(item: SearchRunAccount, running: boolean) {
  if (item.account.trashedAt) return "In Trash";
  if (item.account.status === "suppressed") return "Do not contact";
  if (outsideShortlist(item)) return "Qualified · Outside the shortlist";
  if (hasPolicyLead(item))
    return item.matchedFeatures.some((f) => f.ruleId === "tv_related_policy")
      ? "Pitch or submission instructions · Check eligibility"
      : "Query policy found · Eligibility unconfirmed";
  if (item.state === "failed") return item.rejectionReasons[0] || "Website check failed";
  if (checking(item))
    return running
      ? item.state === "researching"
        ? "Checking public evidence"
        : "Waiting for research"
      : "Checks incomplete";
  return (
    item.rejectionReasons[0] ||
    signals(item)
      .filter((feature) => feature.ruleId !== "tv_route")
      .slice(0, 2)
      .map((feature) => feature.label)
      .join(" · ") ||
    item.discoveryReason
  );
}

function routes(rows: SearchRunAccount[]) {
  const checks = rows.flatMap(
    (item) =>
      item.assessment?.hardGates.filter(
        (gate) =>
          gate.label === "Published business contact" || gate.label === "Official query route"
      ) ?? []
  );
  return checks.length ? checks.filter((gate) => gate.status === "pass").length : "—";
}

function Coverage({ run }: { run: SearchRun }) {
  const groups = new Map<string, SearchRunAccount[]>();
  for (const item of run.accounts) {
    const rows = groups.get(item.discoverySource) ?? [];
    rows.push(item);
    groups.set(item.discoverySource, rows);
  }
  return (
    <details className="discovery-coverage">
      <summary>
        Source coverage · {groups.size}{" "}
        {groups.size === 1 ? "source returned companies" : "sources returned companies"}
      </summary>
      {groups.size ? (
        <table>
          <thead>
            <tr>
              <th>Source</th>
              <th>Found</th>
              <th>Site listed</th>
              <th>Contact or route</th>
              <th>Qualified</th>
              <th>Needs review</th>
              <th>Rejected</th>
              <th>Failed</th>
              <th>Unchecked</th>
            </tr>
          </thead>
          <tbody>
            {Array.from(groups, ([name, rows]) => (
              <tr key={name}>
                <th scope="row">{name}</th>
                <td>{rows.length}</td>
                <td>{rows.filter((item) => item.account.websiteUrl).length}</td>
                <td>{routes(rows)}</td>
                {(["qualified", "needs_review", "rejected", "failed"] as const).map((state) => (
                  <td key={state}>{rows.filter((item) => item.state === state).length}</td>
                ))}
                <td>{rows.filter(checking).length}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p>No source has returned a company for this search yet.</p>
      )}
      <p>
        Counts include individual locations. Open a company to check its citations and business
        contact. Qualified companies outside the top score range can appear on the watchlist.
      </p>
    </details>
  );
}

function Schedule({ schedule, onSchedule }: DiscoveryControls) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  if (!onSchedule) return null;
  const { intervalHours, watchEnabled, nextRunAt, nextCheckAt } = schedule ?? {
    intervalHours: 0,
    watchEnabled: false
  };
  const update = async (hours: number, watch: boolean) => {
    setBusy(true);
    setError(undefined);
    try {
      await onSchedule(hours, watch);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <details className="discovery-schedule">
      <summary>
        Continuous discovery ·{" "}
        {intervalHours === 24 ? "Daily" : intervalHours === 168 ? "Weekly" : "Off"} · Watchlist{" "}
        {watchEnabled ? "on" : "off"}
      </summary>
      <p>
        The app can repeat this approved search to find new companies, or recheck shortlisted
        companies and near matches while open. Both use public sources. No messages are sent.
      </p>
      <div className="discovery-actions">
        <label>
          Repeat search
          <select
            value={intervalHours}
            onChange={(event) => void update(Number(event.target.value), watchEnabled)}
            disabled={busy}
          >
            <option value={0}>Off</option>
            <option value={24}>Daily</option>
            <option value={168}>Weekly</option>
          </select>
        </label>
        <label className="discovery-toggle">
          <input
            type="checkbox"
            checked={watchEnabled}
            disabled={busy}
            onChange={(event) => void update(intervalHours, event.target.checked)}
          />
          Recheck watchlist
        </label>
        {busy && <span role="status">Saving…</span>}
      </div>
      {nextRunAt && <p>Next search · {new Date(nextRunAt).toLocaleString()}</p>}
      {nextCheckAt && <p>Next watchlist check · {new Date(nextCheckAt).toLocaleString()}</p>}
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

interface ResultsProps extends DiscoveryControls {
  onReload?: (runId: string) => Promise<void>;
  run: SearchRun;
  tv: boolean;
  busy?: string;
  status: string;
  onCancel: () => void;
  onOpenAccount: (accountId: string, runId: string) => void;
  onLibraryAction: (ids: string[], action: LibraryAction) => void;
  onEdit: (mode: PlanMode) => void;
  brief?: SearchBrief;
  returnToId?: string;
  onReset: () => void;
}

/** Keyed by run, not by progress. When a company changes tiers or rank, follow
 * it by ID and keep the search text and any comparison in place. */
export function DiscoveryResults({
  run,
  tv,
  busy,
  status,
  onCancel,
  onOpenAccount,
  onLibraryAction,
  onEdit,
  brief,
  returnToId,
  position,
  onRemember,
  onReset,
  schedule,
  onSchedule,
  onPause,
  onResume,
  onReload
}: ResultsProps) {
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    const bounds = panel.current?.getBoundingClientRect();
    if (bounds && bounds.top < 0) panel.current?.scrollIntoView({ block: "start" });
  }, []);
  // View and selection are independent of ranking. A selected company can
  // leave this page after an assessment without replacing the reader.
  const back =
    position?.runId === run.id && position.item.account.id === returnToId ? position : undefined;
  const [list, setList] = useState<View | undefined>(back?.view);
  const [audience, setAudience] = useState<Audience>(back?.audience ?? "original");
  const [offset, setOffset] = useState(back?.offset ?? 0);
  const [picked, setPicked] = useState(returnToId);
  const [pin, setPin] = useState(back?.item);
  const [filter, setFilter] = useState(back?.filter ?? "");
  const [focus, setFocus] = useState<Focus>(back?.focus ?? "all");
  const [order, setOrder] = useState<Order>(back?.order ?? "rank");
  const [checked, setChecked] = useState<SearchRunAccount[]>([]);
  const [notice, setNotice] = useState<string>();
  const [compare, setCompare] = useState(false);
  const [resumeError, setResumeError] = useState<string>();
  const running = run.status === "running";
  const paused = run.status === "paused";
  const progress = searchProgress(run);
  const hasFilter = Boolean(filter.trim() || focus !== "all");
  const paged = usesPages(run);
  const local = paged
    ? []
    : run.accounts.filter((item) => Boolean(item.related) === (audience === "related"));
  const filtered = resultsFor(local, filter, focus, order);
  const localCounts = stageCounts(filtered);
  const prior = run.page?.[audience] ?? localCounts;
  const target = filtered.find((item) => item.account.id === picked);
  const automatic: View =
    (audience === "original" &&
      !hasFilter &&
      (running || paged || local.some((item) => item.verification))) ||
    prior.shortlist ||
    (paged && audience === "original" && run.strongCount)
      ? "Shortlist"
      : running && (prior.checking || (paged && !run.page))
        ? "Checking"
        : prior.qualified
          ? "Qualified"
          : prior.watchlist
            ? "Watchlist"
            : prior.checking
              ? "Checking"
              : prior.excluded
                ? "Excluded"
                : "Shortlist";
  const current =
    target && (!list || !stageMatches(target, list)) ? listFor(target) : (list ?? automatic);
  const limit = 25;
  const { page, meta, coverage, loading, error, retry } = useDiscoveryPage(
    run,
    {
      audience,
      view: stageKey(current),
      filter,
      focus,
      order,
      offset,
      limit
    },
    busy ? 1 : 0
  );
  const counts = meta?.[audience] ?? localCounts;
  const related = meta?.related.discovered ?? run.accounts.filter((item) => item.related).length;
  const relatedMarkets = brief?.relatedSegments?.map((segment) => segment.label).join(" · ");
  const relatedReasons = brief?.assumptions.filter((line) => line.startsWith("Related market · "));
  const localGroups = new Map<string, SearchRun["accounts"][number]>();
  for (const item of filtered) {
    if (!stageMatches(item, current)) continue;
    const key = item.verification?.operatorId ?? item.account.id;
    if (!localGroups.has(key) || item.account.id === picked) localGroups.set(key, item);
  }
  const localRows = Array.from(localGroups.values());
  const visible = paged ? (page?.accounts ?? []) : localRows.slice(offset, offset + limit);
  const total = page?.page?.total ?? localRows.length;
  const start = page?.page?.offset ?? offset;
  const pageSize = page?.page?.limit ?? limit;
  const active =
    visible.find((item) => item.account.id === picked) ??
    (pin?.account.id === picked ? pin : undefined) ??
    visible[0];
  const activeIndex = active ? visible.indexOf(active) : -1;
  const pinned = Boolean(active && activeIndex < 0);
  const pageSizeVisible = visible.length;
  const signalOptions = new Map<string, string>();
  for (const rule of brief?.positiveSignals ?? []) {
    if (rule.component === "signal" && !rule.id.startsWith("tv_"))
      signalOptions.set(rule.id, rule.label);
  }
  for (const item of page?.accounts ?? run.accounts) {
    for (const feature of signals(item)) {
      if (!feature.ruleId.startsWith("tv_")) signalOptions.set(feature.ruleId, feature.label);
    }
  }
  const policies = tv ? (counts.policies ?? local.filter(hasPolicyLead).length) : 0;
  const more = Math.max(0, counts.qualified - counts.shortlist);
  const canWiden =
    !running &&
    !paused &&
    !!run.briefId &&
    audience === "original" &&
    (paged ? more > 0 && counts.shortlist < 50 : canExpand(local));
  const title =
    audience === "related"
      ? relatedMarkets || "Related markets"
      : brief?.segments.length
        ? [...new Set(brief.segments.map((segment) => segment.label))].join(" & ")
        : undefined;
  function unpin() {
    setPicked(undefined);
    setPin(undefined);
  }
  function navigate(nextOffset: number) {
    unpin();
    setOffset(nextOffset);
    setCompare(false);
    const listElement = panel.current?.querySelector(".discovery-list");
    if (listElement) listElement.scrollTop = 0;
  }
  // An edit, removal or re-rank can empty the last page while it is open.
  useEffect(() => {
    if (!loading && !error && offset > 0 && offset >= total && !pageSizeVisible)
      setOffset(Math.max(0, Math.floor((total - 1) / pageSize) * pageSize));
  }, [offset, total, pageSize, pageSizeVisible, loading, error]);
  function narrow(next: Focus, query = filter) {
    setFocus(next);
    setFilter(query);
    setCompare(false);
    setOffset(0);
    if (paged) {
      unpin();
      setList(
        next === "policies" || next === "gaps" || next === "qualified"
          ? "Watchlist"
          : next === "retry"
            ? "Excluded"
            : query.trim() || next !== "all"
              ? "Discovered"
              : undefined
      );
    } else {
      setList(next === "qualified" ? "Watchlist" : undefined);
      if (!resultsFor(local, query, next, order).some((i) => i.account.id === picked)) unpin();
    }
  }
  function choose(item: SearchRunAccount) {
    setList(current);
    setPicked(item.account.id);
    setPin(item);
  }
  function step(delta: number) {
    const next = visible[activeIndex + delta];
    if (!next) return;
    choose(next);
    panel.current
      ?.querySelectorAll(".discovery-row")
      [activeIndex + delta]?.scrollIntoView?.({ block: "nearest" });
  }
  const selectable = visible
    .filter((item) => !item.account.trashedAt)
    .map((item) => item.account.id);
  const selected = checked
    .map((saved) => visible.find((item) => item.account.id === saved.account.id) ?? saved)
    .filter((item) => !item.account.trashedAt);
  const checkedIds = selected.map((item) => item.account.id);
  const all = selectable.length > 0 && selectable.every((id) => checkedIds.includes(id));
  const comparing = compare && selected.length === 2;
  const unchecked = counts.checking;
  const retrySources =
    (run.status === "complete" || run.status === "failed") &&
    coverage?.some(
      (row) => row.status === "waiting" && row.source !== "US coverage" && row.source !== "Market"
    );
  const changeList = (name: View) => {
    navigate(0);
    setList(name);
    if (!paged) setPicked(filtered.find((item) => stageMatches(item, name))?.account.id);
  };
  const select = (ids: string[]) => {
    const pool = new Map([...selected, ...visible].map((item) => [item.account.id, item]));
    setChecked(ids.flatMap((id) => pool.get(id) ?? []));
    setCompare(false);
  };
  const switchMarket = (value: Audience) => {
    setAudience(value);
    setList(undefined);
    setFocus("all");
    setFilter("");
    select([]);
    navigate(0);
  };
  const apply = async (action: () => Promise<void>) => {
    setResumeError(undefined);
    try {
      await action();
    } catch (reason) {
      setResumeError(String(reason));
    }
  };
  const bulk = (action: LibraryAction) => {
    onLibraryAction(
      selected.map((item) => item.account.id),
      action
    );
    select([]);
  };
  async function reviewed(changed: SearchRunAccount[]) {
    const selected = changed.find((i) => i.account.id === picked) ?? changed[0];
    if (selected) {
      setPicked(selected.account.id);
      setPin(selected);
      setList(selected.verification?.correction ? "Excluded" : "Discovered");
      setOffset(0);
      setFilter("");
      setFocus("all");
    }
    select([]);
    retry();
    setNotice(
      selected?.verification?.correction
        ? "Correction saved. Outreach is on hold for the selected locations."
        : "Correction undone. Current evidence and restrictions apply."
    );
    try {
      await onReload?.(run.id);
    } catch (e) {
      setResumeError(String(e));
    }
  }
  const inspect = (item: SearchRunAccount) => (
    <DiscoveryEvidence
      key={[
        item.account.id,
        item.verification?.revision,
        item.verification?.correction?.id,
        item.state,
        item.account.researchedAt,
        item.account.trashedAt,
        item.account.status,
        item.resultTier,
        item.score,
        JSON.stringify(item.matchedFeatures)
      ].join("/")}
      item={item}
      runId={run.id}
      running={running}
      tv={tv}
      onOpenAccount={(id, runId) => {
        onRemember?.({ runId, item, view: current, audience, offset: start, filter, focus, order });
        onOpenAccount(id, runId);
      }}
      pinned={pinned && active === item}
      busy={!!busy}
      onRefresh={setPin}
      onReview={reviewed}
    />
  );
  const empty = loading
    ? "Loading this page…"
    : error
      ? "This page could not load."
      : hasFilter
        ? "No companies match this filter in this list."
        : current === "Shortlist"
          ? running
            ? "Strong matches will appear here as checks finish."
            : "No companies met the shortlist criteria."
          : current === "Watchlist"
            ? "No near matches to revisit."
            : current === "Checking"
              ? "No unfinished checks."
              : current === "Qualified"
                ? "No companies have passed all checks yet."
                : current === "Discovered"
                  ? "No companies have been discovered yet."
                  : current === "Checked"
                    ? "No checks have completed yet."
                    : "No exclusions or failed checks.";
  return (
    <section
      className="discovery-window"
      aria-label="Search results"
      ref={panel}
      data-run-id={run.id}
      data-candidates={counts.discovered}
      data-confirmed={counts.confirmed ?? 0}
      data-run-status={run.status}
      data-market={audience}
      data-loading={loading}
      data-importing={coverage?.some(
        (row) =>
          row.source !== "US coverage" &&
          row.source !== "Market" &&
          ["running", "pending"].includes(row.status)
      )}
    >
      <header>
        <div>
          <small>
            {tv
              ? "TV query policies"
              : audience === "related"
                ? "Related markets"
                : "Original markets"}
            {brief?.geography && <> · {brief.geography}</>}
          </small>
          <h2>{title || run.query}</h2>
          {title && (
            <p className="discovery-description" title={run.query}>
              {run.query}
            </p>
          )}
        </div>
        <div className="discovery-phase">
          <strong role="status" data-status={run.status}>
            {status}
          </strong>
          <small>
            {running
              ? "Updates while the app is open"
              : paused
                ? "Resume when you’re ready"
                : run.progressStage.includes("partial")
                  ? "Partial source coverage"
                  : `Shortlist limit · ${run.resultLimit}`}
          </small>
        </div>
        {!running && !paused && run.briefId && (
          <button type="button" disabled={Boolean(busy)} onClick={() => onEdit("repeat")}>
            Review &amp; run again
          </button>
        )}
        {running && onPause && (
          <button type="button" disabled={!!busy} onClick={() => void apply(onPause)}>
            Pause search
          </button>
        )}
        {paused && onResume && (
          <button type="button" disabled={!!busy} onClick={() => void apply(onResume)}>
            Resume search
          </button>
        )}
        {(running || paused) && (
          <button type="button" disabled={!!busy} onClick={onCancel}>
            Cancel search
          </button>
        )}
      </header>
      {running && <progress value={progress} max={100} aria-label={status} />}
      {run.status === "failed" && run.lastError && (
        <p role="alert">Search failed. {run.lastError}</p>
      )}
      <Stages counts={counts} current={current} choose={changeList} />
      {counts.discovered > 0 && (
        <section className="discovery-insight" aria-label="Business verification">
          <span>
            <b>{numberLabel(counts.confirmed ?? 0)} confirmed operators</b> ·{" "}
            {numberLabel(counts.locations ?? counts.discovered)} locations ·{" "}
            {numberLabel(counts.provisional ?? 0)} groups under review ·{" "}
            {numberLabel(counts.checking)} awaiting checks
          </span>
          {current === "Shortlist" && (
            <button type="button" onClick={() => changeList("Discovered")}>
              View all {numberLabel(counts.discovered)} candidates
            </button>
          )}
        </section>
      )}
      {(more > 0 || (running && unchecked > 0)) && !hasFilter && (
        <div className="discovery-insight">
          <span>
            {more > 0 && (
              <b>
                {numberLabel(more)} more {more === 1 ? "company passed" : "companies passed"} the
                checks.{" "}
              </b>
            )}
            {unchecked > 0 && running
              ? `Research continues on ${numberLabel(unchecked)} more.`
              : more > 0 && "Review them directly in Qualified."}
          </span>
          {more > 0 && (
            <button
              type="button"
              onClick={() => (paged ? changeList("Qualified") : narrow("qualified", ""))}
            >
              See qualified
            </button>
          )}
          {canWiden && (
            <button type="button" disabled={!!busy} onClick={() => onEdit("expand")}>
              Review wider shortlist
            </button>
          )}
        </div>
      )}
      {!!coverage?.length && <CoverageReport coverage={coverage} />}
      {(!!relatedMarkets || related > 0) && (
        <div className="discovery-markets">
          <button
            type="button"
            aria-pressed={audience === "original"}
            onClick={() => switchMarket("original")}
          >
            Original markets
          </button>
          <button
            type="button"
            aria-pressed={audience === "related"}
            onClick={() => switchMarket("related")}
          >
            Related markets · {numberLabel(related)}
          </button>
          <span>
            {relatedMarkets}{" "}
            {audience === "related" ? "· Ranked separately" : "· Counted separately"}
          </span>
        </div>
      )}
      {audience === "related" && !!relatedReasons?.length && (
        <details className="discovery-coverage">
          <summary>Why these markets?</summary>
          {relatedReasons.map((line) => (
            <p key={line}>{line.slice("Related market · ".length)}</p>
          ))}
        </details>
      )}
      <div className="discovery-toolbar">
        <fieldset aria-label="Prospect lists">
          {(["Checking", "Watchlist", "Excluded"] as const).map((name) => (
            <button
              key={name}
              type="button"
              aria-pressed={current === name}
              onClick={() => changeList(name)}
            >
              {name}{" "}
              <span>
                {numberLabel(
                  counts[
                    name === "Checking"
                      ? "checking"
                      : name === "Watchlist"
                        ? "watchlist"
                        : "excluded"
                  ]
                )}
              </span>
            </button>
          ))}
        </fieldset>
        <div className="discovery-tools">
          <input
            type="search"
            aria-label="Filter companies"
            placeholder="Company, place or signal"
            value={filter}
            onChange={(event) => narrow(focus, event.target.value)}
          />
          <select
            aria-label="Filter by evidence"
            value={focus}
            onChange={(event) => narrow(event.target.value as Focus)}
          >
            <option value="all">All results</option>
            {tv && <option value="policies">TV policies to review</option>}
            <option value="qualified">Qualified on watchlist</option>
            <option value="gaps">Missing evidence</option>
            <option value="saved">Saved or starred</option>
            <option value="website">Has website</option>
            <option value="retry">Failed checks</option>
            {signalOptions.size > 0 && (
              <optgroup label="Matched signals">
                {Array.from(signalOptions, ([id, label]) => (
                  <option key={id} value={`signal:${id}`}>
                    {label}
                  </option>
                ))}
              </optgroup>
            )}
          </select>
          {hasFilter && (
            <button type="button" onClick={() => narrow("all", "")}>
              Clear filters
            </button>
          )}
        </div>
      </div>
      {error && (
        <p role="alert">
          {error}{" "}
          <button type="button" onClick={retry}>
            Retry page
          </button>
        </p>
      )}
      {!running && !hasFilter && !more && policies > 0 && (
        <div className="discovery-insight">
          <span>
            <b>
              {policies} {policies === 1 ? "producer has" : "producers have"} policies to review.
            </b>{" "}
            Open query permission is still unconfirmed.
          </span>
          <button type="button" onClick={() => narrow("policies", "")}>
            Review policies
          </button>
        </div>
      )}
      {!running &&
        !hasFilter &&
        !more &&
        !policies &&
        !counts.shortlist &&
        run.accounts.length > 0 && (
          <div className="discovery-insight" data-note="attention">
            <span>
              <b>No shortlisted companies yet.</b>{" "}
              {counts.watchlist
                ? "Review the strongest partial matches and what still needs checking."
                : unchecked
                  ? "Some evidence checks are unfinished."
                  : "Check the exclusion reasons and source coverage before searching again."}
            </span>
          </div>
        )}
      {focus === "qualified" && canWiden && (
        <div className="discovery-insight">
          <span>You can review these companies without changing the shortlist.</span>
          <button type="button" disabled={!!busy} onClick={() => onEdit("expand")}>
            Review wider shortlist
          </button>
        </div>
      )}
      {selected.length > 0 && (
        <div className="discovery-actions discovery-bulk">
          <strong>
            {selected.length <= 2
              ? selected.map((item) => item.account.name).join(" · ")
              : `${selected.length} selected`}
          </strong>
          <button
            type="button"
            onClick={() => setCompare(!comparing)}
            disabled={selected.length !== 2}
          >
            {comparing ? "Back to list" : "Compare two"}
          </button>
          <button type="button" onClick={() => bulk("save")}>
            Save
          </button>
          <button type="button" onClick={() => bulk("favorite")}>
            Favorite
          </button>
          <button type="button" className="danger-text" onClick={() => bulk("trash")}>
            Move to Trash
          </button>
          <button type="button" onClick={() => select([])}>
            Clear
          </button>
        </div>
      )}
      {nativeWorkspace && selected.length >= 2 && selected.length <= 50 && (
        <ReviewControls
          key={JSON.stringify(checkedIds)}
          runId={run.id}
          items={selected}
          onReview={reviewed}
        />
      )}
      {notice && (
        <div role="status" className="discovery-insight">
          {notice}
          <button type="button" onClick={() => setNotice(undefined)}>
            Dismiss
          </button>
        </div>
      )}
      {comparing ? (
        <section className="discovery-comparison" aria-label="Compare companies">
          {selected.map(inspect)}
        </section>
      ) : (
        <div className="discovery-columns">
          <section className="discovery-list" aria-label={current} aria-busy={loading}>
            {selectable.length > 0 && (
              <div className="discovery-select">
                <button
                  type="button"
                  onClick={() =>
                    select(
                      all
                        ? checkedIds.filter((id) => !selectable.includes(id))
                        : Array.from(new Set([...checkedIds, ...selectable]))
                    )
                  }
                >
                  {all ? "Clear visible selection" : "Select all visible matches"}
                </button>
                <select
                  value={order}
                  aria-label="Sort companies"
                  onChange={(event) => {
                    setOrder(event.target.value as Order);
                    navigate(0);
                  }}
                >
                  <option value="rank">Best match</option>
                  <option value="evidence">Most signals</option>
                  <option value="name">Name A–Z</option>
                </select>
              </div>
            )}
            {total > pageSize && (
              <div className="discovery-pages">
                <button
                  type="button"
                  aria-label="Previous page"
                  disabled={start <= 0}
                  onClick={() => navigate(Math.max(0, start - pageSize))}
                >
                  ←
                </button>
                <span>
                  {numberLabel(start + 1)}–{numberLabel(start + visible.length)} of{" "}
                  {numberLabel(total)}
                </span>
                <button
                  type="button"
                  aria-label="Next page"
                  disabled={start + visible.length >= total}
                  onClick={() => navigate(start + pageSize)}
                >
                  →
                </button>
              </div>
            )}
            {visible.map((item) => {
              const { account } = item;
              return (
                <div
                  key={account.id}
                  className="discovery-row"
                  data-current={active?.account.id === account.id}
                  data-id={account.id}
                  data-rank={item.rank}
                >
                  <input
                    type="checkbox"
                    aria-label={`Select ${account.name}`}
                    checked={checkedIds.includes(account.id) && !account.trashedAt}
                    disabled={Boolean(account.trashedAt)}
                    onChange={(event) =>
                      select(
                        event.target.checked
                          ? [...checkedIds, account.id]
                          : checkedIds.filter((id) => id !== account.id)
                      )
                    }
                  />
                  <button
                    type="button"
                    aria-label={`${account.name} · ${summary(item, running)}`}
                    aria-pressed={active?.account.id === account.id}
                    onClick={() => choose(item)}
                    onKeyDown={(event) => {
                      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                      event.preventDefault();
                      const row = event.currentTarget.parentElement;
                      const next =
                        event.key === "ArrowDown"
                          ? row?.nextElementSibling
                          : row?.previousElementSibling;
                      const button =
                        next?.querySelector<HTMLButtonElement>(".discovery-row > button");
                      button?.click();
                      button?.focus();
                    }}
                  >
                    <strong>{account.name}</strong>
                    {item.score != null && !checking(item) && (
                      <span className="discovery-points">{item.score}</span>
                    )}
                    {(account.location || account.savedAt || account.favoritedAt) && (
                      <small className="discovery-place">
                        {[
                          account.favoritedAt ? "★ Favorite" : account.savedAt ? "Saved" : null,
                          account.location
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </small>
                    )}
                    <small>{summary(item, running)}</small>
                  </button>
                </div>
              );
            })}
            {!visible.length && <p>{empty}</p>}
          </section>
          {active ? (
            <div className="discovery-reader">
              <div className="discovery-reader-bar">
                <span>
                  {pinned
                    ? "Pinned"
                    : `${numberLabel(start + activeIndex + 1)} of ${numberLabel(total)}`}{" "}
                  · {current}
                </span>
                {pinned && (
                  <button type="button" onClick={unpin}>
                    Return to list
                  </button>
                )}
                {!pinned && visible.length > 1 && (
                  <>
                    <button
                      type="button"
                      aria-label="Previous company"
                      disabled={!activeIndex}
                      onClick={() => step(-1)}
                    >
                      ←
                    </button>
                    <button
                      type="button"
                      aria-label="Next company"
                      disabled={activeIndex === visible.length - 1}
                      onClick={() => step(1)}
                    >
                      →
                    </button>
                  </>
                )}
                {!active.account.trashedAt && (
                  <button
                    type="button"
                    className="discovery-bookmark"
                    disabled={!!busy}
                    onClick={() =>
                      onLibraryAction(
                        [active.account.id],
                        active.account.savedAt ? "unsave" : "save"
                      )
                    }
                  >
                    {active.account.favoritedAt
                      ? "Remove saved & favorite"
                      : active.account.savedAt
                        ? "Remove from saved"
                        : "Save prospect"}
                  </button>
                )}
              </div>
              {inspect(active)}
            </div>
          ) : (
            <div className="discovery-empty">
              {loading ? (
                <p>Loading companies…</p>
              ) : error ? (
                <p>Retry this page to inspect a company.</p>
              ) : hasFilter ? (
                <p>Change your filter to see other companies.</p>
              ) : !counts.discovered && !running && !paused ? (
                <p>
                  No automatic candidates were returned. Try a different geography or import company
                  websites.
                </p>
              ) : (
                <p>
                  {running
                    ? "Checks continue in the background."
                    : "Review other lists or edit the search plan."}
                </p>
              )}
              {lists
                .filter(
                  (name) =>
                    name !== current &&
                    counts[
                      name.toLowerCase() as "checking" | "watchlist" | "shortlist" | "excluded"
                    ]
                )
                .map((name) => (
                  <button
                    type="button"
                    className="button secondary"
                    key={name}
                    onClick={() => changeList(name)}
                  >
                    View {name} (
                    {numberLabel(
                      counts[
                        name.toLowerCase() as "checking" | "watchlist" | "shortlist" | "excluded"
                      ]
                    )}
                    )
                  </button>
                ))}
            </div>
          )}
        </div>
      )}
      <footer>
        <span>
          {numberLabel(counts.discovered)} discovered · {numberLabel(counts.shortlist)} shortlisted
          · {numberLabel(counts.watchlist)} on watchlist
          {counts.failed > 0 && ` · ${numberLabel(counts.failed)} failed checks`}
          {!running && unchecked > 0 && ` · ${unchecked} unfinished`}
        </span>
        {!running && (
          <div className="discovery-actions">
            {onResume && !paused && (unchecked > 0 || retrySources) && (
              <button
                type="button"
                className="button primary"
                disabled={Boolean(busy)}
                onClick={() => void apply(onResume)}
              >
                {unchecked > 0 ? "Resume checks" : "Resume source checks"}
              </button>
            )}
            {run.briefId && !paused && counts.discovered > 0 && (
              <button
                type="button"
                className="button secondary"
                disabled={Boolean(busy)}
                onClick={() => onEdit("rescore")}
              >
                {tv ? "Edit boundaries and re-score" : "Edit signals and re-score"}
              </button>
            )}
            <button type="button" className="button ghost" onClick={onReset}>
              Start another search
            </button>
          </div>
        )}
      </footer>
      {resumeError && <p role="alert">{resumeError}</p>}
      {run.warnings.map((warning) => (
        <p className="discovery-warning" key={warning.source + warning.message}>
          <strong>{warning.source}</strong> · {warning.message}{" "}
          {warning.usedCachedResults &&
            (warning.cacheAgeHours != null
              ? `Using cached results from ${warning.cacheAgeHours}h ago.`
              : "Using cached results.")}
        </p>
      ))}
      {!paged && !coverage?.length && <Coverage run={run} />}
      {run.briefId && <Schedule schedule={schedule} onSchedule={onSchedule} />}
    </section>
  );
}

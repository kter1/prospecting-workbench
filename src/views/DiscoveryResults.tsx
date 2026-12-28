import { useEffect, useRef, useState } from "react";
import {
  canExpand,
  type Focus,
  hasPolicyLead,
  type List,
  listFor,
  lists,
  type Order,
  outsideShortlist,
  type PlanMode,
  resultsFor
} from "../lib/discovery";
import { searchProgress } from "../lib/search";
import type { LibraryAction, SearchBrief, SearchRun, SearchRunAccount } from "../types";
import { checking, DiscoveryEvidence, signals } from "./DiscoveryEvidence";
import "./discovery.css";

export interface DiscoveryControls {
  schedule?: {
    intervalHours: number;
    watchEnabled: boolean;
    nextRunAt?: string;
    nextCheckAt?: string;
  };
  onSchedule?: (intervalHours: number, watchEnabled: boolean) => Promise<void>;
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
        Counts reflect distinct companies. Open a company to check its citations and business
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
  onReset,
  schedule,
  onSchedule,
  onResume
}: ResultsProps) {
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    const bounds = panel.current?.getBoundingClientRect();
    if (bounds && bounds.top < 0) panel.current?.scrollIntoView({ block: "start" });
  }, []);
  // Follow the strongest available group until the user explicitly picks one.
  const [list, setList] = useState<List>();
  const [picked, setPicked] = useState(returnToId);
  const [filter, setFilter] = useState("");
  const [focus, setFocus] = useState<Focus>("all");
  const [order, setOrder] = useState<Order>("rank");
  const [checked, setChecked] = useState<string[]>([]);
  const [compare, setCompare] = useState(false);
  const [resumeError, setResumeError] = useState<string>();
  const running = run.status === "running";
  const progress = searchProgress(run);
  const needle = filter.trim().toLowerCase();
  const filtered = resultsFor(run.accounts, filter, focus, order);
  const rows = (name: List) => filtered.filter((item) => listFor(item) === name);
  const target = filtered.find((item) => item.account.id === picked);
  const automatic: List = rows("Shortlist").length
    ? "Shortlist"
    : running && rows("Checking").length
      ? "Checking"
      : rows("Watchlist").length
        ? "Watchlist"
        : rows("Checking").length
          ? "Checking"
          : rows("Excluded").length
            ? "Excluded"
            : "Shortlist";
  const current = target ? listFor(target) : (list ?? automatic);
  const visible = rows(current);
  const active = target ?? visible[0];
  const activeIndex = active ? visible.indexOf(active) : -1;
  const hasFilter = Boolean(needle || focus !== "all");
  const signalOptions = new Map<string, string>();
  for (const item of run.accounts) {
    for (const feature of signals(item)) {
      if (!feature.ruleId.startsWith("tv_")) signalOptions.set(feature.ruleId, feature.label);
    }
  }
  const policies = tv ? run.accounts.filter(hasPolicyLead).length : 0;
  const more = run.accounts.filter(outsideShortlist).length;
  const canWiden = !running && !!run.briefId && canExpand(run.accounts);
  const title = brief?.segments.length
    ? [...new Set(brief.segments.map((segment) => segment.label))].join(" & ")
    : undefined;
  function narrow(next: Focus, query = filter) {
    setFocus(next);
    setFilter(query);
    setCompare(false);
    setList(undefined);
    if (!resultsFor(run.accounts, query, next, order).some((i) => i.account.id === picked))
      setPicked(undefined);
  }
  function choose(item: SearchRunAccount) {
    setList(listFor(item));
    setPicked(item.account.id);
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
  const all = selectable.length > 0 && selectable.every((id) => checked.includes(id));
  const selected = checked.flatMap(
    (id) => run.accounts.find((item) => item.account.id === id && !item.account.trashedAt) ?? []
  );
  const comparing = compare && selected.length === 2;
  const unchecked = run.accounts.filter((item) => listFor(item) === "Checking").length;
  const changeList = (name: List) => {
    setList(name);
    setPicked(rows(name)[0]?.account.id);
    setCompare(false);
  };
  const select = (ids: string[]) => {
    setChecked(ids);
    setCompare(false);
  };
  const bulk = (action: LibraryAction) => {
    onLibraryAction(
      selected.map((item) => item.account.id),
      action
    );
    select([]);
  };
  const inspect = (item: SearchRunAccount) => (
    <DiscoveryEvidence
      key={[item.account.id, item.state, item.account.researchedAt, item.account.trashedAt].join(
        "/"
      )}
      item={item}
      runId={run.id}
      running={running}
      tv={tv}
      onOpenAccount={onOpenAccount}
    />
  );
  const empty = hasFilter
    ? "No companies match this filter in this list."
    : current === "Shortlist"
      ? running
        ? "Strong matches will appear here as checks finish."
        : "No companies met the shortlist criteria."
      : current === "Watchlist"
        ? "No near matches to revisit."
        : current === "Checking"
          ? "No unfinished checks."
          : "No exclusions or failed checks.";
  return (
    <section className="discovery-window" aria-label="Search results" ref={panel}>
      <header>
        <div>
          <small>
            {tv ? "TV query policies" : "Company research"}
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
            {run.researchedCount} of {run.candidateCount || run.progressTotal} checked · Up to{" "}
            {run.resultLimit} matches
          </small>
        </div>
        {!running && run.briefId && (
          <button type="button" disabled={Boolean(busy)} onClick={() => onEdit("repeat")}>
            Review &amp; run again
          </button>
        )}
        {running && (
          <button type="button" disabled={busy === "cancel-run"} onClick={onCancel}>
            Cancel search
          </button>
        )}
      </header>
      {running && <progress value={progress} max={100} aria-label={status} />}
      {run.status === "failed" && run.lastError && (
        <p role="alert">Search failed. {run.lastError}</p>
      )}
      <div className="discovery-toolbar">
        <fieldset aria-label="Prospect lists">
          {lists.map((name) => (
            <button
              key={name}
              type="button"
              aria-pressed={current === name}
              onClick={() => changeList(name)}
            >
              {name} <span>{rows(name).length}</span>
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
      {!running && !hasFilter && more > 0 && (
        <div className="discovery-insight">
          <span>
            <b>
              {more} more {more === 1 ? "company passed" : "companies passed"} the checks.
            </b>{" "}
            The score range or result limit kept {more === 1 ? "it" : "them"} on the watchlist.
          </span>
          <button type="button" onClick={() => narrow("qualified", "")}>
            See qualified
          </button>
          {canWiden && (
            <button type="button" disabled={!!busy} onClick={() => onEdit("expand")}>
              Review wider shortlist
            </button>
          )}
        </div>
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
        !rows("Shortlist").length &&
        run.accounts.length > 0 && (
          <div className="discovery-insight" data-note="attention">
            <span>
              <b>No shortlisted companies yet.</b>{" "}
              {rows("Watchlist").length
                ? "Review the strongest partial matches and what still needs checking."
                : unchecked
                  ? "Some evidence checks are unfinished."
                  : "Check the exclusion reasons and source coverage before searching again."}
            </span>
          </div>
        )}
      {focus === "qualified" && canWiden && (
        <div className="discovery-insight">
          <span>Outreach stays on hold until a company makes the shortlist.</span>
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
      {comparing ? (
        <section className="discovery-comparison" aria-label="Compare companies">
          {selected.map(inspect)}
        </section>
      ) : (
        <div className="discovery-columns">
          <section className="discovery-list" aria-label={current}>
            {selectable.length > 0 && (
              <div className="discovery-select">
                <button
                  type="button"
                  onClick={() =>
                    select(
                      all
                        ? checked.filter((id) => !selectable.includes(id))
                        : Array.from(new Set([...checked, ...selectable]))
                    )
                  }
                >
                  {all ? "Clear visible selection" : "Select all visible matches"}
                </button>
                <select
                  value={order}
                  aria-label="Sort companies"
                  onChange={(event) => setOrder(event.target.value as Order)}
                >
                  <option value="rank">Best match</option>
                  <option value="evidence">Most signals</option>
                  <option value="name">Name A–Z</option>
                </select>
              </div>
            )}
            {visible.map((item) => {
              const { account } = item;
              return (
                <div
                  key={account.id}
                  className="discovery-row"
                  data-current={active?.account.id === account.id}
                >
                  <input
                    type="checkbox"
                    aria-label={`Select ${account.name}`}
                    checked={checked.includes(account.id) && !account.trashedAt}
                    disabled={Boolean(account.trashedAt)}
                    onChange={(event) =>
                      select(
                        event.target.checked
                          ? [...checked, account.id]
                          : checked.filter((id) => id !== account.id)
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
            {!active && <p>{empty}</p>}
          </section>
          {active ? (
            <div className="discovery-reader">
              <div className="discovery-reader-bar">
                <span>
                  {activeIndex + 1} of {visible.length} · {current}
                </span>
                {visible.length > 1 && (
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
              {hasFilter ? (
                <p>Change your filter to see other companies.</p>
              ) : !run.accounts.length && !running ? (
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
                .filter((name) => name !== current && rows(name).length)
                .map((name) => (
                  <button
                    type="button"
                    className="button secondary"
                    key={name}
                    onClick={() => changeList(name)}
                  >
                    View {name} ({rows(name).length})
                  </button>
                ))}
            </div>
          )}
        </div>
      )}
      <footer>
        <span>
          {run.candidateCount} discovered ·{" "}
          {run.accounts.filter((item) => listFor(item) === "Shortlist").length} shortlisted ·{" "}
          {run.accounts.filter((item) => listFor(item) === "Watchlist").length} near matches
          {!running && unchecked > 0 && ` · ${unchecked} unfinished`}
        </span>
        {!running && (
          <div className="discovery-actions">
            {onResume && unchecked > 0 && (
              <button
                type="button"
                className="button primary"
                disabled={Boolean(busy)}
                onClick={() => void onResume().catch((reason) => setResumeError(String(reason)))}
              >
                Resume checks
              </button>
            )}
            {run.briefId && run.accounts.length > 0 && (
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
      <Coverage run={run} />
      {run.briefId && <Schedule schedule={schedule} onSchedule={onSchedule} />}
    </section>
  );
}

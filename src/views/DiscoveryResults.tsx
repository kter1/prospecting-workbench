import { useEffect, useRef, useState } from "react";
import { searchProgress } from "../lib/search";
import type { LibraryAction, SearchRun, SearchRunAccount } from "../types";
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

const lists = ["Shortlist", "Checking", "Watchlist", "Excluded"] as const;
type List = (typeof lists)[number];
function listFor(item: SearchRunAccount): List {
  if (item.account.trashedAt) return "Excluded";
  if (checking(item)) return "Checking";
  if (item.resultTier === "strong") return "Shortlist";
  return item.resultTier === "near_match" ? "Watchlist" : "Excluded";
}

function summary(item: SearchRunAccount, running: boolean) {
  if (item.account.trashedAt) return "In Trash";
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
  onEdit: () => void;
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
  const [list, setList] = useState<List>("Shortlist");
  const [picked, setPicked] = useState<string | undefined>(
    () => run.accounts.find((item) => listFor(item) === "Shortlist")?.account.id
  );
  const [filter, setFilter] = useState("");
  const [checked, setChecked] = useState<string[]>([]);
  const [compare, setCompare] = useState(false);
  const [resumeError, setResumeError] = useState<string>();
  const running = run.status === "running";
  const progress = searchProgress(run);
  const needle = filter.trim().toLowerCase();
  const filtered = run.accounts.filter(({ account }) =>
    [account.name, account.domain, account.location].some((value) =>
      value?.toLowerCase().includes(needle)
    )
  );
  const rows = (name: List) => filtered.filter((item) => listFor(item) === name);
  const target = filtered.find((item) => item.account.id === picked);
  const current = target ? listFor(target) : list;
  const visible = rows(current);
  const active = target ?? visible[0];
  const activeId = active?.account.id;
  useEffect(() => {
    if (!picked && activeId) setPicked(activeId);
  }, [picked, activeId]);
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
  const empty = needle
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
          <small>Discover · {tv ? "TV query policies" : "Company research"}</small>
          <h2>{run.query}</h2>
        </div>
        <div className="discovery-phase">
          <strong role="status">{status}</strong>
          <small>
            {run.researchedCount} of {run.candidateCount || run.progressTotal} checked · Up to{" "}
            {run.resultLimit} matches
          </small>
        </div>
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
        <input
          type="search"
          aria-label="Filter companies"
          placeholder="Filter by company or location"
          value={filter}
          onChange={(event) => {
            setList(current);
            setFilter(event.target.value);
            setCompare(false);
          }}
        />
      </div>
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
                <small>Check two to compare</small>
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
                    onClick={() => {
                      setList(current);
                      setPicked(account.id);
                    }}
                  >
                    <strong>{account.name}</strong>
                    {item.score != null && <span>{item.score}</span>}
                    <small>{summary(item, running)}</small>
                  </button>
                </div>
              );
            })}
            {!active && <p>{empty}</p>}
          </section>
          {active ? (
            inspect(active)
          ) : (
            <div className="discovery-empty">
              {!run.accounts.length && !running ? (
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
                onClick={onEdit}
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

import { useState } from "react";
import { type List, listFor, outsideShortlist } from "../lib/discovery";
import type { AudienceCounts, SearchRunAccount, SearchStage, SourceCoverage } from "../types";

export const stages = [
  ["Discovered", "discovered", "All candidates"],
  ["Checked", "checked", "Initial review done"],
  ["Qualified", "qualified", "Passed all checks"],
  ["Shortlist", "shortlist", "Top matches"]
] as const;
export type View = List | (typeof stages)[number][0];
export const stageKey = (name: View): SearchStage =>
  name === "Discovered" ? "all" : (name.toLowerCase() as SearchStage);

export function stageMatches(item: SearchRunAccount, name: View) {
  switch (name) {
    case "Discovered":
      return true;
    case "Checked":
      return !["discovered", "screening", "researching"].includes(item.state);
    case "Qualified":
      return listFor(item) === "Shortlist" || outsideShortlist(item);
    default:
      return listFor(item) === name;
  }
}

export function stageCounts(items: SearchRunAccount[]): AudienceCounts {
  return {
    discovered: items.length,
    confirmed: new Set(
      items
        .filter((i) => i.verification?.state === "confirmed")
        .map((i) => i.verification?.operatorId)
    ).size,
    provisional: new Set(
      items
        .filter((i) => i.verification?.state === "provisional")
        .map((i) => i.verification?.operatorId)
    ).size,
    locations: items.length,
    checked: items.filter((item) => stageMatches(item, "Checked")).length,
    qualified: items.filter((item) => stageMatches(item, "Qualified")).length,
    shortlist: items.filter((item) => listFor(item) === "Shortlist").length,
    checking: items.filter((item) => listFor(item) === "Checking").length,
    watchlist: items.filter((item) => listFor(item) === "Watchlist").length,
    excluded: items.filter((item) => listFor(item) === "Excluded").length,
    failed: items.filter((item) => item.state === "failed").length
  };
}

export function numberLabel(n: number) {
  return n.toLocaleString("en-US");
}

export function Stages({
  counts,
  current,
  choose
}: {
  counts: AudienceCounts;
  current: View;
  choose: (name: View) => void;
}) {
  return (
    <fieldset className="discovery-stages" aria-label="Search stages">
      {stages.map(([name, key, label]) => (
        <button
          type="button"
          key={name}
          data-stage={key}
          data-count={counts[key]}
          aria-pressed={current === name}
          aria-label={`${name} ${numberLabel(counts[key])}`}
          onClick={() => choose(name)}
        >
          <span>{name}</span>
          <strong>{numberLabel(counts[key])}</strong>
          <small>{label}</small>
        </button>
      ))}
    </fieldset>
  );
}

export function CoverageReport({ coverage }: { coverage: SourceCoverage[] }) {
  const [gapsOnly, setGapsOnly] = useState(false);
  const isGap = (row: SourceCoverage) => !["pending", "running", "complete"].includes(row.status);
  const sources = coverage.filter((row) => row.source !== "Market" && row.source !== "US coverage");
  const states = coverage.filter((row) => row.source === "US coverage");
  const gaps = sources.filter(isGap);
  const complete = sources.filter((row) => row.status === "complete").length;
  const bytes = coverage.reduce((total, row) => total + row.bytes, 0);
  const filtered = gapsOnly
    ? coverage.filter((row) => isGap(row) || (row.source === "US coverage" && !row.records))
    : coverage;
  return (
    <details className="discovery-coverage discovery-regions">
      <summary>
        Source coverage{" "}
        <span>
          {complete} of {sources.length} source checks complete
        </span>
        {gaps.length > 0 && <b>{gaps.length} partial or waiting</b>}
        {states.length > 0 && (
          <span>
            {states.filter((row) => row.records > 0).length} of {states.length} regions with records
          </span>
        )}
      </summary>
      <p>
        Source records can overlap. Each company counts once in Discovery.{" "}
        {bytes > 0 && `${(bytes / 1048576).toFixed(1)} MiB downloaded.`}
      </p>
      <label className="discovery-toggle">
        <input type="checkbox" checked={gapsOnly} onChange={(e) => setGapsOnly(e.target.checked)} />{" "}
        Show gaps and retries only
      </label>
      <div className="coverage-scroll">
        <table>
          <thead>
            <tr>
              <th>Source</th>
              <th>Area</th>
              <th>Progress</th>
              <th>Records</th>
              <th>Details</th>
            </tr>
          </thead>
          <tbody>
            {filtered.map((row) => (
              <tr key={[row.source, row.area, row.status, row.detail].join("/")}>
                <th scope="row">{row.source}</th>
                <td>{row.area}</td>
                <td data-gap={isGap(row)}>{row.status}</td>
                <td>{numberLabel(row.records)}</td>
                <td>{row.detail}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {!filtered.length && <p>No gaps or retries reported.</p>}
      </div>
    </details>
  );
}

import type { SearchBrief, SearchRunAccount } from "../types";

export const lists = ["Shortlist", "Checking", "Watchlist", "Excluded"] as const;
export type List = (typeof lists)[number];
export type PlanMode = "rescore" | "expand" | "repeat";
export type Focus =
  | "all"
  | "qualified"
  | "gaps"
  | "policies"
  | "saved"
  | "website"
  | "retry"
  | `signal:${string}`;
export type Order = "rank" | "name" | "evidence";

export function listFor(item: SearchRunAccount): List {
  if (item.account.trashedAt || item.account.status === "suppressed") return "Excluded";
  if (["discovered", "screening", "researching"].includes(item.state)) return "Checking";
  if (item.resultTier === "strong") return "Shortlist";
  return item.resultTier === "near_match" ? "Watchlist" : "Excluded";
}

// An estimate using the last completed assessment, never an outreach permission.
// Keep these conditions aligned with assessment_is_promotable and finalize_search_ranking.
function eligible(item: SearchRunAccount) {
  return (
    item.state === "qualified" &&
    listFor(item) !== "Excluded" &&
    item.score != null &&
    ["medium", "high"].includes(item.evidenceConfidence) &&
    Boolean(item.assessment?.reasons.length) &&
    item.assessment?.hardGates.every((gate) => gate.status === "pass")
  );
}

export function outsideShortlist(item: SearchRunAccount) {
  return listFor(item) === "Watchlist" && eligible(item);
}

export function shortlistPreview(
  items: SearchRunAccount[],
  brief: Pick<SearchBrief, "qualityBand" | "qualificationThreshold" | "resultLimit">
) {
  const scores = items.flatMap((item) =>
    eligible(item) && item.score != null ? [item.score] : []
  );
  const best = Math.max(0, ...scores);
  const cutoff = Math.max(brief.qualificationThreshold, best - brief.qualityBand);
  const count = Math.min(brief.resultLimit, scores.filter((score) => score >= cutoff).length);
  return { best, cutoff, count };
}

export function widerPlan(brief: SearchBrief, items: SearchRunAccount[]) {
  const wider = { ...brief, qualityBand: 20 };
  const { count } = shortlistPreview(items, { ...wider, resultLimit: 50 });
  return {
    ...wider,
    resultLimit: Math.max(brief.resultLimit, count <= 10 ? 10 : count <= 25 ? 25 : 50)
  };
}

export function canExpand(items: SearchRunAccount[]) {
  const strong = items.filter((item) => listFor(item) === "Shortlist");
  const best = Math.max(0, ...strong.map((item) => item.score ?? 0));
  return (
    !!best &&
    strong.length < 50 &&
    items.some((item) => outsideShortlist(item) && item.score != null && item.score >= best - 20)
  );
}

function signalCount(item: SearchRunAccount) {
  return item.matchedFeatures.filter(
    (feature) => feature.component === "signal" && feature.evidenceIds.length
  ).length;
}

export function hasPolicyLead(item: SearchRunAccount) {
  return (
    listFor(item) === "Watchlist" &&
    item.matchedFeatures.some(
      (f) =>
        ["tv_queries", "tv_format", "tv_related_policy"].includes(f.ruleId) &&
        f.evidenceIds.length > 0
    )
  );
}

export function matchFocus(item: SearchRunAccount, focus: Focus) {
  switch (focus) {
    case "all":
      return true;
    case "qualified":
      return outsideShortlist(item);
    case "gaps":
      return listFor(item) === "Watchlist" && !outsideShortlist(item);
    case "policies":
      return hasPolicyLead(item);
    case "saved":
      return Boolean(item.account.savedAt || item.account.favoritedAt);
    case "website":
      return !!item.account.websiteUrl;
    case "retry":
      return item.state === "failed";
    default:
      return item.matchedFeatures.some(
        (f) => f.evidenceIds.length && f.component === "signal" && `signal:${f.ruleId}` === focus
      );
  }
}

export function resultsFor(items: SearchRunAccount[], filter: string, focus: Focus, order: Order) {
  const words = filter.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const results = items.filter((item) => {
    if (!matchFocus(item, focus)) return false;
    if (!words.length) return true;
    const { account } = item;
    const haystack = [
      account.name,
      account.domain,
      account.location,
      account.industry,
      item.discoverySource,
      ...item.matchedFeatures
        .filter((f) => f.component === "signal" && f.ruleId !== "tv_route" && f.evidenceIds.length)
        .map((f) => f.label)
    ]
      .join(" ")
      .toLowerCase();
    return words.every((word) => haystack.includes(word));
  });
  return results.sort((a, b) => {
    if (order === "name") return a.account.name.localeCompare(b.account.name);
    if (order === "evidence") {
      const diff = signalCount(b) - signalCount(a);
      if (diff) return diff;
    }
    if (listFor(a) !== listFor(b)) return lists.indexOf(listFor(a)) - lists.indexOf(listFor(b));
    if (listFor(a) === "Watchlist") {
      const diff =
        Number(outsideShortlist(b)) - Number(outsideShortlist(a)) ||
        Number(hasPolicyLead(b)) - Number(hasPolicyLead(a));
      if (diff) return diff;
    }
    return (a.rank ?? Infinity) - (b.rank ?? Infinity) || (b.score ?? -1) - (a.score ?? -1);
  });
}

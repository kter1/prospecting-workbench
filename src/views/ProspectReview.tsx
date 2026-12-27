import { useEffect, useState } from "react";
import { isDesktopRuntime } from "../api";
import { formatDate } from "../lib/format";
import type { ProspectPackage, SalesPlay } from "../types";
import { type Detail, type Notes, workspace } from "../workspace";
import "./prospect-review.css";

export function useProspectReview(selected?: ProspectPackage, runId?: string, play?: SalesPlay) {
  const [revision, setRevision] = useState(0);
  const [loaded, setLoaded] = useState<{
    accountId: string;
    key: string;
    detail?: Detail;
    error?: string;
  }>();
  const accountId = selected?.account.id;
  // Ignore identity-only polling changes so in-progress notes and drafts survive.
  const key = JSON.stringify([
    revision,
    accountId,
    runId,
    selected?.discoveryContext,
    selected?.account.researchedAt,
    selected?.account.trashedAt,
    selected?.suppressed,
    selected?.latestOutcome,
    selected?.draft?.id,
    selected?.contacts,
    selected?.evidence.map((e) => [
      e.id,
      e.contentHash,
      e.qualityFlags,
      e.freshness,
      e.retrievedAt
    ]),
    play
  ]);
  useEffect(() => {
    if (!accountId || !isDesktopRuntime) return;
    let current = true;
    workspace.detail(accountId, runId).then(
      (detail) => {
        if (!current) return;
        // A validation token must describe the same evidence and contact route
        // the user actually reviews, including after a background recheck.
        if (
          !detail.package ||
          detail.package.account.id !== accountId ||
          (detail.package.discoveryContext?.searchRunId ?? undefined) !== runId
        ) {
          setLoaded({
            accountId,
            key,
            error:
              "The company or search changed. Reopen this prospect to review its current evidence."
          });
          return;
        }
        setLoaded({ accountId, key, detail });
      },
      (reason) => {
        if (current) setLoaded({ accountId, key, error: String(reason) });
      }
    );
    return () => {
      current = false;
    };
  }, [accountId, runId, key]);
  return {
    review: loaded && loaded.accountId === accountId ? loaded.detail : undefined,
    detail: loaded?.key === key ? loaded.detail : undefined,
    error: loaded?.key === key ? loaded.error : undefined,
    reload: () => setRevision((value) => value + 1)
  };
}

export function ProspectReview({
  accountId,
  detail,
  reload,
  onRefresh,
  onError,
  blocked,
  loading
}: {
  accountId: string;
  detail: Detail;
  reload: () => void;
  onRefresh?: () => Promise<void>;
  onError: (message: string) => void;
  blocked: boolean;
  loading: boolean;
}) {
  const [draft, setDraft] = useState<Notes>(detail.notes);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string>();
  const changed = JSON.stringify(draft) !== JSON.stringify(detail.notes);
  const save = async () => {
    if (!isDesktopRuntime || saving || loading) return;
    setSaving(true);
    setError(undefined);
    try {
      const runId = detail.package?.discoveryContext?.searchRunId;
      await workspace.notes(accountId, {
        note: draft.note,
        paused: draft.paused,
        decision: draft.decision,
        ...(runId ? { runId } : {}),
        reason: draft.decision === "pass" ? draft.reason.trim() : "",
        followUp: draft.decision === "pass" || !detail.contacted ? null : draft.followUp || null
      });
      reload();
      if (onRefresh) await onRefresh().catch((reason) => onError(String(reason)));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setSaving(false);
    }
  };
  return (
    <section className="panel review-panel" aria-label="Prospect review">
      <div className="section-heading">
        <h3>My decision</h3>
        {detail.priorContact && (
          <strong className="review-warning">Previous contact in another project</strong>
        )}
      </div>
      {detail.blockedElsewhere && (
        <p className="review-warning">
          Do not contact applies in another project. Outreach is blocked here too.
        </p>
      )}
      <fieldset disabled={saving || loading}>
        <div className="review-buttons">
          {(
            [
              ["", "Undecided"],
              ["worth", "Worth pursuing"],
              ["pass", "Pass"]
            ] as const
          ).map(([value, label]) => (
            <button
              key={value}
              type="button"
              aria-pressed={draft.decision === value}
              onClick={() => setDraft({ ...draft, decision: value })}
            >
              {label}
            </button>
          ))}
        </div>
        {draft.decision === "pass" && (
          <label>
            Reason for passing
            <input
              value={draft.reason}
              maxLength={256}
              placeholder="Outside target market"
              onChange={(event) => setDraft({ ...draft, reason: event.target.value })}
            />
            <small>
              Saving a pass stops outreach, removes the follow-up and pauses checks. Repeated
              reasons appear when you review a search.
            </small>
          </label>
        )}
        <label>
          Private notes
          <textarea
            value={draft.note}
            maxLength={12000}
            rows={3}
            onChange={(event) => setDraft({ ...draft, note: event.target.value })}
            placeholder="What should I confirm before deciding?"
          />
        </label>
        {draft.decision !== "pass" && (
          <div className="review-field-row">
            {detail.contacted && !blocked ? (
              <label>
                Follow-up date
                <input
                  type="date"
                  value={draft.followUp ?? ""}
                  onChange={(event) => setDraft({ ...draft, followUp: event.target.value || null })}
                />
              </label>
            ) : (
              !blocked && <small>Log contact to schedule a follow-up.</small>
            )}
            <label className="review-toggle">
              <input
                type="checkbox"
                checked={draft.paused}
                onChange={(event) => setDraft({ ...draft, paused: event.target.checked })}
              />
              Pause automatic rechecks
            </label>
            {!draft.paused && !blocked && detail.nextCheckAt && (
              <small>Next recheck · {new Date(detail.nextCheckAt).toLocaleString()}</small>
            )}
          </div>
        )}
        <div className="review-field-row">
          <button
            type="button"
            className="button primary"
            disabled={!changed}
            onClick={() => void save()}
          >
            {saving ? "Saving…" : "Save review"}
          </button>
          {changed && <small>Unsaved changes</small>}
          {error && <span role="alert">{error}</span>}
        </div>
      </fieldset>
      {detail.history.length > 0 && (
        <details>
          <summary>Contact history · {detail.history.length}</summary>
          <ol>
            {detail.history.map(([outcome, at]) => (
              <li key={at + outcome}>
                {formatDate(at)} · {outcome.replaceAll("_", " ")}
              </li>
            ))}
          </ol>
        </details>
      )}
    </section>
  );
}

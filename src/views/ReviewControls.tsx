import { useState } from "react";
import type { SearchRunAccount } from "../types";
import { type ReviewAction, type ReviewPreview, workspace } from "../workspace";

export type OnReview = (items: SearchRunAccount[]) => Promise<void>;

export function ReviewControls({
  runId,
  items,
  onReview
}: {
  runId: string;
  items: SearchRunAccount[];
  onReview: OnReview;
}) {
  const [preview, setPreview] = useState<{
    action: ReviewAction;
    data: ReviewPreview;
    ids: string[];
  }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const multiple = items.length > 1;
  const prior = items[0]?.verification;
  const group = prior?.locations ?? [];
  async function review(action: ReviewAction, apply = false) {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    const ids =
      !multiple && action === "separate"
        ? group.map((place) => place.id)
        : items.map((item) => item.account.id);
    try {
      if (apply && preview) {
        const { changed } = await workspace.applyReview(
          runId,
          preview.ids,
          action,
          preview.data.token
        );
        setPreview(undefined);
        await onReview(changed);
      } else {
        setPreview({ action, ids, data: await workspace.previewReview(runId, ids, action) });
      }
    } catch (e) {
      setError(String(e));
      setPreview(undefined);
    } finally {
      setBusy(false);
    }
  }
  const option = (action: ReviewAction, text: string) => (
    <button type="button" disabled={busy} onClick={() => void review(action)}>
      {text}
    </button>
  );
  return (
    <section className="review-controls" aria-label="Correct this search">
      {preview ? (
        <div className="review-preview">
          <strong>
            Review change · {preview.data.locations.length}{" "}
            {preview.data.locations.length === 1 ? "location" : "locations"}
          </strong>
          <p>{preview.data.effect}</p>
          <ul>
            {preview.data.locations.map((place) => (
              <li key={place.id}>
                {place.name} · {place.location || "Location unknown"}
              </li>
            ))}
          </ul>
          {preview.action !== "undo" && (
            <p>
              Outreach pauses for these locations in this search. Find them under Excluded to undo.
              All sources stay intact.
            </p>
          )}
          <div className="discovery-actions">
            <button
              type="button"
              className="button primary"
              disabled={busy}
              onClick={() => void review(preview.action, true)}
            >
              {preview.action === "undo" ? "Confirm undo" : "Apply correction"}
            </button>
            <button type="button" disabled={busy} onClick={() => setPreview(undefined)}>
              Cancel
            </button>
          </div>
        </div>
      ) : (
        <div className="discovery-actions">
          {multiple ? (
            <>
              {option("same", "Same business")}
              {option("separate", "Separate operators")}
            </>
          ) : prior?.correction ? (
            option("undo", "Undo correction")
          ) : (
            <>
              {option("wrong_office", "Wrong office")}
              {option("wrong_fit", "Wrong fit")}
              {group.length > 1 && option("separate", "Separate operators")}
            </>
          )}
        </div>
      )}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}

import { useState } from "react";
import type { DraftReadiness, SalesPlay } from "../types";

export function DraftSetupDialog({
  readiness,
  busy,
  onCancel,
  onSubmit
}: {
  readiness: DraftReadiness;
  busy: boolean;
  onCancel: () => void;
  onSubmit: (play: SalesPlay, overrideReview: boolean) => void;
}) {
  const [play, setPlay] = useState(readiness.suggestedPlay);
  const [overrideReview, setOverrideReview] = useState(false);
  const update = <K extends keyof SalesPlay>(key: K, value: SalesPlay[K]) =>
    setPlay((current) => ({ ...current, [key]: value }));
  return (
    <div className="modal-backdrop" role="presentation">
      <form
        className="modal panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="draft-setup-title"
        onSubmit={(event) => {
          event.preventDefault();
          onSubmit(play, overrideReview);
        }}
      >
        <div className="section-heading">
          <div>
            <span className="step">Local draft setup</span>
            <h2 id="draft-setup-title">Complete once, then generate</h2>
          </div>
          <button type="button" className="icon-button" aria-label="Close" onClick={onCancel}>
            ×
          </button>
        </div>
        <p className="muted">
          These fields are stored only on this computer. Saving them approves the active sales play
          and resumes the Ollama request automatically.
        </p>
        <div className="form-grid">
          <label className="span-2">
            {readiness.tvQuery ? "Series premise for the written query" : "Offer"}
            {readiness.tvQuery && (
              <span className="muted">
                Write a brief logline in your own words. It will appear in the message body. Check
                the producer’s instructions and leave out files and links.
              </span>
            )}
            <textarea
              required
              value={play.offer}
              onChange={(event) => update("offer", event.target.value)}
            />
          </label>
          <label>
            Sender name
            <input
              required
              value={play.senderName}
              onChange={(event) => update("senderName", event.target.value)}
            />
          </label>
          <label>
            Sender company
            <input
              required
              value={play.senderCompany}
              onChange={(event) => update("senderCompany", event.target.value)}
            />
          </label>
          <label className="span-2">
            Postal address
            <textarea
              required
              value={play.postalAddress}
              onChange={(event) => update("postalAddress", event.target.value)}
            />
          </label>
          <label className="span-2">
            Opt-out wording
            <textarea
              required
              value={play.optOutText}
              onChange={(event) => update("optOutText", event.target.value)}
            />
          </label>
        </div>
        {readiness.requiresReviewOverride && (
          <label className="override-check">
            <input
              type="checkbox"
              checked={overrideReview}
              onChange={(event) => setOverrideReview(event.target.checked)}
              required
            />
            <span>
              I reviewed the evidence and want a draft even though this prospect is not currently a
              Strong Match.
            </span>
          </label>
        )}
        <div className="receipt-actions">
          <button type="button" className="button ghost" onClick={onCancel}>
            Cancel
          </button>
          <button
            type="submit"
            className="button primary"
            disabled={busy || (readiness.requiresReviewOverride && !overrideReview)}
          >
            {busy ? "Saving…" : "Save & Generate"}
          </button>
        </div>
      </form>
    </div>
  );
}

import { useEffect } from "react";

/**
 * A confirmation the app draws itself.
 *
 * `window.confirm` does nothing in a Tauri webview. WKWebView has no JS dialog
 * panel and the dialog plugin is not installed, so every destructive action
 * guarded by it silently did nothing when clicked.
 */
export type ConfirmRequest = {
  title: string;
  body: string;
  confirmLabel: string;
  onConfirm: () => void;
};

export function ConfirmDialog({
  request,
  onDismiss
}: {
  request: ConfirmRequest;
  onDismiss: () => void;
}) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onDismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onDismiss]);
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: clicking the backdrop dismisses; the keyboard route is Escape, handled above
    <div className="modal-backdrop" role="presentation" onClick={onDismiss}>
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: not an action, only stops propagation */}
      <div
        className="modal panel confirm-modal"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="confirm-title"
        onClick={(event) => event.stopPropagation()}
      >
        <h2 id="confirm-title">{request.title}</h2>
        <p>{request.body}</p>
        <div className="receipt-actions">
          <button type="button" className="button ghost" onClick={onDismiss}>
            Cancel
          </button>
          <button
            type="button"
            className="button primary danger-solid"
            // biome-ignore lint/a11y/noAutofocus: a modal confirmation must take focus when it opens
            autoFocus
            onClick={() => {
              onDismiss();
              request.onConfirm();
            }}
          >
            {request.confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

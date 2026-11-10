import { openUrl } from "@tauri-apps/plugin-opener";

/**
 * Open a public URL in the user's browser, surfacing any refusal.
 *
 * Every call site used to be `void openUrl(...)`, which discards the promise.
 * When the opener capability rejected a URL the click did nothing at all and
 * reported nothing, which is indistinguishable from a dead button.
 */
export function openExternal(url: string, onError: (message: string) => void) {
  void openUrl(url).catch((reason) => {
    onError(`Could not open ${url}. ${String(reason)}`);
  });
}

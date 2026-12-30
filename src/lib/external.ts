import { invoke } from "@tauri-apps/api/core";

/** The desktop command accepts only validated public web links. */
export function openExternal(url: string, onError: (message: string) => void) {
  void invoke("open_public_url", { url }).catch(() => {
    onError("Could not open this link. Check that it is a public web address.");
  });
}

const storageKey = "tracksmith.session";
let launchToken: string | null = null;

export function bootstrapSession() {
  const params = new URLSearchParams(window.location.hash.slice(1));
  launchToken = params.get("token");
  if (launchToken)
    history.replaceState(null, "", window.location.pathname);
}

export function getSessionToken() {
  return launchToken || localStorage.getItem(storageKey);
}

export function finishLaunch(token: string, authenticated: boolean) {
  if (launchToken !== token) return;
  if (authenticated) localStorage.setItem(storageKey, token);
  launchToken = null;
}

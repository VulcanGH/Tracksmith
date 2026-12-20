let checking = false;

async function reconnect() {
  if (checking) return;
  checking = true;
  try {
    const response = await fetch("/", {
      cache: "no-store",
      signal: AbortSignal.timeout(3000),
    });
    if (response.ok) window.location.reload();
  } catch {
    // The local service may still be starting.
  } finally {
    checking = false;
  }
}

document.getElementById("retry").addEventListener("click", reconnect);
window.setInterval(reconnect, 3000);
void reconnect();

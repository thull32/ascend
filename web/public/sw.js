// Ascend's service worker. It exists only to show the daily reminder as a
// notification (Web Push) and to open the app when one is clicked. It has no
// fetch handler and caches nothing, so it can never serve a stale app.
// Registered from the profile page when a learner turns notifications on.

self.addEventListener("install", () => {
  // Nothing to prepare: take over from an older version at once.
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener("push", (event) => {
  let message = {};
  try {
    message = event.data ? event.data.json() : {};
  } catch {
    message = {};
  }
  const title = typeof message.title === "string" && message.title ? message.title : "Ascend";
  event.waitUntil(
    self.registration.showNotification(title, {
      body: typeof message.body === "string" ? message.body : "",
      tag: typeof message.tag === "string" && message.tag ? message.tag : "ascend",
      // A raster image: not every platform draws an SVG notification icon.
      icon: "/podcast-artwork.png",
      data: { url: typeof message.url === "string" ? message.url : "/dashboard" },
    }),
  );
});

/** Only this site's own pages are opened. */
function target(url) {
  try {
    const u = new URL(url, self.location.origin);
    return u.origin === self.location.origin ? u.href : new URL("/dashboard", self.location.origin).href;
  } catch {
    return new URL("/dashboard", self.location.origin).href;
  }
}

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const url = target(event.notification.data && event.notification.data.url);
  event.waitUntil(
    (async () => {
      const open = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      // An Ascend tab already open: bring it forward and go to the page.
      for (const client of open) {
        if (new URL(client.url).origin === self.location.origin && "focus" in client) {
          await client.focus();
          if ("navigate" in client) await client.navigate(url).catch(() => undefined);
          return;
        }
      }
      await self.clients.openWindow(url);
    })(),
  );
});

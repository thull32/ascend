// Push notifications on this device: the daily reminder's second channel
// (crates/core/src/services/push.rs). The service worker (/sw.js) is
// registered only when the learner turns notifications on; reading the
// state never registers it.
import { api } from "./api";

export type DeviceState =
  | { kind: "checking" }
  /** No Push API here. `homeScreen`: iPhone or iPad in a browser tab, where
   *  push works only for a site added to the Home Screen. */
  | { kind: "unsupported"; homeScreen: boolean }
  /** The server has no VAPID keys (`features.push` is false). */
  | { kind: "unavailable" }
  | { kind: "blocked" }
  | { kind: "off" }
  | { kind: "on"; endpoint: string };

export function pushSupported(): boolean {
  return "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
}

/** iPhone or iPad, including iPadOS reporting itself as a Mac. */
export function isIos(): boolean {
  return /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);
}

function installed(): boolean {
  return window.matchMedia?.("(display-mode: standalone)").matches || (navigator as { standalone?: boolean }).standalone === true;
}

/** Why notifications cannot work in this browser, if they cannot. */
export function unsupported(): DeviceState | null {
  if (pushSupported()) return null;
  return { kind: "unsupported", homeScreen: isIos() && !installed() };
}

async function registration(): Promise<ServiceWorkerRegistration | undefined> {
  return navigator.serviceWorker.getRegistration("/");
}

/** This device's state, without registering anything. "On" means the
 *  browser has a subscription and the server holds it for this account. */
export async function deviceState(): Promise<DeviceState> {
  const missing = unsupported();
  if (missing) return missing;
  if (Notification.permission === "denied") return { kind: "blocked" };
  const sub = await (await registration())?.pushManager.getSubscription();
  if (!sub || Notification.permission !== "granted") return { kind: "off" };
  const { endpoints } = await api.get<{ endpoints: string[] }>("/push/subscriptions");
  return endpoints.includes(sub.endpoint) ? { kind: "on", endpoint: sub.endpoint } : { kind: "off" };
}

/** A failure to show the learner as it is. */
export class PushSetupError extends Error {}

function keyBytes(base64url: string): Uint8Array<ArrayBuffer> {
  const b64 = base64url.replace(/-/g, "+").replace(/_/g, "/").padEnd(Math.ceil(base64url.length / 4) * 4, "=");
  const raw = atob(b64);
  const out = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i++) out[i] = raw.charCodeAt(i);
  return out;
}

function sameKey(a: ArrayBuffer | null, b: Uint8Array): boolean {
  if (!a || a.byteLength !== b.length) return false;
  const view = new Uint8Array(a);
  return view.every((x, i) => x === b[i]);
}

/** Asks for permission, registers the service worker, subscribes with the
 *  browser's push service and saves the subscription. */
export async function turnOn(): Promise<DeviceState> {
  const permission = await Notification.requestPermission();
  if (permission === "denied") return { kind: "blocked" };
  if (permission !== "granted") throw new PushSetupError("Notifications stay off: the browser's permission request was dismissed.");
  const { public_key } = await api.get<{ public_key: string }>("/push/key");
  await navigator.serviceWorker.register("/sw.js", { scope: "/", updateViaCache: "none" });
  const reg = await navigator.serviceWorker.ready;
  const key = keyBytes(public_key);
  let sub = await reg.pushManager.getSubscription();
  // Subscribed under an earlier server key: start again with this one.
  if (sub && !sameKey(sub.options.applicationServerKey, key)) {
    await sub.unsubscribe();
    sub = null;
  }
  if (!sub) {
    try {
      sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
    } catch (e) {
      // Nothing is left half on: without a subscription the worker has no use.
      await reg.unregister().catch(() => undefined);
      const detail = e instanceof Error && e.message ? ` (${e.message})` : "";
      throw new PushSetupError(
        `This browser could not register with its push service, so notifications are still off. Try again later, or use another browser.${detail}`,
      );
    }
  }
  await api.post("/push/subscriptions", sub.toJSON());
  return { kind: "on", endpoint: sub.endpoint };
}

/** Unsubscribes this device, tells the server, and removes the worker. */
export async function turnOff(): Promise<DeviceState> {
  const reg = await registration();
  const sub = await reg?.pushManager.getSubscription();
  if (sub) {
    await api.delete("/push/subscriptions", { endpoint: sub.endpoint });
    await sub.unsubscribe().catch(() => undefined);
  }
  await reg?.unregister().catch(() => undefined);
  return { kind: "off" };
}

export function sendTest(): Promise<{ devices: number; delivered: number }> {
  return api.post<{ devices: number; delivered: number }>("/push/test");
}

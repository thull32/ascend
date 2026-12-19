// The profile's control for push notifications on this device: the daily
// reminder as a notification (lib/push.ts). Each state says what the learner
// can do next; nothing is registered until they turn notifications on.
import { useEffect, useState, type ReactNode } from "react";
import { useFeatures } from "../lib/queries";
import { deviceState, sendTest, turnOff, turnOn, unsupported, type DeviceState } from "../lib/push";
import { Button } from "./ui";

export function DeviceNotifications({ hour }: { hour: number | null }) {
  const features = useFeatures();
  const pushOn = features.data?.push;
  const [state, setState] = useState<DeviceState>({ kind: "checking" });
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; warn: boolean } | null>(null);

  useEffect(() => {
    let live = true;
    const missing = unsupported();
    if (missing) setState(missing);
    else if (pushOn === false) setState({ kind: "unavailable" });
    else if (pushOn)
      deviceState()
        .then((s) => live && setState(s))
        .catch(() => live && setState({ kind: "off" }));
    return () => {
      live = false;
    };
  }, [pushOn]);

  const act = async (action: () => Promise<DeviceState | string>) => {
    setBusy(true);
    setNote(null);
    try {
      const result = await action();
      if (typeof result === "string") setNote({ text: result, warn: false });
      else setState(result);
    } catch (e) {
      setNote({ text: e instanceof Error ? e.message : "Something went wrong. Try again.", warn: true });
    } finally {
      setBusy(false);
    }
  };

  let body: ReactNode;
  switch (state.kind) {
    case "checking":
      body = <p className="text-xs text-muted">Checking this browser…</p>;
      break;
    case "unsupported":
      body = state.homeScreen ? (
        <p className="text-xs text-muted">
          On iPhone and iPad, notifications work only once Ascend is on your Home Screen. In Safari, tap Share, then Add to Home
          Screen, open Ascend from there and come back to this page.
        </p>
      ) : (
        <p className="text-xs text-muted">This browser does not support notifications from websites.</p>
      );
      break;
    case "unavailable":
      body = <p className="text-xs text-muted">Notifications are not set up on this site.</p>;
      break;
    case "blocked":
      body = (
        <p className="text-xs text-warn">
          Notifications are blocked for this site. To allow them, open the site settings in your browser (usually the icon at
          the left of the address bar), set Notifications to Allow, then reload this page.
        </p>
      );
      break;
    case "off":
      body = (
        <Button type="button" variant="secondary" disabled={busy} onClick={() => act(turnOn)}>
          {busy ? "Turning on…" : "Turn on notifications on this device"}
        </Button>
      );
      break;
    case "on":
      body = (
        <>
          <p className="text-xs text-muted">Notifications are on for this device.</p>
          <div className="mt-2 flex flex-wrap gap-2">
            <Button
              type="button"
              variant="secondary"
              disabled={busy}
              onClick={() =>
                act(async () => {
                  const r = await sendTest();
                  if (r.delivered > 0) return `Sent to ${r.delivered === 1 ? "1 device" : `${r.delivered} devices`}. It should appear within a minute.`;
                  throw new Error("No push service accepted the test. Turn notifications off and on again on this device.");
                })
              }
            >
              Send a test notification
            </Button>
            <Button type="button" variant="ghost" disabled={busy} onClick={() => act(turnOff)}>
              Turn off on this device
            </Button>
          </div>
        </>
      );
      break;
  }

  return (
    <div className="block text-sm" data-testid="device-notifications" data-state={state.kind}>
      <span className="mb-1 block font-medium">Notifications on this device</span>
      <span className="mb-2 block text-xs text-muted">The same reminder, as a notification on this phone or computer.</span>
      {body}
      {hour === null && (state.kind === "on" || state.kind === "off") ? (
        <p className="mt-1 text-xs text-warn">The daily reminder is off. Choose an hour above for reminders to arrive.</p>
      ) : null}
      {note ? <p className={note.warn ? "mt-1 text-xs text-warn" : "mt-1 text-xs text-success"}>{note.text}</p> : null}
    </div>
  );
}

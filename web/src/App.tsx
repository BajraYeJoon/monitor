import {
  ConvexProvider,
  ConvexReactClient,
  useMutation,
  useQuery,
} from "convex/react";
import { anyApi } from "convex/server";
import { FormEvent, useEffect, useMemo, useRef, useState } from "react";

const api = anyApi;
const convexUrl = import.meta.env.VITE_CONVEX_URL as string | undefined;
const client = convexUrl ? new ConvexReactClient(convexUrl) : null;

type DeviceRow = {
  deviceId: string;
  name: string;
  platform: string;
  lastSeen: number;
  online?: boolean;
  paused?: boolean;
  sessionActive: boolean;
  blockedHosts: number;
  totalEvents: number;
};

type SettingsRow = {
  revision: number;
  paused: boolean;
  blockedDomains?: string[];
  collectSeconds: number;
} | null;

type EventRow = {
  _id: string;
  ts: number;
  domain: string;
  title: string;
  url: string;
  browser: string;
  blocked: boolean;
};

type SessionRow = {
  _id: string;
  status: string;
  minutes: number;
  endsAt: number;
  requestedAt: number;
  note: string;
};

type Snapshot = {
  now: number;
  device: DeviceRow | null;
  settings: SettingsRow;
  events: EventRow[];
  sessions: SessionRow[];
  activeSession: SessionRow | null;
  summary: {
    total: number;
    blocked: number;
    domains: { domain: string; count: number; blocked: number }[];
  };
};

export default function App() {
  if (!client) {
    return (
      <main className="wrap">
        <h1>Guardian</h1>
        <div className="card">
          <p className="muted" style={{ margin: 0 }}>
            Set <code>VITE_CONVEX_URL</code> to your Convex deployment URL and
            rebuild. Until then this page has no data source.
          </p>
        </div>
      </main>
    );
  }

  return (
    <ConvexProvider client={client}>
      <Dashboard />
    </ConvexProvider>
  );
}

function Dashboard() {
  const [parentKey, setParentKey] = useState("");
  const [keyReady, setKeyReady] = useState(false);
  const [deviceId, setDeviceId] = useState("");
  const [minutes, setMinutes] = useState(30);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState("");
  const seededFor = useRef("");

  useEffect(() => {
    setParentKey(localStorage.getItem("guardian.parentKey") ?? "");
    setKeyReady(true);
  }, []);

  const devices = useQuery(api.devices.list, {}) as DeviceRow[] | undefined;
  useEffect(() => {
    if (!deviceId && devices && devices.length > 0) {
      setDeviceId(devices[0].deviceId);
    }
  }, [devices, deviceId]);

  const since = useMemo(() => {
    const start = new Date();
    start.setHours(0, 0, 0, 0);
    return start.getTime();
  }, []);

  const snap = useQuery(
    api.dashboard.snapshot,
    parentKey && deviceId ? { parentKey, deviceId, since } : "skip",
  ) as Snapshot | null | undefined;

  const update = useMutation(api.settings.update);
  const requestSession = useMutation(api.sessions.request);
  const endSession = useMutation(api.sessions.end);

  // Seed the editor once per device; a reactive pause update must not wipe typing.
  useEffect(() => {
    if (!snap || snap.device?.deviceId !== deviceId) return;
    if (seededFor.current !== deviceId) {
      seededFor.current = deviceId;
      setDraft((snap.settings?.blockedDomains ?? []).join("\n"));
    }
  }, [snap, deviceId]);

  if (!keyReady) return <main className="wrap" />;

  if (!parentKey) {
    return (
      <main className="wrap">
        <div className="gate">
          <h1>Guardian</h1>
          <p className="muted">
            Enter the parent key you set with{" "}
            <code>npx convex env set PARENT_KEY ...</code>
          </p>
          <KeyGate
            onSubmit={(value) => {
              localStorage.setItem("guardian.parentKey", value);
              setParentKey(value);
            }}
          />
        </div>
      </main>
    );
  }

  if (snap === null) {
    return (
      <main className="wrap">
        <div className="gate">
          <h1>Guardian</h1>
          <div className="error">That parent key was rejected.</div>
          <button
            className="primary"
            style={{ marginTop: 12 }}
            onClick={() => {
              localStorage.removeItem("guardian.parentKey");
              setParentKey("");
            }}
          >
            Try another key
          </button>
        </div>
      </main>
    );
  }

  const paused = snap?.settings?.paused ?? false;
  const lastSeen = snap?.device?.lastSeen;
  const online = Boolean(snap?.device?.online);

  async function act(run: Promise<unknown>) {
    setError("");
    try {
      await run;
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <main className="wrap">
      <div className="row">
        <div>
          <h1>Guardian</h1>
          <div className="muted" style={{ fontSize: 13 }}>
            <span className={`dot ${online ? "on" : "off"}`} />
            {snap ? (
              <>
                {online ? "online" : "offline"}
                {lastSeen ? ` · seen ${ago(lastSeen, snap.now)}` : ""}
              </>
            ) : (
              "connecting…"
            )}
            {paused ? " · collection paused" : ""}
          </div>
        </div>
        {devices && devices.length > 1 ? (
          <select
            value={deviceId}
            onChange={(e) => {
              seededFor.current = "";
              setDeviceId(e.target.value);
            }}
            style={{ width: "auto" }}
          >
            {devices.map((device) => (
              <option key={device.deviceId} value={device.deviceId}>
                {device.name}
              </option>
            ))}
          </select>
        ) : null}
      </div>

      {error ? <div className="error">{error}</div> : null}

      {!snap ? (
        <div className="card">
          <p className="muted" style={{ margin: 0 }}>
            Loading device state…
          </p>
        </div>
      ) : (
        <>
          <div className="stats">
            <div className="stat">
              <b>{snap.summary.total}</b>
              <span>visits today</span>
            </div>
            <div className="stat">
              <b>{snap.summary.blocked}</b>
              <span>blocked hits</span>
            </div>
            <div className="stat">
              <b>{snap.settings?.blockedDomains?.length ?? 0}</b>
              <span>domains blocked</span>
            </div>
          </div>

          {snap.summary.domains.length > 0 ? (
            <div className="chips">
              {snap.summary.domains.map((entry) => (
                <span className="chip" key={entry.domain}>
                  {entry.domain} · {entry.count}
                </span>
              ))}
            </div>
          ) : null}

          <div className="card">
            <div className="row">
              <div>
                <h2 style={{ margin: 0 }}>Session</h2>
                <div className="muted" style={{ fontSize: 13 }}>
                  {snap.activeSession
                    ? `${Math.max(
                        0,
                        Math.ceil((snap.activeSession.endsAt - snap.now) / 60000),
                      )} min left — child accepted`
                    : "No active window"}
                </div>
              </div>
              {snap.activeSession ? (
                <button
                  className="warn"
                  onClick={() =>
                    act(
                      endSession({
                        parentKey,
                        sessionId: snap.activeSession!._id,
                      }),
                    )
                  }
                >
                  End
                </button>
              ) : null}
            </div>

            <div className="stack">
              <div className="row">
                <select
                  value={minutes}
                  onChange={(e) => setMinutes(Number(e.target.value))}
                  style={{ width: 130 }}
                >
                  {[10, 15, 30, 45, 60, 120].map((value) => (
                    <option key={value} value={value}>
                      {value} minutes
                    </option>
                  ))}
                </select>
                <button
                  className="primary"
                  onClick={() =>
                    act(requestSession({ parentKey, deviceId, minutes }))
                  }
                >
                  Ask to monitor
                </button>
              </div>
              <p className="muted" style={{ margin: 0, fontSize: 12 }}>
                Starts collecting every 10 s only after the child accepts on the
                device.
              </p>
            </div>
          </div>

          <div className="card">
            <div className="row">
              <div>
                <h2 style={{ margin: 0 }}>Collection</h2>
                <div className="muted" style={{ fontSize: 13 }}>
                  {paused
                    ? "Paused from this page"
                    : `Scanning every ${snap.settings?.collectSeconds ?? 60}s`}
                </div>
              </div>
              <button
                onClick={() =>
                  act(
                    update({
                      parentKey,
                      deviceId,
                      paused: !paused,
                    }),
                  )
                }
              >
                {paused ? "Resume" : "Pause"}
              </button>
            </div>
          </div>

          <div className="card">
            <h2>Blocked domains</h2>
            <textarea
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder={"roblox.com\npornhub.com"}
              spellCheck={false}
            />
            <div className="row" style={{ marginTop: 10 }}>
              <span className="muted" style={{ fontSize: 12 }}>
                One domain per line. Applied to the hosts file on the next poll.
              </span>
              <button
                className="primary"
                onClick={() =>
                  act(
                    update({
                      parentKey,
                      deviceId,
                      blockedDomains: draft
                        .split(/[\n,]/)
                        .map((value) => value.trim())
                        .filter(Boolean),
                    }),
                  )
                }
              >
                Save
              </button>
            </div>
          </div>

          <div className="card">
            <h2>Today</h2>
            {snap.events.length === 0 ? (
              <p className="muted" style={{ margin: 0 }}>
                Nothing recorded yet today.
              </p>
            ) : (
              <ul className="events">
                {snap.events.map((event) => (
                  <li key={event._id}>
                    <div className="event-top">
                      <span className="domain">
                        {event.domain}
                        {event.blocked ? (
                          <span className="badge">blocked</span>
                        ) : null}
                      </span>
                      <span className="time">{clock(event.ts)}</span>
                    </div>
                    {event.title ? (
                      <div className="title">{event.title}</div>
                    ) : null}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}
    </main>
  );
}

function KeyGate({ onSubmit }: { onSubmit: (value: string) => void }) {
  const [value, setValue] = useState("");

  function submit(event: FormEvent) {
    event.preventDefault();
    if (value.trim()) onSubmit(value.trim());
  }

  return (
    <form onSubmit={submit} className="stack">
      <input
        type="password"
        value={value}
        onChange={(e) => setValue(e.target.value)}
        placeholder="Parent key"
        autoFocus
      />
      <button className="primary" type="submit">
        Open dashboard
      </button>
    </form>
  );
}

function clock(ts: number): string {
  return new Date(ts).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function ago(ts: number, now: number): string {
  const seconds = Math.max(0, Math.round((now - ts) / 1000));
  if (seconds < 60) return `${seconds}s ago`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.round(hours / 24)}d ago`;
}

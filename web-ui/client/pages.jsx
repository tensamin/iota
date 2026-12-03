import React, { useState } from "react";
import { Button } from "@nonanium/ui/button";
import { Label } from "@nonanium/ui/label";
import { Switch } from "@nonanium/ui/switch";
import {
  ArrowDownToLine,
  Database,
  Globe,
  LogOut,
  Network,
  PanelTop,
  Server,
} from "lucide-react";
import { displayName, useResource } from "./api.js";
import {
  CopyButton,
  HealthLabel,
  Notice,
  Spinner,
  bytes,
  dateTime,
  isoTime,
  since,
} from "./common.jsx";

const services = {
  storage: ["Local storage", Database],
  admin_ui: ["Web dashboard", PanelTop],
  omikron: ["Omikron relay", Network],
  web: ["Network services", Globe],
  updater: ["Updater", ArrowDownToLine],
};

function headline(status, failing) {
  if (status.startup_phase === "stopping") return "Iota is stopping";
  if (!["ready", "degraded"].includes(status.startup_phase))
    return "Iota is starting";
  if (status.overall_health === "failed")
    return failing === 1 ? "A service has failed" : "Services have failed";
  if (status.overall_health === "degraded")
    return "Iota is running with problems";
  return "Iota is running";
}

function Metric({ label, samples, unit, ceiling }) {
  const [hover, setHover] = useState(null);
  const history = samples.slice(-60).map(([, value]) => value);
  const maximum = ceiling ?? Math.max(1, ...history) * 1.15;
  const width = 240;
  const height = 56;
  const x = (index) => (index / Math.max(1, history.length - 1)) * width;
  const y = (value) =>
    height - 3 - (Math.min(value, maximum) / maximum) * (height - 6);
  const line = history
    .map((value, index) => `${x(index).toFixed(1)},${y(value).toFixed(1)}`)
    .join(" ");
  const format = (value) =>
    value === undefined
      ? "No data"
      : `${value.toFixed(unit === "%" ? 1 : 0)}${unit === "%" ? "%" : ` ${unit}`}`;
  const index =
    hover === null
      ? history.length - 1
      : Math.round(hover * (history.length - 1));
  const shown = history[index];
  const low = Math.min(...history);
  const high = Math.max(...history);

  return (
    <div className="metric">
      <div className="metric-head">
        <h3>{label}</h3>
        <p className="metric-value">
          {format(shown)}
          {hover !== null && <span> at cursor</span>}
        </p>
      </div>
      {history.length > 1 ? (
        <>
          <svg
            className="spark"
            viewBox={`0 0 ${width} ${height}`}
            preserveAspectRatio="none"
            role="img"
            aria-label={`${label} over the last ${history.length} samples, between ${format(low)} and ${format(high)}`}
            onPointerMove={(event) => {
              const box = event.currentTarget.getBoundingClientRect();
              const ratio = (event.clientX - box.left) / box.width;
              setHover(Math.min(1, Math.max(0, ratio)));
            }}
            onPointerLeave={() => setHover(null)}
          >
            <polygon
              className="spark-area"
              points={`0,${height} ${line} ${width},${height}`}
            />
            <polyline
              className="spark-line"
              points={line}
              vectorEffect="non-scaling-stroke"
            />
            {hover !== null && (
              <line
                className="spark-cursor"
                x1={x(index)}
                x2={x(index)}
                y1="0"
                y2={height}
                vectorEffect="non-scaling-stroke"
              />
            )}
          </svg>
          <p className="metric-range">
            Low {format(low)}, high {format(high)}
          </p>
        </>
      ) : (
        <p className="metric-range">Waiting for samples</p>
      )}
    </div>
  );
}

function Ago({ at, none = "Never" }) {
  if (!Number.isFinite(at)) return none;
  return (
    <time dateTime={isoTime(at)} title={dateTime.format(at)}>
      {since(at)}
    </time>
  );
}

function Fact({ label, children }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}

function Backlog({ state }) {
  if (!state?.count) return "None";
  return (
    <>
      {state.count}, oldest queued{" "}
      <Ago at={state.oldest_at_ms} none="at an unknown time" />
    </>
  );
}

function Certificate({ tls }) {
  if (!tls) return "No active public TLS listener";
  if (!Number.isFinite(tls.expires_at_ms)) return "Unknown";
  const left = tls.expires_at_ms - Date.now();
  const text = `${left > 0 ? "Expires" : "Expired"} ${since(tls.expires_at_ms)}`;
  if (left <= 0) return <HealthLabel status="failed">{text}</HealthLabel>;
  if (left < 14 * 86_400_000)
    return <HealthLabel status="degraded">{text}</HealthLabel>;
  return (
    <time
      dateTime={isoTime(tls.expires_at_ms)}
      title={dateTime.format(tls.expires_at_ms)}
    >
      {text}
    </time>
  );
}

function Step({ state, at }) {
  if (state === "complete") return <Ago at={at} />;
  const text = (
    <>
      {displayName(state)}
      {Number.isFinite(at) && (
        <>
          , last succeeded <Ago at={at} />
        </>
      )}
    </>
  );
  return state === "failed" ? (
    <HealthLabel status="failed">{text}</HealthLabel>
  ) : (
    text
  );
}

const managers = {
  nixos: "Managed by Nix",
  external: "Managed outside Iota",
};

function Operations() {
  const operations = useResource("operations", 10_000);
  const value = operations.value;
  const notice = operations.error && (
    <Notice
      error={operations.error}
      action={
        <Button variant="outline" size="sm" onClick={operations.reload}>
          Retry
        </Button>
      }
    />
  );

  if (!value)
    return (
      notice || (
        <p className="quiet">
          <Spinner /> Loading delivery, disk and maintenance details…
        </p>
      )
    );

  const { delivery, storage, tls, maintenance } = value;
  const updates = maintenance.updates;
  const installer = updates.management === "installer";

  return (
    <>
      {notice}

      <section className="delivery-panel">
        <h2>Delivery</h2>
        {delivery ? (
          <>
            <dl className="facts">
              <Fact label="Ready to send">
                <Backlog state={delivery.ready} />
              </Fact>
              <Fact label="Waiting for client">
                <Backlog state={delivery.waiting_client} />
              </Fact>
              <Fact label="Quarantined">
                {delivery.quarantined?.count ? (
                  <HealthLabel status="degraded">
                    <Backlog state={delivery.quarantined} />
                  </HealthLabel>
                ) : (
                  "None"
                )}
              </Fact>
            </dl>
            {delivery.retry_reasons.length > 0 && (
              <>
                <h3>Common retry reasons</h3>
                <dl className="facts facts--compact">
                  {delivery.retry_reasons.map(({ reason, count }) => (
                    <Fact key={reason} label={displayName(reason)}>
                      {count}
                    </Fact>
                  ))}
                </dl>
              </>
            )}
          </>
        ) : (
          <p className="quiet">The delivery backlog is unavailable.</p>
        )}
      </section>

      <section className="disk-panel">
        <h2>Disk</h2>
        {storage ? (
          <dl className="facts">
            <Fact label="Free space">
              {storage.available_bytes <= storage.reserved_bytes ? (
                <HealthLabel status="degraded">
                  {bytes(storage.available_bytes)}, at or below the upload
                  reserve
                </HealthLabel>
              ) : (
                bytes(storage.available_bytes)
              )}
            </Fact>
            <Fact label="Upload reserve">{bytes(storage.reserved_bytes)}</Fact>
            <Fact label="Database">{bytes(storage.database_bytes)}</Fact>
            <Fact label="Assets">{bytes(storage.asset_bytes)}</Fact>
          </dl>
        ) : (
          <p className="quiet">Disk usage is unavailable.</p>
        )}
      </section>

      <section className="upkeep-panel">
        <h2>Maintenance</h2>
        <dl className="facts facts--strip">
          <Fact label="Listener certificate">
            <Certificate tls={tls} />
          </Fact>
          {tls && tls.restart_required !== false && (
            <Fact label="Renewed certificate">
              {tls.restart_required ? (
                <HealthLabel status="degraded">
                  Restart Iota to load it
                </HealthLabel>
              ) : (
                "Cannot check"
              )}
            </Fact>
          )}
          <Fact label="Startup integrity check">
            <Step
              state={maintenance.integrity_state}
              at={maintenance.integrity_checked_at_ms}
            />
          </Fact>
          <Fact label="Snapshot">
            <Step
              state={maintenance.snapshot_state}
              at={maintenance.snapshot_at_ms}
            />
          </Fact>
          <Fact label="Updates">
            {installer
              ? `Installer, ${displayName(updates.channel)} channel`
              : (managers[updates.management] ??
                displayName(updates.management))}
          </Fact>
          {installer && (
            <Fact label="Active release">
              <span className="mono">
                {updates.active_version ?? "Unknown"}
              </span>
            </Fact>
          )}
          {updates.pending_version && (
            <Fact label="Pending release">
              <span className="mono">{updates.pending_version}</span>
            </Fact>
          )}
          {installer && (
            <Fact label="Last failed activation">
              {!updates.activation_history_available ? (
                "Unavailable"
              ) : updates.last_failed_sequence == null ? (
                "None"
              ) : (
                <HealthLabel status="degraded">
                  Release sequence {updates.last_failed_sequence}
                </HealthLabel>
              )}
            </Fact>
          )}
        </dl>
        <a href="https://docs.tensamin.net/hosting/backups-and-moving-hosts/">
          Backup and recovery guide
        </a>
      </section>
    </>
  );
}

export function Overview({ status }) {
  const components = Object.entries(status.components);
  const failing = components.filter(
    ([, component]) => component.status !== "healthy",
  );
  const detail =
    status.degraded_reason ||
    status.startup_step ||
    (components.length > 0 &&
      (failing.length === 0
        ? `All ${components.length} services are healthy.`
        : `${components.length - failing.length} of ${components.length} services are healthy.`));

  return (
    <div className="overview">
      <header className="overview-lead">
        <h1 tabIndex={-1}>
          {headline(
            status,
            failing.filter(([, component]) => component.status === "failed")
              .length,
          )}
        </h1>
        {detail && <p>{detail}</p>}
      </header>

      <section className="facts-panel" aria-labelledby="instance-title">
        <h2 id="instance-title" className="sr-only">
          Instance
        </h2>
        <dl className="facts facts--strip">
          <div>
            <dt>Version</dt>
            <dd className="mono">{status.version}</dd>
          </div>
          <div>
            <dt>Lifecycle</dt>
            <dd>{displayName(status.lifecycle)}</dd>
          </div>
          <div>
            <dt>Startup phase</dt>
            <dd>{displayName(status.startup_phase)}</dd>
          </div>
          <div>
            <dt>Omega accounts</dt>
            <dd>{status.omega_accounts ? "Configured" : "Not configured"}</dd>
          </div>
          <div>
            <dt>Dashboard address</dt>
            <dd className="mono">{location.host}</dd>
          </div>
        </dl>
      </section>

      <section className="trace-panel" aria-labelledby="services-title">
        <h2 id="services-title">Services</h2>
        {components.length > 0 ? (
          <ol className="trace">
            {components.map(([id, component]) => {
              const [name, Icon] = services[id] ?? [displayName(id), Server];
              return (
                <li key={id} data-tone={component.status}>
                  <span className="trace-node" aria-hidden="true">
                    <Icon size={16} />
                  </span>
                  <div className="trace-copy">
                    <h3>{name}</h3>
                    {component.message && <p>{component.message}</p>}
                  </div>
                  <div className="trace-state">
                    <HealthLabel status={component.status} />
                    <time dateTime={isoTime(component.changed_at_ms)}>
                      {since(component.changed_at_ms)}
                    </time>
                  </div>
                </li>
              );
            })}
          </ol>
        ) : (
          <p className="quiet">Services appear here while Iota starts them.</p>
        )}
      </section>

      <section className="load-panel" aria-labelledby="load-title">
        <h2 id="load-title">Load</h2>
        <Metric label="Processor" samples={status.cpu} unit="%" ceiling={100} />
        <Metric label="Memory" samples={status.ram} unit="%" ceiling={100} />
        {status.storage.length > 0 && (
          <Metric
            label="Storage"
            samples={status.storage}
            unit="%"
            ceiling={100}
          />
        )}
        {status.ping.length > 0 && (
          <Metric label="Relay latency" samples={status.ping} unit="ms" />
        )}
      </section>

      <Operations />
    </div>
  );
}

const logTime = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

export function Logs() {
  const logs = useResource("logs", 4_000);
  const [errorsOnly, setErrorsOnly] = useState(false);
  const all = logs.value?.entries;
  const seen = new Map();
  const entries = all
    ?.map((entry) => {
      const base = `${entry.timestamp_ms}-${entry.sender}-${entry.message}`;
      seen.set(base, (seen.get(base) ?? 0) + 1);
      return { ...entry, key: `${base}-${seen.get(base)}` };
    })
    .filter((entry) => !errorsOnly || entry.is_error);
  const errorCount = all?.filter((entry) => entry.is_error).length ?? 0;

  return (
    <section className="page" aria-labelledby="logs-title">
      <header className="page-head">
        <div>
          <h1 id="logs-title" className="sr-only" tabIndex={-1}>
            Logs
          </h1>
          <p>
            {all
              ? `${all.length} recent events, ${errorCount} ${errorCount === 1 ? "error" : "errors"}. Refreshes every 4 seconds.`
              : "Recent events from this node."}
          </p>
        </div>
        <div className="toggle-field">
          <Switch
            id="errors-only"
            aria-labelledby="errors-only-label"
            checked={errorsOnly}
            onCheckedChange={setErrorsOnly}
          />
          <Label id="errors-only-label" htmlFor="errors-only">
            Errors only
          </Label>
        </div>
      </header>

      {logs.error && <Notice error={logs.error} />}
      {entries?.length > 0 ? (
        <ol
          className="log"
          aria-label={
            errorsOnly
              ? "Recent errors, newest first"
              : "Recent events, newest first"
          }
        >
          {entries.reverse().map((entry) => (
            <li key={entry.key} data-error={entry.is_error || undefined}>
              <time dateTime={isoTime(entry.timestamp_ms)}>
                {logTime.format(entry.timestamp_ms)}
              </time>
              <span className="log-sender">{entry.sender}</span>
              <p>
                {entry.is_error && <span className="sr-only">Error: </span>}
                {entry.message}
              </p>
            </li>
          ))}
        </ol>
      ) : (
        <p className="quiet empty">
          {entries ? (
            errorsOnly ? (
              "No errors among the recent events."
            ) : (
              "Nothing has been logged yet."
            )
          ) : logs.error ? (
            "Logs are unavailable."
          ) : (
            <>
              <Spinner /> Loading logs…
            </>
          )}
        </p>
      )}
    </section>
  );
}

export function Settings({ onDisconnect, disconnectError }) {
  const settings = useResource("settings");

  return (
    <section className="page" aria-labelledby="settings-title">
      <header className="page-head">
        <div>
          <h1 id="settings-title" className="sr-only" tabIndex={-1}>
            Settings
          </h1>
          <p>
            The non-secret configuration this node is running with. Edit the
            configuration file to change it.
          </p>
        </div>
        {settings.value && (
          <CopyButton text={settings.value.yaml} label="Copy configuration" />
        )}
      </header>

      {settings.error && (
        <Notice
          error={settings.error}
          action={
            <Button variant="outline" size="sm" onClick={settings.reload}>
              Retry
            </Button>
          }
        />
      )}
      {settings.value ? (
        <pre
          className="config"
          tabIndex={0}
          role="region"
          aria-label="Configuration"
        >
          {settings.value.yaml}
        </pre>
      ) : (
        !settings.error && (
          <p className="quiet empty">
            <Spinner /> Loading configuration…
          </p>
        )
      )}

      {onDisconnect && (
        <>
          {disconnectError && <Notice error={disconnectError} />}
          <div className="actions">
            <Button variant="outline" onClick={() => onDisconnect()}>
              <LogOut aria-hidden="true" /> Disconnect
            </Button>
          </div>
        </>
      )}
    </section>
  );
}

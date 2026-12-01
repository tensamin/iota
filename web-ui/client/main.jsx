import React, { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Alert, AlertDescription } from "@nonanium/ui/alert";
import { Button } from "@nonanium/ui/button";
import { Checkbox } from "@nonanium/ui/checkbox";
import {
  ChevronDown,
  ExternalLink,
  FileText,
  LayoutDashboard,
  LogOut,
  ScrollText,
  Settings as SettingsIcon,
  Users,
} from "lucide-react";
import ReactMarkdown from "react-markdown";
import { Accounts } from "./accounts.jsx";
import { Login, Setup } from "./auth.jsx";
import { api, displayName, useResource } from "./api.js";
import { HealthLabel, Notice, Spinner } from "./common.jsx";
import { Logs, Overview, Settings } from "./pages.jsx";
import icon from "./iota.png";
import "virtual:nonanium-theme.css";
import "@nonanium/ui/index.css";
import "./style.css";

const darkScheme = matchMedia("(prefers-color-scheme: dark)");
const applyScheme = () =>
  document.documentElement.classList.toggle("dark", darkScheme.matches);
applyScheme();
darkScheme.addEventListener("change", applyScheme);

const pages = [
  ["overview", "Overview", LayoutDashboard],
  ["accounts", "Accounts", Users],
  ["logs", "Logs", ScrollText],
  ["settings", "Settings", SettingsIcon],
];

function currentPage() {
  const section = location.hash.slice(1);
  return pages.some(([id]) => id === section) ? section : "overview";
}

function Mark() {
  return (
    <span className="mark">
      <img className="mark-logo" src={icon} alt="" />
      Iota
    </span>
  );
}

function CutoutEdge() {
  return (
    <svg className="cutout-edge" viewBox="0 0 18 48">
      <path d="M0 0V6.5C1.2 6.5 2 7 3 8C4.5 9.5 7.2 22.05 9 27C10.8 31.95 13.5 44.5 15 46C16 47 16.8 47.5 18 47.5V0Z" />
      <path d="M0 6.5C1.2 6.5 2 7 3 8C4.5 9.5 7.2 22.05 9 27C10.8 31.95 13.5 44.5 15 46C16 47 16.8 47.5 18 47.5" />
    </svg>
  );
}

function Terms({
  documents,
  revised,
  onAccept,
  onLater,
  onDisconnect,
  disconnectError,
}) {
  const [accepted, setAccepted] = useState([]);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(null);
  const items = documents.value?.documents;
  const acceptedCount =
    items?.filter(({ hash }) => accepted.includes(hash)).length ?? 0;

  async function accept(event) {
    event.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await api("terms", {
        method: "POST",
        body: { hashes: items.map(({ hash }) => hash) },
      });
      onAccept();
    } catch (failure) {
      setError(failure);
    } finally {
      setSaving(false);
    }
  }

  useEffect(() => {
    document.title = "Agreements | Iota";
  }, []);

  return (
    <main className="agreements">
      <header className="agreements-header">
        <div className="agreements-bar">
          <Mark />
          <div className="actions">
            {onLater && (
              <Button variant="outline" size="sm" onClick={onLater}>
                Back to dashboard
              </Button>
            )}
            {onDisconnect && (
              <Button variant="ghost" size="sm" onClick={() => onDisconnect()}>
                <LogOut aria-hidden="true" /> Disconnect
              </Button>
            )}
          </div>
        </div>
        <h1>{revised ? "The agreements changed" : "Review the agreements"}</h1>
        <p>
          {revised
            ? "Tensamin published new versions. Accept them to keep this node running."
            : "Accept all three agreements to start this Iota node."}
        </p>
      </header>

      {disconnectError && <Notice error={disconnectError} />}
      {documents.error && (
        <Notice
          error={documents.error}
          action={
            <Button variant="outline" size="sm" onClick={documents.reload}>
              Retry
            </Button>
          }
        />
      )}
      {!items && !documents.error && (
        <p className="quiet">
          <Spinner /> Loading the agreements…
        </p>
      )}
      {items?.length > 0 && (
        <form className="agreements-body" onSubmit={accept}>
          <ul className="agreement-list">
            {items.map((item) => (
              <li key={item.kind} className="agreement">
                <label className="agreement-accept">
                  <Checkbox
                    aria-labelledby={`accept-${item.kind}`}
                    disabled={saving}
                    checked={accepted.includes(item.hash)}
                    onCheckedChange={(checked) =>
                      setAccepted((current) =>
                        checked
                          ? [...current, item.hash]
                          : current.filter((hash) => hash !== item.hash),
                      )
                    }
                  />
                  <span id={`accept-${item.kind}`}>
                    I accept the {item.title}
                  </span>
                </label>
                <details className="agreement-read">
                  <summary>
                    Read the {item.title}
                    <ChevronDown size={16} aria-hidden="true" />
                  </summary>
                  {item.url && (
                    <a href={item.url} target="_blank" rel="noreferrer">
                      Published copy{" "}
                      <ExternalLink size={14} aria-hidden="true" />
                    </a>
                  )}
                  <div
                    className="agreement-text"
                    tabIndex={0}
                    role="region"
                    aria-label={`${item.title} text`}
                  >
                    <ReactMarkdown>{item.content}</ReactMarkdown>
                  </div>
                </details>
              </li>
            ))}
          </ul>

          <footer className="agreements-footer">
            <p>
              {acceptedCount} of {items.length} accepted
            </p>
            {error && (
              <Notice
                error={error}
                action={
                  error.status === 409 && (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      onClick={() => {
                        setError(null);
                        setAccepted([]);
                        documents.reload();
                      }}
                    >
                      Reload agreements
                    </Button>
                  )
                }
              />
            )}
            <Button
              type="submit"
              disabled={saving || acceptedCount < items.length}
            >
              {revised
                ? saving
                  ? "Saving…"
                  : "Accept agreements"
                : saving
                  ? "Starting Iota…"
                  : "Accept and start Iota"}
            </Button>
          </footer>
        </form>
      )}
    </main>
  );
}

function nodeState(status) {
  if (!["ready", "degraded"].includes(status.startup_phase))
    return ["neutral", displayName(status.startup_phase)];
  return [status.overall_health, displayName(status.overall_health)];
}

function Dashboard({
  status,
  error,
  revised,
  onReview,
  onEnter,
  onDisconnect,
  disconnectError,
}) {
  const [page, setPage] = useState(currentPage);
  const title = pages.find(([id]) => id === page)[1];
  const [tone, label] = nodeState(status);
  const workspace = useRef();
  const navigated = useRef(false);

  useEffect(() => onEnter(), []);

  useEffect(() => {
    const navigate = () => {
      navigated.current = true;
      setPage(currentPage());
    };
    window.addEventListener("hashchange", navigate);
    return () => window.removeEventListener("hashchange", navigate);
  }, []);

  useEffect(() => {
    document.title = `${title} | Iota`;
    if (navigated.current) workspace.current.querySelector("h1")?.focus();
  }, [page]);

  return (
    <div className="shell">
      <aside className="sidebar">
        <nav className="sidebar-nav" aria-label="Sections">
          {pages.map(([id, title, Icon]) => (
            <Button
              key={id}
              variant={id === page ? "secondary" : "ghost"}
              nativeButton={false}
              render={<a href={`#${id}`} />}
              aria-current={id === page ? "page" : undefined}
            >
              <Icon />
              <span>{title}</span>
            </Button>
          ))}
        </nav>
      </aside>

      <div className="frame">
        <header className="navbar">
          <div className="cutout" data-side="left">
            <CutoutEdge />
            <p className="navbar-title">{title}</p>
          </div>
          <svg className="navbar-corner" viewBox="0 0 20 13">
            <path d="M0 0H12.5V.5C5.873.5.5 5.873.5 12.5V13H0Z" />
            <path d="M12.5 .5C5.873.5.5 5.873.5 12.5V13" />
          </svg>
          <div className="cutout" data-side="right">
            <CutoutEdge />
            <HealthLabel status={tone}>
              <span className="sr-only">Node status: </span>
              {label}
            </HealthLabel>
          </div>
        </header>

        <main className="workspace" ref={workspace}>
          {error && <Notice error={error} />}
          {revised && (
            <Alert className="revised">
              <FileText />
              <AlertDescription>
                <span>Tensamin published new versions of the agreements.</span>
                <Button variant="outline" size="sm" onClick={onReview}>
                  Review agreements
                </Button>
              </AlertDescription>
            </Alert>
          )}
          {page === "overview" && <Overview status={status} />}
          {page === "accounts" && (
            <Accounts omegaAccounts={status.omega_accounts} />
          )}
          {page === "logs" && <Logs />}
          {page === "settings" && (
            <Settings
              onDisconnect={onDisconnect}
              disconnectError={disconnectError}
            />
          )}
        </main>
      </div>
    </div>
  );
}

function Session({ onExpired, onDisconnect, disconnectError }) {
  const status = useResource("status", 2_000);
  const documents = useResource("terms", 300_000);
  const [acceptedNow, setAcceptedNow] = useState(false);
  const [entered, setEntered] = useState(false);
  const [reviewing, setReviewing] = useState(false);

  useEffect(() => setAcceptedNow(false), [documents.value]);

  useEffect(() => {
    if (status.error?.status === 401)
      onExpired("Your session ended. Sign in again.");
  }, [status.error]);

  if (!status.value) {
    return (
      <main className="gate">
        <section className="gate-panel">
          <Mark />
          <h1>Connecting to Iota</h1>
          {status.error ? (
            <Notice error={status.error} />
          ) : (
            <p className="quiet">
              <Spinner /> Waiting for the node to answer…
            </p>
          )}
          {disconnectError && <Notice error={disconnectError} />}
          {onDisconnect && (
            <Button variant="outline" onClick={() => onDisconnect()}>
              Disconnect
            </Button>
          )}
        </section>
      </main>
    );
  }

  const revised =
    !acceptedNow &&
    !status.value.consent_required &&
    documents.value?.accepted === false;
  if (status.value.consent_required || (revised && (!entered || reviewing))) {
    return (
      <Terms
        documents={documents}
        revised={revised}
        onLater={
          entered && !status.value.consent_required
            ? () => setReviewing(false)
            : undefined
        }
        onDisconnect={onDisconnect}
        disconnectError={disconnectError}
        onAccept={() => {
          setAcceptedNow(true);
          setReviewing(false);
          documents.reload();
          status.reload();
        }}
      />
    );
  }

  return (
    <Dashboard
      status={status.value}
      error={status.error}
      revised={revised}
      onReview={() => setReviewing(true)}
      onEnter={() => setEntered(true)}
      onDisconnect={onDisconnect}
      disconnectError={disconnectError}
    />
  );
}

function App() {
  const [auth, setAuth] = useState(null);
  const [error, setError] = useState(null);
  const [message, setMessage] = useState(null);
  const [disconnectError, setDisconnectError] = useState(null);

  async function refresh(notice = null, forbidden) {
    setMessage(notice);
    setError(null);
    try {
      setAuth(await api("auth"));
    } catch (failure) {
      setAuth(null);
      setError(
        failure.status === 403 && forbidden ? new Error(forbidden) : failure,
      );
    }
  }

  useEffect(() => {
    refresh();
  }, []);

  async function signOut(reason) {
    setDisconnectError(null);
    if (!reason) {
      try {
        await api("auth/logout", { method: "POST" });
      } catch (failure) {
        if (failure.status !== 401) return setDisconnectError(failure);
        reason = "Your session had already ended.";
      }
    }
    setMessage(reason ?? null);
    setAuth((current) => ({ ...current, authenticated: false }));
  }

  if (!auth) {
    return (
      <main className="gate">
        <section className="gate-panel">
          <Mark />
          <h1>Connecting to Iota</h1>
          {error ? (
            <Notice
              error={error}
              action={
                <Button variant="outline" size="sm" onClick={() => refresh()}>
                  Retry
                </Button>
              }
            />
          ) : (
            <p className="quiet">
              <Spinner /> Waiting for the node to answer…
            </p>
          )}
        </section>
      </main>
    );
  }

  if (!auth.method)
    return <Setup message={message} onDone={refresh} onConflict={refresh} />;
  if (!auth.authenticated)
    return (
      <Login
        method={auth.method}
        message={message}
        onSignedIn={() => refresh()}
        onConflict={refresh}
      />
    );
  return (
    <Session
      onExpired={auth.method === "none" ? () => refresh() : signOut}
      onDisconnect={auth.method === "none" ? undefined : signOut}
      disconnectError={disconnectError}
    />
  );
}

createRoot(document.getElementById("root")).render(<App />);

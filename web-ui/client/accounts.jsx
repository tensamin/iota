import React, { useEffect, useId, useRef, useState } from "react";
import { Alert, AlertDescription } from "@nonanium/ui/alert";
import { Badge } from "@nonanium/ui/badge";
import { Button } from "@nonanium/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@nonanium/ui/table";
import { CircleCheck, Download, FileUp, Lock, Plus, X } from "lucide-react";
import { api, displayName, useResource } from "./api.js";
import {
  CopyButton,
  Field,
  Modal,
  Notice,
  Spinner,
  bytes,
  dateTime,
} from "./common.jsx";

function Done({ children }) {
  return (
    <Alert className="done" role="none">
      <CircleCheck />
      <AlertDescription>{children}</AlertDescription>
    </Alert>
  );
}

function Confirm({
  title,
  consequence,
  label,
  pending,
  error,
  onConfirm,
  onCancel,
}) {
  const titleId = useId();

  return (
    <Modal
      open={Boolean(title)}
      onClose={onCancel}
      busy={pending}
      className="modal"
      labelledBy={titleId}
    >
      <h2 id={titleId} className="modal-title">
        {title}
      </h2>
      <p className="modal-text">{consequence}</p>
      {error && <Notice error={error} />}
      <div className="modal-actions">
        <Button variant="ghost" disabled={pending} onClick={onCancel}>
          Cancel
        </Button>
        <Button variant="destructive" disabled={pending} onClick={onConfirm}>
          {pending ? "Working…" : label}
        </Button>
      </div>
    </Modal>
  );
}

function CredentialDownload({ credential, filename }) {
  const [url, setUrl] = useState(null);

  useEffect(() => {
    const objectUrl = URL.createObjectURL(
      new Blob([credential], { type: "application/octet-stream" }),
    );
    setUrl(objectUrl);
    return () => URL.revokeObjectURL(objectUrl);
  }, [credential]);

  return (
    <div className="credential">
      <p>
        <strong>{filename} is ready.</strong> Anyone with this file can sign in
        as this user. Store it somewhere private.
      </p>
      {url && (
        <a className="credential-link" href={url} download={filename}>
          <Download size={15} aria-hidden="true" /> Download {filename}
        </a>
      )}
    </div>
  );
}

function passwordLogin(enrolled) {
  if (enrolled == null) return "Not available";
  return enrolled ? "Enrolled" : "Not enrolled";
}

function userActions(user, omegaAccounts) {
  const managed = user.state === "managed";
  const localCredential = managed && user.credential_status === "local_present";
  const idle = !user.pending_operation;
  return [
    {
      group: "Check",
      items: [
        {
          id: "diagnostics",
          title: "Diagnostics",
          text: "Read the stored state for this user.",
          label: "Run",
        },
        omegaAccounts && {
          id: "assignment",
          title: "Check Omega assignment",
          text: "Ask Omega which Iota this user is assigned to. Nothing changes.",
          label: "Check",
        },
        omegaAccounts && {
          id: "reconcile",
          title: "Reconcile with Omega",
          text: "Compare local residency with the Omega assignment. Releases the user locally if Omega moved them.",
          label: "Reconcile",
        },
        localCredential && {
          id: "credential",
          title: "Export TU",
          text: "Download the TU credential file stored on this node.",
          label: "Export",
        },
      ],
    },
    {
      group: "Move off this node",
      items: [
        managed &&
          omegaAccounts &&
          idle && {
            id: "release",
            title: "Release from this Iota",
            text: "Local credentials are removed. Hosted data is retained.",
            label: "Release",
            confirm: "Release user",
          },
        managed && {
          id: "force-detach",
          title: "Force local detach",
          text: omegaAccounts
            ? "Releases the user locally and removes local credentials without asking Omega. The Omega assignment and hosted data are retained."
            : "Releases the user locally and removes local credentials. Hosted data is retained.",
          label: "Detach",
          confirm: "Force detach",
        },
        user.state === "released" &&
          !user.data_present &&
          !user.pending_operation && {
            id: "forget",
            title: "Forget residency record",
            text: "Removes this node's record of the released user.",
            label: "Forget",
            confirm: "Forget record",
          },
      ],
    },
    {
      group: "Delete",
      items: [
        user.data_present &&
          (idle || user.pending_operation.operation === "purge") && {
            id: "purge",
            title: "Purge hosted data",
            text: "Deletes the data this node hosts for the user. The account and its assignment are retained.",
            label: "Purge",
            confirm: "Purge data",
          },
        localCredential &&
          idle && {
            id: "delete",
            title: "Delete Tensamin account",
            text: "Signs a deletion request with the local TU. The account and its hosted data are deleted for good.",
            label: "Delete",
            confirm: "Delete account",
          },
      ],
    },
  ]
    .map(({ group, items }) => ({ group, items: items.filter(Boolean) }))
    .filter(({ items }) => items.length > 0);
}

const assignments = {
  this_iota: "This Iota",
  another_iota: "Another Iota",
  unassigned: "No Iota",
  unavailable: "Unavailable",
};

function ManageUser({
  user,
  defaultAssetLimit,
  omegaAccounts,
  onClose,
  onReload,
  onQuotaChanged,
  onRemoved,
  onBusy,
}) {
  const [confirm, setConfirm] = useState(null);
  const [pending, setPending] = useState(null);
  const [error, setError] = useState(null);
  const [result, setResult] = useState(null);
  const [editingQuota, setEditingQuota] = useState(false);
  const output = useRef();
  const groups = userActions(user, omegaAccounts);

  useEffect(() => {
    if (result) output.current.focus();
  }, [result]);

  async function saveQuota(limit) {
    setPending("asset-quota");
    onBusy(true);
    setError(null);
    setResult(null);
    try {
      const quota = await api(`users/${user.user_id}/asset-quota`, {
        method: limit === null ? "DELETE" : "PUT",
        body: limit === null ? undefined : { limit_bytes: limit },
      });
      setEditingQuota(false);
      setResult({
        message:
          limit === null ? "Node default restored." : "Asset quota saved.",
      });
      onQuotaChanged(quota);
    } catch (failure) {
      setError(failure);
    } finally {
      setPending(null);
      onBusy(false);
    }
  }

  async function run(action) {
    setPending(action.id);
    onBusy(true);
    setError(null);
    setResult(null);
    try {
      const read = ["diagnostics", "credential", "assignment"].includes(
        action.id,
      );
      const response = await api(`users/${user.user_id}/${action.id}`, {
        method: read ? "GET" : "POST",
      });
      setConfirm(null);
      if (action.id === "diagnostics") {
        setResult({ diagnostics: response });
      } else if (action.id === "assignment") {
        setResult({ assignment: response });
      } else if (action.id === "credential") {
        setResult({ credential: response.credential });
      } else if (action.id === "forget" || action.id === "delete") {
        onRemoved(
          action.id === "delete"
            ? `The Tensamin account ${user.username} was deleted.`
            : `Iota forgot the residency record for ${user.username}.`,
        );
      } else {
        let message = response.message;
        if (action.id === "reconcile") {
          message =
            response.action === "released_locally"
              ? `${user.username} was released locally because Omega assigns them elsewhere.`
              : response.omega_iota_id
                ? `Omega has an Iota assigned for ${user.username}. Local residency is unchanged.`
                : `Omega has no Iota assigned for ${user.username}. Local residency is unchanged.`;
        } else if (action.id === "purge") {
          message = `Hosted data for ${user.username} was purged.`;
        }
        setResult({ message });
        onReload();
      }
    } catch (failure) {
      setError(failure);
    } finally {
      setPending(null);
      onBusy(false);
    }
  }

  return (
    <>
      <header className="panel-head">
        <h2 id="manage-title" className="modal-title">
          {user.username}
        </h2>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Close"
          disabled={Boolean(pending)}
          onClick={onClose}
        >
          <X aria-hidden="true" />
        </Button>
      </header>

      <div className="manage">
        <dl className="facts facts--compact">
          <div>
            <dt>Residency</dt>
            <dd>{displayName(user.state)}</dd>
          </div>
          <div>
            <dt>Credential</dt>
            <dd>{displayName(user.credential_status)}</dd>
          </div>
          <div>
            <dt>Password login</dt>
            <dd>{passwordLogin(user.password_login_enrolled)}</dd>
          </div>
          <div>
            <dt>Hosted data</dt>
            <dd>{user.data_present ? "Present" : "None"}</dd>
          </div>
          <div>
            <dt>Asset storage</dt>
            <dd>{assetUsage(user)}</dd>
          </div>
          {user.pending_operation && (
            <div>
              <dt>In progress</dt>
              <dd>
                {displayName(user.pending_operation.operation)},{" "}
                {displayName(user.pending_operation.phase)}
              </dd>
            </div>
          )}
        </dl>

        {user.state === "managed" && (
          <section className="action-group">
            <h2>Asset quota</h2>
            {user.asset_limit_bytes != null && (
              <p className="quiet">
                {user.asset_quota_override
                  ? "Account override"
                  : "Node default"}
              </p>
            )}
            {user.asset_limit_bytes == null ? (
              <Notice
                action={
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={onReload}
                  >
                    Retry
                  </Button>
                }
              >
                Asset quota is unavailable.
              </Notice>
            ) : editingQuota ? (
              <form
                className="modal-form"
                onSubmit={(event) => {
                  event.preventDefault();
                  saveQuota(
                    new FormData(event.currentTarget).get("limit_bytes"),
                  );
                }}
              >
                <Field
                  id="asset-quota"
                  name="limit_bytes"
                  label="Asset quota in bytes"
                  hint={`Node default is ${bytes(Number(defaultAssetLimit))}. Existing files and reserved uploads are kept.`}
                  inputMode="numeric"
                  pattern="[1-9][0-9]{0,18}"
                  defaultValue={user.asset_limit_bytes}
                  required
                  disabled={Boolean(pending)}
                />
                <div className="actions">
                  <Button type="submit" size="sm" disabled={Boolean(pending)}>
                    Save quota
                  </Button>
                  {user.asset_quota_override && (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={Boolean(pending)}
                      onClick={() => saveQuota(null)}
                    >
                      Use node default
                    </Button>
                  )}
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={Boolean(pending)}
                    onClick={() => {
                      setEditingQuota(false);
                      setError(null);
                    }}
                  >
                    Cancel
                  </Button>
                </div>
              </form>
            ) : (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={Boolean(pending)}
                onClick={() => setEditingQuota(true)}
              >
                Edit quota
              </Button>
            )}
          </section>
        )}

        {!confirm && error && <Notice error={error} />}
        <div ref={output} tabIndex={-1}>
          {result?.message && <Done>{result.message}</Done>}
          {result?.credential && (
            <CredentialDownload
              credential={result.credential}
              filename={`${user.username}.tu`}
            />
          )}
          {result?.assignment && (
            <section className="diagnostics">
              <h2>Omega assignment</h2>
              <dl className="facts facts--compact">
                <div>
                  <dt>Assigned to</dt>
                  <dd>
                    {assignments[result.assignment.state] ??
                      displayName(result.assignment.state)}
                    {result.assignment.iota_id && (
                      <span className="mono"> {result.assignment.iota_id}</span>
                    )}
                  </dd>
                </div>
                <div>
                  <dt>Local residency</dt>
                  <dd>{displayName(result.assignment.local_state)}</dd>
                </div>
                <div>
                  <dt>Checked</dt>
                  <dd>
                    {result.assignment.checked_at_ms == null
                      ? "Not checked"
                      : dateTime.format(result.assignment.checked_at_ms)}
                  </dd>
                </div>
              </dl>
            </section>
          )}
          {result?.diagnostics && (
            <section
              className="diagnostics"
              aria-labelledby="diagnostics-title"
            >
              <h2 id="diagnostics-title">Diagnostics</h2>
              <dl className="facts facts--compact">
                <div>
                  <dt>Local state</dt>
                  <dd>{displayName(result.diagnostics.local_state)}</dd>
                </div>
                <div>
                  <dt>Hosted data</dt>
                  <dd>
                    {result.diagnostics.data_present ? "Present" : "Empty"}
                  </dd>
                </div>
                <div>
                  <dt>Credential</dt>
                  <dd>{displayName(result.diagnostics.credential_status)}</dd>
                </div>
                <div>
                  <dt>Pending operation</dt>
                  <dd>
                    {result.diagnostics.pending_operation
                      ? displayName(result.diagnostics.pending_operation)
                      : "None"}
                  </dd>
                </div>
              </dl>
            </section>
          )}
        </div>

        {groups.map(({ group, items }) => (
          <section
            key={group}
            className="action-group"
            data-danger={group === "Delete" || undefined}
            aria-label={group}
          >
            <h2>{group}</h2>
            <ul>
              {items.map((action) => (
                <li key={action.id}>
                  <div>
                    <strong id={`action-${action.id}`}>{action.title}</strong>
                    <p>{action.text}</p>
                  </div>
                  <Button
                    variant={action.confirm ? "outline" : "secondary"}
                    size="sm"
                    disabled={Boolean(pending)}
                    aria-describedby={`action-${action.id}`}
                    onClick={() => {
                      setError(null);
                      if (action.confirm) setConfirm(action);
                      else run(action);
                    }}
                  >
                    {pending === action.id && !action.confirm && <Spinner />}
                    {action.label}
                  </Button>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>

      <Confirm
        title={confirm && `${confirm.title} for ${user.username}?`}
        consequence={confirm?.text}
        label={confirm?.confirm}
        pending={Boolean(pending)}
        error={confirm && error}
        onConfirm={() => run(confirm)}
        onCancel={() => {
          setConfirm(null);
          setError(null);
        }}
      />
    </>
  );
}

function assetUsage(user) {
  if (user.asset_limit_bytes == null) return bytes(user.asset_bytes);
  return `${bytes(user.asset_bytes)} / ${bytes(Number(user.asset_limit_bytes))}`;
}

function CreateUser({ onCreated, onClose, onBusy }) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(null);

  async function submit(event) {
    event.preventDefault();
    const username = new FormData(event.currentTarget).get("username");
    setPending(true);
    onBusy(true);
    setError(null);
    try {
      await api("users", { method: "POST", body: { username } });
      onCreated(`${username} was created on this node.`);
    } catch (failure) {
      setError(failure);
      setPending(false);
    }
    onBusy(false);
  }

  return (
    <form className="modal-form" onSubmit={submit}>
      <h2 id="dialog-title" className="modal-title">
        Add a user
      </h2>
      <p className="modal-text">
        Creates a Tensamin account hosted on this node, with its TU stored here.
      </p>
      <Field
        id="new-username"
        name="username"
        label="Username"
        hint="1 to 15 lowercase letters or digits."
        pattern="[a-z0-9]{1,15}"
        maxLength={15}
        autoComplete="off"
        disabled={pending}
        required
      />
      {error && <Notice error={error} />}
      <div className="modal-actions">
        <Button
          type="button"
          variant="ghost"
          disabled={pending}
          onClick={onClose}
        >
          Cancel
        </Button>
        <Button type="submit" disabled={pending}>
          {pending ? "Creating…" : "Create user"}
        </Button>
      </div>
    </form>
  );
}

function ImportUser({ onCreated, onClose, onBusy }) {
  const [preview, setPreview] = useState(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(null);
  const title = useRef();

  useEffect(() => {
    if (preview) title.current.focus();
  }, [preview]);

  async function submit(event) {
    event.preventDefault();
    setPending(true);
    onBusy(true);
    setError(null);
    try {
      const file =
        preview?.file ?? new FormData(event.currentTarget).get("credential");
      const account = await api(preview ? "users/attach" : "users/inspect", {
        method: "POST",
        body: { credential: await file.text() },
      });
      if (preview) {
        onCreated(`${preview.account.username} was imported.`);
        return;
      }
      setPreview({ file, account });
    } catch (failure) {
      setError(failure);
    } finally {
      setPending(false);
      onBusy(false);
    }
  }

  return (
    <form className="modal-form" onSubmit={submit}>
      <h2 id="dialog-title" className="modal-title" ref={title} tabIndex={-1}>
        {preview ? `Import ${preview.account.username}?` : "Import a TU"}
      </h2>
      <p className="modal-text">
        {preview
          ? "Iota will host this account and store its credential on this node."
          : "Choose a TU credential file. Iota reads it and shows the account before importing."}
      </p>
      {preview ? (
        <dl className="facts facts--compact">
          <div>
            <dt>Username</dt>
            <dd>{preview.account.username}</dd>
          </div>
          <div>
            <dt>Iota assignment</dt>
            <dd>
              {preview.account.assigned_iota_id == null
                ? "Unassigned"
                : "Assigned"}
            </dd>
          </div>
        </dl>
      ) : (
        <Field
          id="credential-file"
          name="credential"
          label="TU credential file"
          type="file"
          accept=".tu"
          disabled={pending}
          required
        />
      )}
      {error && <Notice error={error} />}
      <div className="modal-actions">
        <Button
          type="button"
          variant="ghost"
          disabled={pending}
          onClick={() => {
            setError(null);
            if (preview) setPreview(null);
            else onClose();
          }}
        >
          {preview ? "Back" : "Cancel"}
        </Button>
        <Button type="submit" disabled={pending}>
          {preview
            ? pending
              ? "Importing…"
              : "Import user"
            : pending
              ? "Reading…"
              : "Review credential"}
        </Button>
      </div>
    </form>
  );
}

function LocalUsers({ omegaAccounts }) {
  const users = useResource("users", 30_000);
  const [dialog, setDialog] = useState(null);
  const [busy, setBusy] = useState(false);
  const [panelBusy, setPanelBusy] = useState(false);
  const [selectedId, setSelectedId] = useState(null);
  const [message, setMessage] = useState(null);
  const list = users.value?.users;
  const selected = list?.find(({ user_id }) => user_id === selectedId);
  const closeDialog = () => setDialog(null);

  const heading = useRef();
  const removed = useRef(false);

  function finish(text) {
    setDialog(null);
    setSelectedId(null);
    setMessage(text);
    users.reload();
  }

  return (
    <section className="accounts-section" aria-labelledby="users-title">
      <header className="block-head">
        <div>
          <h2 id="users-title" ref={heading} tabIndex={-1}>
            Local users
          </h2>
          <p>
            {list
              ? `${list.length} ${list.length === 1 ? "account" : "accounts"} known to this node`
              : "Accounts known to this node"}
          </p>
        </div>
        <div className="actions">
          <Button variant="outline" onClick={() => setDialog("import")}>
            <FileUp aria-hidden="true" /> Import TU
          </Button>
          <Button onClick={() => setDialog("create")}>
            <Plus aria-hidden="true" /> Add user
          </Button>
        </div>
      </header>

      <div aria-live="polite">{message && <Done>{message}</Done>}</div>
      {users.error && (
        <Notice
          error={users.error}
          action={
            <Button variant="outline" size="sm" onClick={users.reload}>
              Retry
            </Button>
          }
        />
      )}

      {list?.length > 0 ? (
        <div
          className="table-frame"
          tabIndex={0}
          role="region"
          aria-label="Local users table"
        >
          <Table className="stack-table" role="table">
            <TableHeader role="rowgroup">
              <TableRow role="row">
                <TableHead role="columnheader">User</TableHead>
                <TableHead role="columnheader">Residency</TableHead>
                <TableHead role="columnheader">Credential</TableHead>
                <TableHead role="columnheader">Password login</TableHead>
                <TableHead role="columnheader">Hosted data</TableHead>
                <TableHead>Assets</TableHead>
                <TableHead role="columnheader">
                  <span className="sr-only">Actions</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody role="rowgroup">
              {list.map((user) => (
                <TableRow role="row" key={user.user_id}>
                  <TableCell role="cell" data-label="User">
                    <strong>{user.username}</strong>
                  </TableCell>
                  <TableCell role="cell" data-label="Residency">
                    <Badge
                      variant={
                        user.state === "managed" ? "secondary" : "outline"
                      }
                    >
                      {displayName(user.state)}
                    </Badge>
                    {user.pending_operation && (
                      <small>
                        {displayName(user.pending_operation.operation)},{" "}
                        {displayName(user.pending_operation.phase)}
                      </small>
                    )}
                  </TableCell>
                  <TableCell role="cell" data-label="Credential">
                    {displayName(user.credential_status)}
                  </TableCell>
                  <TableCell role="cell" data-label="Password login">
                    {passwordLogin(user.password_login_enrolled)}
                  </TableCell>
                  <TableCell role="cell" data-label="Hosted data">
                    {user.data_present ? "Present" : "None"}
                  </TableCell>
                  <TableCell data-label="Assets">{assetUsage(user)}</TableCell>
                  <TableCell role="cell" className="cell-action">
                    <Button
                      variant="ghost"
                      size="sm"
                      aria-label={`Manage ${user.username}`}
                      onClick={() => {
                        setMessage(null);
                        setSelectedId(user.user_id);
                      }}
                    >
                      Manage
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      ) : (
        <p className="quiet">
          {list ? (
            "No local users yet. Add a user or import a TU."
          ) : users.error ? (
            "Local users are unavailable."
          ) : (
            <>
              <Spinner /> Loading users…
            </>
          )}
        </p>
      )}

      <Modal
        open={Boolean(dialog)}
        onClose={closeDialog}
        busy={busy}
        className="modal"
        labelledBy="dialog-title"
      >
        {dialog === "create" && (
          <CreateUser
            onCreated={finish}
            onClose={closeDialog}
            onBusy={setBusy}
          />
        )}
        {dialog === "import" && (
          <ImportUser
            onCreated={finish}
            onClose={closeDialog}
            onBusy={setBusy}
          />
        )}
      </Modal>

      <Modal
        open={Boolean(selected)}
        onClose={() => {
          setSelectedId(null);
          if (removed.current) heading.current.focus();
          removed.current = false;
        }}
        className="side-panel"
        labelledBy="manage-title"
        closedby="any"
        busy={panelBusy}
      >
        {selected && (
          <ManageUser
            key={selected.user_id}
            user={selected}
            defaultAssetLimit={users.value.default_asset_limit_bytes}
            omegaAccounts={omegaAccounts}
            onClose={() => setSelectedId(null)}
            onReload={users.reload}
            onQuotaChanged={(quota) =>
              users.reload((current) => ({
                ...current,
                users: current.users.map((user) =>
                  user.user_id === selected.user_id
                    ? { ...user, ...quota }
                    : user,
                ),
              }))
            }
            onRemoved={(text) => {
              removed.current = true;
              finish(text);
            }}
            onBusy={setPanelBusy}
          />
        )}
      </Modal>
    </section>
  );
}

function CreateInvitation({ onCreated, onClose, onBusy }) {
  const [created, setCreated] = useState(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(null);

  async function submit(event) {
    event.preventDefault();
    const fields = new FormData(event.currentTarget);
    setPending(true);
    onBusy(true);
    setError(null);
    try {
      const result = await api("invitations", {
        method: "POST",
        body: {
          authority: "omega",
          lifetime_seconds: Number(fields.get("hours")) * 3_600,
          label: fields.get("label") || undefined,
          password: fields.get("password") || undefined,
        },
      });
      setCreated(result);
      onCreated();
    } catch (failure) {
      setError(failure);
      onBusy(false);
    }
    setPending(false);
  }

  if (created) {
    const link = created.short_url || created.raw_token;
    return (
      <div className="modal-form">
        <h2 id="invitation-title" className="modal-title">
          Invitation created
        </h2>
        <p className="modal-text">
          Copy it now. Iota shows it only once, so this dialog stays open until
          you choose Done. It expires {dateTime.format(created.expires_at)}.
        </p>
        <div className="secret">
          <code>{link}</code>
          <CopyButton text={link} label="Copy invitation" />
        </div>
        <div className="modal-actions">
          <Button
            onClick={() => {
              onBusy(false);
              onClose();
            }}
          >
            Done
          </Button>
        </div>
      </div>
    );
  }

  return (
    <form className="modal-form" onSubmit={submit}>
      <h2 id="invitation-title" className="modal-title">
        Create an invitation
      </h2>
      <p className="modal-text">
        Omega issues the invitation. The person who redeems it gets an account
        on this node.
      </p>
      <Field
        id="invitation-label"
        name="label"
        label="Label"
        hint="Optional. Only operators see it."
        disabled={pending}
      />
      <Field
        id="invitation-hours"
        name="hours"
        label="Valid for, in hours"
        hint="1 to 168 hours, which is 7 days."
        type="number"
        min="1"
        max="168"
        step="1"
        defaultValue="24"
        disabled={pending}
        required
      />
      <Field
        id="invitation-password"
        name="password"
        label="Password"
        hint="Optional. The person redeeming the invitation must enter it."
        type="password"
        autoComplete="new-password"
        disabled={pending}
      />
      {error && <Notice error={error} />}
      <div className="modal-actions">
        <Button
          type="button"
          variant="ghost"
          disabled={pending}
          onClick={onClose}
        >
          Cancel
        </Button>
        <Button type="submit" disabled={pending}>
          {pending ? "Creating…" : "Create invitation"}
        </Button>
      </div>
    </form>
  );
}

function Invitations({ omegaAccounts }) {
  const invitations = useResource("invitations", 30_000);
  const [creating, setCreating] = useState(false);
  const [busy, setBusy] = useState(false);
  const [revoking, setRevoking] = useState(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(null);
  const [message, setMessage] = useState(null);
  const heading = useRef();
  const revoked = useRef(false);
  const list = invitations.value?.invitations;
  const name = (invitation) =>
    invitation.label || `Invitation ${invitation.invitation_id}`;

  async function revoke() {
    setPending(true);
    setError(null);
    try {
      const result = await api(
        `invitations/${revoking.authority}/${revoking.invitation_id}`,
        { method: "DELETE" },
      );
      setMessage(
        result.state === "revocation_pending"
          ? `Iota asked Omega to revoke ${name(revoking)}. Until Omega confirms, the invitation may still be redeemed.`
          : `${name(revoking)} was revoked.`,
      );
      revoked.current = true;
      setRevoking(null);
      invitations.reload();
    } catch (failure) {
      setError(failure);
    }
    setPending(false);
  }

  return (
    <section className="accounts-section" aria-labelledby="invitations-title">
      <header className="block-head">
        <div>
          <h2 id="invitations-title" ref={heading} tabIndex={-1}>
            Invitations
          </h2>
          <p>
            {omegaAccounts
              ? "Links that let someone create an account on this node"
              : "Configure Omega to issue invitations."}
          </p>
        </div>
        {omegaAccounts && (
          <div className="actions">
            <Button
              variant="outline"
              onClick={() => {
                setMessage(null);
                setCreating(true);
              }}
            >
              <Plus aria-hidden="true" /> Create invitation
            </Button>
          </div>
        )}
      </header>

      {invitations.error && (
        <Notice
          error={invitations.error}
          action={
            <Button variant="outline" size="sm" onClick={invitations.reload}>
              Retry
            </Button>
          }
        />
      )}

      <div aria-live="polite">{message && <Done>{message}</Done>}</div>
      {list?.length > 0 ? (
        <div
          className="table-frame"
          tabIndex={0}
          role="region"
          aria-label="Invitations table"
        >
          <Table className="stack-table" role="table">
            <TableHeader role="rowgroup">
              <TableRow role="row">
                <TableHead role="columnheader">Invitation</TableHead>
                <TableHead role="columnheader">State</TableHead>
                <TableHead role="columnheader">Expires</TableHead>
                <TableHead role="columnheader">
                  <span className="sr-only">Actions</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody role="rowgroup">
              {list.map((invitation) => (
                <TableRow
                  role="row"
                  key={`${invitation.authority}-${invitation.invitation_id}`}
                >
                  <TableCell role="cell" data-label="Invitation">
                    <strong>{name(invitation)}</strong>
                    <small>
                      Issued by{" "}
                      {invitation.authority === "iota" ? "Iota" : "Omega"}
                      {invitation.password_protected && (
                        <>
                          , <Lock size={12} aria-hidden="true" /> password
                        </>
                      )}
                    </small>
                  </TableCell>
                  <TableCell role="cell" data-label="State">
                    <Badge
                      variant={
                        invitation.state === "pending" ? "secondary" : "outline"
                      }
                    >
                      {displayName(invitation.state)}
                    </Badge>
                  </TableCell>
                  <TableCell role="cell" data-label="Expires">
                    {invitation.expires_at == null
                      ? "Never"
                      : dateTime.format(invitation.expires_at)}
                  </TableCell>
                  <TableCell role="cell" className="cell-action">
                    {omegaAccounts &&
                      invitation.authority === "omega" &&
                      invitation.state === "pending" && (
                        <Button
                          variant="outline"
                          size="sm"
                          aria-label={`Revoke ${name(invitation)}`}
                          onClick={() => {
                            setError(null);
                            setRevoking(invitation);
                          }}
                        >
                          Revoke
                        </Button>
                      )}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      ) : (
        <p className="quiet">
          {list ? (
            "No invitations yet."
          ) : invitations.error ? (
            "Invitations are unavailable."
          ) : (
            <>
              <Spinner /> Loading invitations…
            </>
          )}
        </p>
      )}

      <Modal
        open={creating}
        onClose={() => setCreating(false)}
        busy={busy}
        className="modal"
        labelledBy="invitation-title"
      >
        <CreateInvitation
          onCreated={invitations.reload}
          onClose={() => setCreating(false)}
          onBusy={setBusy}
        />
      </Modal>

      <Confirm
        title={revoking && `Revoke ${name(revoking)}?`}
        consequence="Iota asks Omega to revoke it. Once Omega confirms, nobody can redeem it."
        label="Revoke invitation"
        pending={pending}
        error={error}
        onConfirm={revoke}
        onCancel={() => {
          setRevoking(null);
          if (revoked.current) heading.current.focus();
          revoked.current = false;
        }}
      />
    </section>
  );
}

export function Accounts({ omegaAccounts }) {
  return (
    <div className="page">
      <h1 className="sr-only" tabIndex={-1}>
        Accounts
      </h1>
      <LocalUsers omegaAccounts={omegaAccounts} />
      <Invitations omegaAccounts={omegaAccounts} />
    </div>
  );
}

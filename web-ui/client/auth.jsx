import React, { useEffect, useState } from "react";
import { Button } from "@nonanium/ui/button";
import { Label } from "@nonanium/ui/label";
import { RadioGroup, RadioGroupItem } from "@nonanium/ui/radio-group";
import { Textarea } from "@nonanium/ui/textarea";
import { Info } from "lucide-react";
import { api } from "./api.js";
import { Field, Notice } from "./common.jsx";
import icon from "./iota.png";

// Lets password managers file the password under one entry.
function Username() {
  return (
    <input
      type="text"
      name="username"
      autoComplete="username"
      value="admin"
      readOnly
      hidden
    />
  );
}

export function Login({ method, message, onSignedIn, onConflict }) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(null);

  useEffect(() => {
    document.title = "Sign in | Iota";
  }, []);

  async function submit(event) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const body =
      method === "server_token"
        ? { token: data.get("token").trim() }
        : {
            password: data.get("password"),
            ...(method === "password_totp" && { code: data.get("code") }),
          };

    setPending(true);
    setError(null);
    try {
      await api("auth/login", { method: "POST", body });
      onSignedIn();
    } catch (failure) {
      setError(failure);
      setPending(false);
      if (failure.status === 409) onConflict(failure.message);
    }
  }

  return (
    <main className="gate">
      <section className="gate-panel" aria-labelledby="login-title">
        <img className="gate-logo" src={icon} alt="" />
        <h1 id="login-title">Sign in to Iota</h1>

        {error ? (
          <Notice error={error} />
        ) : (
          message && <Notice>{message}</Notice>
        )}
        <form className="gate-form" onSubmit={submit}>
          {method === "server_token" ? (
            <Field
              id="token"
              name="token"
              label="Server token"
              hint='Use the newest "Iota web UI server token:" line in the Iota log.'
              type="password"
              autoComplete="off"
              disabled={pending}
              required
              autoFocus
            />
          ) : (
            <>
              <Username />
              <Field
                id="current-password"
                name="password"
                label="Password"
                type="password"
                autoComplete="current-password"
                disabled={pending}
                required
                autoFocus
              />
              {method === "password_totp" && (
                <Field
                  id="code"
                  name="code"
                  label="One-time code"
                  inputMode="numeric"
                  autoComplete="one-time-code"
                  pattern="[0-9]{6}"
                  maxLength={6}
                  disabled={pending}
                  required
                />
              )}
            </>
          )}
          <Button type="submit" disabled={pending}>
            {pending ? "Signing in…" : "Sign in"}
          </Button>
        </form>
      </section>
    </main>
  );
}

const methods = [
  [
    "password",
    "Password",
    "Sign in with a password of at least 12 characters.",
  ],
  [
    "server_token",
    "Token",
    "Sign in with the token Iota writes to its log each time it starts.",
  ],
  [
    "none",
    "None",
    "Anyone who reaches the dashboard from an allowed address can use it.",
  ],
];

const titles = {
  method:
    "Choose how you want to authenticate yourself on this iota in the future",
  password: "Choose a password",
  server_token: "Choose how long you stay signed in",
  ips: "Choose who can reach this dashboard",
};

export function Setup({ message, onDone, onConflict }) {
  const [step, setStep] = useState("method");
  const [method, setMethod] = useState("password");
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [checked, setChecked] = useState(false);
  const [rememberDays, setRememberDays] = useState("30");
  const [allowedIps, setAllowedIps] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(null);
  const passwordProblem =
    [...password].length < 12
      ? "Use at least 12 characters."
      : new TextEncoder().encode(password).length > 1024
        ? "Use a shorter password. The limit is 1024 bytes."
        : null;
  const passwordError = checked ? passwordProblem : null;
  const mismatch = checked && confirmation !== password;

  useEffect(() => {
    document.title = "Set up sign-in | Iota";
  }, []);

  function next(event) {
    event.preventDefault();
    if (step === "method") return setStep(method === "none" ? "ips" : method);
    if (step === "password" && (passwordProblem || confirmation !== password))
      return setChecked(true);
    setStep("ips");
  }

  async function save(event) {
    event.preventDefault();
    const body = {
      method,
      allowed_ips: allowedIps.split(/[\s,]+/).filter(Boolean),
      ...(method === "password" && {
        password,
        password_confirmation: confirmation,
      }),
      ...(method === "server_token" && { remember_days: Number(rememberDays) }),
    };

    setPending(true);
    setError(null);
    try {
      await api("auth/setup", { method: "POST", body });
      onDone(
        null,
        "Sign-in is saved, but this address is not in the allowed list. Open the dashboard from a permitted address.",
      );
    } catch (failure) {
      setError(failure);
      setPending(false);
      if (failure.status === 409) onConflict(failure.message);
    }
  }

  const back = (
    <Button
      type="button"
      variant="ghost"
      disabled={pending}
      onClick={() => {
        setError(null);
        setStep(step === "ips" && method !== "none" ? method : "method");
      }}
    >
      Back
    </Button>
  );

  return (
    <main className="gate">
      <section className="gate-panel" aria-labelledby="setup-title">
        <img className="gate-logo" src={icon} alt="" />
        <h1 id="setup-title">{titles[step]}</h1>
        {message && !error && <Notice>{message}</Notice>}

        {step === "method" && (
          <form className="gate-form gate-form--wide" onSubmit={next}>
            <RadioGroup
              aria-labelledby="setup-title"
              value={method}
              onValueChange={setMethod}
            >
              {methods.map(([id, title, text]) => (
                <label key={id} className="method">
                  <RadioGroupItem value={id} />
                  <span>
                    <strong>{title}</strong>
                    <span>{text}</span>
                  </span>
                </label>
              ))}
            </RadioGroup>
            <div className="setup-actions">
              <Button type="submit">Continue</Button>
            </div>
          </form>
        )}

        {step === "password" && (
          <form className="gate-form gate-form--wide" onSubmit={next}>
            <Username />
            <Field
              id="new-password"
              name="password"
              label="Password"
              hint={passwordError ?? "At least 12 characters."}
              type="password"
              autoComplete="new-password"
              minLength={12}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              data-error={passwordError ? true : undefined}
              required
            />
            <Field
              id="confirm-password"
              name="password_confirmation"
              label="Confirm password"
              hint={
                mismatch
                  ? "Passwords don't match. Enter the same password twice."
                  : undefined
              }
              type="password"
              autoComplete="new-password"
              value={confirmation}
              onChange={(event) => setConfirmation(event.target.value)}
              onBlur={() => confirmation && setChecked(true)}
              data-error={mismatch || undefined}
              required
            />
            <div className="setup-actions">
              {back}
              <Button type="submit">Continue</Button>
            </div>
          </form>
        )}

        {step === "server_token" && (
          <form className="gate-form gate-form--wide" onSubmit={next}>
            <Field
              id="remember-days"
              name="remember_days"
              label="Stay signed in for (days)"
              hint="0 signs you out when the browser closes."
              type="number"
              inputMode="numeric"
              min={0}
              max={365}
              step={1}
              value={rememberDays}
              onChange={(event) => setRememberDays(event.target.value)}
              required
            />
            <div className="setup-actions">
              {back}
              <Button type="submit">Continue</Button>
            </div>
          </form>
        )}

        {step === "ips" && (
          <form className="gate-form gate-form--wide" onSubmit={save}>
            <fieldset className="gate-fields" disabled={pending}>
              <div className="field">
                <div className="field-label">
                  <Label htmlFor="allowed-ips">Allowed addresses</Label>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    className="field-help-trigger"
                    popoverTarget="allowed-ips-help"
                  >
                    <Info aria-hidden="true" />
                    <span className="sr-only">About allowed addresses</span>
                  </Button>
                  <div
                    id="allowed-ips-help"
                    className="field-help"
                    popover="auto"
                  >
                    <ul className="setup-hints">
                      <li>IP addresses or CIDR ranges, one per line.</li>
                      <li>
                        Empty allows only the server's loopback addresses.
                      </li>
                      <li>
                        VPN access also needs IOTA_UI_BIND set on the server.
                      </li>
                      <li>Include 127.0.0.1 to keep local access.</li>
                    </ul>
                  </div>
                </div>
                <Textarea
                  id="allowed-ips"
                  name="allowed_ips"
                  rows={3}
                  placeholder="100.64.0.0/10"
                  autoComplete="off"
                  spellCheck={false}
                  value={allowedIps}
                  onChange={(event) => setAllowedIps(event.target.value)}
                />
              </div>

              {error && <Notice error={error} />}
              <div className="setup-actions">
                {back}
                <Button type="submit">
                  {pending ? "Saving…" : "Finish setup"}
                </Button>
              </div>
            </fieldset>
          </form>
        )}
      </section>
    </main>
  );
}

import React, { useEffect, useRef, useState } from "react";
import { Alert, AlertDescription } from "@nonanium/ui/alert";
import { Button } from "@nonanium/ui/button";
import { Input } from "@nonanium/ui/input";
import { Label } from "@nonanium/ui/label";
import {
  Check,
  Clock,
  CircleAlert,
  CircleCheck,
  CircleX,
  Copy,
  LoaderCircle,
  TriangleAlert,
} from "lucide-react";
import { displayName } from "./api.js";

export function Notice({ error, children = error?.message, action }) {
  return (
    <Alert variant="destructive" className="notice">
      <CircleAlert />
      <AlertDescription>
        <span>{children}</span>
        {action}
      </AlertDescription>
    </Alert>
  );
}

export function Field({ id, label, hint, ...input }) {
  return (
    <div className="field">
      <Label htmlFor={id}>{label}</Label>
      <Input
        id={id}
        variant="outline"
        aria-describedby={hint ? `${id}-hint` : undefined}
        {...input}
      />
      {hint && <p id={`${id}-hint`}>{hint}</p>}
    </div>
  );
}

export function Spinner() {
  return <LoaderCircle className="spinner" size={16} aria-hidden="true" />;
}

export function Modal({
  open,
  onClose,
  busy = false,
  className,
  labelledBy,
  closedby = "closerequest",
  children,
}) {
  const ref = useRef();

  useEffect(() => {
    const dialog = ref.current;
    if (open && !dialog.open) dialog.showModal();
    if (!open && dialog.open) dialog.close();
  }, [open]);

  return (
    <dialog
      ref={ref}
      className={className}
      aria-labelledby={labelledBy}
      closedby={busy ? "none" : closedby}
      onCancel={(event) => {
        if (busy && event.target === event.currentTarget)
          event.preventDefault();
      }}
      onClose={(event) => event.target === event.currentTarget && onClose()}
      onClick={(event) => {
        if (
          busy ||
          closedby !== "any" ||
          "closedBy" in HTMLDialogElement.prototype
        )
          return;
        const box = event.currentTarget.getBoundingClientRect();
        const outside =
          event.clientX < box.left ||
          event.clientX > box.right ||
          event.clientY < box.top ||
          event.clientY > box.bottom;
        if (event.target === event.currentTarget && outside)
          event.currentTarget.close();
      }}
    >
      {open && children}
    </dialog>
  );
}

const healthIcons = {
  neutral: Clock,
  healthy: CircleCheck,
  degraded: TriangleAlert,
  failed: CircleX,
};

export function HealthLabel({ status, children = displayName(status) }) {
  const Icon = healthIcons[status] ?? TriangleAlert;
  return (
    <span className="health" data-tone={status}>
      <Icon size={15} aria-hidden="true" />
      {children}
    </span>
  );
}

export function CopyButton({ text, label }) {
  const [result, setResult] = useState("");
  const timer = useRef();

  useEffect(() => () => clearTimeout(timer.current), []);

  async function copy() {
    clearTimeout(timer.current);
    try {
      await navigator.clipboard.writeText(text);
      setResult("Copied");
    } catch {
      setResult(
        navigator.clipboard
          ? "Copy failed. Select the text instead."
          : "Copying needs HTTPS or localhost. Select the text instead.",
      );
    }
    timer.current = setTimeout(() => setResult(""), 2500);
  }

  return (
    <span className="copy">
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={copy}
        aria-label={label}
      >
        {result === "Copied" ? (
          <Check aria-hidden="true" />
        ) : (
          <Copy aria-hidden="true" />
        )}
        Copy
      </Button>
      <span className="copy-result" role="status">
        {result}
      </span>
    </span>
  );
}

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });

export function since(timestamp) {
  if (!Number.isFinite(timestamp)) return "";
  const seconds = Math.round((timestamp - Date.now()) / 1000);
  const size = Math.abs(seconds);
  if (size < 60) return relative.format(seconds, "second");
  if (size < 3_600) return relative.format(Math.round(seconds / 60), "minute");
  if (size < 86_400)
    return relative.format(Math.round(seconds / 3_600), "hour");
  return relative.format(Math.round(seconds / 86_400), "day");
}

export function isoTime(timestamp) {
  const date = new Date(timestamp);
  return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
}

export const dateTime = new Intl.DateTimeFormat(undefined, {
  dateStyle: "medium",
  timeStyle: "short",
});

const byteFormats = [
  "byte",
  "kilobyte",
  "megabyte",
  "gigabyte",
  "terabyte",
].map(
  (unit, power) =>
    new Intl.NumberFormat(undefined, {
      style: "unit",
      unit,
      unitDisplay: "short",
      maximumFractionDigits: power ? 1 : 0,
    }),
);

export function bytes(value) {
  if (!Number.isFinite(value)) return "Unknown";
  const power = Math.min(
    byteFormats.length - 1,
    Math.floor(Math.log10(Math.max(1, value)) / 3),
  );
  return byteFormats[power].format(value / 1000 ** power);
}

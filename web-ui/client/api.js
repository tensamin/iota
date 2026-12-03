import { useEffect, useRef, useState } from "react";

export async function api(resource, { method = "GET", body, signal } = {}) {
  const response = await fetch(`/api/${resource}`, {
    method,
    signal,
    headers: body !== undefined ? { "Content-Type": "application/json" } : {},
    body: JSON.stringify(body),
  }).catch((failure) => {
    if (signal?.aborted) throw failure;
    throw new Error("Cannot reach Iota. Check that it is still running.");
  });

  if (response.status === 204) return;
  if (!response.ok) {
    const result = response.headers
      .get("Content-Type")
      ?.includes("application/json")
      ? await response.json()
      : null;
    throw Object.assign(
      new Error(result?.error ?? `Iota request failed (${response.status}).`),
      {
        status: response.status,
      },
    );
  }

  return response.json();
}

export function useResource(resource, interval = 0) {
  const [value, setValue] = useState(null);
  const [error, setError] = useState(null);
  const [revision, setRevision] = useState(0);
  const active = useRef(null);

  useEffect(() => {
    const controller = new AbortController();
    active.current = controller;
    let timeout;

    async function load() {
      try {
        const result = await api(resource, {
          signal: controller.signal,
        });
        if (controller.signal.aborted) return;
        setValue(result);
        setError(null);
      } catch (failure) {
        if (controller.signal.aborted) return;
        setError(failure);
      }
      if (interval) timeout = setTimeout(load, interval);
    }

    load();
    return () => {
      controller.abort();
      clearTimeout(timeout);
    };
  }, [resource, interval, revision]);

  function reload(update) {
    active.current?.abort();
    if (typeof update === "function") setValue(update);
    setRevision((current) => current + 1);
  }

  return { value, error, reload };
}

export function displayName(value) {
  if (!value) return "Unknown";
  const words = value.replaceAll("_", " ");
  return words[0].toUpperCase() + words.slice(1);
}

import * as Sentry from "@sentry/browser";

/**
 * Loupe App — Strictly Opt-In, GDPR-Compliant Telemetry & Crash Reporting
 *
 * - Both Umami (usage analytics) and GlitchTip (crash/error reporting) are
 *   self-hosted by Loupe on OVHcloud EU and are DISABLED BY DEFAULT.
 * - Zero network requests leave the device unless the user explicitly opts in
 *   under Settings → Privacy & Diagnostics.
 * - Never transmits user IDs, emails, device serials, filesystem paths, or
 *   skin/capture measurement data.
 */

const KEY_ANALYTICS = "loupe.telemetry.analytics_opt_in";
const KEY_CRASHES = "loupe.telemetry.crashes_opt_in";
const KEY_OFFLINE_QUEUE = "loupe.telemetry.umami_queue";

export const UMAMI_ENDPOINT = "https://cloud.loupe.care/_u/api/send";
export const UMAMI_BATCH_ENDPOINT = "https://cloud.loupe.care/_u/api/batch";
export const UMAMI_APP_WEBSITE_ID = "def4e92c-3536-46e8-8063-d856ac962444";
export const GLITCHTIP_APP_DSN =
  "https://8b361eede016469390a716a336cbef66@bug-report.loupe.care/1";

const APP_VERSION = "0.1.0";
const MAX_QUEUE_LEN = 100;

let sentryInitialized = false;

export interface TelemetryPrefs {
  analyticsOptIn: boolean;
  crashesOptIn: boolean;
}

export function getTelemetryPrefs(): TelemetryPrefs {
  try {
    return {
      analyticsOptIn: localStorage.getItem(KEY_ANALYTICS) === "true",
      crashesOptIn: localStorage.getItem(KEY_CRASHES) === "true",
    };
  } catch {
    return { analyticsOptIn: false, crashesOptIn: false };
  }
}

export function setAnalyticsOptIn(enabled: boolean): void {
  try {
    localStorage.setItem(KEY_ANALYTICS, enabled ? "true" : "false");
    if (!enabled) {
      localStorage.removeItem(KEY_OFFLINE_QUEUE);
    }
  } catch {
    // ignore storage errors
  }
  if (enabled) {
    void flushOfflineQueue();
  }
}

export function setCrashReportingOptIn(enabled: boolean): void {
  try {
    localStorage.setItem(KEY_CRASHES, enabled ? "true" : "false");
  } catch {
    // ignore storage errors
  }
  if (enabled) {
    initCrashReportingIfOptedIn();
  } else if (sentryInitialized) {
    // Close active client so no further events are sent
    const client = Sentry.getClient();
    if (client) {
      void client.close(1000);
    }
    sentryInitialized = false;
  }
}

function detectPlatform(): string {
  const ua = (navigator.userAgent || "").toLowerCase();
  if (ua.includes("iphone") || ua.includes("ipad")) return "ios";
  if (ua.includes("android")) return "android";
  if (ua.includes("mac")) return "macos";
  if (ua.includes("win")) return "windows";
  if (ua.includes("linux")) return "linux";
  return "unknown";
}

function scrubString(input: string): string {
  return input
    // Redact emails
    .replace(/[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}/gi, "[redacted-email]")
    // Redact local user home paths (macOS / Linux / Windows)
    .replace(/\/Users\/[^/\s]+/g, "/Users/[redacted]")
    .replace(/\/home\/[^/\s]+/g, "/home/[redacted]")
    .replace(/[A-Za-z]:\\Users\\[^\\\s]+/g, "C:\\Users\\[redacted]")
    // Redact bearer/JWT tokens
    .replace(/eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/g, "[redacted-jwt]");
}

export function initCrashReportingIfOptedIn(): void {
  const { crashesOptIn } = getTelemetryPrefs();
  if (!crashesOptIn || sentryInitialized || !GLITCHTIP_APP_DSN) {
    return;
  }
  Sentry.init({
    dsn: GLITCHTIP_APP_DSN,
    release: `loupe-app@${APP_VERSION}`,
    environment: "production",
    maxBreadcrumbs: 20,
    beforeSend(event) {
      if (!getTelemetryPrefs().crashesOptIn) {
        return null;
      }
      // Strip all potentially identifying fields (GDPR data minimization)
      delete event.user;
      if (event.request) {
        delete event.request.cookies;
        delete event.request.headers;
        delete event.request.query_string;
      }
      if (event.message) {
        event.message = scrubString(event.message);
      }
      if (event.exception?.values) {
        for (const ex of event.exception.values) {
          if (ex.value) ex.value = scrubString(ex.value);
        }
      }
      if (event.breadcrumbs) {
        event.breadcrumbs = event.breadcrumbs.map((b) => ({
          ...b,
          message: b.message ? scrubString(b.message) : b.message,
          data: undefined,
        }));
      }
      return event;
    },
  });
  sentryInitialized = true;
}

export function captureAppError(err: unknown, area?: string): void {
  if (!getTelemetryPrefs().crashesOptIn) return;
  if (!sentryInitialized) initCrashReportingIfOptedIn();
  if (!sentryInitialized) return;
  Sentry.withScope((scope) => {
    if (area) scope.setTag("area", area);
    scope.setTag("platform", detectPlatform());
    Sentry.captureException(err);
  });
}

interface UmamiQueuedEvent {
  type: "event";
  payload: Record<string, unknown>;
}

function enqueueOffline(item: UmamiQueuedEvent): void {
  try {
    const raw = localStorage.getItem(KEY_OFFLINE_QUEUE);
    const list: UmamiQueuedEvent[] = raw ? JSON.parse(raw) : [];
    list.push(item);
    if (list.length > MAX_QUEUE_LEN) {
      list.splice(0, list.length - MAX_QUEUE_LEN);
    }
    localStorage.setItem(KEY_OFFLINE_QUEUE, JSON.stringify(list));
  } catch {
    // ignore
  }
}

export async function flushOfflineQueue(): Promise<void> {
  if (!getTelemetryPrefs().analyticsOptIn || !navigator.onLine) return;
  let list: UmamiQueuedEvent[] = [];
  try {
    const raw = localStorage.getItem(KEY_OFFLINE_QUEUE);
    if (!raw) return;
    list = JSON.parse(raw);
    if (!Array.isArray(list) || list.length === 0) return;
    localStorage.removeItem(KEY_OFFLINE_QUEUE);
  } catch {
    return;
  }

  try {
    const res = await fetch(UMAMI_BATCH_ENDPOINT, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(list),
      keepalive: true,
    });
    if (!res.ok) {
      localStorage.setItem(KEY_OFFLINE_QUEUE, JSON.stringify(list.slice(-MAX_QUEUE_LEN)));
    }
  } catch {
    try {
      localStorage.setItem(KEY_OFFLINE_QUEUE, JSON.stringify(list.slice(-MAX_QUEUE_LEN)));
    } catch {
      // ignore
    }
  }
}

function buildUmamiBody(
  url: string,
  title: string,
  name?: string,
  data?: Record<string, string | number | boolean>
): UmamiQueuedEvent {
  const payload: Record<string, unknown> = {
    website: UMAMI_APP_WEBSITE_ID,
    hostname: "app.loupe.care",
    language: navigator.language || "en-US",
    screen: `${window.screen?.width || 0}x${window.screen?.height || 0}`,
    url,
    title,
    timestamp: Math.floor(Date.now() / 1000),
  };
  if (name) {
    payload.name = name;
  }
  payload.data = {
    platform: detectPlatform(),
    app_version: APP_VERSION,
    ...(data || {}),
  };
  return { type: "event", payload };
}

async function dispatchUmami(item: UmamiQueuedEvent): Promise<void> {
  if (!getTelemetryPrefs().analyticsOptIn) return;
  if (!navigator.onLine) {
    enqueueOffline(item);
    return;
  }
  try {
    const res = await fetch(UMAMI_ENDPOINT, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(item),
      keepalive: true,
    });
    if (!res.ok) {
      enqueueOffline(item);
    }
  } catch {
    enqueueOffline(item);
  }
}

export function trackScreen(path: string, title: string): void {
  if (!getTelemetryPrefs().analyticsOptIn) return;
  void dispatchUmami(buildUmamiBody(path, title));
}

export function trackEvent(
  name: string,
  data?: Record<string, string | number | boolean>,
  path = "/app"
): void {
  if (!getTelemetryPrefs().analyticsOptIn) return;
  void dispatchUmami(buildUmamiBody(path, name, name, data));
}

export function initTelemetry(): void {
  initCrashReportingIfOptedIn();
  if (getTelemetryPrefs().analyticsOptIn) {
    void flushOfflineQueue();
  }
  window.addEventListener("online", () => {
    void flushOfflineQueue();
  });
}

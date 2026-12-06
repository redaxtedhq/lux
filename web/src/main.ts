import "./main.css";
import { Elm, type Ports } from "./Main.elm";

// <lux-modal> opens the <dialog> inside it as a modal as soon as Elm renders
// it: showModal() is a method call, which Elm can't make. Elm closes a dialog
// by no longer rendering it, which skips the browser's own close, so focus is
// handed back here to whatever had it before. See Ui/Dialog.elm.
customElements.define(
  "lux-modal",
  class extends HTMLElement {
    private returnFocusTo: HTMLElement | null = null;

    connectedCallback(): void {
      const dialog = this.querySelector<HTMLDialogElement>(":scope > dialog");
      if (!dialog || dialog.open) return;

      this.returnFocusTo =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }

    disconnectedCallback(): void {
      // The opener may have gone too (a removed library's button).
      if (this.returnFocusTo?.isConnected) this.returnFocusTo.focus();
      this.returnFocusTo = null;
    }
  },
);

// <lux-time> shows a time the way the user's preferences say. The browser
// formats it, because it knows each time zone's rules: Elm's Time.here is
// today's offset, which is an hour off for half the year's dates. Elm sets the
// attributes (see Format.elm); `time-zone` is left out for the browser's own,
// and a name the browser doesn't know falls back to it.
customElements.define(
  "lux-time",
  class extends HTMLElement {
    static observedAttributes = ["datetime", "format", "date-format", "time-format", "time-zone"];

    connectedCallback(): void {
      this.render();
    }

    attributeChangedCallback(): void {
      if (this.isConnected) this.render();
    }

    private render(): void {
      // Without one, nothing: `new Date(null)` would be 1970.
      const datetime = this.getAttribute("datetime");
      const time = datetime === null ? null : new Date(datetime);
      if (time === null || Number.isNaN(time.getTime())) {
        this.textContent = "";
        return;
      }

      const timeZone = knownZone(this.getAttribute("time-zone"));

      this.textContent = formatTime(time, {
        withTime: this.getAttribute("format") === "date-time",
        dateFormat: this.getAttribute("date-format"),
        timeFormat: this.getAttribute("time-format"),
        timeZone,
      });

      this.title = new Intl.DateTimeFormat("en-US", {
        dateStyle: "full",
        timeStyle: "long",
        timeZone,
      }).format(time);
    }
  },
);

// <lux-copy for="id"> copies the text of the element with that id when the
// button inside it is clicked, then marks itself `data-copied` (or
// `data-failed`) for two seconds, which the labels Elm renders follow. Elm
// can't reach the clipboard. See Page/MediaFile.elm.
customElements.define(
  "lux-copy",
  class extends HTMLElement {
    private timer: number | undefined;

    connectedCallback(): void {
      this.addEventListener("click", this.onClick);
    }

    disconnectedCallback(): void {
      this.removeEventListener("click", this.onClick);
      clearTimeout(this.timer);
    }

    private onClick = async (event: MouseEvent): Promise<void> => {
      if (!(event.target instanceof Element) || !event.target.closest("button")) return;

      const id = this.getAttribute("for");
      const source = id === null ? null : document.getElementById(id);
      const copied = source ? await copyText(source.textContent ?? "") : false;

      delete this.dataset.copied;
      delete this.dataset.failed;
      this.dataset[copied ? "copied" : "failed"] = "";

      clearTimeout(this.timer);
      this.timer = setTimeout(() => {
        delete this.dataset.copied;
        delete this.dataset.failed;
      }, 2000);
    };
  },
);

// The clipboard API exists only on secure origins, and Lūx is often reached
// over plain HTTP on a home network, so there's the old way as well: select
// the text in an off-screen <textarea> and ask the browser to copy it.
async function copyText(text: string): Promise<boolean> {
  // Absent on plain HTTP, whatever the types say.
  if (navigator.clipboard && window.isSecureContext) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Denied: try the old way.
    }
  }

  const focused = document.activeElement;
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";

  document.body.append(area);
  area.select();

  try {
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    area.remove();
    if (focused instanceof HTMLElement) focused.focus();
  }
}

// The zone, if the browser knows it; otherwise undefined, which is the
// browser's own.
function knownZone(zone: string | null): string | undefined {
  if (!zone) return undefined;

  try {
    new Intl.DateTimeFormat("en-US", { timeZone: zone });
    return zone;
  } catch {
    return undefined;
  }
}

interface TimeFormat {
  /** With the time of day, or the date alone. */
  withTime: boolean;
  /** "month_day_year", "day_month_year" or "year_month_day" (the preferences' values). */
  dateFormat: string | null;
  /** "twenty_four_hour" or "twelve_hour". */
  timeFormat: string | null;
  /** An IANA zone, or undefined for the browser's own. */
  timeZone: string | undefined;
}

// "Dec 6, 2026", "6 Dec 2026" or "2026-12-06", then ", 14:05" or ", 2:05 PM"
// ("2026-12-06 14:05" without the comma).
function formatTime(
  time: Date,
  { withTime, dateFormat, timeFormat, timeZone }: TimeFormat,
): string {
  const twelveHour = timeFormat === "twelve_hour";

  const parts: Partial<Record<Intl.DateTimeFormatPartTypes, string>> = Object.fromEntries(
    new Intl.DateTimeFormat("en-US", {
      timeZone,
      year: "numeric",
      month: dateFormat === "year_month_day" ? "2-digit" : "short",
      day: dateFormat === "year_month_day" ? "2-digit" : "numeric",
      hour: twelveHour ? "numeric" : "2-digit",
      minute: "2-digit",
      hourCycle: twelveHour ? "h12" : "h23",
    })
      .formatToParts(time)
      .map(({ type, value }) => [type, value]),
  );

  const date =
    dateFormat === "year_month_day"
      ? `${parts.year}-${parts.month}-${parts.day}`
      : dateFormat === "day_month_year"
        ? `${parts.day} ${parts.month} ${parts.year}`
        : `${parts.month} ${parts.day}, ${parts.year}`;

  if (!withTime) return date;

  const clock = twelveHour
    ? `${parts.hour}:${parts.minute} ${parts.dayPeriod}`
    : `${parts.hour}:${parts.minute}`;

  return dateFormat === "year_month_day" ? `${date} ${clock}` : `${date}, ${clock}`;
}

numberRequests();

const isApple = /Mac|iPhone|iPad/.test(navigator.platform);
const app = Elm.Main.init({ flags: { ...timeZones(), searchShortcut: isApple ? "⌘K" : "Ctrl K" } });

followEvents(app.ports);
listenForSearch(app.ports);

// The zones to choose from in Settings, and the browser's own.
function timeZones(): { timeZones: string[]; browserTimeZone: string } {
  const browserTimeZone = Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC";
  // Missing from older browsers, whatever the types say.
  const known =
    typeof Intl.supportedValuesOf === "function" ? Intl.supportedValuesOf("timeZone") : [];
  const zones = new Set([...known, "UTC", browserTimeZone]);

  return { timeZones: [...zones].sort(), browserTimeZone };
}

// Keeps the server's event stream open and hands each event's JSON to Elm,
// which decodes it (see EventStream.elm). The browser retries a stream that
// drops by itself, but gives up for good when an attempt gets an answer that
// isn't a stream (a proxy's 502 while the server restarts), so then it's
// reopened here, waiting longer after each failure, up to half a minute.
function followEvents(ports: Ports | undefined): void {
  // Elm leaves out ports nothing subscribes to.
  const { serverEvent, eventStreamChanged } = ports ?? {};
  if (!serverEvent || !eventStreamChanged) return;

  const shortestWait = 1000;
  const longestWait = 30_000;
  let wait = shortestWait;

  const open = (): void => {
    const source = new EventSource("/api/events");

    source.addEventListener("open", () => {
      wait = shortestWait;
      eventStreamChanged.send(true);
    });

    source.addEventListener("message", (event: MessageEvent<string>) =>
      serverEvent.send(event.data),
    );

    source.addEventListener("error", () => {
      eventStreamChanged.send(false);

      if (source.readyState === EventSource.CLOSED) {
        setTimeout(open, wait);
        wait = Math.min(wait * 2, longestWait);
      }
    });
  };

  open();
}

// The search palette's shortcuts: ⌘K (Ctrl K elsewhere) from anywhere, and
// "/" outside a text field. They're caught here so that the browser doesn't
// act on them too (Ctrl K focuses its address bar in some browsers). See
// SearchPalette.elm.
function listenForSearch(ports: Ports | undefined): void {
  const searchShortcutPressed = ports?.searchShortcutPressed;
  if (!searchShortcutPressed) return;

  document.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.isComposing || event.repeat) return;

    const modifier = isApple ? event.metaKey : event.ctrlKey;
    const isPalette =
      modifier && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "k";
    const isSlash =
      event.key === "/" &&
      !event.metaKey &&
      !event.ctrlKey &&
      !event.altKey &&
      !isTyping(event.target);
    if (!isPalette && !isSlash) return;

    // Not over another modal (a library's form), nor over the palette itself.
    if (document.querySelector("dialog[open]")) return;

    event.preventDefault();
    searchShortcutPressed.send(null);
  });
}

function isTyping(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || target.closest("input, textarea, select") !== null)
  );
}

// WebKit merges a request with an identical one still on its way, and gives
// both the first one's answer, which can be from before whatever prompted the
// second (a page fetching again because a scan has just finished got the scan
// as running). Caching headers don't stop it; a header that differs does, so
// every request Elm sends is numbered. See docs/architecture.md, "API
// conventions".
function numberRequests(): void {
  const send = XMLHttpRequest.prototype.send;
  let sent = 0;

  XMLHttpRequest.prototype.send = function (
    this: XMLHttpRequest,
    body?: Document | XMLHttpRequestBodyInit | null,
  ) {
    sent += 1;
    this.setRequestHeader("x-lux-request", String(sent));

    return send.call(this, body);
  };
}

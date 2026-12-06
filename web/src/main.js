import "./main.css";
import { Elm } from "./Main.elm";

// <lux-modal> opens the <dialog> inside it as a modal as soon as Elm renders
// it: showModal() is a method call, which Elm can't make. Elm closes a dialog
// by no longer rendering it, which skips the browser's own close, so focus is
// handed back here to whatever had it before. See Ui/Dialog.elm.
customElements.define(
  "lux-modal",
  class extends HTMLElement {
    connectedCallback() {
      const dialog = this.querySelector(":scope > dialog");
      if (!dialog || dialog.open) return;
      this.returnFocusTo = document.activeElement;
      dialog.showModal();
    }

    disconnectedCallback() {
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

    connectedCallback() {
      this.render();
    }

    attributeChangedCallback() {
      if (this.isConnected) this.render();
    }

    render() {
      const time = new Date(this.getAttribute("datetime"));
      if (Number.isNaN(time.getTime())) {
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

// The zone, if the browser knows it; otherwise undefined, which is the
// browser's own.
function knownZone(zone) {
  if (!zone) return undefined;
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: zone });
    return zone;
  } catch {
    return undefined;
  }
}

// "Dec 6, 2026", "6 Dec 2026" or "2026-12-06", then ", 14:05" or ", 2:05 PM"
// ("2026-12-06 14:05" without the comma).
function formatTime(time, { withTime, dateFormat, timeFormat, timeZone }) {
  const twelveHour = timeFormat === "twelve_hour";
  const parts = Object.fromEntries(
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

const app = Elm.Main.init({ flags: timeZones() });
followEvents(app.ports);

// The zones to choose from in Settings, and the browser's own.
function timeZones() {
  const browserTimeZone = Intl.DateTimeFormat().resolvedOptions().timeZone ?? "UTC";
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
function followEvents(ports) {
  // Elm leaves out ports nothing subscribes to.
  if (!ports?.serverEvent || !ports.eventStreamChanged) return;

  const shortestWait = 1000;
  const longestWait = 30_000;
  let wait = shortestWait;

  const open = () => {
    const source = new EventSource("/api/events");
    source.addEventListener("open", () => {
      wait = shortestWait;
      ports.eventStreamChanged.send(true);
    });
    source.addEventListener("message", (event) => ports.serverEvent.send(event.data));
    source.addEventListener("error", () => {
      ports.eventStreamChanged.send(false);
      if (source.readyState === EventSource.CLOSED) {
        setTimeout(open, wait);
        wait = Math.min(wait * 2, longestWait);
      }
    });
  };

  open();
}

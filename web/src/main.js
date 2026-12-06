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

const app = Elm.Main.init();
followEvents(app.ports);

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
